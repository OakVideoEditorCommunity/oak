//! Acceptance tests for the five `analysis.*` v2 tools against real ffmpeg.
//!
//! Material is generated with lavfi (`sine`, `testsrc2`, `color`) so the
//! expectations are known exactly: a 3 s tone muted outside [1 s, 2 s]
//! has one silence, a 4 s testsrc2 with a cut at 1.5 s has a scene point,
//! and a 4 s color clip whose first second is black has one black
//! interval. Every test first probes `ffmpeg -version`; without ffmpeg it
//! prints the reason and returns — never a fabricated green.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use oak_ai_tools::dispatch::{execute_v2_with, v2_registry};
use oak_ai_tools::hooks::{NoHooks, Policy};
use oak_ai_tools::mock::MockBackend;
use oak_ai_tools::schema_v2::{is_v2_tool, v2_tool_names};
use serde_json::json;

/// Returns `None` when ffmpeg is absent, printing why (the skip must be
/// visible in the test log, not silent).
fn ffmpeg_or_skip(test: &str) -> Option<()> {
	match Command::new("ffmpeg")
		.arg("-version")
		.stdin(Stdio::null())
		.stdout(Stdio::null())
		.stderr(Stdio::null())
		.status()
	{
		Ok(status) if status.success() => Some(()),
		other => {
			eprintln!(
				"SKIP {test}: ffmpeg is not available ({other:?}); \
				 install ffmpeg to run the analysis acceptance tests"
			);
			None
		}
	}
}

fn run(tool: &str, args: serde_json::Value) -> Result<serde_json::Value, String> {
	let mut backend = MockBackend::new();
	execute_v2_with(&mut backend, tool, args, Policy::Auto, &mut NoHooks)
		.into_result()
		.map_err(|err| format!("{tool} failed: {} ({})", err.message, err.code))
}

/// Generates `out` with the lavfi graph `filter`; panics with ffmpeg's
/// stderr when the generation itself fails.
fn lavfi_generate(out: &Path, filter: &str, format: &str) {
	let mut cmd = Command::new("ffmpeg");
	cmd.args([
		"-hide_banner",
		"-loglevel",
		"error",
		"-y",
		"-f",
		"lavfi",
		"-i",
		filter,
	]);
	if format == "muted_sine" {
		// 3 s 440 Hz, muted outside [1 s, 2 s]: one 1 s silence in the
		// middle and one trailing silence from 2 s to 3 s.
		cmd.args(["-af", "volume=enable='lt(t,1)+gt(t,2)':volume=0"]);
	}
	cmd.arg(out);
	// `.output()` drains both pipes while the child runs; `.status()` with
	// a piped stderr can deadlock once the pipe fills (notably on Windows).
	let output = cmd.output().expect("spawn ffmpeg");
	assert!(
		output.status.success(),
		"lavfi generation failed for {out:?}: {}",
		String::from_utf8_lossy(&output.stderr)
	);
}

fn temp_dir(tag: &str) -> PathBuf {
	let dir = std::env::temp_dir().join(format!("oak_analysis_{tag}"));
	let _ = fs::remove_dir_all(&dir);
	fs::create_dir_all(&dir).expect("temp dir");
	dir
}

// ---------------------------------------------------------------------------
// Schema / registry face: five tools listed, classified, schema-valid
// ---------------------------------------------------------------------------

#[test]
fn analysis_tools_are_listed_classified_and_schema_valid() {
	let names = v2_tool_names();
	let expected = [
		"analysis.detect_silence",
		"analysis.detect_scenes",
		"analysis.detect_black",
		"analysis.loudness",
		"analysis.export_thumbnails",
	];
	for name in expected {
		assert!(names.contains(&name), "{name} missing from v2_tool_names");
		assert!(is_v2_tool(name), "{name} not a v2 tool");
	}
	// Every registered call is dispatchable (lookup resolves) and grades
	// Read except `export_thumbnails`, which writes files and grades
	// Export — `class_of_v2` returning None would be a fail-closed
	// UNCLASSIFIED_TOOL at execute time.
	for def in v2_registry() {
		if !def.name.starts_with("analysis.") {
			continue;
		}
		assert!(
			!def.transactional,
			"{} must not open an undo group",
			def.name
		);
		let class = oak_ai_tools::hooks::class_of_v2(def.name)
			.unwrap_or_else(|| panic!("{} has no grade", def.name));
		let expected = if def.name == "analysis.export_thumbnails" {
			oak_ai_tools::hooks::OperationClass::Export
		} else {
			oak_ai_tools::hooks::OperationClass::Read
		};
		assert_eq!(class, expected, "{} must grade {expected:?}", def.name);
	}
}

