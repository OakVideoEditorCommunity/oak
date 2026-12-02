//! An audio level meter: lit segments per channel with a peak-hold marker.
//!
//! Data-agnostic: the host implements [`AudioMeterDataSource`] over its
//! engine's channel levels (in Oak, queried from the audio engine). The peak
//! hold decays locally; the pure arithmetic is in [`scopes::math`].

use gpui_kit::{
	App, Bounds, Context, Entity, FocusHandle, Focusable, Font, Hsla, Pixels, Render, SharedString,
	TextAlign, TextRun, Window, canvas, colors::DefaultColors, fill, hsla, point, prelude::*, px,
	size,
};

pub use crate::widgets::scopes::{
	METER_SCALE_DB, SILENCE_DB_THRESHOLD, SILENCE_SYMBOL, db_to_linear, format_db,
	format_db_compact, format_db_scale_label, format_level_db, linear_to_db, peak_level,
};
use crate::widgets::scopes::{decay_peak, meter_lit_segments};

/// The number of segments per channel.
const SEGMENTS: usize = 16;
/// Peak decay per frame (fraction of full scale).
const PEAK_DECAY: f32 = 0.01;
/// Decibel threshold above which the numeric peak readout turns red.
const CLIP_READOUT_DB: f32 = -1.0;

#[derive(Debug, Clone, PartialEq)]
struct PlacedTick {
	db: f32,
	anchor: f32,
	start: f32,
	extent: f32,
}

fn db_axis_fraction(db: f32) -> f32 {
	if !db.is_finite() || db <= SILENCE_DB_THRESHOLD {
		0.0
	} else {
		db_to_linear(db).clamp(0.0, 1.0)
	}
}

/// Plan non-overlapping, in-bounds tick labels along `[axis_start, axis_start + axis_len]`.
///
/// When `reverse` is `false`, `0 dB` lies at the end of the axis and `-∞` at
/// the start (horizontal left-to-right). When `reverse` is `true`, `0 dB` lies
/// at the start and `-∞` at the end (vertical top-to-bottom).
fn place_scale_ticks(
	axis_start: f32,
	axis_len: f32,
	reverse: bool,
	min_gap: f32,
	items: &[(f32, f32)],
) -> Vec<PlacedTick> {
	if !axis_start.is_finite() || !axis_len.is_finite() || axis_len <= 0.0 {
		return Vec::new();
	}
	let axis_end = axis_start + axis_len;
	let mut placed: Vec<PlacedTick> = Vec::with_capacity(items.len());

	for &(db, extent) in items {
		if !extent.is_finite() || extent <= 0.0 || extent > axis_len {
			continue;
		}
		let frac = db_axis_fraction(db);
		let pos = if reverse { 1.0 - frac } else { frac };
		let anchor = axis_start + pos * axis_len;
		let at_start = (reverse && frac >= 1.0 - 1e-4) || (!reverse && frac <= 1e-4);
		let at_end = (reverse && frac <= 1e-4) || (!reverse && frac >= 1.0 - 1e-4);
		let raw_start = if at_start {
			axis_start
		} else if at_end {
			axis_end - extent
		} else {
			anchor - extent * 0.5
		};
		let start = raw_start.clamp(axis_start, axis_end - extent);
		let end = start + extent;

		let overlaps = placed.iter().any(|other| {
			start < other.start + other.extent + min_gap && end + min_gap > other.start
		});
		if overlaps {
			continue;
		}
		placed.push(PlacedTick {
			db,
			anchor: anchor.clamp(axis_start, axis_end),
			start,
			extent,
		});
	}

	placed
}

fn shape_text(
	window: &mut Window,
	text: impl Into<SharedString>,
	font_size: Pixels,
	color: Hsla,
) -> gpui_kit::ShapedLine {
	let text: SharedString = text.into();
	let len = text.len();
	window.text_system().shape_line(
		text,
		font_size,
		&[TextRun {
			len,
			font: Font::default(),
			color,
			background_color: None,
			underline: None,
			strikethrough: None,
		}],
		None,
	)
}

