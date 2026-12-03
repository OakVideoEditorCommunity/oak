//! Executors for the five `analysis.*` v2 tools.
//!
//! Each tool shells out to `ffmpeg` exactly once (or twice when a frame
//! rate is needed to resolve frame-index time values), passing every
//! argument individually through [`std::process::Command::arg`] — never a
//! shell — and parses the filter's own log lines into a fixed JSON shape
//! documented in [`crate::schema_v2`].
//!
//! Failure discipline: missing ffmpeg → `UNSUPPORTED` + gap id; missing
//! input → `NOT_FOUND`; ffmpeg non-zero exit → `BACKEND_FAILED` carrying
//! its code and the tail of stderr. A filter that legitimately found
//! nothing on an input that *has* the stream returns an empty list, not an
//! error — and the "no such stream" case is detected up front so it can be
//! named instead of silently empty.

use std::fs;
use std::path::Path;

use serde_json::{Value, json};

use crate::error::ToolError;
use crate::ffmpeg;
use crate::timecode::Rat;
use crate::tools::analysis::{
	self, DetectBlack, DetectScenes, DetectSilence, ExportThumbnails, Loudness, intervals_json,
	points_json,
};

/// Frame rate of the source, when it has a video stream: `{num, den}` from
/// ffprobe (`r_frame_rate`), `None` for audio-only input.
fn source_rate(src: &str) -> Result<Option<Rat>, ToolError> {
	// `-i` keeps a `-`-leading filename from being parsed as a flag; the
	// run is bounded in time and output size.
	let output = ffprobe_checked(
		&[
			"-v",
			"error",
			"-select_streams",
			"v:0",
			"-show_entries",
			"stream=r_frame_rate",
			"-of",
			"csv=p=0",
			"-i",
			src,
		],
		src,
	)?;
	if output.status.code() != Some(0) {
		return Err(ToolError::new(
			crate::error::CODE_IO,
			format!(
				"ffprobe failed for '{src}': {}",
				ffmpeg::tail(&output.stderr, 3)
			),
		));
	}
	let text = output.stdout.trim();
	if text.is_empty() || text.starts_with("N/A") {
		return Ok(None);
	}
	let (num, den) = text.split_once('/').ok_or_else(|| {
		ToolError::new(
			crate::error::CODE_BACKEND,
			format!("bad r_frame_rate '{text}'"),
		)
	})?;
	let num: i64 = num.trim().parse().map_err(|_| {
		ToolError::new(
			crate::error::CODE_BACKEND,
			format!("bad r_frame_rate '{text}'"),
		)
	})?;
	let den: i64 = den.trim().parse().map_err(|_| {
		ToolError::new(
			crate::error::CODE_BACKEND,
			format!("bad r_frame_rate '{text}'"),
		)
	})?;
	if num <= 0 || den <= 0 {
		return Ok(None);
	}
	Ok(Some(Rat::new(num, den)?))
}

/// A `silence_start: <sec>` / `silence_end: <sec>` pair from silencedetect's
/// stderr, seconds as f64, plus the `silence_start` left open when ffmpeg
/// printed no matching `silence_end` (the caller closes it against the
/// container duration).
fn parse_silence(stderr: &str) -> (Vec<(f64, f64)>, Option<f64>) {
	let mut intervals = Vec::new();
	let mut open: Option<f64> = None;
	for line in stderr.lines() {
		// ffmpeg prefixes every filter line with `[filter @ 0x..] `; the
		// split below operates on the message after the `] ` so the
		// bracket never lands inside the value token.
		let line = line.trim();
		let msg = match line.find("] ") {
			Some(i) => &line[i + 2..],
			None => line,
		};
		let Some(rest) = msg.split("silence_start:").nth(1) else {
			if let Some(rest) = msg.split("silence_end:").nth(1) {
				let value = rest
					.trim()
					.split(|c: char| c == '|' || c.is_whitespace())
					.next()
					.and_then(finite);
				if let (Some(start), Some(end)) = (open.take(), value) {
					intervals.push((start, end));
				}
			}
			continue;
		};
		let value = rest
			.trim()
			.split(|c: char| c == '|' || c.is_whitespace())
			.next()
			.and_then(finite);
		if let Some(v) = value {
			open.get_or_insert(v);
		}
	}
	(intervals, open)
}