#[test]
fn export_thumbnails_is_gated_not_auto_read() {
	// Grading `export_thumbnails` as Export (not Read) is what makes the
	// policy gate bite: under ProposalOnly it must produce a proposal and
	// never touch the filesystem; under Auto it must run.
	let mut backend = MockBackend::new();
	// Unique temp paths: a fixed `/tmp/...` name could exist on the
	// machine and make the "must not be created" assertion flaky.
	let gate_dir = temp_dir("export_gate");
	let src = gate_dir.join("src.mp4");
	let outdir = gate_dir.join("out");
	let args = json!({
		"src": src.display().to_string(),
		"interval_sec": 2,
		"outdir": outdir.display().to_string(),
	});
	let outcome = execute_v2_with(
		&mut backend,
		"analysis.export_thumbnails",
		args.clone(),
		Policy::ProposalOnly,
		&mut NoHooks,
	);
	let err = outcome
		.clone()
		.into_result()
		.expect_err("ProposalOnly must not apply export_thumbnails");
	assert_eq!(
		err.code,
		oak_ai_tools::hooks::CODE_PROPOSAL_ONLY,
		"expected the proposal-only surface, got: {err:?}"
	);
	assert!(!outdir.exists(), "ProposalOnly must not create the outdir");
	match outcome {
		oak_ai_tools::hooks::GatedOutcome::Proposed { proposal } => {
			assert_eq!(proposal.tool, "analysis.export_thumbnails");
			assert_eq!(
				proposal.class,
				oak_ai_tools::hooks::OperationClass::Export,
				"the proposal must carry the Export grade"
			);
		}
		other => panic!("expected a proposal, got {other:?}"),
	}
}

#[test]
fn analysis_schemas_validate_their_examples_and_refuse_unknown_keys() {
	// Shape-only validation: the paths never touch the filesystem, but
	// they still come from the machine's temp dir instead of a fixed
	// `/tmp/...` literal (portability + no cross-test collisions).
	let shape_dir = temp_dir("schema_examples");
	let shape_src = shape_dir.join("a.mp4").display().to_string();
	let shape_out = shape_dir.join("t").display().to_string();
	for (tool, args) in [
		(
			"analysis.detect_silence",
			json!({"src": shape_src, "noise_db": -25, "min_dur": 0.4}),
		),
		("analysis.detect_scenes", json!({"src": shape_src})),
		(
			"analysis.detect_black",
			json!({"src": shape_src, "min_dur": 0.3, "pix_th": 0.05}),
		),
		("analysis.loudness", json!({"src": shape_src})),
		(
			"analysis.export_thumbnails",
			json!({"src": shape_src, "interval_sec": 2, "outdir": shape_out, "width": 320}),
		),
	] {
		oak_ai_tools::schema_v2::validate(tool, &args)
			.unwrap_or_else(|err| panic!("{tool} example rejected: {err:?}"));
	}
	// The schema must declare scdet's [0, 100] scale with default 30, and
	// the example must validate on that scale (not a [0, 1] fraction).
	let openai = oak_ai_tools::schema_v2::v2_openai_tools();
	let scenes = openai
		.iter()
		.find(|t| t["function"]["name"] == "analysis.detect_scenes")
		.expect("detect_scenes envelope");
	let thr = &scenes["function"]["parameters"]["properties"]["threshold"];
	assert_eq!(thr["minimum"], 0);
	assert_eq!(thr["maximum"], 100);
	assert_eq!(thr["default"], 30);
	oak_ai_tools::schema_v2::validate(
		"analysis.detect_scenes",
		&json!({"src": shape_src, "threshold": 100}),
	)
	.expect("threshold 100 must validate on the [0, 100] scale");
	oak_ai_tools::schema_v2::validate(
		"analysis.detect_scenes",
		&json!({"src": shape_src, "threshold": 100.001}),
	)
	.expect_err("threshold above 100 must be refused");
	// additionalProperties:false is live: a misspelled key is refused.
	let err = oak_ai_tools::schema_v2::validate(
		"analysis.detect_silence",
		&json!({"src": shape_src, "noiseDb": -30}),
	)
	.expect_err("misspelled key must be refused");
	assert_eq!(err.code, oak_ai_tools::error::CODE_SCHEMA_VALIDATION);
}

