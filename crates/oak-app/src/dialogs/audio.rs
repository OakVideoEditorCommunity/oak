use super::*;
use crate::oakui::engine::AudioBusEdit;
use quercus_engine_rs::editor::AudioBusEffect;

/// Per-clip audio properties and the sequence's master-bus effect chain.
pub struct AudioPropertiesContent {
	gain: Entity<SpinBox>,
	pan: Entity<SpinBox>,
	fade_in: Entity<SpinBox>,
	fade_out: Entity<SpinBox>,
	volume_enabled: Entity<CheckBox>,
	volume: Entity<SpinBox>,
	pan_effect_enabled: Entity<CheckBox>,
	pan_effect: Entity<SpinBox>,
	eq_enabled: Entity<CheckBox>,
	eq_low: Entity<SpinBox>,
	eq_mid: Entity<SpinBox>,
	eq_high: Entity<SpinBox>,
	comp_enabled: Entity<CheckBox>,
	comp_threshold: Entity<SpinBox>,
	comp_ratio: Entity<SpinBox>,
	comp_attack: Entity<SpinBox>,
	comp_release: Entity<SpinBox>,
	comp_makeup: Entity<SpinBox>,
	limiter_enabled: Entity<CheckBox>,
	limiter_ceiling: Entity<SpinBox>,
	limiter_release: Entity<SpinBox>,
	gate_enabled: Entity<CheckBox>,
	gate_threshold: Entity<SpinBox>,
	gate_attack: Entity<SpinBox>,
	gate_release: Entity<SpinBox>,
	gate_hold: Entity<SpinBox>,
	duck_enabled: Entity<CheckBox>,
	duck_threshold: Entity<SpinBox>,
	duck_amount: Entity<SpinBox>,
	duck_attack: Entity<SpinBox>,
	duck_release: Entity<SpinBox>,
	bus_effects: Vec<BusEffectRow>,
	removed_bus_effects: Vec<usize>,
	next_bus_control: usize,
	loudness: Option<quercus_engine_rs::editor::LoudnessMeasurement>,
	initial_mix: (f64, f64, f64, f64),
	initial_clip_effects: Vec<(String, Vec<(String, f64)>)>,
	initial_effects: Vec<quercus_engine_rs::editor::ClipAudioEffect>,
	error: Option<String>,
}

type BusParam = (&'static str, &'static str, f64, f64, f64, f64);

struct BusEffectSpec {
	id: &'static str,
	name: &'static str,
	add_label: &'static str,
	params: &'static [BusParam],
}

// Parameter entries are (input id, label, minimum, maximum, step, default).
const BUS_EFFECTS: &[BusEffectSpec] = &[
	BusEffectSpec {
		id: "org.olivevideoeditor.Olive.volume",
		name: "audio.props.volume",
		add_label: "audio.props.volume_effect",
		params: &[("volume_in", "audio.props.volume", 0.0, 4.0, 0.05, 1.0)],
	},
	BusEffectSpec {
		id: "org.olivevideoeditor.Olive.pan",
		name: "audio.props.pan",
		add_label: "audio.props.pan_effect",
		params: &[("panning_in", "audio.props.pan_value", -1.0, 1.0, 0.05, 0.0)],
	},
	BusEffectSpec {
		id: "org.olivevideoeditor.Olive.eq",
		name: "audio.props.eq",
		add_label: "audio.props.eq_effect",
		params: &[
			("low_gain_db", "audio.props.eq_low", -24.0, 24.0, 1.0, 0.0),
			("mid_gain_db", "audio.props.eq_mid", -24.0, 24.0, 1.0, 0.0),
			("high_gain_db", "audio.props.eq_high", -24.0, 24.0, 1.0, 0.0),
		],
	},
	BusEffectSpec {
		id: "org.olivevideoeditor.Olive.compressor",
		name: "audio.props.compressor",
		add_label: "audio.props.comp_effect",
		params: &[
			(
				"threshold_db",
				"audio.props.comp_threshold",
				-80.0,
				0.0,
				1.0,
				-24.0,
			),
			("ratio", "audio.props.comp_ratio", 1.0, 40.0, 0.1, 4.0),
			(
				"attack_ms",
				"audio.props.comp_attack",
				0.1,
				1000.0,
				0.1,
				10.0,
			),
			(
				"release_ms",
				"audio.props.comp_release",
				1.0,
				5000.0,
				1.0,
				100.0,
			),
			(
				"makeup_db",
				"audio.props.comp_makeup",
				-24.0,
				24.0,
				1.0,
				0.0,
			),
		],
	},
	BusEffectSpec {
		id: "org.olivevideoeditor.Olive.limiter",
		name: "audio.props.bus_limiter",
		add_label: "audio.props.limiter_effect",
		params: &[
			(
				"ceiling_db",
				"audio.props.bus_limiter_ceiling",
				-60.0,
				0.0,
				0.1,
				-1.0,
			),
			(
				"release_ms",
				"audio.props.bus_limiter_release",
				1.0,
				5000.0,
				1.0,
				50.0,
			),
		],
	},
	BusEffectSpec {
		id: "org.olivevideoeditor.Olive.gate",
		name: "audio.props.gate",
		add_label: "audio.props.gate_effect",
		params: &[
			(
				"threshold_db",
				"audio.props.gate_threshold",
				-100.0,
				0.0,
				1.0,
				-40.0,
			),
			(
				"attack_ms",
				"audio.props.gate_attack",
				0.1,
				1000.0,
				0.1,
				5.0,
			),
			(
				"release_ms",
				"audio.props.gate_release",
				1.0,
				5000.0,
				1.0,
				100.0,
			),
			("hold_ms", "audio.props.gate_hold", 0.0, 5000.0, 1.0, 20.0),
		],
	},
];