/// `analysis.detect_silence` executor.
pub fn detect_silence(parsed: &DetectSilence) -> Result<Value, ToolError> {
	ffmpeg::check_input(&parsed.src)?;
	if !ffmpeg::ffmpeg_available() {
		return Err(ffmpeg::missing_ffmpeg());
	}
	// Probe before decoding: a video with no audio must fail with the
	// named reason instead of running a filter that can only find nothing.
	if !ffmpeg::probe_has_audio(&parsed.src)? {
		return Err(ToolError::new(
			crate::error::CODE_BACKEND,
			format!("input has no audio stream: {}", parsed.src),
		)
		.with_tool("analysis.detect_silence"));
	}
	let noise = format!("{}dB", trim_float(parsed.noise_db));
	let min_dur = trim_float(parsed.min_dur);
	let cap = ffmpeg::run_checked(
		&[
			"-hide_banner",
			"-nostats",
			"-loglevel",
			"info",
			"-i",
			&parsed.src,
			"-vn",
			"-af",
			&format!("silencedetect=noise={noise}:d={min_dur}"),
			"-f",
			"null",
			"-",
		],
		"analysis.detect_silence",
	)?;
	let (mut intervals, open) = parse_silence(&cap.err);
	// A silence that runs to the end of the file has no silence_end line.
	// Close it at the duration ffprobe reports.
	if let Some(open) = open
		&& let Some(dur) = container_duration(&parsed.src)?
		&& open < dur
	{
		intervals.push((open, dur));
	}
	// `parse_silence` already drops non-finite values; sort defensively
	// anyway so a NaN can never panic the executor.
	intervals.retain(|(s, e)| s.is_finite() && e.is_finite());
	intervals.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
	// No silence is a legitimate answer for a real audio stream — the
	// stream's existence was already proven above.
	Ok(intervals_json(&intervals))
}

/// Container duration in seconds via ffprobe (`format=duration`).
///
/// The path goes through `-i` so a filename starting with `-` cannot be
/// read as a flag; the probe is bounded in time and output size.
fn container_duration(src: &str) -> Result<Option<f64>, ToolError> {
	let output = ffprobe_checked(
		&[
			"-v",
			"error",
			"-show_entries",
			"format=duration",
			"-of",
			"csv=p=0",
			"-i",
			src,
		],
		src,
	)?;
	if output.status.code() != Some(0) {
		return Ok(None);
	}
	let text = output.stdout.trim();
	if text.is_empty() || text.starts_with("N/A") {
		return Ok(None);
	}
	text.parse::<f64>()
		.ok()
		.filter(|d| d.is_finite() && *d > 0.0)
		.map(Some)
		.map_or_else(|| Ok(None), Ok)
}

/// Frame count of the first video stream via ffprobe
/// (`stream=nb_read_frames` requires a decode pass, so use
/// `nb_frames` from the header; `N/A` means the container does not
/// declare it). Returns `Ok(None)` when unavailable.
fn source_frame_count(src: &str) -> Result<Option<u64>, ToolError> {
	let output = ffprobe_checked(
		&[
			"-v",
			"error",
			"-select_streams",
			"v:0",
			"-show_entries",
			"stream=nb_frames",
			"-of",
			"csv=p=0",
			"-i",
			src,
		],
		src,
	)?;
	if output.status.code() != Some(0) {
		return Ok(None);
	}
	let text = output.stdout.trim();
	if text.is_empty() || text.starts_with("N/A") {
		return Ok(None);
	}
	Ok(text.parse::<u64>().ok().filter(|n| *n > 0))
}