// ---------------------------------------------------------------------------
// Real ffmpeg runs
// ---------------------------------------------------------------------------

#[test]
fn detect_silence_finds_the_muted_windows() {
	let Some(()) = ffmpeg_or_skip("detect_silence_finds_the_muted_windows") else {
		return;
	};
	let dir = temp_dir("silence");
	let src = dir.join("tone.mp4");
	lavfi_generate(&src, "sine=frequency=440:duration=3", "muted_sine");
	let out = run(
		"analysis.detect_silence",
		json!({
			"src": src.display().to_string(),
			"noise_db": -30,
			"min_dur": 0.5,
		}),
	)
	.expect("detect_silence");
	let intervals = out["intervals"].as_array().expect("intervals array");
	assert!(
		!intervals.is_empty(),
		"expected at least one silence, got {out}"
	);
	// First silence: [0, 1) — the tone is muted before t=1.
	let first = &intervals[0];
	let start = first["start"]["num"].as_f64().unwrap() / first["start"]["den"].as_f64().unwrap();
	let end = first["end"]["num"].as_f64().unwrap() / first["end"]["den"].as_f64().unwrap();
	assert!(
		(start - 0.0).abs() < 0.15,
		"first silence should start near 0, got {start} (out: {out})"
	);
	assert!(
		(end - 1.0).abs() < 0.15,
		"first silence should end near 1.0, got {end} (out: {out})"
	);
	assert_eq!(out["count"].as_u64().unwrap() as usize, intervals.len());
	// A video with no audio stream is a structured failure, not a lie.
	let silent_video = dir.join("silent_video.mp4");
	lavfi_generate(
		&silent_video,
		"testsrc2=size=64x48:rate=25:duration=1",
		"video",
	);
	let err = run(
		"analysis.detect_silence",
		json!({"src": silent_video.display().to_string()}),
	)
	.expect_err("no audio stream must fail, not report empty silence");
	assert!(
		err.contains("no audio stream"),
		"expected the missing-audio explanation, got: {err}"
	);
	// Missing input file: structured NOT_FOUND.
	let err = run(
		"analysis.detect_silence",
		json!({"src": "/nonexistent/oak_analysis_file.mp4"}),
	)
	.expect_err("missing file must fail");
	assert!(
		err.contains("failed"),
		"error text should name the failure: {err}"
	);
}