enum BusEffectSource {
	Existing(usize),
	Added(&'static str),
}

struct BusEffectRow {
	control: usize,
	source: BusEffectSource,
	was_enabled: bool,
	enabled: Entity<CheckBox>,
	params: Vec<BusParamField>,
}

struct BusParamField {
	input: &'static str,
	label: &'static str,
	initial: f64,
	field: Entity<SpinBox>,
}

impl BusEffectRow {
	fn new(
		control: usize,
		source: BusEffectSource,
		spec: Option<&BusEffectSpec>,
		initial: Option<&AudioBusEffect>,
		window: &mut Window,
		cx: &mut Context<AudioPropertiesContent>,
	) -> Self {
		let was_enabled = initial.is_none_or(|effect| effect.enabled);
		let name: SharedString = match spec {
			Some(spec) => i18n::tr(spec.name).into(),
			None => initial
				.map_or_else(String::new, |effect| effect.type_id.clone())
				.into(),
		};
		let enabled = cx.new(|cx| {
			let state = if was_enabled {
				CheckState::Checked
			} else {
				CheckState::Unchecked
			};
			CheckBox::new(control, state, window, cx).with_label(name)
		});
		subscribe_checkbox(&enabled, cx);
		let params = spec
			.into_iter()
			.flat_map(|spec| spec.params)
			.enumerate()
			.map(|(offset, &(input, label, min, max, step, default))| {
				let value = initial
					.and_then(|effect| effect.params.iter().find(|(id, _)| id == input))
					.map(|(_, value)| *value)
					.filter(|value| value.is_finite())
					.unwrap_or(default);
				let (eff_min, eff_max) = (min.min(value), max.max(value));
				let field = cx.new(|cx| {
					SpinBox::new(
						control + offset + 1,
						SliderModel::new(ValueKind::Float, eff_min, eff_max, step, value),
						window,
						cx,
					)
				});
				BusParamField {
					input,
					label,
					initial: value,
					field,
				}
			})
			.collect();
		Self {
			control,
			source,
			was_enabled,
			enabled,
			params,
		}
	}
}

const BUS_CONTROL_START: usize = 130;
const BUS_CONTROL_STRIDE: usize = 8;

impl AudioPropertiesContent {
	/// Builds the audio properties editor seeded from `audio` and `bus`.
	///
	/// `audio` is the clip's current audio state: `gain` (`0.0..=4.0`, `1.0` =
	/// unity), `pan` (`-1.0..=1.0`), `fade_in`/`fade_out` (seconds, shown in a
	/// `0.0..=10.0` spin box) seed the mix row, and `audio.effects` drives the
	/// effect sections — a section is checked exactly when an effect with that
	/// type id is present, and each parameter falls back to the documented
	/// slider default when the effect or parameter is missing (Volume `1.0`,
	/// Pan `0.0`, EQ gains `0.0`, compressor threshold `-24.0`/ratio `4.0`/
	/// attack `10.0`/release `100.0`/makeup `0.0`, limiter ceiling `-1.0`/
	/// release `50.0`, gate threshold `-40.0`/attack `5.0`/release `100.0`/
	/// hold `20.0`, ducking threshold `-30.0`/amount `-12.0`/attack `50.0`/
	/// release `300.0`).
	///
	/// `bus` seeds the ordered master-bus controls with their stored enabled
	/// states and parameters. All edits stay in the dialog until confirmation.
	pub fn new(
		audio: &quercus_engine_rs::editor::ClipAudioState,
		bus: &[AudioBusEffect],
		window: &mut Window,
		cx: &mut Context<Self>,
	) -> Self {
		let volume_effect = audio
			.effects
			.iter()
			.find(|effect| effect.type_id == "org.olivevideoeditor.Olive.volume");
		let pan_effect_entry = audio
			.effects
			.iter()
			.find(|effect| effect.type_id == "org.olivevideoeditor.Olive.pan");
		let gain = cx.new(|cx| {
			SpinBox::new(
				91,
				SliderModel::new(ValueKind::Float, 0.0, 4.0, 0.05, audio.gain),
				window,
				cx,
			)
		});
		let pan = cx.new(|cx| {
			SpinBox::new(
				92,
				SliderModel::new(ValueKind::Float, -1.0, 1.0, 0.05, audio.pan),
				window,
				cx,
			)
		});
		let fade_in = cx.new(|cx| {
			SpinBox::new(
				93,
				SliderModel::new(ValueKind::Float, 0.0, 10.0, 0.1, audio.fade_in.to_f64()),
				window,
				cx,
			)
		});
		let fade_out = cx.new(|cx| {
			SpinBox::new(
				94,
				SliderModel::new(ValueKind::Float, 0.0, 10.0, 0.1, audio.fade_out.to_f64()),
				window,
				cx,
			)
		});
		let volume_enabled = cx.new(|cx| {
			CheckBox::new(
				95,
				if volume_effect.is_some() {
					CheckState::Checked
				} else {
					CheckState::Unchecked
				},
				window,
				cx,
			)
			.with_label(i18n::tr("audio.props.volume_effect"))
		});
		subscribe_checkbox(&volume_enabled, cx);
		let volume = cx.new(|cx| {
			SpinBox::new(
				96,
				SliderModel::new(
					ValueKind::Float,
					0.0,
					4.0,
					0.05,
					volume_effect
						.and_then(|effect| effect.volume)
						.unwrap_or(1.0),
				),
				window,
				cx,
			)
		});
		let pan_effect_enabled = cx.new(|cx| {
			CheckBox::new(
				97,
				if pan_effect_entry.is_some() {
					CheckState::Checked
				} else {
					CheckState::Unchecked
				},
				window,
				cx,
			)
			.with_label(i18n::tr("audio.props.pan_effect"))
		});
		subscribe_checkbox(&pan_effect_enabled, cx);
		let pan_effect = cx.new(|cx| {
			SpinBox::new(
				98,
				SliderModel::new(
					ValueKind::Float,
					-1.0,
					1.0,
					0.05,
					pan_effect_entry
						.and_then(|effect| effect.pan)
						.unwrap_or(0.0),
				),
				window,
				cx,
			)
		});
		let eq = audio
			.effects
			.iter()
			.find(|effect| effect.type_id == "org.olivevideoeditor.Olive.eq");
		let eq_param = |input: &str, default: f64| {
			eq.and_then(|effect| {
				effect
					.params
					.iter()
					.find(|(id, _)| id == input)
					.map(|(_, value)| *value)
			})
			.unwrap_or(default)
		};
		let comp = audio
			.effects
			.iter()
			.find(|effect| effect.type_id == "org.olivevideoeditor.Olive.compressor");
		let comp_param = |input: &str, default: f64| {
			comp.and_then(|effect| {
				effect
					.params
					.iter()
					.find(|(id, _)| id == input)
					.map(|(_, value)| *value)
			})
			.unwrap_or(default)
		};
		let eq_enabled = cx.new(|cx| {
			CheckBox::new(
				100,
				if eq.is_some() {
					CheckState::Checked
				} else {
					CheckState::Unchecked
				},
				window,
				cx,
			)
			.with_label(i18n::tr("audio.props.eq_effect"))
		});
		subscribe_checkbox(&eq_enabled, cx);
		let eq_low = cx.new(|cx| {
			SpinBox::new(
				101,
				SliderModel::new(
					ValueKind::Float,
					-24.0,
					24.0,
					1.0,
					eq_param("low_gain_db", 0.0),
				),
				window,
				cx,
			)
		});
		let eq_mid = cx.new(|cx| {
			SpinBox::new(
				102,
				SliderModel::new(
					ValueKind::Float,
					-24.0,
					24.0,
					1.0,
					eq_param("mid_gain_db", 0.0),
				),
				window,
				cx,
			)
		});
		let eq_high = cx.new(|cx| {
			SpinBox::new(
				103,
				SliderModel::new(
					ValueKind::Float,
					-24.0,
					24.0,
					1.0,
					eq_param("high_gain_db", 0.0),
				),
				window,
				cx,
			)
		});
		let comp_enabled = cx.new(|cx| {
			CheckBox::new(
				104,
				if comp.is_some() {
					CheckState::Checked
				} else {
					CheckState::Unchecked
				},
				window,
				cx,
			)
			.with_label(i18n::tr("audio.props.comp_effect"))
		});
		subscribe_checkbox(&comp_enabled, cx);
		let comp_threshold = cx.new(|cx| {
			SpinBox::new(
				105,
				SliderModel::new(
					ValueKind::Float,
					-60.0,
					0.0,
					1.0,
					comp_param("threshold_db", -24.0),
				),
				window,
				cx,
			)
		});
		let comp_ratio = cx.new(|cx| {
			SpinBox::new(
				106,
				SliderModel::new(ValueKind::Float, 1.0, 20.0, 0.1, comp_param("ratio", 4.0)),
				window,
				cx,
			)
		});
		let comp_attack = cx.new(|cx| {
			SpinBox::new(
				107,
				SliderModel::new(
					ValueKind::Float,
					0.1,
					200.0,
					0.1,
					comp_param("attack_ms", 10.0),
				),
				window,
				cx,
			)
		});
		let comp_release = cx.new(|cx| {
			SpinBox::new(
				108,
				SliderModel::new(
					ValueKind::Float,
					1.0,
					2000.0,
					1.0,
					comp_param("release_ms", 100.0),
				),
				window,
				cx,
			)
		});
		let comp_makeup = cx.new(|cx| {
			SpinBox::new(
				109,
				SliderModel::new(
					ValueKind::Float,
					-24.0,
					24.0,
					1.0,
					comp_param("makeup_db", 0.0),
				),
				window,
				cx,
			)
		});
		let limiter = audio
			.effects
			.iter()
			.find(|effect| effect.type_id == "org.olivevideoeditor.Olive.limiter");
		let limiter_param = |input: &str, default: f64| {
			limiter
				.and_then(|effect| {
					effect
						.params
						.iter()
						.find(|(id, _)| id == input)
						.map(|(_, v)| *v)
				})
				.unwrap_or(default)
		};
		let limiter_enabled = cx.new(|cx| {
			CheckBox::new(
				110,
				if limiter.is_some() {
					CheckState::Checked
				} else {
					CheckState::Unchecked
				},
				window,
				cx,
			)
			.with_label(i18n::tr("audio.props.limiter_effect"))
		});
		subscribe_checkbox(&limiter_enabled, cx);
		let limiter_ceiling = cx.new(|cx| {
			SpinBox::new(
				111,
				SliderModel::new(
					ValueKind::Float,
					-24.0,
					0.0,
					0.1,
					limiter_param("ceiling_db", -1.0),
				),
				window,
				cx,
			)
		});
		let limiter_release = cx.new(|cx| {
			SpinBox::new(
				112,
				SliderModel::new(
					ValueKind::Float,
					1.0,
					1000.0,
					1.0,
					limiter_param("release_ms", 50.0),
				),
				window,
				cx,
			)
		});
		let gate = audio
			.effects
			.iter()
			.find(|effect| effect.type_id == "org.olivevideoeditor.Olive.gate");
		let gate_param = |input: &str, default: f64| {
			gate.and_then(|effect| {
				effect
					.params
					.iter()
					.find(|(id, _)| id == input)
					.map(|(_, v)| *v)
			})
			.unwrap_or(default)
		};
		let gate_enabled = cx.new(|cx| {
			CheckBox::new(
				113,
				if gate.is_some() {
					CheckState::Checked
				} else {
					CheckState::Unchecked
				},
				window,
				cx,
			)
			.with_label(i18n::tr("audio.props.gate_effect"))
		});
		subscribe_checkbox(&gate_enabled, cx);
		let gate_threshold = cx.new(|cx| {
			SpinBox::new(
				114,
				SliderModel::new(
					ValueKind::Float,
					-80.0,
					0.0,
					1.0,
					gate_param("threshold_db", -40.0),
				),
				window,
				cx,
			)
		});
		let gate_attack = cx.new(|cx| {
			SpinBox::new(
				115,
				SliderModel::new(
					ValueKind::Float,
					0.1,
					200.0,
					0.1,
					gate_param("attack_ms", 5.0),
				),
				window,
				cx,
			)
		});
		let gate_release = cx.new(|cx| {
			SpinBox::new(
				116,
				SliderModel::new(
					ValueKind::Float,
					1.0,
					2000.0,
					1.0,
					gate_param("release_ms", 100.0),
				),
				window,
				cx,
			)
		});
		let gate_hold = cx.new(|cx| {
			SpinBox::new(
				117,
				SliderModel::new(
					ValueKind::Float,
					0.0,
					500.0,
					1.0,
					gate_param("hold_ms", 20.0),
				),
				window,
				cx,
			)
		});
		let duck = audio
			.effects
			.iter()
			.find(|effect| effect.type_id == "org.olivevideoeditor.Olive.ducking");
		let duck_param = |input: &str, default: f64| {
			duck.and_then(|effect| {
				effect
					.params
					.iter()
					.find(|(id, _)| id == input)
					.map(|(_, v)| *v)
			})
			.unwrap_or(default)
		};
		let duck_enabled = cx.new(|cx| {
			CheckBox::new(
				118,
				if duck.is_some() {
					CheckState::Checked
				} else {
					CheckState::Unchecked
				},
				window,
				cx,
			)
			.with_label(i18n::tr("audio.props.duck_effect"))
		});
		subscribe_checkbox(&duck_enabled, cx);
		let duck_threshold = cx.new(|cx| {
			SpinBox::new(
				119,
				SliderModel::new(
					ValueKind::Float,
					-80.0,
					0.0,
					1.0,
					duck_param("threshold_db", -30.0),
				),
				window,
				cx,
			)
		});
		let duck_amount = cx.new(|cx| {
			SpinBox::new(
				120,
				SliderModel::new(
					ValueKind::Float,
					-40.0,
					0.0,
					1.0,
					duck_param("amount_db", -12.0),
				),
				window,
				cx,
			)
		});
		let duck_attack = cx.new(|cx| {
			SpinBox::new(
				121,
				SliderModel::new(
					ValueKind::Float,
					0.1,
					500.0,
					0.1,
					duck_param("attack_ms", 50.0),
				),
				window,
				cx,
			)
		});
		let duck_release = cx.new(|cx| {
			SpinBox::new(
				122,
				SliderModel::new(
					ValueKind::Float,
					1.0,
					3000.0,
					1.0,
					duck_param("release_ms", 300.0),
				),
				window,
				cx,
			)
		});
		let bus_effects = bus
			.iter()
			.enumerate()
			.map(|(index, effect)| {
				let spec = BUS_EFFECTS.iter().find(|spec| spec.id == effect.type_id);
				BusEffectRow::new(
					BUS_CONTROL_START + index * BUS_CONTROL_STRIDE,
					BusEffectSource::Existing(index),
					spec,
					Some(effect),
					window,
					cx,
				)
			})
			.collect();
		let mut content = Self {
			gain,
			pan,
			fade_in,
			fade_out,
			volume_enabled,
			volume,
			pan_effect_enabled,
			pan_effect,
			eq_enabled,
			eq_low,
			eq_mid,
			eq_high,
			comp_enabled,
			comp_threshold,
			comp_ratio,
			comp_attack,
			comp_release,
			comp_makeup,
			limiter_enabled,
			limiter_ceiling,
			limiter_release,
			gate_enabled,
			gate_threshold,
			gate_attack,
			gate_release,
			gate_hold,
			duck_enabled,
			duck_threshold,
			duck_amount,
			duck_attack,
			duck_release,
			bus_effects,
			removed_bus_effects: Vec::new(),
			next_bus_control: BUS_CONTROL_START + bus.len() * BUS_CONTROL_STRIDE,
			loudness: None,
			initial_mix: (0.0, 0.0, 0.0, 0.0),
			initial_clip_effects: Vec::new(),
			initial_effects: audio.effects.clone(),
			error: None,
		};
		content.initial_mix = content.mix(cx);
		content.initial_clip_effects = content.effects(cx);
		content
	}