/// Segment color by position, per the NLE convention: green for the body,
/// yellow approaching full scale, red at the top (segments count from the
/// meter's zero end).
fn segment_color(segment: usize) -> Hsla {
	let yellow_from = SEGMENTS * 5 / 8; // top ~37% caution
	let red_from = SEGMENTS * 13 / 16; // top ~19% clip zone
	if segment >= red_from {
		hsla(0.0, 0.65, 0.5, 1.0)
	} else if segment >= yellow_from {
		hsla(0.13, 0.75, 0.5, 1.0)
	} else {
		hsla(0.35, 0.6, 0.45, 1.0)
	}
}

/// The orientation of an [`AudioLevelMeter`].
///
/// A horizontal meter stacks channels vertically and lights segments left to
/// right; a vertical meter (e.g. the 26px strip in the Oak transport bar)
/// places channels side by side and lights segments bottom to top.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MeterOrientation {
	/// Channels stacked vertically, segments lit left to right.
	#[default]
	Horizontal,
	/// Channels side by side, segments lit bottom to top.
	Vertical,
}

/// Provides per-channel levels in `0..1` (linear or dB-normalized).
pub trait AudioMeterDataSource: 'static {
	/// The current level of each channel, `0..1`.
	fn levels(&self) -> Vec<f32>;
}

/// An audio level meter.
pub struct AudioLevelMeter<D: AudioMeterDataSource> {
	data: Entity<D>,
	focus_handle: FocusHandle,
	peak: Vec<f32>,
	orientation: MeterOrientation,
}

impl<D: AudioMeterDataSource> AudioLevelMeter<D> {
	/// Creates a meter that visualizes `data`.
	///
	/// `data` is the shared entity the meter reads channel levels from on
	/// every render; the meter only caches the peak-hold state, it never
	/// mutates the source. `_control` is currently ignored; callers pass a
	/// numeric control id for it. `_window` is unused, and `cx`
	/// supplies the focus handle. The meter starts as horizontal with an
	/// empty peak vector; `data` is not read until the first render or
	/// [`Self::update`].
	pub fn new(
		_control: usize,
		data: Entity<D>,
		_window: &mut Window,
		cx: &mut Context<Self>,
	) -> Self {
		Self {
			data,
			focus_handle: cx.focus_handle(),
			peak: Vec::new(),
			orientation: MeterOrientation::Horizontal,
		}
	}

	/// Builder-style setter for the meter's layout orientation.
	///
	/// `orientation` chooses how channels and lit segments are arranged (see
	/// [`MeterOrientation`]); the default set by [`Self::new`] is
	/// horizontal. Consumes `self` and returns it, so it can be chained onto
	/// the constructor: `AudioLevelMeter::new(..).with_orientation(
	/// MeterOrientation::Vertical)`. The field is read on the next render;
	/// nothing is repainted or notified here.
	pub fn with_orientation(mut self, orientation: MeterOrientation) -> Self {
		self.orientation = orientation;
		self
	}

	/// Returns the orientation the meter is currently laid out in.
	///
	/// Defaults to [`MeterOrientation::Horizontal`]; the value is set with
	/// [`Self::with_orientation`] and read when rendering to decide whether
	/// channels stack vertically with left-to-right segments, or sit side by
	/// side with bottom-to-top segments.
	pub fn orientation(&self) -> MeterOrientation {
		self.orientation
	}

	/// Reads the current per-channel levels from the data source.
	///
	/// `cx` is only used to borrow the [`AudioMeterDataSource`] entity. The
	/// result has one linear value per channel in `0..1` (the same values
	/// the render path lights); it may be empty when the source reports no
	/// channels, so callers should not index it blindly. This is a read-only
	/// query: it does not advance the peak-hold state, which only
	/// [`Self::update`] does.
	pub fn levels(&self, cx: &App) -> Vec<f32> {
		self.data.read(cx).levels()
	}