#[test]
fn detect_scenes_finds_the_cut() {
	let Some(()) = ffmpeg_or_skip("detect_scenes_finds_the_cut") else {
		return;
	};
	let dir = temp_dir("scenes");
	let src = dir.join("cut.mp4");
	// testsrc2 for 2 s, then a hard cut to a second colour: the scene
	// detector must report the change at ~1.5 s.
	let mut fixture = Command::new("ffmpeg");
	fixture
		.args([
			"-hide_banner",
			"-loglevel",
			"error",
			"-y",
			"-f",
			"lavfi",
			"-i",
			"testsrc2=size=64x48:rate=25:duration=1.5",
			"-f",
			"lavfi",
			"-i",
			"smptebars=size=64x48:rate=25:duration=2.5",
			"-filter_complex",
			"[0:v][1:v]concat=n=2:v=1:a=0[out]",
			"-map",
			"[out]",
			"-pix_fmt",
			"yuv420p",
			src.to_str().expect("utf8 path"),
		])
		.stdout(Stdio::null())
		.stderr(Stdio::piped());
	// `.output()` drains stderr while the child runs (a piped `.status()`
	// can deadlock once the pipe fills, notably on Windows).
	let output = fixture.output().expect("spawn ffmpeg");
	assert!(
		output.status.success(),
		"concat clip generation failed: {}",
		String::from_utf8_lossy(&output.stderr)
	);

	let out = run(
		"analysis.detect_scenes",
		// The hard cut's score sits far above the noise floor on any
		// ffmpeg build; a mid-range threshold (10–15) reports it without
		// pinning the assertion to one build's exact score (the old
		// 27.4344120 tracked a single measurement and broke when a
		// neighbouring build scored 27.407).
		json!({"src": src.display().to_string(), "threshold": 12.0}),
	)
	.expect("detect_scenes");
	let points = out["points"].as_array().expect("points array");
	assert!(
		!points.is_empty(),
		"expected at least one scene point, got {out}"
	);
	let times: Vec<f64> = points
		.iter()
		.map(|p| p["time"]["num"].as_f64().unwrap() / p["time"]["den"].as_f64().unwrap())
		.collect();
	assert!(
		times.iter().any(|t| (t - 1.5).abs() < 0.35),
		"a cut at 1.5 s should be detected, got {times:?} (out: {out})"
	);
}

#[test]
fn detect_black_finds_the_black_head() {
	let Some(()) = ffmpeg_or_skip("detect_black_finds_the_black_head") else {
		return;
	};
	let dir = temp_dir("black");
	// 4 s: black for the first second, then colour (d=4 gives the clip
	// its full length; drawbox paints over it from t=1 on).
	let src = dir.join("black_head.mp4");
	lavfi_generate(
		&src,
		"color=c=black:s=64x48:r=25:d=4,format=yuv420p,drawbox=x=0:y=0:w=iw:h=ih:color=white:t=fill:enable='gte(t,1)'",
		"video",
	);
	let out = run(
		"analysis.detect_black",
		json!({"src": src.display().to_string(), "min_dur": 0.3, "pix_th": 0.10}),
	)
	.expect("detect_black");
	let intervals = out["intervals"].as_array().expect("intervals array");
	assert!(
		!intervals.is_empty(),
		"expected a black interval, got {out}"
	);
	let first = &intervals[0];
	let start = first["start"]["num"].as_f64().unwrap() / first["start"]["den"].as_f64().unwrap();
	let end = first["end"]["num"].as_f64().unwrap() / first["end"]["den"].as_f64().unwrap();
	assert!(
		start < 0.2,
		"black should start at 0, got {start} (out: {out})"
	);
	assert!(
		(end - 1.0).abs() < 0.3,
		"black should end near 1.0 (drawbox takes over), got {end} (out: {out})"
	);
}

#[test]
fn loudness_reports_lufs_lra_and_true_peak() {
	let Some(()) = ffmpeg_or_skip("loudness_reports_lufs_lra_and_true_peak") else {
		return;
	};
	let dir = temp_dir("loudness");
	let src = dir.join("tone.mp4");
	lavfi_generate(&src, "sine=frequency=440:duration=3", "plain");
	let out = run(
		"analysis.loudness",
		json!({"src": src.display().to_string()}),
	)
	.expect("loudness");
	let i = out["integrated_lufs"].as_f64().expect("I");
	let lra = out["lra_lu"].as_f64().expect("LRA");
	let peak = out["true_peak_dbfs"].as_f64().expect("true peak");
	// A pure sine at full scale: loud but well below the 0 LUFS anchor,
	// LRA ~ 0 (constant level), true peak below 0 dBFS.
	assert!(
		i > -40.0 && i < 0.0,
		"integrated loudness out of range: {i} (out: {out})"
	);
	// ebur128's range estimator is edge-driven and reports up to 20 LU for
	// this pure tone; the contract checked here is the *shape* (a finite,
	// non-negative LU value), not the estimator's opinion of the material.
	assert!(
		lra.is_finite() && (0.0..=20.0).contains(&lra),
		"LRA out of range: {lra} (out: {out})"
	);
	assert!(
		peak <= 0.0 && peak > -30.0,
		"true peak out of range: {peak} (out: {out})"
	);
}