	/// Returns the per-clip mix controls as
	/// `(gain, pan, fade_in_seconds, fade_out_seconds)`.
	///
	/// `gain` is linear (`0.0..=4.0`, `1.0` = unity), `pan` runs `-1.0` (hard
	/// left) to `1.0` (hard right), and the fade lengths are in seconds
	/// (`0.0..=10.0`). The host multiplies the two fades by 1000 before passing
	/// them to the engine, which expects milliseconds. `cx` is only used to read
	/// the widgets.
	pub fn mix(&self, cx: &App) -> (f64, f64, f64, f64) {
		(
			self.gain.read(cx).value_on_commit(cx).to_f64(),
			self.pan.read(cx).value_on_commit(cx).to_f64(),
			self.fade_in.read(cx).value_on_commit(cx).to_f64(),
			self.fade_out.read(cx).value_on_commit(cx).to_f64(),
		)
	}

	/// Whether any per-clip audio control changed since the dialog opened.
	pub fn clip_changed(&self, cx: &App) -> bool {
		self.mix(cx) != self.initial_mix || self.effects(cx) != self.initial_clip_effects
	}

	/// Collects the enabled clip audio effects for the commit.
	///
	/// Returns one `(effect_type_id, params)` pair per checked effect section,
	/// in the dialog's fixed chain order: Volume, Pan, EQ, Compressor, Limiter,
	/// Gate, Ducking. Unchecked sections are omitted entirely. `params` holds
	/// `(input_id, value)` pairs in that effect's own order — Volume sends
	/// `volume_in`, Pan `panning_in`, EQ `low_gain_db`/`mid_gain_db`/
	/// `high_gain_db`, the compressor threshold/ratio/attack/release/makeup, the
	/// limiter ceiling/release, the gate threshold/attack/release/hold, and
	/// ducking threshold/amount/attack/release. Values are raw slider values in
	/// their natural units (dB for gains and thresholds, ms for times, `1.0` =
	/// unity volume). The host diffs the result against
	/// [`Self::initial_effects`] to derive updates, additions and removals; `cx`
	/// is only used to read the widgets.
	pub fn effects(&self, cx: &App) -> Vec<(String, Vec<(String, f64)>)> {
		let mut effects = Vec::new();
		if self.volume_enabled.read(cx).state() == CheckState::Checked {
			effects.push((
				"org.olivevideoeditor.Olive.volume".to_string(),
				vec![(
					"volume_in".to_string(),
					self.volume.read(cx).value_on_commit(cx).to_f64(),
				)],
			));
		}
		if self.pan_effect_enabled.read(cx).state() == CheckState::Checked {
			effects.push((
				"org.olivevideoeditor.Olive.pan".to_string(),
				vec![(
					"panning_in".to_string(),
					self.pan_effect.read(cx).value_on_commit(cx).to_f64(),
				)],
			));
		}
		if self.eq_enabled.read(cx).state() == CheckState::Checked {
			effects.push((
				"org.olivevideoeditor.Olive.eq".to_string(),
				vec![
					(
						"low_gain_db".to_string(),
						self.eq_low.read(cx).value_on_commit(cx).to_f64(),
					),
					(
						"mid_gain_db".to_string(),
						self.eq_mid.read(cx).value_on_commit(cx).to_f64(),
					),
					(
						"high_gain_db".to_string(),
						self.eq_high.read(cx).value_on_commit(cx).to_f64(),
					),
				],
			));
		}
		if self.comp_enabled.read(cx).state() == CheckState::Checked {
			effects.push((
				"org.olivevideoeditor.Olive.compressor".to_string(),
				vec![
					(
						"threshold_db".to_string(),
						self.comp_threshold.read(cx).value_on_commit(cx).to_f64(),
					),
					(
						"ratio".to_string(),
						self.comp_ratio.read(cx).value_on_commit(cx).to_f64(),
					),
					(
						"attack_ms".to_string(),
						self.comp_attack.read(cx).value_on_commit(cx).to_f64(),
					),
					(
						"release_ms".to_string(),
						self.comp_release.read(cx).value_on_commit(cx).to_f64(),
					),
					(
						"makeup_db".to_string(),
						self.comp_makeup.read(cx).value_on_commit(cx).to_f64(),
					),
				],
			));
		}
		if self.limiter_enabled.read(cx).state() == CheckState::Checked {
			effects.push((
				"org.olivevideoeditor.Olive.limiter".to_string(),
				vec![
					(
						"ceiling_db".to_string(),
						self.limiter_ceiling.read(cx).value_on_commit(cx).to_f64(),
					),
					(
						"release_ms".to_string(),
						self.limiter_release.read(cx).value_on_commit(cx).to_f64(),
					),
				],
			));
		}
		if self.gate_enabled.read(cx).state() == CheckState::Checked {
			effects.push((
				"org.olivevideoeditor.Olive.gate".to_string(),
				vec![
					(
						"threshold_db".to_string(),
						self.gate_threshold.read(cx).value_on_commit(cx).to_f64(),
					),
					(
						"attack_ms".to_string(),
						self.gate_attack.read(cx).value_on_commit(cx).to_f64(),
					),
					(
						"release_ms".to_string(),
						self.gate_release.read(cx).value_on_commit(cx).to_f64(),
					),
					(
						"hold_ms".to_string(),
						self.gate_hold.read(cx).value_on_commit(cx).to_f64(),
					),
				],
			));
		}
		if self.duck_enabled.read(cx).state() == CheckState::Checked {
			effects.push((
				"org.olivevideoeditor.Olive.ducking".to_string(),
				vec![
					(
						"threshold_db".to_string(),
						self.duck_threshold.read(cx).value_on_commit(cx).to_f64(),
					),
					(
						"amount_db".to_string(),
						self.duck_amount.read(cx).value_on_commit(cx).to_f64(),
					),
					(
						"attack_ms".to_string(),
						self.duck_attack.read(cx).value_on_commit(cx).to_f64(),
					),
					(
						"release_ms".to_string(),
						self.duck_release.read(cx).value_on_commit(cx).to_f64(),
					),
				],
			));
		}
		effects
	}