	/// Update the peak-hold state from the current levels (call each frame).
	pub fn update(&mut self, cx: &mut Context<Self>) {
		let levels = self.data.read(cx).levels();
		self.peak.resize(levels.len(), 0.0);
		for (peak, level) in self.peak.iter_mut().zip(&levels) {
			*peak = decay_peak(*peak, *level, PEAK_DECAY);
		}
		cx.notify();
	}

	fn display_peak_linear(&self, levels: &[f32]) -> f32 {
		let held = peak_level(&self.peak[..self.peak.len().min(levels.len())]);
		let current = peak_level(levels);
		held.max(current)
	}

	/// Current display peak across all channels in dBFS (`-∞` when silent or empty).
	pub fn peak_db(&self, cx: &App) -> f32 {
		let levels = self.data.read(cx).levels();
		linear_to_db(self.display_peak_linear(&levels))
	}

	/// Formatted peak readout across all channels (e.g. `"-6.0 dB"` or `"-∞"`).
	pub fn peak_readout(&self, cx: &App) -> String {
		format_db(self.peak_db(cx))
	}
}

impl<D: AudioMeterDataSource> Focusable for AudioLevelMeter<D> {
	fn focus_handle(&self, _cx: &App) -> FocusHandle {
		self.focus_handle.clone()
	}
}

impl<D: AudioMeterDataSource> Render for AudioLevelMeter<D> {
	fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let colors = cx.default_colors().clone();
		let levels = self.data.read(cx).levels();
		self.peak.resize(levels.len(), 0.0);
		let peaks = self.peak.clone();
		let display_peak = self.display_peak_linear(&levels);
		let lit_counts: Vec<usize> = levels
			.iter()
			.map(|level| meter_lit_segments(*level, SEGMENTS))
			.collect();
		let orientation = self.orientation;