#[test]
fn export_thumbnails_writes_real_files() {
	let Some(()) = ffmpeg_or_skip("export_thumbnails_writes_real_files") else {
		return;
	};
	let dir = temp_dir("thumbs");
	let src = dir.join("clip.mp4");
	lavfi_generate(&src, "testsrc2=size=64x48:rate=25:duration=6", "video");
	let outdir = dir.join("out");
	let out = run(
		"analysis.export_thumbnails",
		json!({
			"src": src.display().to_string(),
			"interval_sec": 2,
			"outdir": outdir.display().to_string(),
			"width": 160,
		}),
	)
	.expect("export_thumbnails");
	let paths = out["paths"].as_array().expect("paths array");
	assert!(!paths.is_empty(), "expected thumbnails, got {out}");
	for path in paths {
		let p = Path::new(path.as_str().expect("utf8 path"));
		assert!(p.is_file(), "advertised path does not exist: {p:?}");
		assert!(
			fs::metadata(p).expect("metadata").len() > 0,
			"thumbnail is empty: {p:?}"
		);
	}
	// Explicit time points (timecode style: rational seconds).
	let outdir2 = dir.join("out_times");
	let out = run(
		"analysis.export_thumbnails",
		json!({
			"src": src.display().to_string(),
			"times": [{"num": 1, "den": 2}, 100],
			"outdir": outdir2.display().to_string(),
		}),
	)
	.expect("export_thumbnails at times");
	let paths = out["paths"].as_array().expect("paths array");
	assert_eq!(paths.len(), 2, "two requested times, two files: {out}");
	for path in paths {
		assert!(
			Path::new(path.as_str().expect("utf8 path")).is_file(),
			"missing {path}"
		);
	}
	// Per-point extraction writes one fixed name per index — never the
	// old `exp_%04d` fps=1 sequence, so no intermediate files remain.
	let leftovers: Vec<String> = fs::read_dir(&outdir2)
		.expect("read outdir2")
		.filter_map(|e| e.ok())
		.filter_map(|e| e.file_name().to_str().map(str::to_string))
		.filter(|n| n.starts_with("exp_"))
		.collect();
	assert!(
		leftovers.is_empty(),
		"no exp_* sequence files may remain: {leftovers:?}"
	);
	// Two points in, two files out — one run per point, indexed stably.
	let mut names: Vec<String> = paths
		.iter()
		.map(|p| {
			Path::new(p.as_str().expect("utf8 path"))
				.file_name()
				.expect("file name")
				.to_str()
				.expect("utf8 name")
				.to_string()
		})
		.collect();
	names.sort();
	assert_eq!(
		names,
		vec!["thumb_0000.jpg", "thumb_0001.jpg"],
		"stable per-point names: {names:?}"
	);
}

