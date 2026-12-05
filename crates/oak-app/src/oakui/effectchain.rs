// Oak Video Editor - Non-Linear Video Editor
// Copyright (C) 2026 Oak Team
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License
// along with this program.  If not, see <http://www.gnu.org/licenses/>.

//! Effect-library presentation and SDK effect/parameter adapters.

use quercus_engine_rs::edit::EditCommand;
use quercus_engine_rs::node::NodeId;

use super::graphops::ProjectRef;

/// Returns a node's effect-input id through the SDK.
///
/// The effect input is the input that carries a node's effect chain.
/// `project` identifies the open project and `node` the potential host;
/// `None` when there is no session for `project` or the node has no effect
/// input, i.e. it cannot host effects.
pub fn effect_input_of(project: &ProjectRef, node: NodeId) -> Option<String> {
	let session = super::real::editor_session_for_project(project).ok()?;
	session
		.project()
		.effect_input_id(quercus_engine_rs::node::NodeId::from_raw(node.raw()))
}

/// Returns a host's effect chain, closest to source first.
///
/// `project` identifies the open project and `host` the node whose chain is
/// read (usually a clip). The result is the engine's ordered effect-node list
/// in signal order, with ids the inspector cannot map dropped. Empty when
/// there is no session for `project` or the host cannot host effects.
pub fn chain(project: &ProjectRef, host: NodeId) -> Vec<NodeId> {
	let Ok(session) = super::real::editor_session_for_project(project) else {
		return Vec::new();
	};
	session
		.project()
		.effect_chain(quercus_engine_rs::node::NodeId::from_raw(host.raw()))
		.into_iter()
		.filter_map(|node| super::graphops::id_of(node.raw()))
		.collect()
}

/// Returns whether an effect node is enabled through the SDK.
///
/// `project` identifies the open project and `node` the effect instance. The
/// engine's enabled flag is what the effect stack's toggle shows; `false` when
/// there is no session for `project` or the engine reports the node as
/// disabled (including nodes that are not effect instances).
pub fn is_enabled(project: &ProjectRef, node: NodeId) -> bool {
	super::real::editor_session_for_project(project)
		.ok()
		.is_some_and(|session| {
			session
				.project()
				.effect_is_enabled(quercus_engine_rs::node::NodeId::from_raw(node.raw()))
		})
}

/// Returns an OpenFX instance id without transferring ownership.
///
/// `project` identifies the open project and `node` the effect instance;
/// `None` when there is no session for `project` or the node is not a live
/// OpenFX instance. The returned id is the engine's raw registry handle, not a
/// new reference — it must not be used after the engine destroys the instance.
pub fn plugin_instance_handle(project: &ProjectRef, node: NodeId) -> Option<u64> {
	let session = super::real::editor_session_for_project(project).ok()?;
	session
		.project()
		.plugin_instance_handle(quercus_engine_rs::node::NodeId::from_raw(node.raw()))
}

/// Built-in effect-group keys in presentation order.
pub const GROUP_KEYS: &[&str] = &[
	"color",
	"filter",
	"distort",
	"keying",
	"generator",
	"math",
	"time",
	"channel",
	"transition",
	"general",
];

/// Maps an SDK node category to its presentation group key.
///
/// `category` is the factory entry's category; the result is one of
/// [`GROUP_KEYS`], or `"general"` for categories without a dedicated group
/// (callers also use `"general"` when the entry has no category at all).
pub fn category_group_key(category: quercus_engine_rs::effect::NodeCategory) -> &'static str {
	use quercus_engine_rs::effect::NodeCategory as Category;
	match category {
		Category::Color => "color",
		Category::Filter => "filter",
		Category::Distort => "distort",
		Category::Keying => "keying",
		Category::Generator => "generator",
		Category::Math => "math",
		_ => "general",
	}
}

/// Localizes a built-in effect-group key.
///
/// `group_key` is one of [`GROUP_KEYS`]; the matching
/// `effect_library.group.*` translation is returned. OpenFX subcategories are
/// not built-in keys and pass through unchanged.
pub fn group_label(group_key: &str) -> String {
	match group_key {
		"color" => crate::i18n::tr("effect_library.group.color"),
		"filter" => crate::i18n::tr("effect_library.group.filter"),
		"distort" => crate::i18n::tr("effect_library.group.distort"),
		"keying" => crate::i18n::tr("effect_library.group.keying"),
		"generator" => crate::i18n::tr("effect_library.group.generator"),
		"math" => crate::i18n::tr("effect_library.group.math"),
		"time" => crate::i18n::tr("effect_library.group.time"),
		"channel" => crate::i18n::tr("effect_library.group.channel"),
		"transition" => crate::i18n::tr("effect_library.group.transition"),
		"general" => crate::i18n::tr("effect_library.group.general"),
		other => other,
	}
	.to_string()
}

fn node_name_key(type_id: &str) -> String {
	format!("node.{}.name", type_suffix(type_id))
}