		canvas(
			move |_bounds, _window, _cx| (),
			move |bounds, (), window, cx| {
				let width = f32::from(bounds.size.width);
				let height = f32::from(bounds.size.height);
				if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
					return;
				}
				let dim_color = Hsla::from(colors.border);
				let peak_color = Hsla::from(colors.text);
				let scale_text_color = Hsla::from(colors.disabled);
				let tick_color = Hsla::from(colors.border);
				let peak_db = linear_to_db(display_peak);
				let readout_color = if peak_db.is_finite() && peak_db >= CLIP_READOUT_DB {
					hsla(0.0, 0.65, 0.5, 1.0)
				} else {
					peak_color
				};

				match orientation {
					MeterOrientation::Horizontal => {
						let (readout_text, readout_template) = if width >= 140.0 {
							(format_db(peak_db), "-96.0 dB")
						} else {
							(format_db_compact(peak_db), "-96")
						};
						let readout_font_f32 = if height < 24.0 { 9.0 } else { 10.0 };
						let readout_line =
							shape_text(window, readout_text, px(readout_font_f32), readout_color);
						let template_line = shape_text(
							window,
							readout_template,
							px(readout_font_f32),
							readout_color,
						);
						let readout_text_w = f32::from(readout_line.width);
						let reserved_w = f32::from(template_line.width).max(readout_text_w);
						let max_readout_w = width * 0.45;
						let show_readout = width >= 72.0 && reserved_w + 4.0 <= max_readout_w;
						let readout_box_w = if show_readout {
							(reserved_w + 6.0).min(max_readout_w)
						} else {
							0.0
						};
						let bar_w = (width - readout_box_w).max(0.0);
						if bar_w <= 0.0 {
							return;
						}

						let show_scale = height >= 28.0 && bar_w >= 40.0;
						let scale_h = if show_scale { 13.0 } else { 0.0 };
						let bar_h = (height - scale_h).max(2.0);
						let bar_left = f32::from(bounds.left());
						let bar_top = f32::from(bounds.top());
						let bar_right = bar_left + bar_w;

						let channel_h = if lit_counts.is_empty() {
							bar_h
						} else {
							bar_h / lit_counts.len() as f32
						};
						let gap_y = if channel_h > 3.0 { 2.0 } else { 0.0 };
						let seg_w = bar_w / SEGMENTS as f32;
						for (channel, &lit) in lit_counts.iter().enumerate() {
							let y = bar_top + channel as f32 * channel_h;
							let seg_h = (channel_h - gap_y)
								.max(1.0)
								.min((bar_top + bar_h - y).max(0.0));
							for segment in 0..SEGMENTS {
								let x = bar_left + segment as f32 * seg_w;
								let seg = Bounds::new(
									point(px(x), px(y)),
									size(
										px((seg_w - 1.0).max(1.0).min((bar_right - x).max(0.0))),
										px(seg_h),
									),
								);
								window.paint_quad(fill(
									seg,
									if segment < lit {
										segment_color(segment)
									} else {
										dim_color
									},
								));
							}
							// Peak marker.
							if let Some(&raw_peak) = peaks.get(channel) {
								let peak = if raw_peak.is_finite() {
									raw_peak.clamp(0.0, 1.0)
								} else {
									0.0
								};
								let x = (bar_left + peak * bar_w - 1.0)
									.clamp(bar_left, (bar_right - 2.0).max(bar_left));
								let marker = Bounds::new(
									point(px(x), px(y)),
									size(px(2.0_f32.min(bar_w)), px(seg_h)),
								);
								window.paint_quad(fill(marker, peak_color));
							}
						}

						if show_scale {
							let scale_font = px(9.0);
							let scale_top = bar_top + bar_h;
							let mut tick_items = Vec::with_capacity(METER_SCALE_DB.len());
							let mut shaped = Vec::with_capacity(METER_SCALE_DB.len());
							for &db in METER_SCALE_DB {
								let label = format_db_scale_label(db);
								let line = shape_text(window, label, scale_font, scale_text_color);
								let w = f32::from(line.width);
								tick_items.push((db, w));
								shaped.push((db, line));
							}
							let placed =
								place_scale_ticks(bar_left, bar_w, false, 4.0, &tick_items);
							for tick in placed {
								let tick_x =
									tick.anchor.clamp(bar_left, (bar_right - 1.0).max(bar_left));
								window.paint_quad(fill(
									Bounds::new(
										point(px(tick_x), px(scale_top)),
										size(px(1.0), px(2.0)),
									),
									tick_color,
								));
								if let Some((_, line)) = shaped
									.iter()
									.find(|(db, _)| db.to_bits() == tick.db.to_bits())
								{
									let _ = line.paint(
										point(px(tick.start), px(scale_top + 2.0)),
										px(10.0),
										TextAlign::Left,
										Some(px(tick.extent)),
										window,
										cx,
									);
								}
							}
						}

						if show_readout {
							let readout_left = bar_right + 4.0;
							let avail_w = (f32::from(bounds.right()) - readout_left).max(0.0);
							if avail_w >= readout_text_w {
								let line_h = readout_font_f32 + 2.0;
								let y = bar_top + ((bar_h - line_h) * 0.5).max(0.0);
								let _ = readout_line.paint(
									point(px(readout_left), px(y)),
									px(line_h),
									TextAlign::Right,
									Some(px(avail_w)),
									window,
									cx,
								);
							}
						}
					}
					MeterOrientation::Vertical => {
						// Channels side by side; segments stack bottom to top,
						// lit from the bottom like an equalizer column.
						let bounds_left = f32::from(bounds.left());
						let bounds_top = f32::from(bounds.top());
						let bounds_right = f32::from(bounds.right());
						let bounds_bottom = f32::from(bounds.bottom());

						let readout_text = if width >= 52.0 {
							format_db(peak_db)
						} else {
							format_db_compact(peak_db)
						};
						let readout_font_f32 = if width >= 44.0 { 9.5 } else { 8.0 };
						let readout_line =
							shape_text(window, readout_text, px(readout_font_f32), readout_color);
						let show_readout = height >= 36.0
							&& width >= 16.0 && f32::from(readout_line.width)
							<= width;
						let readout_h = if show_readout {
							(readout_font_f32 + 5.0).min(height * 0.25)
						} else {
							0.0
						};

						let bar_top = bounds_top + readout_h;
						let bar_bottom = bounds_bottom;
						let bar_h = (bar_bottom - bar_top).max(2.0);

						let scale_font_f32 = if width >= 44.0 { 9.0 } else { 7.5 };
						let scale_line_h = scale_font_f32 + 1.0;
						let max_scale_w = (width - 8.0).max(0.0);
						let (scale_w, shaped_ticks) = if bar_h >= 40.0
							&& width >= 22.0 && max_scale_w >= 8.0
						{
							let mut ticks = Vec::with_capacity(METER_SCALE_DB.len());
							let mut max_label_w = 0.0_f32;
							for &db in METER_SCALE_DB {
								let label = format_db_scale_label(db);
								let line =
									shape_text(window, label, px(scale_font_f32), scale_text_color);
								max_label_w = max_label_w.max(f32::from(line.width));
								ticks.push((db, line));
							}
							let w = (max_label_w + 3.0).min(max_scale_w);
							if w >= 8.0 {
								(w, ticks)
							} else {
								(0.0, Vec::new())
							}
						} else {
							(0.0, Vec::new())
						};

						let bar_left = bounds_left + scale_w;
						let bar_w = (bounds_right - bar_left).max(0.0);
						if bar_w <= 0.0 {
							return;
						}

						if show_readout {
							let line_h = readout_font_f32 + 2.0;
							let y = bounds_top + ((readout_h - line_h) * 0.5).max(0.0);
							let _ = readout_line.paint(
								point(px(bounds_left), px(y)),
								px(line_h),
								TextAlign::Center,
								Some(px(width)),
								window,
								cx,
							);
						}

						if scale_w > 0.0 {
							let tick_items: Vec<(f32, f32)> = METER_SCALE_DB
								.iter()
								.map(|&db| (db, scale_line_h))
								.collect();
							let placed = place_scale_ticks(bar_top, bar_h, true, 2.0, &tick_items);
							let label_avail_w = (scale_w - 3.0).max(0.0);
							for tick in placed {
								let tick_y =
									tick.anchor.clamp(bar_top, (bar_bottom - 1.0).max(bar_top));
								window.paint_quad(fill(
									Bounds::new(
										point(px((bar_left - 2.0).max(bounds_left)), px(tick_y)),
										size(px(2.0), px(1.0)),
									),
									tick_color,
								));
								if let Some((_, line)) = shaped_ticks
									.iter()
									.find(|(db, _)| db.to_bits() == tick.db.to_bits())
									&& f32::from(line.width) <= label_avail_w
								{
									let _ = line.paint(
										point(px(bounds_left), px(tick.start)),
										px(scale_line_h),
										TextAlign::Right,
										Some(px(label_avail_w)),
										window,
										cx,
									);
								}
							}
						}

						let channel_w = if lit_counts.is_empty() {
							bar_w
						} else {
							bar_w / lit_counts.len() as f32
						};
						let gap_x = if channel_w > 3.0 { 2.0 } else { 0.0 };
						let seg_h = bar_h / SEGMENTS as f32;
						for (channel, &lit) in lit_counts.iter().enumerate() {
							let x = bar_left + channel as f32 * channel_w;
							let seg_w = (channel_w - gap_x)
								.max(1.0)
								.min((bounds_right - x).max(0.0));
							if seg_w <= 0.0 {
								continue;
							}
							for segment in 0..SEGMENTS {
								let y = bar_bottom - (segment + 1) as f32 * seg_h;
								let h = (seg_h - 1.0).max(1.0).min((bar_bottom - y).max(0.0));
								let seg = Bounds::new(point(px(x), px(y)), size(px(seg_w), px(h)));
								window.paint_quad(fill(
									seg,
									if segment < lit {
										segment_color(segment)
									} else {
										dim_color
									},
								));
							}
							// Peak marker.
							if let Some(&raw_peak) = peaks.get(channel) {
								let peak = if raw_peak.is_finite() {
									raw_peak.clamp(0.0, 1.0)
								} else {
									0.0
								};
								let y = (bar_bottom - peak * bar_h)
									.clamp(bar_top, (bar_bottom - 2.0).max(bar_top));
								let marker = Bounds::new(
									point(px(x), px(y)),
									size(px(seg_w), px(2.0_f32.min(bar_h))),
								);
								window.paint_quad(fill(marker, peak_color));
							}
						}
					}
				}
			},
		)
		.size_full()
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::widgets::scopes::meter_lit_segments;
	use gpui_kit::{Entity, Render, TestAppContext, Window, div, px, size};

	#[test]
	fn meter_math_matches_scope_core() {
		assert_eq!(meter_lit_segments(0.0, SEGMENTS), 0);
		assert_eq!(meter_lit_segments(0.5, SEGMENTS), SEGMENTS / 2);
	}

	struct MockAudio(Vec<f32>);
	impl AudioMeterDataSource for MockAudio {
		fn levels(&self) -> Vec<f32> {
			self.0.clone()
		}
	}

	struct Host {
		meter: Entity<AudioLevelMeter<MockAudio>>,
	}
	impl Render for Host {
		fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
			div().size_full().child(self.meter.clone())
		}
	}

	#[gpui_kit::test]
	async fn meter_renders_and_decays_peak(cx: &mut TestAppContext) {
		cx.update(|cx| cx.init_colors());
		let window = cx.open_window(size(px(200.0), px(60.0)), |window, cx| {
			let audio = cx.new(|_| MockAudio(vec![0.8, 0.2]));
			let meter = cx.new(|cx| AudioLevelMeter::new(4, audio, window, cx));
			Host { meter }
		});
		cx.run_until_parked();

		// update() refreshes peaks from levels.
		let (peaks, levels) = window
			.update(cx, |host, _, cx| {
				host.meter.update(cx, |meter, cx| meter.update(cx));
				let levels = host.meter.read(cx).levels(cx);
				let peaks = host.meter.read(cx).peak.clone();
				(peaks, levels)
			})
			.unwrap();
		assert_eq!(levels, vec![0.8, 0.2]);
		// Peaks track the levels on the first update.
		assert!((peaks[0] - 0.8).abs() < 0.001);
	}

	#[gpui_kit::test]
	async fn vertical_meter_renders_in_a_narrow_strip(cx: &mut TestAppContext) {
		// The Oak transport design needs a 26px-wide vertical strip: channels
		// side by side, segments lit bottom to top. Render one at that exact
		// size and exercise the paint path (the orientation default is
		// horizontal, so this also covers the builder).
		struct StripHost {
			meter: Entity<AudioLevelMeter<MockAudio>>,
		}
		impl Render for StripHost {
			fn render(
				&mut self,
				_window: &mut Window,
				_cx: &mut Context<Self>,
			) -> impl IntoElement {
				div().size_full().child(self.meter.clone())
			}
		}

		cx.update(|cx| cx.init_colors());
		let window = cx.open_window(size(px(26.0), px(200.0)), |window, cx| {
			let audio = cx.new(|_| MockAudio(vec![0.7]));
			let meter = cx.new(|cx| {
				AudioLevelMeter::new(5, audio, window, cx)
					.with_orientation(MeterOrientation::Vertical)
			});
			assert_eq!(meter.read(cx).orientation(), MeterOrientation::Vertical);
			StripHost { meter }
		});
		cx.run_until_parked();
		window
			.update(cx, |host, _, cx| {
				host.meter.update(cx, |meter, cx| meter.update(cx));
			})
			.unwrap();
		// Still valid after a vertical render + peak update.
		assert!(
			window
				.update(cx, |host, _, cx| host.meter.read(cx).orientation())
				.unwrap() == MeterOrientation::Vertical
		);
	}

	#[test]
	fn meter_orientation_defaults_to_horizontal() {
		assert_eq!(MeterOrientation::default(), MeterOrientation::Horizontal);
		assert_ne!(MeterOrientation::Horizontal, MeterOrientation::Vertical);
	}

	#[test]
	fn scale_tick_placement_stays_in_bounds_and_non_overlapping() {
		let items: Vec<(f32, f32)> = METER_SCALE_DB.iter().map(|&db| (db, 9.0)).collect();
		for (axis_start, axis_len, reverse, min_gap) in [
			(0.0, 148.0, false, 4.0),
			(0.0, 45.0, false, 4.0),
			(14.0, 184.0, true, 2.0),
			(14.0, 50.0, true, 2.0),
			(0.0, 0.0, false, 4.0),
		] {
			let placed = place_scale_ticks(axis_start, axis_len, reverse, min_gap, &items);
			if axis_len <= 0.0 {
				assert!(placed.is_empty());
				continue;
			}
			for tick in &placed {
				assert!(tick.start >= axis_start - 1e-4);
				assert!(tick.start + tick.extent <= axis_start + axis_len + 1e-4);
				assert!(tick.anchor >= axis_start - 1e-4);
				assert!(tick.anchor <= axis_start + axis_len + 1e-4);
			}
			for (i, a) in placed.iter().enumerate() {
				for b in &placed[i + 1..] {
					let separated = a.start + a.extent + min_gap <= b.start + 1e-4
						|| b.start + b.extent + min_gap <= a.start + 1e-4;
					assert!(
						separated,
						"overlapping ticks {:?} and {:?} on len {axis_len}",
						a, b
					);
				}
			}
		}

		// Standard vertical axis pins 0 dB at top and -∞ at bottom, with exact linear midpoints.
		let vertical = place_scale_ticks(14.0, 184.0, true, 2.0, &items);
		let find_tick = |target_db: f32| {
			vertical
				.iter()
				.find(|tick| tick.db.to_bits() == target_db.to_bits())
				.expect("expected tick")
		};
		assert_eq!(format_db_scale_label(find_tick(0.0).db), "0");
		assert!((find_tick(0.0).anchor - 14.0).abs() < 1e-3);
		assert_eq!(
			format_db_scale_label(find_tick(f32::NEG_INFINITY).db),
			SILENCE_SYMBOL
		);
		assert!((find_tick(f32::NEG_INFINITY).anchor - 198.0).abs() < 1e-3);
		assert!(
			(find_tick(-6.0).anchor - (14.0 + (1.0 - db_to_linear(-6.0)) * 184.0)).abs() < 1e-2
		);
		assert!((find_tick(-20.0).anchor - (14.0 + (1.0 - 0.1) * 184.0)).abs() < 1e-2);
	}

	#[gpui_kit::test]
	async fn meter_peak_readout_tracks_db_values_and_silence(cx: &mut TestAppContext) {
		cx.update(|cx| {
			gpui_kit::init(cx);
			cx.init_colors();
		});
		let audio = cx.new(|_| MockAudio(vec![1.0, 0.5]));
		let horiz = cx.open_window(size(px(200.0), px(60.0)), |window, cx| {
			let meter = cx.new(|cx| AudioLevelMeter::new(10, audio.clone(), window, cx));
			Host { meter }
		});
		let vert_strip = cx.open_window(size(px(26.0), px(200.0)), |window, cx| {
			let meter = cx.new(|cx| {
				AudioLevelMeter::new(11, audio.clone(), window, cx)
					.with_orientation(MeterOrientation::Vertical)
			});
			Host { meter }
		});
		let vert_wide = cx.open_window(size(px(64.0), px(240.0)), |window, cx| {
			let meter = cx.new(|cx| {
				AudioLevelMeter::new(12, audio.clone(), window, cx)
					.with_orientation(MeterOrientation::Vertical)
			});
			Host { meter }
		});
		cx.run_until_parked();

		for (levels, expected_readout, expected_db) in [
			(vec![1.0, 0.25], "0.0 dB", Some(0.0)),
			(vec![db_to_linear(-6.0), 0.1], "-6.0 dB", Some(-6.0)),
			(vec![0.1, 0.05], "-20.0 dB", Some(-20.0)),
			(vec![0.0, 0.0], SILENCE_SYMBOL, None),
		] {
			audio.update(cx, |src, _| src.0 = levels);
			let got = horiz
				.update(cx, |host, _, cx| {
					host.meter.update(cx, |meter, cx| {
						meter.peak.clear();
						meter.update(cx);
					});
					let meter = host.meter.read(cx);
					(meter.peak_readout(cx), meter.peak_db(cx))
				})
				.unwrap();
			assert_eq!(got.0, expected_readout);
			match expected_db {
				Some(db) => assert!((got.1 - db).abs() < 1e-4, "expected {db}, got {}", got.1),
				None => assert_eq!(got.1, f32::NEG_INFINITY),
			}
			for win in [vert_strip, vert_wide] {
				win.update(cx, |host, _, cx| {
					host.meter.update(cx, |meter, cx| {
						meter.peak.clear();
						meter.update(cx);
					});
				})
				.unwrap();
			}
			for win in [horiz, vert_strip, vert_wide] {
				let mut visual = gpui_kit::VisualTestContext::from_window(win.into(), cx);
				visual.update(|window, cx| {
					window.draw(cx).clear(cx);
				});
			}
		}
	}

	#[gpui_kit::test]
	async fn meter_handles_empty_channel_changes_and_invalid_levels(cx: &mut TestAppContext) {
		cx.update(|cx| {
			gpui_kit::init(cx);
			cx.init_colors();
		});
		let audio = cx.new(|_| MockAudio(Vec::new()));
		let horiz = cx.open_window(size(px(200.0), px(60.0)), |window, cx| {
			let meter = cx.new(|cx| AudioLevelMeter::new(13, audio.clone(), window, cx));
			Host { meter }
		});
		let vert = cx.open_window(size(px(26.0), px(200.0)), |window, cx| {
			let meter = cx.new(|cx| {
				AudioLevelMeter::new(14, audio.clone(), window, cx)
					.with_orientation(MeterOrientation::Vertical)
			});
			Host { meter }
		});
		cx.run_until_parked();

		let phases = [
			(vec![], SILENCE_SYMBOL, 0),
			(vec![db_to_linear(-6.0), 0.25], "-6.0 dB", 2),
			(
				vec![
					f32::NAN,
					f32::INFINITY,
					f32::NEG_INFINITY,
					-1.0,
					0.1,
					db_to_linear(-6.0),
				],
				"-6.0 dB",
				6,
			),
			// Shrinking to 3 channels drops ch5 and leaves ch0 after two 0.01 decays (~0.481 -> -6.4 dB).
			(
				vec![f32::NAN, f32::INFINITY, f32::NEG_INFINITY],
				"-6.4 dB",
				3,
			),
			(vec![], SILENCE_SYMBOL, 0),
		];

		for (levels, expected_readout, expected_channels) in phases {
			audio.update(cx, |src, _| src.0 = levels);
			for win in [horiz, vert] {
				let (readout, peak_len) = win
					.update(cx, |host, _, cx| {
						host.meter.update(cx, |meter, cx| meter.update(cx));
						let meter = host.meter.read(cx);
						(meter.peak_readout(cx), meter.peak.len())
					})
					.unwrap();
				assert_eq!(readout, expected_readout);
				assert_eq!(peak_len, expected_channels);
				let mut visual = gpui_kit::VisualTestContext::from_window(win.into(), cx);
				visual.update(|window, cx| {
					window.draw(cx).clear(cx);
				});
			}
		}
	}
}