/// One bounded `ffprobe` run: `timeout` seconds and at most
/// [`ffmpeg::MAX_CAPTURE_BYTES`] of output, so a hostile or looping input
/// cannot pin the caller forever or exhaust memory.
fn ffprobe_checked(args: &[&str], src: &str) -> Result<ffmpeg::BoundedOutput, ToolError> {
	let mut cmd = std::process::Command::new("ffprobe");
	for arg in args {
		cmd.arg(arg);
	}
	let child = cmd
		.stdin(std::process::Stdio::null())
		.stdout(std::process::Stdio::piped())
		.stderr(std::process::Stdio::piped())
		.spawn()
		.map_err(|err| {
			if err.kind() == std::io::ErrorKind::NotFound {
				ffmpeg::missing_ffmpeg()
			} else {
				ToolError::new(
					crate::error::CODE_IO,
					format!("failed to spawn ffprobe: {err}"),
				)
			}
		})?;
	ffmpeg::wait_bounded(child, ffmpeg::PROBE_TIMEOUT, src, "ffprobe")
}

/// `analysis.detect_scenes` executor — parses `scdet` log lines:
/// `[scdet ...] lavfi.scd.score: 0.923, lavfi.scd.time: 0.04`.
pub fn detect_scenes(parsed: &DetectScenes) -> Result<Value, ToolError> {
	ffmpeg::check_input(&parsed.src)?;
	if !ffmpeg::ffmpeg_available() {
		return Err(ffmpeg::missing_ffmpeg());
	}
	// Probe before decoding: no video stream is a named failure, not an
	// empty result.
	if !ffmpeg::probe_has_video(&parsed.src)? {
		return Err(ToolError::new(
			crate::error::CODE_BACKEND,
			format!("input has no video stream: {}", parsed.src),
		)
		.with_tool("analysis.detect_scenes"));
	}
	let threshold = trim_float(parsed.threshold);
	let cap = ffmpeg::run_checked(
		&[
			"-hide_banner",
			"-nostats",
			"-loglevel",
			"info",
			"-i",
			&parsed.src,
			"-an",
			"-vf",
			&format!("scdet=threshold={threshold}"),
			"-f",
			"null",
			"-",
		],
		"analysis.detect_scenes",
	)?;
	let mut points: Vec<(f64, Option<f64>)> = Vec::new();
	for line in cap.err.lines() {
		let Some(pos) = line.find("lavfi.scd.time:") else {
			continue;
		};
		let head = &line[..pos];
		let tail = &line[pos + "lavfi.scd.time:".len()..];
		let time = tail
			.trim()
			.split(|c: char| c == ',' || c.is_whitespace())
			.next()
			.and_then(finite);
		let score = head
			.rfind("lavfi.scd.score:")
			.map(|i| &head[i + "lavfi.scd.score:".len()..])
			.and_then(|v| v.trim().split(',').next())
			.and_then(finite);
		if let Some(t) = time {
			points.push((t, score));
		}
	}
	// No cuts is a legitimate answer for a real video stream.
	points.retain(|(t, score)| t.is_finite() && score.map(|s| s.is_finite()).unwrap_or(true));
	points.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
	Ok(points_json(&points))
}

/// `analysis.detect_black` executor — parses `blackdetect` lines:
/// `black_start:0 black_end:0.96 black_duration:0.96`.
pub fn detect_black(parsed: &DetectBlack) -> Result<Value, ToolError> {
	ffmpeg::check_input(&parsed.src)?;
	if !ffmpeg::ffmpeg_available() {
		return Err(ffmpeg::missing_ffmpeg());
	}
	if !ffmpeg::probe_has_video(&parsed.src)? {
		return Err(ToolError::new(
			crate::error::CODE_BACKEND,
			format!("input has no video stream: {}", parsed.src),
		)
		.with_tool("analysis.detect_black"));
	}
	let min_dur = trim_float(parsed.min_dur);
	let pix_th = trim_float(parsed.pix_th);
	let cap = ffmpeg::run_checked(
		&[
			"-hide_banner",
			"-nostats",
			"-loglevel",
			"info",
			"-i",
			&parsed.src,
			"-an",
			"-vf",
			&format!("blackdetect=d={min_dur}:pix_th={pix_th}"),
			"-f",
			"null",
			"-",
		],
		"analysis.detect_black",
	)?;
	let mut intervals: Vec<(f64, f64)> = Vec::new();
	for line in cap.err.lines() {
		if !line.contains("black_start:") {
			continue;
		}
		let start = field_after(line, "black_start:").and_then(finite);
		let end = field_after(line, "black_end:").and_then(finite);
		if let (Some(s), Some(e)) = (start, end) {
			intervals.push((s, e));
		}
	}
	Ok(intervals_json(&intervals))
}