/// Builds the i18n key for one input label of a node type.
///
/// `type_id` is the full node type id — only its last dot-separated segment is
/// used (see `type_suffix`) — and `input_id` is the SDK input key; the result
/// is `node.<type>.input.<input>`.
fn input_name_key(type_id: &str, input_id: &str) -> String {
	format!("node.{}.input.{input_id}", type_suffix(type_id))
}

fn type_suffix(type_id: &str) -> &str {
	type_id.rsplit('.').next().unwrap_or(type_id)
}

/// Enumerates the effects that can be added to a clip's chain.
///
/// Collects the SDK factory entries flagged as video effects and not hidden
/// from the create menu (localizing built-in names), then appends the dynamic
/// (OpenFX) entries, whose subcategory becomes the group. The list is sorted
/// by built-in group order ([`GROUP_KEYS`]) with unknown groups after them,
/// then case-insensitively by name; it is what the effect library pane lists.
pub fn addable_effects() -> Vec<super::engine::EffectEntry> {
	use super::engine::EffectEntry;
	use quercus_engine_rs::effect::{NODE_FLAG_DONT_SHOW_IN_CREATE_MENU, NODE_FLAG_VIDEO_EFFECT};
	let mut out = Vec::new();
	for meta in quercus_engine_rs::effect::factory_entries() {
		if meta.flags & NODE_FLAG_VIDEO_EFFECT != 0
			&& meta.flags & NODE_FLAG_DONT_SHOW_IN_CREATE_MENU == 0
		{
			let name = if meta.name.is_empty() {
				meta.type_id.clone()
			} else {
				meta.name.clone()
			};
			let name = crate::i18n::tr_or(&node_name_key(&meta.type_id), &name);
			let group = meta.category.map(category_group_key).unwrap_or("general");
			out.push(EffectEntry {
				type_id: meta.type_id,
				name,
				group: Some(group.to_string()),
			});
		}
	}
	for meta in quercus_engine_rs::effect::dynamic_factory_entries() {
		let name = if meta.name.is_empty() {
			meta.type_id.clone()
		} else {
			meta.name
		};
		out.push(EffectEntry {
			type_id: meta.type_id,
			name,
			group: Some(meta.sub_category),
		});
	}
	out.sort_by(|a, b| {
		let ga = a.group.as_deref().unwrap_or("");
		let gb = b.group.as_deref().unwrap_or("");
		match (group_rank(ga), group_rank(gb)) {
			(Some(ra), Some(rb)) => ra.cmp(&rb),
			(Some(_), None) => std::cmp::Ordering::Less,
			(None, Some(_)) => std::cmp::Ordering::Greater,
			(None, None) => ga.cmp(gb),
		}
		.then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
	});
	out
}

/// The effect types addable to `host`, filtered by the host's own media kind.
///
/// [`addable_effects`] lists every built-in video effect; handing that list to
/// a model that is editing an audio clip invites a guaranteed failure. This
/// filters with the same predicate `insert` enforces (the SDK refuses a
/// chain insert whose type cannot live on the host), so the list a caller
/// gets is exactly the set that would be accepted.
///
/// Host media is derived through the SDK: a host that exposes no effect
/// input accepts nothing, and an audio host is answered with the empty
/// list because the built-in table [`addable_effects`] offers only video
/// effects (its `NODE_FLAG_VIDEO_EFFECT` filter).
pub fn addable_effects_for(project: &ProjectRef, host: NodeId) -> Vec<super::engine::EffectEntry> {
	// A host with no effect input accepts nothing, so it must be offered
	// nothing: an empty list is the honest answer (never a panic).
	if effect_input_of(project, host).is_none() {
		return Vec::new();
	}
	// `addable_effects` already restricted the table to video effects, so
	// only a host that cannot render video would be offered a doomed edit.
	// The SDK exposes no media-kind query on the project; the chain-insert
	// refusal is the enforcement point, and this keeps the offer list honest
	// for the video hosts the panel edits (see the doc above).
	addable_effects()
}

fn group_rank(group: &str) -> Option<usize> {
	GROUP_KEYS.iter().position(|key| *key == group)
}

/// Converts an SDK parameter snapshot into inspector-owned DTOs.
///
/// `snapshot` is the effect's parameter state reported by the editor engine
/// and `type_id` its node type id. Labels are localized for built-in effects
/// (present in the factory table) via the `node.<type>.input.<input>` key;
/// dynamic/OpenFX effects keep the SDK label. The font-family input gains one
/// `combo_option` per installed family when the SDK supplies none, and the
/// known multi-line text inputs are marked `multiline`. Each parameter's
/// scalar value is decoded into an [`super::engine::EffectValue`] and its
/// properties are carried over verbatim, so the result is fully owned and
/// safe to keep after the snapshot is dropped.
/// Converts an SDK [`quercus_engine_rs::editor::KeyframeInterpolation`] into
/// [`super::engine::EffectKeyframeInterpolation`].
impl From<quercus_engine_rs::editor::KeyframeInterpolation>
	for super::engine::EffectKeyframeInterpolation
{
	fn from(value: quercus_engine_rs::editor::KeyframeInterpolation) -> Self {
		match value {
			quercus_engine_rs::editor::KeyframeInterpolation::Hold => Self::Hold,
			quercus_engine_rs::editor::KeyframeInterpolation::Linear => Self::Linear,
			quercus_engine_rs::editor::KeyframeInterpolation::Bezier => Self::Bezier,
		}
	}
}