	/// Returns only the changes the user made to the master-bus chain.
	pub(crate) fn bus_effect_edits(&self, cx: &App) -> Vec<AudioBusEdit> {
		let mut removed = self.removed_bus_effects.clone();
		removed.sort_unstable_by(|a, b| b.cmp(a));
		let mut edits: Vec<_> = removed.into_iter().map(AudioBusEdit::Remove).collect();
		for (index, row) in self.bus_effects.iter().enumerate() {
			if let BusEffectSource::Added(type_id) = row.source {
				edits.push(AudioBusEdit::Add(type_id));
			}
			let enabled = row.enabled.read(cx).state() == CheckState::Checked;
			if enabled != row.was_enabled {
				edits.push(AudioBusEdit::SetEnabled(index, enabled));
			}
			for param in &row.params {
				let value = param.field.read(cx).value_on_commit(cx).to_f64();
				if value != param.initial {
					edits.push(AudioBusEdit::SetParam(index, param.input, value));
				}
			}
		}
		edits
	}

	/// Shows an integrated-LUFS / peak measurement under the audio form.
	///
	/// `loudness` is the measurement to display (`None` hides the row); `cx` is
	/// notified so the dialog repaints. The text is formatted as
	/// "N.N LUFS / N.N dBFS". This is display-only: the value is not read by
	/// [`Self::mix`], [`Self::effects`] or [`Self::bus_effect_edits`], so it never
	/// feeds back into the commit.
	pub fn set_loudness(
		&mut self,
		loudness: Option<quercus_engine_rs::editor::LoudnessMeasurement>,
		cx: &mut Context<Self>,
	) {
		self.loudness = loudness;
		cx.notify();
	}