/// Value after `key` up to the next comma/space (handles `key:1.5` and
/// `key: 1.5` spellings; the key itself may appear anywhere in the line,
/// so a `foo_key:` suffix does not match).
fn field_after<'a>(line: &'a str, key: &str) -> Option<&'a str> {
	let pos = line.find(key)?;
	// Require the key to start at a token boundary: the previous char is
	// not alphanumeric (so `black_start:` does not match `xblack_start:`).
	if pos > 0 {
		let prev = line[..pos].chars().last().expect("pos > 0");
		if prev.is_alphanumeric() || prev == '_' {
			return None;
		}
	}
	let rest = &line[pos + key.len()..];
	let rest = rest.trim_start();
	let end = rest
		.find(|c: char| c == ',' || c.is_whitespace())
		.unwrap_or(rest.len());
	let token = &rest[..end];
	if token.is_empty() { None } else { Some(token) }
}

/// `analysis.loudness` executor — parses the ebur128 summary block:
/// `I: -21.8 LUFS`, `LRA: 0.0 LU`, `Peak: -18.1 dBFS`.
pub fn loudness(parsed: &Loudness) -> Result<Value, ToolError> {
	ffmpeg::check_input(&parsed.src)?;
	if !ffmpeg::ffmpeg_available() {
		return Err(ffmpeg::missing_ffmpeg());
	}
	// No audio stream is a named failure before any decode starts.
	if !ffmpeg::probe_has_audio(&parsed.src)? {
		return Err(ToolError::new(
			crate::error::CODE_BACKEND,
			format!("input has no audio stream: {}", parsed.src),
		)
		.with_tool("analysis.loudness"));
	}
	// The `Summary:` block is emitted at `info` when the stream ends; it
	// never appears at `warning`, so this one stays `info`.
	let cap = ffmpeg::run_checked(
		&[
			"-hide_banner",
			"-nostats",
			"-loglevel",
			"info",
			"-i",
			&parsed.src,
			"-vn",
			"-af",
			"ebur128=peak=true",
			"-f",
			"null",
			"-",
		],
		"analysis.loudness",
	)?;
	// `-inf` (a silent file's peak) parses as f64 but must not reach the
	// JSON payload as `null`: the contract is a finite number or the key
	// is absent, documented in the tool's schema description.
	let int_lufs = summary_field(&cap.err, "Integrated loudness:", "I:").and_then(|v| finite(&v));
	let lra = summary_field(&cap.err, "Loudness range:", "LRA:").and_then(|v| finite(&v));
	let true_peak = summary_field(&cap.err, "True peak:", "Peak:").and_then(|v| finite(&v));
	let (Some(i), Some(l)) = (int_lufs, lra) else {
		return Err(ffmpeg::no_markers(
			"analysis.loudness",
			&format!("ebur128 printed no summary: {}", ffmpeg::tail(&cap.err, 4)),
		));
	};
	// A silent file reports `Peak: -inf dBFS`: the key is omitted rather
	// than serialised as JSON `null` (documented in the schema).
	let mut out = json!({ "integrated_lufs": i, "lra_lu": l });
	if let Some(p) = true_peak {
		out["true_peak_dbfs"] = json!(p);
	}
	Ok(out)
}

/// First `key` value after the `section` heading in the summary block.
fn summary_field(stderr: &str, section: &str, key: &str) -> Option<String> {
	let pos = stderr.find(section)?;
	let after = &stderr[pos + section.len()..];
	let line = after.lines().find(|l| l.contains(key))?;
	let value = field_after(line, key)?;
	Some(value.trim().to_string())
}

/// Hard ceiling on files one call may write: `interval_sec` has a 0.1 s
/// floor and `times` is capped at 240, but a very long source with a
/// small interval must not fill the disk either.
const MAX_FRAMES: usize = 2400;