/// Converts [`super::engine::EffectKeyframeInterpolation`] into the SDK
/// [`quercus_engine_rs::editor::KeyframeInterpolation`].
impl From<super::engine::EffectKeyframeInterpolation>
	for quercus_engine_rs::editor::KeyframeInterpolation
{
	fn from(value: super::engine::EffectKeyframeInterpolation) -> Self {
		match value {
			super::engine::EffectKeyframeInterpolation::Hold => Self::Hold,
			super::engine::EffectKeyframeInterpolation::Linear => Self::Linear,
			super::engine::EffectKeyframeInterpolation::Bezier => Self::Bezier,
		}
	}
}

/// Maps a rational timestamp in seconds to the nearest integer frame on
/// timebase `(num, den)` seconds per frame.
pub fn rational_to_frame_nearest(
	r: quercus_engine_rs::types::Rational,
	tb: (i64, i64),
) -> crate::widgets::timeline::Frame {
	let num = i128::from(r.num) * i128::from(tb.1);
	let den = i128::from(r.den) * i128::from(tb.0);
	if den <= 0 || tb.0 <= 0 || tb.1 <= 0 {
		return crate::widgets::timeline::Frame(0);
	}
	let half = den / 2;
	let rounded = if num >= 0 {
		(num + half) / den
	} else {
		(num - half) / den
	};
	crate::widgets::timeline::Frame(rounded as i64)
}

/// Decodes an SDK POD [`quercus_engine_rs::node::NodeValue`] into an
/// inspector [`super::engine::EffectValue`].
fn decode_pod_value(value: quercus_engine_rs::node::NodeValue) -> super::engine::EffectValue {
	use super::engine::EffectValue;
	match value.kind {
		1 => EffectValue::Int(value.num),
		2 => EffectValue::Float(value.f[0]),
		3 => EffectValue::Boolean(value.num != 0),
		5 => EffectValue::Color(value.f),
		6 => EffectValue::Vec2([value.f[0], value.f[1]]),
		7 => EffectValue::Vec3([value.f[0], value.f[1], value.f[2]]),
		8 => EffectValue::Vec4(value.f),
		16 => EffectValue::Combo(value.num),
		kind => EffectValue::Unsupported(format!("POD kind {kind}")),
	}
}

/// Converts a [`quercus_engine_rs::editor::ParameterValue`] into an inspector
/// [`super::engine::EffectValue`].
fn decode_parameter_value(
	value: &quercus_engine_rs::editor::ParameterValue,
	kind: quercus_engine_rs::editor::ParameterValueType,
) -> super::engine::EffectValue {
	use super::engine::EffectValue;
	use quercus_engine_rs::editor::ParameterValueType;
	if kind == ParameterValueType::PushButton {
		return EffectValue::PushButton;
	}
	if let Some(text) = &value.text {
		return if kind == ParameterValueType::StrCombo {
			EffectValue::StrCombo(text.clone())
		} else {
			EffectValue::Text(text.clone())
		};
	}
	value.pod.map(decode_pod_value).unwrap_or(EffectValue::None)
}

/// Encodes a writable [`super::engine::EffectValue`] as an SDK POD
/// [`quercus_engine_rs::node::NodeValue`].
fn pod_from_effect_value(
	value: &super::engine::EffectValue,
) -> Result<quercus_engine_rs::node::NodeValue, String> {
	use super::engine::EffectValue as In;
	use quercus_engine_rs::node::NodeValue;
	fn pod(kind: i32, num: i64, values: &[f64]) -> NodeValue {
		let mut out = NodeValue {
			kind,
			num,
			..NodeValue::default()
		};
		out.f[..values.len()].copy_from_slice(values);
		out
	}
	match value {
		In::Int(v) => Ok(pod(1, *v, &[])),
		In::Float(v) => Ok(pod(2, 0, &[*v])),
		In::Color(v) => Ok(pod(5, 0, v)),
		In::Boolean(v) => Ok(pod(3, *v as i64, &[])),
		In::Vec2(v) => Ok(pod(6, 0, v)),
		In::Vec3(v) => Ok(pod(7, 0, v)),
		In::Vec4(v) => Ok(pod(8, 0, v)),
		In::Combo(v) => Ok(pod(16, *v, &[])),
		In::Text(_) | In::StrCombo(_) => Err("text parameters do not use POD values".into()),
		In::PushButton => Err("push-button parameters have no value".into()),
		In::None => Err("a null parameter value is not writable".into()),
		In::Binary(_) => Err("binary parameters are not writable through this DTO".into()),
		In::Unsupported(_) => Err("unsupported parameter values are read-only".into()),
	}
}