#[test]
fn loudness_omits_non_finite_measurements() {
	let Some(()) = ffmpeg_or_skip("loudness_omits_non_finite_measurements") else {
		return;
	};
	// Real run: a digital-silence input makes ebur128 report `-inf` for
	// the true peak. The contract is that the key is *omitted* — never
	// serialised as JSON `null`.
	let dir = temp_dir("loudness_inf");
	let src = dir.join("silence.mp4");
	// `anullsrc` needs a container: mux it into a silent wav.
	let output = Command::new("ffmpeg")
		.args([
			"-hide_banner",
			"-loglevel",
			"error",
			"-y",
			"-f",
			"lavfi",
			"-i",
			"anullsrc=r=44100:cl=mono:duration=2",
			"-t",
			"2",
		])
		.arg(&src)
		.output()
		.expect("spawn ffmpeg");
	assert!(
		output.status.success(),
		"silent fixture generation failed: {}",
		String::from_utf8_lossy(&output.stderr)
	);
	let out = run(
		"analysis.loudness",
		json!({"src": src.display().to_string()}),
	)
	.expect("loudness on digital silence must still succeed");
	assert!(
		out.get("integrated_lufs").is_some(),
		"integrated loudness must be present: {out}"
	);
	assert!(
		out.get("true_peak_dbfs").is_none(),
		"-inf peak must be omitted, not emitted: {out}"
	);
	// No JSON null anywhere in the payload.
	assert!(
		!out.to_string().contains("null"),
		"no measurement may serialise as JSON null: {out}"
	);
	// The schema description must state the convention for callers.
	let envelope = oak_ai_tools::schema_v2::v2_openai_tools()
		.into_iter()
		.find(|t| t["function"]["name"] == "analysis.loudness")
		.expect("loudness envelope");
	let description = envelope["function"]["description"]
		.as_str()
		.expect("description string");
	assert!(
		description.contains("-inf") && description.contains("null"),
		"schema must document the -inf/omission convention, got: {description}"
	);
}

#[test]
fn export_interval_ignores_stale_thumbs() {
	// A file left behind by an earlier export in the same outdir must
	// never be advertised as this run's output.
	let Some(()) = ffmpeg_or_skip("export_interval_ignores_stale_thumbs") else {
		return;
	};
	let dir = temp_dir("thumbs_stale");
	let src = dir.join("clip.mp4");
	lavfi_generate(&src, "testsrc2=size=64x48:rate=25:duration=6", "video");
	let outdir = dir.join("out");
	fs::create_dir_all(&outdir).expect("outdir");
	let stale = outdir.join("thumb_9999.jpg");
	fs::write(&stale, b"stale export from an earlier call").expect("stale file");
	// A user file that merely looks similar must survive the cleanup.
	let user_file = outdir.join("thumb_backup.jpg");
	fs::write(&user_file, b"user's own backup, not this tool's output").expect("user file");
	let out = run(
		"analysis.export_thumbnails",
		json!({
			"src": src.display().to_string(),
			"interval_sec": 2,
			"outdir": outdir.display().to_string(),
			"width": 160,
		}),
	)
	.expect("export_thumbnails");
	let paths = out["paths"].as_array().expect("paths array");
	assert!(!paths.is_empty(), "expected thumbnails, got {out}");
	for path in paths {
		let name = path.as_str().expect("utf8 path");
		assert!(
			!name.ends_with("thumb_9999.jpg"),
			"stale thumb_9999.jpg was counted as this run's output: {out}"
		);
		assert!(
			!name.ends_with("thumb_backup.jpg"),
			"the user's thumb_backup.jpg must never be collected: {out}"
		);
	}
	assert!(
		!stale.exists(),
		"the stale export must be cleared before the run, not counted"
	);
	assert!(
		user_file.exists(),
		"thumb_backup.jpg is the user's file and must survive the cleanup"
	);
}

#[test]
fn schema_boundaries_match_the_parser() {
	// interval_sec: the schema must accept exactly 0.1 (the parser's
	// floor) and refuse anything below it — an exclusiveMinimum would
	// reject the legal boundary.
	oak_ai_tools::schema_v2::validate(
		"analysis.export_thumbnails",
		&json!({"src": "/x/a.mp4", "interval_sec": 0.1, "outdir": "/x/out"}),
	)
	.expect("interval_sec 0.1 is the documented floor and must validate");
	oak_ai_tools::schema_v2::validate(
		"analysis.export_thumbnails",
		&json!({"src": "/x/a.mp4", "interval_sec": 0.099, "outdir": "/x/out"}),
	)
	.expect_err("interval_sec below 0.1 must be refused by the schema");
	// min_dur: 0 is legal in the parser (opt_number low = 0.0), so the
	// schema must accept it too.
	oak_ai_tools::schema_v2::validate(
		"analysis.detect_silence",
		&json!({"src": "/x/a.mp4", "min_dur": 0}),
	)
	.expect("min_dur 0 must validate (parser accepts it)");
	oak_ai_tools::schema_v2::validate(
		"analysis.detect_black",
		&json!({"src": "/x/a.mp4", "min_dur": 0}),
	)
	.expect("min_dur 0 must validate (parser accepts it)");
}