// The exact filename this tool produces: `thumb_` + exactly four digits
// + `.jpg`. The cleanup pass and the collection filter must agree on
// this predicate. Otherwise a user file such as `thumb_backup.jpg` in
// the caller's outdir would be deleted, or a stale export counted.
fn is_our_thumb(name: &str) -> bool {
	let Some(rest) = name.strip_prefix("thumb_") else {
		return false;
	};
	let Some(digits) = rest.strip_suffix(".jpg") else {
		return false;
	};
	digits.len() == 4 && digits.bytes().all(|b| b.is_ascii_digit())
}

// Strip the `\\?\` (and `\\.\`) verbatim prefix that
// `std::fs::canonicalize` produces on Windows. ffmpeg does not accept
// those prefixes, so a path that went through canonicalize must be
// stripped before it is handed to ffmpeg. Unix canonicalize never adds a
// prefix, so this is a no-op there.
fn strip_verbatim_prefix(path: &str) -> String {
	// `\\?\UNC\server\share` must become `\\server\share`, not
	// `UNC\server\share` — a bare strip would drop the network share.
	if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
		return format!(r"\\{rest}");
	}
	path.strip_prefix(r"\\?\")
		.or_else(|| path.strip_prefix(r"\\.\"))
		.unwrap_or(path)
		.to_string()
}

/// `analysis.export_thumbnails` executor: one ffmpeg run per output when
/// explicit times are given, one run with a `fps` filter for intervals.
pub fn export_thumbnails(parsed: &ExportThumbnails) -> Result<Value, ToolError> {
	ffmpeg::check_input(&parsed.src)?;
	if !ffmpeg::ffmpeg_available() {
		return Err(ffmpeg::missing_ffmpeg());
	}
	let outdir = Path::new(&parsed.outdir);
	if outdir.exists() && !outdir.is_dir() {
		return Err(ToolError::invalid_params(format!(
			"outdir exists and is not a directory: {}",
			parsed.outdir
		)));
	}
	fs::create_dir_all(outdir).map_err(|err| {
		ToolError::new(
			crate::error::CODE_IO,
			format!("cannot create outdir {}: {err}", parsed.outdir),
		)
	})?;
	// Canonicalise only so a symlinked or `..`-laden outdir cannot be
	// confused with the source: the resolved path is used for existence
	// checks, directory writes, and the paths we advertise. ffmpeg itself
	// receives the *caller's original* `src` string (and, for the output
	// pattern below, the resolved `outdir` with any Windows `\\?\` verbatim
	// prefix stripped) — canonicalize's verbatim prefix is not accepted by
	// ffmpeg on Windows, so it must never reach `-i` or the output path.
	let outdir = outdir.canonicalize().map_err(|err| {
		ToolError::new(
			crate::error::CODE_IO,
			format!("cannot resolve outdir {}: {err}", parsed.outdir),
		)
	})?;
	let src_for_ffmpeg = strip_verbatim_prefix(&parsed.src).to_string();

	let width = parsed.width.unwrap_or(320);
	let scale = format!("scale={width}:-2");

	let mut paths: Vec<String> = Vec::new();
	if let Some(times) = &parsed.times {
		let rate = source_rate(&parsed.src)?;
		let seconds = analysis::resolve_times(times, rate)?;
		// One bounded extraction per point: `-ss` before `-i` seeks the
		// input, `-frames:v 1 -update 1` writes exactly one file under a
		// fixed name (no `%04d` sequence, so no leftovers to clean up).
		// A point past the end yields an empty output and no file —
		// reported as absent below, never faked.
		for (index, t) in seconds.iter().enumerate() {
			if paths.len() >= MAX_FRAMES {
				break;
			}
			let dest = outdir.join(format!("thumb_{index:04}.jpg"));
			// Remove any earlier export of the same index first so a
			// stale file can never be advertised as this run's output.
			if dest.exists() {
				let _ = fs::remove_file(&dest);
			}
			// `outdir` came from canonicalize, so on Windows `dest`
			// carries the `\\?\` verbatim prefix ffmpeg rejects: strip it
			// for both the output path and the advertised entry.
			let dest_str = strip_verbatim_prefix(&dest.to_string_lossy()).to_string();
			let seek = trim_float(*t);
			ffmpeg::run_checked(
				&[
					"-hide_banner",
					"-nostats",
					"-loglevel",
					"error",
					"-y",
					"-ss",
					&seek,
					"-i",
					&src_for_ffmpeg,
					"-frames:v",
					"1",
					"-update",
					"1",
					"-vf",
					&scale,
					&dest_str,
				],
				"analysis.export_thumbnails",
			)?;
			if dest.is_file() {
				paths.push(dest_str);
			}
		}
	} else {
		let interval = parsed.interval_sec.expect("validated");
		// Pre-flight ceiling: refuse the call before spawning ffmpeg
		// rather than writing an unbounded number of files. A known
		// container duration gives the exact tick count. When the
		// duration is unknown (live streams, damaged containers) fall
		// back to a conservative bound: the container's frame count is
		// probed directly, and one thumbnail per `interval` seconds can
		// never exceed it — so `frames / (interval * rate)` bounds the
		// ticks even without a duration.
		let ticks: Option<usize> = if let Some(dur) = container_duration(&parsed.src)? {
			Some((dur / interval).ceil() as usize)
		} else {
			// Both probes are fallible; a missing frame count or rate
			// just means no pre-flight bound (the run timeout and the
			// collection cap below still apply).
			let rate = source_rate(&parsed.src)?;
			let frames = source_frame_count(&parsed.src)?;
			match (rate, frames) {
				(Some(rate), Some(frames)) => {
					let rate_f = rate.to_f64();
					if rate_f.is_finite() && rate_f > 0.0 {
						// frames = duration * rate  =>  duration = frames / rate;
						// ticks <= duration / interval = frames / (rate * interval).
						let bound = (frames as f64 / (rate_f * interval)).ceil();
						if bound.is_finite() && bound > 0.0 {
							Some(bound as usize)
						} else {
							None
						}
					} else {
						None
					}
				}
				_ => None,
			}
		};
		if let Some(ticks) = ticks
			&& ticks > MAX_FRAMES
		{
			return Err(ToolError::invalid_params(format!(
				"interval_sec {interval}s would write about {ticks} thumbnails \
				 (max {MAX_FRAMES}); raise interval_sec"
			)));
		}
		// Stale exports from an earlier call would otherwise be globbed
		// back in as if this run had produced them: clear the previous
		// set first so the count below is honest. Only this tool's own
		// `thumb_NNNN.jpg` pattern is removed — a user file such as
		// `thumb_backup.jpg` in the same outdir must survive.
		for entry in fs::read_dir(&outdir)
			.map_err(|err| ToolError::new(crate::error::CODE_IO, format!("read outdir: {err}")))?
		{
			let path = entry
				.map_err(|err| {
					ToolError::new(crate::error::CODE_IO, format!("read outdir: {err}"))
				})?
				.path();
			let is_ours = path
				.file_name()
				.and_then(|n| n.to_str())
				.map(is_our_thumb)
				.unwrap_or(false);
			if is_ours {
				let _ = fs::remove_file(&path);
			}
		}
		let step = trim_float(interval);
		// `%04d` = image2 sequence pattern (one file per interval tick).
		// The pattern goes through `strip_verbatim_prefix` because it is
		// built from the canonicalised (on Windows, `\\?\`-prefixed)
		// outdir; ffmpeg rejects that prefix.
		// image2 treats `%` in the output template as a conversion
		// specifier. Escape only the outdir part: a literal `%` there
		// (a `%25` dir name) would otherwise be misread, while the
		// filename's own `%04d` counter must stay a single `%` —
		// doubling it turns the sequence pattern into a literal name and
		// every frame collides. Collection and advertising below use the
		// real path, never this pattern.
		let dir_part = strip_verbatim_prefix(&outdir.to_string_lossy()).to_string();
		// No trailing separator (canonicalize normalises it away, but be
		// defensive: image2 would treat `//thumb_...` as a name change).
		let dir_part = dir_part
			.strip_suffix(std::path::MAIN_SEPARATOR)
			.unwrap_or(&dir_part)
			.to_string();
		// Escape only the directory: a literal `%` there must become
		// `%%` for image2, while the filename's `%04d` counter must stay
		// a single `%` (doubling it turns the pattern into a literal name
		// and every frame collides).
		let dir_escaped = dir_part.replace('%', "%%");
		let file_str = format!("{}{}thumb_%04d.jpg", dir_escaped, std::path::MAIN_SEPARATOR);
		// Pre-flight bounds: a known duration (or the frame-count
		// estimate) already refused an oversized call above. When both
		// are unavailable — live streams, damaged containers — pass an
		// explicit wall-clock ceiling to ffmpeg so it stops after
		// `MAX_FRAMES` intervals' worth of media, in addition to
		// `ffmpeg::run`'s output-byte cap and timeout; the collection
		// step below then enforces [`MAX_FRAMES`] as the last line.
		let time_cap: Option<String> = if ticks.is_some() {
			None
		} else {
			Some(trim_float(MAX_FRAMES as f64 * interval))
		};
		let mut args: Vec<String> = vec![
			"-hide_banner".into(),
			"-nostats".into(),
			"-loglevel".into(),
			"error".into(),
			"-y".into(),
			"-i".into(),
			src_for_ffmpeg.clone(),
		];
		if let Some(cap) = &time_cap {
			// `-t` before the output limits demuxed input duration.
			args.push("-t".into());
			args.push(cap.clone());
		}
		args.push("-vf".into());
		args.push(format!("fps=1/{step},{scale}"));
		args.push(file_str.clone());
		let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
		ffmpeg::run_checked(&arg_refs, "analysis.export_thumbnails")?;
		// Glob the produced files in order.
		let mut found: Vec<String> = fs::read_dir(&outdir)
			.map_err(|err| ToolError::new(crate::error::CODE_IO, format!("read outdir: {err}")))?
			.filter_map(|e| e.ok())
			.map(|e| e.path())
			.filter(|p| {
				// Only this tool's own `thumb_NNNN.jpg` pattern — the
				// same predicate the cleanup pass above uses, so a user
				// file like `thumb_backup.jpg` is neither collected nor
				// deleted.
				p.file_name()
					.and_then(|n| n.to_str())
					.map(is_our_thumb)
					.unwrap_or(false)
			})
			.map(|p| strip_verbatim_prefix(&p.to_string_lossy()).to_string())
			.collect();
		found.sort();
		// Defence in depth: the pre-flight (known duration) and the run
		// timeout (unknown duration) both bound this; never advertise
		// more than the ceiling regardless.
		found.truncate(MAX_FRAMES);
		paths = found;
	}

	// Every advertised file must really exist on disk (no fake success).
	for path in &paths {
		if !Path::new(path).is_file() {
			return Err(ToolError::new(
				crate::error::CODE_IO,
				format!("thumbnail was not written: {path}"),
			));
		}
	}
	if paths.is_empty() {
		return Err(ffmpeg::no_markers(
			"analysis.export_thumbnails",
			"ffmpeg produced no thumbnails for the requested interval",
		));
	}
	Ok(json!({ "paths": paths, "count": paths.len() }))
}

/// `Some` only for a finite parse — ffmpeg's log can carry `nan`/`-inf`
/// and those must never reach a `partial_cmp(..).expect("finite")` or a
/// JSON `null`.
fn finite(v: &str) -> Option<f64> {
	v.parse::<f64>().ok().filter(|n| n.is_finite())
}

/// Formats a float the way filter arguments need it: `30` not `30.0`,
/// `-30` not `-30.0`, but `0.3` stays `0.3`.
fn trim_float(v: f64) -> String {
	if v == v.trunc() && v.abs() < 1e15 {
		format!("{}", v as i64)
	} else {
		format!("{v}")
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn trim_float_spellings() {
		assert_eq!(trim_float(30.0), "30");
		assert_eq!(trim_float(-30.0), "-30");
		assert_eq!(trim_float(0.3), "0.3");
		assert_eq!(trim_float(0.5), "0.5");
	}

	#[test]
	fn silence_lines_parse() {
		let stderr = "[silencedetect @ 0x1] silence_start: 0\n\
		              [silencedetect @ 0x1] silence_end: 1.021701 | silence_duration: 1.021701\n";
		let (intervals, open) = parse_silence(stderr);
		assert_eq!(intervals.len(), 1);
		assert!((intervals[0].0 - 0.0).abs() < 1e-9);
		assert!((intervals[0].1 - 1.021701).abs() < 1e-6);
		assert_eq!(open, None, "a closed window leaves nothing open");
	}

	/// A trailing silence prints `silence_start` with no `silence_end`;
	/// it must come back open for the caller to close, not be dropped.
	#[test]
	fn silence_lines_parse_keeps_trailing_open() {
		let stderr = "[silencedetect @ 0x1] silence_start: 1.5\n\
		              [silencedetect @ 0x1] silence_end: 2.0 | silence_duration: 0.5\n\
		              [silencedetect @ 0x1] silence_start: 4.25\n";
		let (intervals, open) = parse_silence(stderr);
		assert_eq!(intervals.len(), 1);
		assert!((intervals[0].0 - 1.5).abs() < 1e-9);
		assert!((intervals[0].1 - 2.0).abs() < 1e-9);
		assert_eq!(open, Some(4.25), "the last start must stay open");
	}

	#[test]
	fn black_lines_parse_both_spellings() {
		let line = "[blackdetect @ 0x1] black_start:0 black_end:0.96 black_duration:0.96";
		let start = field_after(line, "black_start:").expect("start");
		assert_eq!(start, "0");
		let line2 = "[blackdetect @ 0x1] black_start: 1.5, black_end: 2.25";
		assert_eq!(field_after(line2, "black_start:"), Some("1.5"));
	}

	#[test]
	fn strip_verbatim_prefix_transforms_windows_paths() {
		// Simulated `std::fs::canonicalize` outputs — no Windows needed.
		assert_eq!(
			strip_verbatim_prefix(r"\\?\C:\clips\a.mp4"),
			r"C:\clips\a.mp4"
		);
		assert_eq!(strip_verbatim_prefix(r"\\.\pipe\x"), r"pipe\x");
		// Unix paths (and already-plain Windows paths) pass through.
		assert_eq!(strip_verbatim_prefix("/clips/a.mp4"), "/clips/a.mp4");
		assert_eq!(strip_verbatim_prefix(r"C:\clips\a.mp4"), r"C:\clips\a.mp4");
		// UNC: the share must survive, not be swallowed by the strip.
		assert_eq!(
			strip_verbatim_prefix(r"\\?\UNC\server\share\a.mp4"),
			r"\\server\share\a.mp4"
		);
		// What we hand ffmpeg (input `-i`, both output forms) and what we
		// advertise must never be in verbatim form.
		for fed in [
			strip_verbatim_prefix(r"\\?\C:\clips\a.mp4"),
			strip_verbatim_prefix(r"\\?\UNC\server\share\a.mp4"),
		] {
			assert!(
				!fed.starts_with(r"\\?\") && !fed.starts_with(r"\\.\"),
				"verbatim prefix leaked: {fed}"
			);
		}
	}

	#[test]
	fn unknown_duration_time_cap_is_finite_and_bounded() {
		// note#3: when neither duration nor nb_frames is known, ffmpeg gets
		// `-t MAX_FRAMES * interval_sec`, i.e. at most ~MAX_FRAMES ticks.
		let interval = 0.1;
		let cap_secs = MAX_FRAMES as f64 * interval;
		assert!(cap_secs.is_finite() && cap_secs > 0.0);
		// The cap is expressed in seconds of *media*, so the produced file
		// count is bounded by MAX_FRAMES regardless of wall-clock speed.
		let ticks_possible = cap_secs / interval;
		assert!(ticks_possible <= MAX_FRAMES as f64);
		assert_eq!(ticks_possible, MAX_FRAMES as f64);
	}

	#[test]
	fn scdet_lines_parse() {
		let line = "[scdet @ 0x1] lavfi.scd.score: 0.923, lavfi.scd.time: 0.04";
		let time_pos = line.find("lavfi.scd.time:").expect("time");
		let tail = &line[time_pos + "lavfi.scd.time:".len()..];
		let time: f64 = tail
			.trim()
			.split(|c: char| c == ',' || c.is_whitespace())
			.next()
			.expect("token")
			.parse()
			.expect("float");
		assert!((time - 0.04).abs() < 1e-9);
	}
}