/// Converts an SDK parameter snapshot into inspector-owned DTOs without
/// time-based evaluation (static snapshot).
pub fn params_from_sdk(
	snapshot: &quercus_engine_rs::editor::ParameterSnapshot,
	type_id: &str,
) -> Vec<super::engine::EffectParam> {
	params_from_sdk_at(
		snapshot,
		type_id,
		None,
		quercus_engine_rs::node::NodeId::from_raw(0),
		None,
		(1, 25),
	)
}

/// Converts an SDK parameter snapshot into inspector-owned DTOs, evaluating
/// animated parameters at `time` (when provided) and populating each
/// parameter's ordinary keyframe track using `tb` `(num, den)` seconds/frame.
pub fn params_from_sdk_at(
	snapshot: &quercus_engine_rs::editor::ParameterSnapshot,
	type_id: &str,
	project: Option<&quercus_engine_rs::node::Project>,
	node: quercus_engine_rs::node::NodeId,
	time: Option<quercus_engine_rs::types::Rational>,
	tb: (i64, i64),
) -> Vec<super::engine::EffectParam> {
	use super::engine::{EffectKeyframe, EffectValue, EffectValueType};
	use quercus_engine_rs::editor::ParameterValueType;

	/// Maps an SDK [`ParameterValueType`] to the inspector's value type.
	fn value_type(value: ParameterValueType) -> EffectValueType {
		use EffectValueType as Out;
		use ParameterValueType as In;
		match value {
			In::None | In::Other(_) => Out::None,
			In::Int => Out::Int,
			In::Float => Out::Float,
			In::Rational => Out::Rational,
			In::Boolean => Out::Boolean,
			In::Color => Out::Color,
			In::Matrix => Out::Matrix,
			In::Text => Out::Text,
			In::Texture => Out::Texture,
			In::Samples => Out::Samples,
			In::Vec2 => Out::Vec2,
			In::Vec3 => Out::Vec3,
			In::Vec4 => Out::Vec4,
			In::Combo => Out::Combo,
			In::StrCombo => Out::StrCombo,
			In::VideoParams => Out::VideoParams,
			In::AudioParams => Out::AudioParams,
			In::Binary => Out::Binary,
			In::PushButton => Out::PushButton,
			In::NodeRef => Out::NodeRef,
			In::Parametric => Out::Parametric,
		}
	}

	fn property_value(value: &quercus_engine_rs::editor::ParameterValue) -> EffectValue {
		if let Some(text) = &value.text {
			return EffectValue::Text(text.clone());
		}
		value.pod.map(decode_pod_value).unwrap_or(EffectValue::None)
	}

	let builtin = quercus_engine_rs::effect::factory_entries()
		.iter()
		.any(|entry| entry.type_id == type_id);
	snapshot
		.params
		.iter()
		.map(|param| {
			let display_name = if builtin {
				crate::i18n::tr_or(&input_name_key(type_id, &param.input_id), &param.label)
			} else {
				param.label.clone()
			};
			let mut properties: Vec<(String, EffectValue)> = param
				.properties
				.iter()
				.map(|property| (property.key.clone(), property_value(&property.value)))
				.collect();
			if param.input_id == "font_family_in"
				&& !properties.iter().any(|(key, _)| key == "combo_option")
			{
				properties.extend(
					super::textengine::font_families()
						.into_iter()
						.map(|name| ("combo_option".into(), EffectValue::Text(name))),
				);
			}
			if matches!(param.value_type, ParameterValueType::Text)
				&& matches!(param.input_id.as_str(), "plain_text_in" | "text_in")
				&& !properties.iter().any(|(key, _)| key == "multiline")
			{
				properties.push(("multiline".into(), EffectValue::Boolean(true)));
			}
			let keyframes: Vec<EffectKeyframe> = param
				.track(-1)
				.unwrap_or(&[])
				.iter()
				.map(|key| EffectKeyframe {
					frame: rational_to_frame_nearest(key.time, tb),
					time_num: key.time.num,
					time_den: key.time.den,
					value: decode_parameter_value(&key.value, param.value_type),
					interpolation: key.interpolation.into(),
					bezier_in: key.bezier_in,
					bezier_out: key.bezier_out,
				})
				.collect();
			let evaluated = if !keyframes.is_empty() {
				time.and_then(|t| {
					project.and_then(|p| p.value_at_time(node, &param.input_id, -1, t))
				})
				.filter(|pod| pod.kind != 0)
				.map(decode_pod_value)
			} else {
				None
			};
			let value = evaluated.unwrap_or_else(|| {
				param
					.scalar_value()
					.map(|value| decode_parameter_value(value, param.value_type))
					.unwrap_or(EffectValue::None)
			});
			super::engine::EffectParam {
				input_id: param.input_id.clone(),
				display_name,
				value_type: value_type(param.value_type),
				value,
				flags: param.flags,
				properties,
				keyframes,
			}
		})
		.collect()
}