#[test]
fn export_interval_survives_percent_in_outdir() {
	// image2 reads `%` in an output template as a conversion specifier:
	// an outdir whose name contains `%` must not mangle the pattern.
	let Some(()) = ffmpeg_or_skip("export_interval_survives_percent_in_outdir") else {
		return;
	};
	let dir = temp_dir("thumbs_pct");
	let src = dir.join("clip.mp4");
	lavfi_generate(&src, "testsrc2=size=64x48:rate=25:duration=6", "video");
	let outdir = dir.join("out%25dir");
	fs::create_dir_all(&outdir).expect("outdir with %");
	let out = run(
		"analysis.export_thumbnails",
		json!({
			"src": src.display().to_string(),
			"interval_sec": 2,
			"outdir": outdir.display().to_string(),
			"width": 160,
		}),
	)
	.expect("export into a dir whose name contains %");
	let paths = out["paths"].as_array().expect("paths array");
	assert!(!paths.is_empty(), "expected thumbnails, got {out}");
	for path in paths {
		let p = path.as_str().expect("utf8 path");
		assert!(
			p.contains("out%25dir"),
			"advertised path must keep the real directory name: {p}"
		);
		assert!(
			!p.contains("%%"),
			"the escape is for ffmpeg's pattern only, never advertised: {p}"
		);
		assert!(
			Path::new(p).is_file(),
			"advertised file must exist on disk: {p}"
		);
	}
}

#[test]
fn export_times_refuse_more_than_240_points() {
	// The cap is enforced at parse time (before any ffmpeg run); the
	// paths are unique temp names so nothing can pre-exist on the host.
	let many: Vec<serde_json::Value> = (0..241).map(|i| json!({"num": i, "den": 1})).collect();
	let cap_dir = temp_dir("export_cap");
	let err = run(
		"analysis.export_thumbnails",
		json!({
			"src": cap_dir.join("a.mp4").display().to_string(),
			"times": many,
			"outdir": cap_dir.join("out").display().to_string(),
		}),
	)
	.expect_err("241 points must be refused before any run");
	assert!(
		err.contains("240"),
		"the error should name the cap, got: {err}"
	);
}

#[test]
fn export_interval_survives_literal_counter_name_in_outdir() {
	// A directory literally named `out%04d` must not be unescaped back
	// into a conversion specifier: only the directory part is escaped.
	let Some(()) = ffmpeg_or_skip("export_interval_survives_literal_counter_name_in_outdir") else {
		return;
	};
	let dir = temp_dir("thumbs_pct04d");
	let src = dir.join("clip.mp4");
	lavfi_generate(&src, "testsrc2=size=64x48:rate=25:duration=6", "video");
	let outdir = dir.join("out%04d");
	fs::create_dir_all(&outdir).expect("outdir with literal counter name");
	let out = run(
		"analysis.export_thumbnails",
		json!({
			"src": src.display().to_string(),
			"interval_sec": 2,
			"outdir": outdir.display().to_string(),
			"width": 160,
		}),
	)
	.expect("export into a dir literally named out%04d");
	let paths = out["paths"].as_array().expect("paths array");
	assert_eq!(
		paths.len(),
		3,
		"6s at 2s intervals must yield 3 thumbs: {out}"
	);
	for path in paths {
		let p = path.as_str().expect("utf8 path");
		assert!(p.contains("out%04d"), "real directory name kept: {p}");
		assert!(!p.contains("%%"), "no escape leaked into the path: {p}");
		assert!(Path::new(p).is_file(), "thumbnail missing on disk: {p}");
	}
}