	/// The effect chain as it was when the dialog opened.
	pub fn initial_effects(&self) -> &[quercus_engine_rs::editor::ClipAudioEffect] {
		&self.initial_effects
	}

	/// Sets or clears the validation error shown under the audio form.
	///
	/// `error` is rendered in red below the fields while it is `Some`; passing
	/// `None` removes the row. `cx` is notified so the dialog repaints. The host
	/// calls this with the engine's message when the commit is rejected, and the
	/// dialog stays open so the user can correct the values.
	pub fn set_error(&mut self, error: Option<String>, cx: &mut Context<Self>) {
		self.error = error;
		cx.notify();
	}
}

impl Render for AudioPropertiesContent {
	fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let colors = cx.default_colors().clone();
		let fields = div()
			.flex()
			.flex_col()
			.gap_3()
			.w_full()
			.child(section_header(
				&colors,
				i18n::tr("audio.props.master_bus").into(),
			))
			.child(
				div()
					.flex()
					.flex_wrap()
					.gap_2()
					.children(BUS_EFFECTS.iter().map(|spec| {
						let name = spec.id.rsplit('.').next().unwrap_or(spec.id);
						pill_button(
							spec.id,
							i18n::tr(spec.add_label),
							colors.background,
							crate::widgets::theme::neutral_hover(&colors),
							colors.text,
						)
						.debug_selector(move || format!("master-bus-add-{name}"))
						.on_click(cx.listener(move |this, _, window, cx| {
							this.bus_effects.push(BusEffectRow::new(
								this.next_bus_control,
								BusEffectSource::Added(spec.id),
								Some(spec),
								None,
								window,
								cx,
							));
							this.next_bus_control += BUS_CONTROL_STRIDE;
							cx.notify();
						}))
					})),
			)
			.children(self.bus_effects.iter().enumerate().map(|(index, row)| {
				div()
					.id(ElementId::named_usize("master-bus-effect", row.control))
					.flex()
					.flex_col()
					.gap_2()
					.p_2()
					.rounded_md()
					.border_1()
					.border_color(colors.border)
					.child(
						div()
							.flex()
							.items_center()
							.justify_between()
							.gap_2()
							.child(
								div()
									.debug_selector(move || format!("master-bus-enable-{index}"))
									.child(row.enabled.clone()),
							)
							.child(
								pill_button(
									"remove-master-bus-effect",
									i18n::tr("inspector.context.remove"),
									colors.background,
									crate::widgets::theme::neutral_hover(&colors),
									colors.text,
								)
								.debug_selector(move || format!("master-bus-remove-{index}"))
								.on_click(cx.listener(move |this, _, _, cx| {
									if let BusEffectSource::Existing(original) =
										this.bus_effects.remove(index).source
									{
										this.removed_bus_effects.push(original);
									}
									cx.notify();
								})),
							),
					)
					.children(row.params.iter().map(|param| {
						let input = param.input;
						form_row(
							&colors,
							i18n::tr(param.label).into(),
							div()
								.debug_selector(move || format!("master-bus-param-{index}-{input}"))
								.child(param.field.clone()),
						)
					}))
			}))
			.child(div().h_px().border_t_1().border_color(colors.border))
			.child(section_header(
				&colors,
				i18n::tr("audio.props.clip_audio").into(),
			))
			.child(form_row(
				&colors,
				i18n::tr("audio.props.gain").into(),
				self.gain.clone(),
			))
			.child(form_row(
				&colors,
				i18n::tr("audio.props.pan").into(),
				self.pan.clone(),
			))
			.child(form_row(
				&colors,
				i18n::tr("audio.props.fade_in").into(),
				self.fade_in.clone(),
			))
			.child(form_row(
				&colors,
				i18n::tr("audio.props.fade_out").into(),
				self.fade_out.clone(),
			))
			.child(self.volume_enabled.clone())
			.child(form_row(
				&colors,
				i18n::tr("audio.props.volume").into(),
				self.volume.clone(),
			))
			.child(self.pan_effect_enabled.clone())
			.child(form_row(
				&colors,
				i18n::tr("audio.props.pan_value").into(),
				self.pan_effect.clone(),
			))
			.child(self.eq_enabled.clone())
			.child(form_row(
				&colors,
				i18n::tr("audio.props.eq_low").into(),
				self.eq_low.clone(),
			))
			.child(form_row(
				&colors,
				i18n::tr("audio.props.eq_mid").into(),
				self.eq_mid.clone(),
			))
			.child(form_row(
				&colors,
				i18n::tr("audio.props.eq_high").into(),
				self.eq_high.clone(),
			))
			.child(self.comp_enabled.clone())
			.child(form_row(
				&colors,
				i18n::tr("audio.props.comp_threshold").into(),
				self.comp_threshold.clone(),
			))
			.child(form_row(
				&colors,
				i18n::tr("audio.props.comp_ratio").into(),
				self.comp_ratio.clone(),
			))
			.child(form_row(
				&colors,
				i18n::tr("audio.props.comp_attack").into(),
				self.comp_attack.clone(),
			))
			.child(form_row(
				&colors,
				i18n::tr("audio.props.comp_release").into(),
				self.comp_release.clone(),
			))
			.child(form_row(
				&colors,
				i18n::tr("audio.props.comp_makeup").into(),
				self.comp_makeup.clone(),
			))
			.child(self.limiter_enabled.clone())
			.child(form_row(
				&colors,
				i18n::tr("audio.props.limiter_ceiling").into(),
				self.limiter_ceiling.clone(),
			))
			.child(form_row(
				&colors,
				i18n::tr("audio.props.limiter_release").into(),
				self.limiter_release.clone(),
			))
			.child(self.gate_enabled.clone())
			.child(form_row(
				&colors,
				i18n::tr("audio.props.gate_threshold").into(),
				self.gate_threshold.clone(),
			))
			.child(form_row(
				&colors,
				i18n::tr("audio.props.gate_attack").into(),
				self.gate_attack.clone(),
			))
			.child(form_row(
				&colors,
				i18n::tr("audio.props.gate_release").into(),
				self.gate_release.clone(),
			))
			.child(form_row(
				&colors,
				i18n::tr("audio.props.gate_hold").into(),
				self.gate_hold.clone(),
			))
			.child(self.duck_enabled.clone())
			.child(form_row(
				&colors,
				i18n::tr("audio.props.duck_threshold").into(),
				self.duck_threshold.clone(),
			))
			.child(form_row(
				&colors,
				i18n::tr("audio.props.duck_amount").into(),
				self.duck_amount.clone(),
			))
			.child(form_row(
				&colors,
				i18n::tr("audio.props.duck_attack").into(),
				self.duck_attack.clone(),
			))
			.child(form_row(
				&colors,
				i18n::tr("audio.props.duck_release").into(),
				self.duck_release.clone(),
			));
		div()
			.flex()
			.flex_col()
			.gap_2()
			.child(
				div()
					.id("audio-properties-scroll")
					.overflow_y_scroll()
					.max_h(window.viewport_size().height * 0.65)
					.pr_2()
					.child(fields),
			)
			.child(if let Some(l) = self.loudness {
				gpui_kit::div().text_xs().child(format!(
					"{}: {:.1} LUFS / {:.1} dBFS",
					i18n::tr("audio.props.loudness"),
					l.integrated_lufs,
					l.peak_dbfs
				))
			} else {
				gpui_kit::div()
			})
			.child(if let Some(error) = &self.error {
				div()
					.debug_selector(|| "audio-props-error".into())
					.text_color(gpui_kit::rgb(0xe5484d))
					.text_xs()
					.child(error.clone())
			} else {
				div()
			})
	}
}