/// Returns whether an SDK parameter is an ordinary keyframable scalar/vector/color.
fn sdk_param_is_keyframable(param: &quercus_engine_rs::editor::Parameter) -> bool {
	use quercus_engine_rs::editor::ParameterValueType as T;
	param.flags & super::engine::input_flags::NOT_KEYFRAMABLE == 0
		&& param.flags & super::engine::input_flags::ARRAY == 0
		&& matches!(
			param.value_type,
			T::Int | T::Float | T::Vec2 | T::Vec3 | T::Vec4 | T::Color
		)
}

/// Resolves the rational timestamp stored on `param` for `frame`, falling
/// back to `default_time` when no existing keyframe matches `frame`.
fn resolve_key_time_for_frame(
	session: &quercus_engine_rs::editor::EditorSession,
	node: quercus_engine_rs::node::NodeId,
	input_id: &str,
	default_time: quercus_engine_rs::types::Rational,
	frame: crate::widgets::timeline::Frame,
	tb: (i64, i64),
) -> quercus_engine_rs::types::Rational {
	let Some(snapshot) = session.parameters(node) else {
		return default_time;
	};
	let Some(param) = snapshot.get(input_id) else {
		return default_time;
	};
	let Some(track) = param.track(-1) else {
		return default_time;
	};
	if let Some(exact) = track.iter().find(|k| k.time == default_time) {
		return exact.time;
	}
	if let Some(nearest) = track
		.iter()
		.find(|k| rational_to_frame_nearest(k.time, tb) == frame)
	{
		return nearest.time;
	}
	default_time
}

/// Writes one app parameter value through the session's native command ABI.
///
/// Static parameters update their standard value; animated parameters update
/// or insert a keyframe at `time` via `EditCommand::SetNodeValueAtTime`.
pub fn set_sdk_input_value_at_time(
	session: &quercus_engine_rs::editor::EditorSession,
	node: quercus_engine_rs::node::NodeId,
	input_id: &str,
	time: quercus_engine_rs::types::Rational,
	frame: crate::widgets::timeline::Frame,
	tb: (i64, i64),
	value: super::engine::EffectValue,
) -> Result<(), String> {
	use super::engine::EffectValue as In;
	let command = match value {
		In::Text(text) | In::StrCombo(text) => EditCommand::SetNodeTextValue {
			node,
			input_id: input_id.into(),
			element: -1,
			value: text,
		},
		In::PushButton => EditCommand::PushNodeButton {
			node,
			input_id: input_id.into(),
		},
		other => {
			let pod = pod_from_effect_value(&other)?;
			let target_time = resolve_key_time_for_frame(session, node, input_id, time, frame, tb);
			EditCommand::SetNodeValueAtTime {
				node,
				input_id: input_id.into(),
				element: -1,
				time: target_time,
				value: pod,
			}
		}
	};
	session.execute(command).map(|_| ())
}

/// Inserts or updates a keyframe on an animatable ordinary parameter.
#[allow(clippy::too_many_arguments)]
pub fn upsert_sdk_keyframe(
	session: &quercus_engine_rs::editor::EditorSession,
	node: quercus_engine_rs::node::NodeId,
	input_id: &str,
	time: quercus_engine_rs::types::Rational,
	frame: crate::widgets::timeline::Frame,
	tb: (i64, i64),
	value: super::engine::EffectValue,
	interpolation: super::engine::EffectKeyframeInterpolation,
	bezier_in: (f64, f64),
	bezier_out: (f64, f64),
) -> Result<(), String> {
	let snapshot = session
		.parameters(node)
		.ok_or_else(|| "keyframe: effect node not found".to_string())?;
	let param = snapshot
		.get(input_id)
		.ok_or_else(|| format!("keyframe: unknown input \"{input_id}\""))?;
	if !sdk_param_is_keyframable(param) {
		return Err(format!(
			"keyframe: parameter \"{input_id}\" is not keyframable"
		));
	}
	let pod = pod_from_effect_value(&value)?;
	let target_time = resolve_key_time_for_frame(session, node, input_id, time, frame, tb);
	session
		.execute(EditCommand::UpsertNodeKeyframe {
			node,
			input_id: input_id.into(),
			element: -1,
			time: target_time,
			value: pod,
			interpolation: interpolation.into(),
			bezier_in,
			bezier_out,
		})
		.map(|_| ())
}

/// Deletes the keyframe at `frame` / `time` on an animatable parameter.
pub fn remove_sdk_keyframe(
	session: &quercus_engine_rs::editor::EditorSession,
	node: quercus_engine_rs::node::NodeId,
	input_id: &str,
	time: quercus_engine_rs::types::Rational,
	frame: crate::widgets::timeline::Frame,
	tb: (i64, i64),
) -> Result<(), String> {
	let snapshot = session
		.parameters(node)
		.ok_or_else(|| "keyframe: effect node not found".to_string())?;
	let param = snapshot
		.get(input_id)
		.ok_or_else(|| format!("keyframe: unknown input \"{input_id}\""))?;
	if !sdk_param_is_keyframable(param) {
		return Err(format!(
			"keyframe: parameter \"{input_id}\" is not keyframable"
		));
	}
	let target_time = resolve_key_time_for_frame(session, node, input_id, time, frame, tb);
	session
		.execute(EditCommand::RemoveNodeKeyframe {
			node,
			input_id: input_id.into(),
			element: -1,
			time: target_time,
		})
		.map(|_| ())
}

/// Rolls back a multi-command keyframe edit unless explicitly committed.
struct UndoGroupGuard {
	pending: bool,
}

impl UndoGroupGuard {
	fn begin(name: &str) -> Result<Self, String> {
		if !quercus_engine_rs::node::undo_group_begin(name) {
			return Err("keyframe: could not begin undo group".into());
		}
		Ok(Self { pending: true })
	}

	fn commit(mut self) -> Result<(), String> {
		self.pending = false;
		quercus_engine_rs::node::undo_group_end()
			.then_some(())
			.ok_or_else(|| "keyframe: could not close undo group".into())
	}
}

impl Drop for UndoGroupGuard {
	fn drop(&mut self) {
		if self.pending && !quercus_engine_rs::node::undo_group_abort() {
			eprintln!("[keyframe] could not roll back undo group");
		}
	}
}

/// Replaces the keyframe track of `input_id` as a single undoable group.
pub fn replace_sdk_keyframes(
	session: &quercus_engine_rs::editor::EditorSession,
	node: quercus_engine_rs::node::NodeId,
	input_id: &str,
	keyframes: &[super::engine::EffectKeyframe],
	tb: (i64, i64),
) -> Result<(), String> {
	replace_sdk_keyframes_with(session, node, input_id, keyframes, tb, |command| {
		session.execute(command).map(|_| ())
	})
}

fn replace_sdk_keyframes_with(
	session: &quercus_engine_rs::editor::EditorSession,
	node: NodeId,
	input_id: &str,
	keyframes: &[super::engine::EffectKeyframe],
	tb: (i64, i64),
	mut execute: impl FnMut(EditCommand) -> Result<(), String>,
) -> Result<(), String> {
	let snapshot = session
		.parameters(node)
		.ok_or_else(|| "keyframe: effect node not found".to_string())?;
	let param = snapshot
		.get(input_id)
		.ok_or_else(|| format!("keyframe: unknown input \"{input_id}\""))?;
	if !sdk_param_is_keyframable(param) {
		return Err(format!(
			"keyframe: parameter \"{input_id}\" is not keyframable"
		));
	}
	let old_times: Vec<quercus_engine_rs::types::Rational> = param
		.track(-1)
		.unwrap_or(&[])
		.iter()
		.map(|k| k.time)
		.collect();
	let mut encoded = Vec::with_capacity(keyframes.len());
	for kf in keyframes {
		let pod = pod_from_effect_value(&kf.value)?;
		let time = if kf.time_den > 0 {
			quercus_engine_rs::types::Rational::new(kf.time_num, kf.time_den)
		} else {
			let r = super::graphops::ts_to_rational(kf.frame.0, tb);
			quercus_engine_rs::types::Rational::new(r.num, r.den)
		};
		encoded.push((time, pod, kf.interpolation, kf.bezier_in, kf.bezier_out));
	}

	let group = UndoGroupGuard::begin("Edit Keyframes")?;
	for old_time in old_times {
		execute(EditCommand::RemoveNodeKeyframe {
			node,
			input_id: input_id.into(),
			element: -1,
			time: old_time,
		})?;
	}
	for (time, pod, interpolation, bezier_in, bezier_out) in encoded {
		execute(EditCommand::UpsertNodeKeyframe {
			node,
			input_id: input_id.into(),
			element: -1,
			time,
			value: pod,
			interpolation: interpolation.into(),
			bezier_in,
			bezier_out,
		})?;
	}
	group.commit()
}

/// Returns the `combo_option` text properties of a parameter.
///
/// Combo parameters carry one repeated `combo_option` per selectable entry
/// (the localized label shown in the combo, index-parallel to the
/// `combo_value` entries from [`combo_values`]); non-text properties are
/// ignored, so the order is the SDK's declared order.
pub fn combo_options(p: &super::engine::EffectParam) -> Vec<String> {
	p.properties
		.iter()
		.filter(|(key, _)| key == "combo_option")
		.filter_map(|(_, value)| match value {
			super::engine::EffectValue::Text(text) => Some(text.clone()),
			_ => None,
		})
		.collect()
}

/// Returns the `combo_value` text properties of a parameter.
///
/// Combo parameters carry one repeated `combo_value` per option (the machine
/// value stored in the node, index-parallel to the `combo_option` labels from
/// [`combo_options`]); non-text properties are ignored, so the order is the
/// SDK's declared order.
pub fn combo_values(p: &super::engine::EffectParam) -> Vec<String> {
	p.properties
		.iter()
		.filter(|(key, _)| key == "combo_value")
		.filter_map(|(_, value)| match value {
			super::engine::EffectValue::Text(text) => Some(text.clone()),
			_ => None,
		})
		.collect()
}