/// Creates a single-line text field already holding `value`.
///
/// `value` is moved into a new [`TextValue`] that wraps a fresh [`InputState`]
/// built against `window`; `cx` is the caller's context and is used both to
/// create the nested input entity and to seed the text. `T` is only the caller's
/// view type, it is not stored anywhere. The returned entity is readable
/// immediately, so callers can inspect the seeded text without another update;
/// an empty `value` yields an empty field.
pub(crate) fn text_field<T: 'static>(
	value: String,
	window: &mut Window,
	cx: &mut Context<T>,
) -> Entity<TextValue> {
	let field = cx.new(|cx| {
		let editor = cx.new(|cx| InputState::new(window, cx));
		TextValue { editor }
	});
	field.update(cx, |field, cx| field.set_value(value, window, cx));
	field
}

/// Keeps a dialog checkbox in sync with its own toggle events.
///
/// A [`CheckBox`] is request-only: it emits [`CheckBoxEvent::Toggled`] carrying
/// the state it *would* move to, and leaves changing itself to its owner. This
/// subscribes to `check` on `cx` and accepts every toggle by writing the
/// proposed state back through [`CheckBox::set_state`], which is how the
/// dialogs in this module react to checkbox clicks without a separate model.
/// The subscription is detached, so it lives as long as `cx` (the owning view);
/// `check` must stay alive at least that long. `T` is the subscribing view type
/// and is not stored.
pub(crate) fn subscribe_checkbox<T: 'static>(check: &Entity<CheckBox>, cx: &mut Context<T>) {
	cx.subscribe(check, |_this, check, event: &CheckBoxEvent, cx| {
		let CheckBoxEvent::Toggled { state, .. } = event;
		check.update(cx, |check, cx| check.set_state(*state, cx));
	})
	.detach();
}

pub(crate) fn rgba_from_array(color: [f64; 4]) -> gpui_kit::Rgba {
	gpui_kit::Rgba {
		r: color[0] as f32,
		g: color[1] as f32,
		b: color[2] as f32,
		a: color[3] as f32,
	}
}

pub(crate) fn color_from_rgba(color: gpui_kit::Rgba) -> [f64; 4] {
	[
		color.r as f64,
		color.g as f64,
		color.b as f64,
		color.a as f64,
	]
}

#[allow(dead_code)]
fn parse_hex_color(text: SharedString) -> Option<[f64; 4]> {
	let text = text.trim().trim_start_matches('#');
	if text.len() != 6 {
		return None;
	}
	let r = u8::from_str_radix(&text[0..2], 16).ok()?;
	let g = u8::from_str_radix(&text[2..4], 16).ok()?;
	let b = u8::from_str_radix(&text[4..6], 16).ok()?;
	Some([r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0, 1.0])
}