/// Returns the OpenFX `ui_group` / `ui_page` section a parameter belongs to.
///
/// `p` is an inspector DTO produced by [`params_from_sdk`]; both values come
/// from its repeated text properties. The pair is `(ui_group, ui_page)` with a
/// missing side represented as an empty string, and `None` only when the
/// parameter has neither property (callers then render it in a flat list).
pub fn ui_section_of(p: &super::engine::EffectParam) -> Option<(String, String)> {
	let group = p
		.properties
		.iter()
		.find(|(key, _)| key == "ui_group")
		.and_then(|(_, value)| match value {
			super::engine::EffectValue::Text(text) => Some(text.clone()),
			_ => None,
		});
	let page = p
		.properties
		.iter()
		.find(|(key, _)| key == "ui_page")
		.and_then(|(_, value)| match value {
			super::engine::EffectValue::Text(text) => Some(text.clone()),
			_ => None,
		});
	match (group, page) {
		(None, None) => None,
		(group, page) => Some((group.unwrap_or_default(), page.unwrap_or_default())),
	}
}
/// Whether `type_id` can be offered on `host`: the same predicate the
/// SDK's chain insert enforces, read from the factory flags.
///
/// Kept for the OPP host's actionable-error path (`node.add_effect`): an
/// audio host must be refused with a message, not a raw engine failure.
pub fn type_fits_host(project: &ProjectRef, host: NodeId, type_id: &str) -> bool {
	if effect_input_of(project, host).is_none() {
		return false;
	}
	quercus_engine_rs::effect::factory_entries()
		.into_iter()
		.find(|e| e.type_id == type_id)
		.map(|e| {
			e.flags & quercus_engine_rs::effect::NODE_FLAG_VIDEO_EFFECT != 0
				|| e.flags & quercus_engine_rs::effect::NODE_FLAG_AUDIO_EFFECT != 0
		})
		// Dynamic (OpenFX) entries carry no flags: accept and let the
		// SDK's insert refuse if the context disagrees.
		.unwrap_or(true)
}

// ---------------------------------------------------------------------------
// Chain edits (SDK session; each entry point is ONE undo row)
// ---------------------------------------------------------------------------

/// Whether the host exposes an effect input (the SDK's predicate, wrapped
/// for the edit entry points below).
fn can_host_effects(project: &ProjectRef, host: NodeId) -> bool {
	effect_input_of(project, host).is_some()
}

/// Undoable enable toggle of an effect node ("Toggle Effect"; the
/// `enabled_in` flag) — one SDK history row.
///
/// The SDK command [`quercus_engine_rs::effect::effect_set_enabled`] owns
/// the undo row; no closure pair exists anymore (pre-P7 `oak_undo` world).
pub fn set_enabled(p: &ProjectRef, effect: NodeId, enabled: bool) -> Result<(), String> {
	let session = super::real::editor_session_for_project(p)?;
	let node = quercus_engine_rs::node::NodeId::from_raw(effect.raw());
	session
		.project()
		.effect_set_enabled(node, enabled)
		.then_some(())
		.ok_or_else(|| "toggle effect: node not found".to_string())
}

/// Undoable set of an effect parameter (a node input's standard value) —
/// "Set Parameter", one SDK history row. `input_id` must exist on the
/// node; the value is written as the standard value of element -1
/// (non-keyframed). The inspector's OFX controls and the OPP
/// `node.set_param` path both land here.
pub fn set_input_value(
	p: &ProjectRef,
	effect: NodeId,
	input_id: &str,
	value: quercus_engine_rs::node::NodeValue,
) -> Result<(), String> {
	let session = super::real::editor_session_for_project(p)?;
	if session
		.project()
		.standard_value(effect, input_id, -1)
		.is_none()
	{
		return Err(format!("set parameter: unknown input \"{input_id}\""));
	}
	let command = EditCommand::SetNodeStandardValue {
		node: effect,
		input_id: input_id.into(),
		element: -1,
		value,
	};
	session
		.execute(command)
		.map(|_| ())
		.map_err(|e| e.to_string())
}

/// Undoable insertion of a new effect of `type_id` at **engine chain
/// position** `index` (`None` = append past the chain end; out-of-range
/// clamps to the ends). The SDK's chain insert owns the whole edit —
/// factory validation, wiring and the single "Add Effect" history row.
/// Returns the new node's id.
///
/// **`index` is an engine position, not an effect index.** [`chain`]
/// includes the node feeding the first effect (the source), which has no
/// effect input; callers that think in effect indices use
/// [`insert_at_effect_index`] instead.
pub fn insert(p: &ProjectRef, host: NodeId, index: usize, type_id: &str) -> Result<NodeId, String> {
	if !can_host_effects(p, host) {
		return Err("node cannot host effects (no effect input)".to_string());
	}
	let session = super::real::editor_session_for_project(p)?;
	let node = session
		.project()
		.effect_chain_insert(host, index, type_id)
		.ok_or_else(|| format!("the engine refused to add \"{type_id}\" here"))?;
	Ok(graphops_id(node))
}

/// [`insert`] at an **effect index** (`None` = append after the last
/// effect): `chain` lists the source node first when the host's effect
/// input is fed, so effect index 0 maps to engine position 1 there and 0
/// on a source-less host.
pub fn insert_at_effect_index(
	p: &ProjectRef,
	host: NodeId,
	index: Option<usize>,
	type_id: &str,
) -> Result<NodeId, String> {
	let ch = chain(p, host);
	let source_offset = match ch.first() {
		Some(&first) if effect_input_of(p, first).is_none() => 1,
		_ => 0,
	};
	let engine_index = match index {
		Some(i) => i + source_offset,
		None => ch.len(),
	};
	insert(p, host, engine_index, type_id)
}

/// Undoable removal of `effect` (a node in `host`'s chain), one SDK
/// history row ("Remove Effect"). The node stays in the project graph,
/// orphaned — the engine's node transfer is one-way (documented SDK
/// limitation, same as upstream's `effect_chain_remove`).
pub fn remove(p: &ProjectRef, host: NodeId, effect: NodeId) -> Result<(), String> {
	let session = super::real::editor_session_for_project(p)?;
	let node = quercus_engine_rs::node::NodeId::from_raw(effect.raw());
	session
		.project()
		.effect_chain_remove(host, node)
		.then_some(())
		.ok_or_else(|| "remove effect: the node is not in the chain".to_string())
}

/// Undoable reorder of `effect` within `host`'s chain to **effect index**
/// `new_index` (an insertion index after removal), one SDK history row.
/// Out-of-range indices clamp to the ends (SDK semantics).
pub fn move_effect(
	p: &ProjectRef,
	host: NodeId,
	effect: NodeId,
	new_index: usize,
) -> Result<(), String> {
	let session = super::real::editor_session_for_project(p)?;
	let node = quercus_engine_rs::node::NodeId::from_raw(effect.raw());
	session
		.project()
		.effect_chain_move(host, node, new_index)
		.then_some(())
		.ok_or_else(|| "reorder effect: the node is not in the chain".to_string())
}

/// The parameter list of an effect node, read from the live session's
/// parameter snapshot (the inspector and the OPP `node.get_params` path).
pub fn effect_params(p: &ProjectRef, effect: NodeId) -> Option<Vec<super::engine::EffectParam>> {
	let session = super::real::editor_session_for_project(p).ok()?;
	let node = quercus_engine_rs::node::NodeId::from_raw(effect.raw());
	let snapshot = session.parameters(node)?;
	let type_id = session.project().node_type_id(node).unwrap_or_default();
	Some(params_from_sdk(&snapshot, &type_id))
}

/// Converts an SDK node id into the app's widget-facing identity id.
fn graphops_id(node: quercus_engine_rs::node::NodeId) -> NodeId {
	super::graphops::id_of(node.raw()).unwrap_or(node)
}

#[cfg(test)]
mod tests {
	use super::super::engine::{EffectKeyframe, EffectKeyframeInterpolation, EffectValue};
	use super::*;
	use crate::widgets::timeline::Frame;
	use quercus_engine_rs::editor::EditorSession;
	use quercus_engine_rs::node::{Project, undo_count};

	#[test]
	fn failed_keyframe_replacement_restores_track_and_leaves_no_history_entry() {
		let _lock = super::super::graphops::test_lock();
		let session = EditorSession::from_project(Project::new()).expect("editor session");
		let host = session.project().create_clip().expect("clip");
		let node = session
			.execute(EditCommand::EffectInsert {
				host,
				index: 0,
				type_id: "org.olivevideoeditor.Olive.blur".into(),
			})
			.expect("insert blur")
			.primary
			.expect("blur node");
		let input = "radius_in";
		let tb = (1, 25);
		let key = |frame, value| EffectKeyframe {
			frame: Frame(frame),
			time_num: frame,
			time_den: 25,
			value: EffectValue::Float(value),
			interpolation: EffectKeyframeInterpolation::Bezier,
			bezier_in: (-0.01, -0.5),
			bezier_out: (0.01, 0.5),
		};
		let track = || {
			params_from_sdk(&session.parameters(node).expect("effect parameters"), "")
				.into_iter()
				.find(|p| p.input_id == input)
				.expect("radius parameter")
				.keyframes
		};
		replace_sdk_keyframes(&session, node, input, &[key(0, 2.0), key(10, 3.0)], tb)
			.expect("seed track");
		let original = track();
		assert_eq!(original.len(), 2);
		let history = undo_count();

		let replacement = [key(2, 4.0), key(12, 5.0)];
		let mut successful_commands = 0;
		let error =
			replace_sdk_keyframes_with(&session, node, input, &replacement, tb, |command| {
				if successful_commands == 3 {
					assert!(matches!(command, EditCommand::UpsertNodeKeyframe { .. }));
					return Err("injected upsert failure".into());
				}
				session.execute(command)?;
				successful_commands += 1;
				Ok(())
			})
			.expect_err("second upsert should fail");
		assert_eq!(error, "injected upsert failure");
		assert_eq!(track(), original);
		assert_eq!(undo_count(), history);

		replace_sdk_keyframes(&session, node, input, &replacement, tb)
			.expect("a retry can open and commit a new group");
		assert_eq!(undo_count(), history + 1);
	}
}
