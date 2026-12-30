//! What a native guest sends its host for each node: the kind codes of
//! `node_create`, and the JSON object of `node_set_props`.
//!
//! The guest writes both and the Wasm host reads both, so each is defined
//! once, here. Two separate tables once disagreed: the host had no code for
//! maps or live photos, and showed both as plain views.

use std::collections::BTreeMap;

use aria::read_packed_aria;
use aria::write_packed_aria;
use leptoskit_yoga::Direction;

use crate::Appearance;
use crate::Backdrop;
use crate::BorderWidths;
use crate::Capitalize;
use crate::Color;
use crate::FontFamily;
use crate::FontWeight;
use crate::HoverTracking;
use crate::Keyboard;
use crate::LineHeight;
use crate::NativeKind;
use crate::NativeProps;
use crate::Overlay;
use crate::Progress;
use crate::RadioGroup;
use crate::RevealRequest;
use crate::ScrollOffset;
use crate::SelectOption;
use crate::SliderState;
use crate::SubmitLabel;
use crate::TextAlign;
use crate::TextSpan;
use crate::Transform;
use crate::aria::Aria;
use crate::props::PropValue;
use crate::vector::Drawing;

mod aria;

/// Leading magic byte of a compact binary [`WireNode`] payload (`LKW1`).
///
/// JSON objects begin with `{` (or ASCII whitespace), never `0x01`, so the
/// host distinguishes binary guests from JSON guests (including raw ABI and
/// older bundles) in one byte inspection.
pub const BINARY_MAGIC: u8 = 0x01;

/// A wire feature: a node's layout style travels as
/// [`Style::write_packed`](leptoskit_yoga::Style::write_packed) bytes
/// instead of in the binary format's JSON tail.
pub const WIRE_PACKED_STYLE: u64 = 1 << 0;

/// A wire feature: a node's ARIA properties travel as packed bytes, behind
/// [`BINARY_MAGIC_EXTENDED`], instead of in the binary format's JSON tail.
/// Virtual list rows set a role and their place in the set, so this keeps
/// a scrolled list's rows out of JSON altogether.
pub const WIRE_PACKED_ARIA: u64 = 1 << 1;

/// Leading magic byte of a binary node with a second presence word, for the
/// fields the [`READ_FEATURES`] add beyond the first word's 32. The word and
/// its fields follow the first word's fields and come before the JSON tail. A
/// guest sends it only to a host that offered one of those fields.
pub const BINARY_MAGIC_EXTENDED: u8 = 0x02;

/// The wire features [`WireNode::from_wire`] reads, beyond the formats every
/// host reads.
///
/// A host passes these to a guest's optional `leptoskit_wire_features(i64)`
/// export before any other entry point. A guest sends a feature only once its
/// host has offered it, so a guest delivered by code push to a host that
/// predates the feature, or the export, sends what that host reads.
pub const READ_FEATURES: u64 = WIRE_PACKED_STYLE | WIRE_PACKED_ARIA;

thread_local! {
	/// The wire features the host offered, which this guest also reads.
	#[cfg_attr(target_os = "android", expect(clippy::missing_const_for_thread_local, reason = "Android fallback TLS: rust-clippy#13422"))]
	static OFFERED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Records the wire features the host reads, as its call to the guest's
/// `leptoskit_wire_features` export reports them. Features this version does
/// not know are ignored.
pub fn offer_features(features: u64) {
	OFFERED.set(features & READ_FEATURES);
}

fn offered(feature: u64) -> bool {
	OFFERED.get() & feature != 0
}

/// Every kind a guest can create, at the index that is its ABI code.
///
/// Codes are append-only: a kind keeps its index for as long as the ABI
/// version stays the same.
pub const KINDS: [NativeKind; 34] = [
	NativeKind::View,
	NativeKind::Text,
	NativeKind::TextRun,
	NativeKind::Image,
	NativeKind::ScrollView,
	NativeKind::TextInput,
	NativeKind::Button,
	NativeKind::Switch,
	NativeKind::Checkbox,
	NativeKind::Radio,
	NativeKind::Slider,
	NativeKind::LinearProgressIndicator,
	NativeKind::ActivityIndicator,
	NativeKind::PasswordInput,
	NativeKind::Pressable,
	NativeKind::Vector,
	NativeKind::Rive,
	NativeKind::Scene3d,
	NativeKind::Video,
	NativeKind::Camera,
	NativeKind::Map,
	NativeKind::LivePhoto,
	NativeKind::TextArea,
	NativeKind::Modal,
	NativeKind::Popover,
	NativeKind::CanvistEditor,
	NativeKind::Form,
	NativeKind::HiddenInput,
	NativeKind::Select,
	NativeKind::NumberInput,
	NativeKind::FileInput,
	NativeKind::ColorPicker,
	NativeKind::RichText,
	NativeKind::Canvas,
];

/// The ABI code of `kind`, or `None` for a custom widget, which has none.
///
/// The code is the kind's index in [`KINDS`], which a test holds this match
/// to: a match instead of a search through the list, since a guest asks it
/// of every element it builds.
#[must_use]
#[inline]
pub fn kind_code(kind: NativeKind) -> Option<i32> {
	Some(match kind {
		NativeKind::View => 0,
		NativeKind::Text => 1,
		NativeKind::TextRun => 2,
		NativeKind::Image => 3,
		NativeKind::ScrollView => 4,
		NativeKind::TextInput => 5,
		NativeKind::Button => 6,
		NativeKind::Switch => 7,
		NativeKind::Checkbox => 8,
		NativeKind::Radio => 9,
		NativeKind::Slider => 10,
		NativeKind::LinearProgressIndicator => 11,
		NativeKind::ActivityIndicator => 12,
		NativeKind::PasswordInput => 13,
		NativeKind::Pressable => 14,
		NativeKind::Vector => 15,
		NativeKind::Rive => 16,
		NativeKind::Scene3d => 17,
		NativeKind::Video => 18,
		NativeKind::Camera => 19,
		NativeKind::Map => 20,
		NativeKind::LivePhoto => 21,
		NativeKind::TextArea => 22,
		NativeKind::Modal => 23,
		NativeKind::Popover => 24,
		NativeKind::CanvistEditor => 25,
		NativeKind::Form => 26,
		NativeKind::HiddenInput => 27,
		NativeKind::Select => 28,
		NativeKind::NumberInput => 29,
		NativeKind::FileInput => 30,
		NativeKind::ColorPicker => 31,
		NativeKind::RichText => 32,
		NativeKind::Canvas => 33,
		NativeKind::Custom(_) => return None,
	})
}

/// The kind an ABI code names, or `None` for a code this host does not
/// know, such as one a newer guest sends.
#[must_use]
pub fn kind(code: i32) -> Option<NativeKind> {
	usize::try_from(code)
		.ok()
		.and_then(|index| KINDS.get(index))
		.copied()
}

/// A node's properties as the host reads them: the native props, plus the
/// keys the guest sends beside them in the same wire payload.
#[derive(Debug, Clone, Default)]
pub struct WireNode {
	/// The widget properties.
	pub props: NativeProps,
	/// The layout style.
	pub style: crate::LayoutStyle,
	/// Built-in Tailwind utilities, validated before a tree is committed.
	pub class: String,
	/// Replaces inputs while reusing this node's existing Rive asset and scene.
	/// Valid only without `props.rive`, after that same node received full
	/// content.
	pub rive_inputs: Option<BTreeMap<leptoskit_rive::Name, leptoskit_rive::Update>>,
	/// Where the guest created the node, as `file:line:column`. Only a guest
	/// built with `DevTools` sends it, as `source_location`, for the host's
	/// agent to report.
	pub source: Option<String>,
	/// The `#[component]` whose body created the node. Only a guest built
	/// with `DevTools` sends it.
	pub component: Option<String>,
	/// Serialized gesture recognizer tree attached to this node, if any.
	pub gesture: Option<crate::GestureSpec>,
	/// Whether the guest registered an `on_layout` observer on this node.
	pub observes_layout: bool,
}

/// The keys of a [`WireNode`] that are not props. A host reads it alone only
/// to name the field a JSON node failed to decode at.
#[derive(serde::Deserialize)]
#[allow(
	dead_code,
	reason = "deserialized by leptoskit_wasm to report JSON field paths on error"
)]
pub struct Envelope {
	#[serde(default)]
	style: leptoskit_yoga::Style,
	#[serde(default)]
	class: String,
	#[serde(default)]
	rive_inputs: Option<BTreeMap<leptoskit_rive::Name, leptoskit_rive::Update>>,
	#[serde(default)]
	source_location: Option<String>,
	#[serde(default)]
	component: Option<String>,
	#[serde(default)]
	gesture: Option<crate::GestureSpec>,
	#[serde(default)]
	observes_layout: bool,
}

/// The keys the guest sends beside the props. No prop may use one.
pub const ENVELOPE_KEYS: [&str; 7] = [
	"style",
	"class",
	"rive_inputs",
	"source_location",
	"component",
	"gesture",
	"observes_layout",
];

/// Flat single-pass JSON representation of [`WireNode`].
///
/// Listing every [`NativeProps`] field alongside the envelope keys avoids both
/// `#[serde(flatten)]` (which buffers values and breaks under `serde_json`'s
/// `arbitrary_precision`) and parsing the payload twice. Converting to
/// `NativeProps` with an exhaustive struct literal guarantees compile-time
/// parity whenever a prop is added.
#[derive(Default, serde::Deserialize)]
#[serde(default)]
struct FlatWireNode {
	rive: Option<Box<leptoskit_rive::Playback>>,
	scene3d: Option<u32>,
	canvas: Option<u32>,
	video: Option<u32>,
	camera: Option<u32>,
	map: Option<u32>,
	live_photo: Option<u32>,
	canvist_editor: Option<u32>,
	text: Option<String>,
	source: Option<String>,
	placeholder: Option<String>,
	autocomplete: Option<String>,
	keyboard: Option<Keyboard>,
	read_only: Option<bool>,
	max_length: Option<usize>,
	capitalize: Option<Capitalize>,
	backdrop: Option<Backdrop>,
	autocorrect: Option<bool>,
	submit_label: Option<SubmitLabel>,
	value: Option<String>,
	checked: Option<bool>,
	radio_group: Option<RadioGroup>,
	select_options: Option<Vec<SelectOption>>,
	tooltip: Option<String>,
	tracks_hover: Option<HoverTracking>,
	tracks_context_menu: Option<bool>,
	slider: Option<SliderState>,
	progress: Option<Progress>,
	running: Option<bool>,
	drawing: Option<Drawing>,
	color: Option<Color>,
	background: Option<Color>,
	enabled: Option<bool>,
	accessibility_label: Option<String>,
	aria: Option<Box<Aria>>,
	id: Option<String>,
	corner_radius: Option<f32>,
	border_width: Option<f32>,
	border_widths: Option<BorderWidths>,
	corner_radii: Option<crate::props::CornerRadii>,
	box_shadow: Option<crate::props::BoxShadow>,
	z_index: Option<i32>,
	theme_vars: Option<BTreeMap<String, String>>,
	border_color: Option<Color>,
	opacity: Option<f32>,
	transform: Option<Transform>,
	animation: Option<Box<crate::Animation>>,
	hidden: Option<bool>,
	clip: Option<bool>,
	font_size: Option<f32>,
	font_weight: Option<FontWeight>,
	line_height: Option<LineHeight>,
	italic: Option<bool>,
	font_family: Option<FontFamily>,
	spans: Option<Vec<TextSpan>>,
	text_align: Option<TextAlign>,
	direction: Option<Direction>,
	focused: Option<bool>,
	focus_request: Option<u64>,
	reveal: Option<RevealRequest>,
	scroll_offset: Option<ScrollOffset>,
	overlay: Option<Overlay>,
	appearance: Option<Appearance>,
	extra: BTreeMap<String, PropValue>,
	// Envelope fields
	style: leptoskit_yoga::Style,
	class: String,
	rive_inputs: Option<BTreeMap<leptoskit_rive::Name, leptoskit_rive::Update>>,
	source_location: Option<String>,
	component: Option<String>,
	gesture: Option<crate::GestureSpec>,
	observes_layout: bool,
}

impl From<FlatWireNode> for WireNode {
	fn from(flat: FlatWireNode) -> Self {
		Self {
			props: NativeProps {
				text: flat.text,
				color: flat.color,
				background: flat.background,
				enabled: flat.enabled,
				corner_radius: flat.corner_radius,
				hidden: flat.hidden,
				clip: flat.clip,
				font_size: flat.font_size,
				font_weight: flat.font_weight,
				italic: flat.italic,
				text_align: flat.text_align,
				direction: flat.direction,
				rare: crate::props::RareProps {
					source: flat.source,
					accessibility_label: flat.accessibility_label,
					aria: flat.aria,
					id: flat.id,
					border_width: flat.border_width,
					border_color: flat.border_color,
					opacity: flat.opacity,
					line_height: flat.line_height,
					font_family: flat.font_family,
					rive: flat.rive,
					scene3d: flat.scene3d,
					canvas: flat.canvas,
					video: flat.video,
					camera: flat.camera,
					map: flat.map,
					live_photo: flat.live_photo,
					canvist_editor: flat.canvist_editor,
					placeholder: flat.placeholder,
					autocomplete: flat.autocomplete,
					keyboard: flat.keyboard,
					read_only: flat.read_only,
					max_length: flat.max_length,
					capitalize: flat.capitalize,
					backdrop: flat.backdrop,
					autocorrect: flat.autocorrect,
					submit_label: flat.submit_label,
					value: flat.value,
					checked: flat.checked,
					radio_group: flat.radio_group,
					select_options: flat.select_options,
					tooltip: flat.tooltip,
					tracks_hover: flat.tracks_hover,
					tracks_context_menu: flat.tracks_context_menu,
					slider: flat.slider,
					progress: flat.progress,
					running: flat.running,
					drawing: flat.drawing,
					border_widths: flat.border_widths,
					content_insets: None,
					corner_radii: flat.corner_radii,
					box_shadow: flat.box_shadow,
					z_index: flat.z_index,
					theme_vars: flat.theme_vars,
					transform: flat.transform,
					animation: flat.animation,
					spans: flat.spans,
					focused: flat.focused,
					focus_request: flat.focus_request,
					reveal: flat.reveal,
					scroll_offset: flat.scroll_offset,
					overlay: flat.overlay,
					motion: None,
					appearance: flat.appearance,
					extra: flat.extra,
				}
				.into(),
			},
			style: crate::LayoutStyle::from(flat.style),
			class: flat.class,
			rive_inputs: flat.rive_inputs,
			source: flat.source_location,
			component: flat.component,
			gesture: flat.gesture,
			observes_layout: flat.observes_layout,
		}
	}
}

/// Rare fields carried as a compact flat JSON tail when set (never using
/// `#[serde(flatten)]` and never cloning hot fields).
#[derive(serde::Serialize)]
struct RestWireNode<'a> {
	#[serde(skip_serializing_if = "Option::is_none")]
	rive: Option<&'a leptoskit_rive::Playback>,
	#[serde(skip_serializing_if = "Option::is_none")]
	scene3d: Option<u32>,
	#[serde(skip_serializing_if = "Option::is_none")]
	canvas: Option<u32>,
	#[serde(skip_serializing_if = "Option::is_none")]
	video: Option<u32>,
	#[serde(skip_serializing_if = "Option::is_none")]
	camera: Option<u32>,
	#[serde(skip_serializing_if = "Option::is_none")]
	map: Option<u32>,
	#[serde(skip_serializing_if = "Option::is_none")]
	live_photo: Option<u32>,
	#[serde(skip_serializing_if = "Option::is_none")]
	canvist_editor: Option<u32>,
	#[serde(skip_serializing_if = "Option::is_none")]
	autocomplete: Option<&'a str>,
	#[serde(skip_serializing_if = "Option::is_none")]
	keyboard: Option<Keyboard>,
	#[serde(skip_serializing_if = "Option::is_none")]
	read_only: Option<bool>,
	#[serde(skip_serializing_if = "Option::is_none")]
	max_length: Option<usize>,
	#[serde(skip_serializing_if = "Option::is_none")]
	capitalize: Option<Capitalize>,
	#[serde(skip_serializing_if = "Option::is_none")]
	backdrop: Option<Backdrop>,
	#[serde(skip_serializing_if = "Option::is_none")]
	autocorrect: Option<bool>,
	#[serde(skip_serializing_if = "Option::is_none")]
	submit_label: Option<SubmitLabel>,
	#[serde(skip_serializing_if = "Option::is_none")]
	radio_group: Option<&'a RadioGroup>,
	#[serde(skip_serializing_if = "Option::is_none")]
	select_options: Option<&'a [SelectOption]>,
	#[serde(skip_serializing_if = "Option::is_none")]
	tooltip: Option<&'a str>,
	#[serde(skip_serializing_if = "Option::is_none")]
	tracks_hover: Option<HoverTracking>,
	#[serde(skip_serializing_if = "Option::is_none")]
	tracks_context_menu: Option<bool>,
	#[serde(skip_serializing_if = "Option::is_none")]
	slider: Option<SliderState>,
	#[serde(skip_serializing_if = "Option::is_none")]
	progress: Option<Progress>,
	#[serde(skip_serializing_if = "Option::is_none")]
	drawing: Option<&'a Drawing>,
	#[serde(skip_serializing_if = "Option::is_none")]
	aria: Option<&'a Aria>,
	#[serde(skip_serializing_if = "Option::is_none")]
	border_widths: Option<BorderWidths>,
	#[serde(skip_serializing_if = "Option::is_none")]
	corner_radii: Option<crate::props::CornerRadii>,
	#[serde(skip_serializing_if = "Option::is_none")]
	box_shadow: Option<crate::props::BoxShadow>,
	#[serde(skip_serializing_if = "Option::is_none")]
	z_index: Option<i32>,
	#[serde(skip_serializing_if = "Option::is_none")]
	theme_vars: Option<&'a BTreeMap<String, String>>,
	#[serde(skip_serializing_if = "Option::is_none")]
	transform: Option<Transform>,
	#[serde(skip_serializing_if = "Option::is_none")]
	animation: Option<&'a crate::Animation>,
	#[serde(skip_serializing_if = "Option::is_none")]
	font_family: Option<FontFamily>,
	#[serde(skip_serializing_if = "Option::is_none")]
	spans: Option<&'a [TextSpan]>,
	#[serde(skip_serializing_if = "Option::is_none")]
	reveal: Option<RevealRequest>,
	#[serde(skip_serializing_if = "Option::is_none")]
	overlay: Option<&'a Overlay>,
	#[serde(skip_serializing_if = "BTreeMap::is_empty")]
	extra: &'a BTreeMap<String, PropValue>,
	#[serde(skip_serializing_if = "Option::is_none")]
	style: Option<&'a leptoskit_yoga::Style>,
	#[serde(skip_serializing_if = "Option::is_none")]
	rive_inputs: Option<&'a BTreeMap<leptoskit_rive::Name, leptoskit_rive::Update>>,
	#[serde(skip_serializing_if = "Option::is_none")]
	gesture: Option<&'a crate::GestureSpec>,
	#[serde(skip_serializing_if = "std::ops::Not::not")]
	observes_layout: bool,
}

#[derive(Default, serde::Deserialize)]
#[serde(default)]
struct RestWireNodeOwned {
	rive: Option<Box<leptoskit_rive::Playback>>,
	scene3d: Option<u32>,
	canvas: Option<u32>,
	video: Option<u32>,
	camera: Option<u32>,
	map: Option<u32>,
	live_photo: Option<u32>,
	canvist_editor: Option<u32>,
	autocomplete: Option<String>,
	keyboard: Option<Keyboard>,
	read_only: Option<bool>,
	max_length: Option<usize>,
	capitalize: Option<Capitalize>,
	backdrop: Option<Backdrop>,
	autocorrect: Option<bool>,
	submit_label: Option<SubmitLabel>,
	radio_group: Option<RadioGroup>,
	select_options: Option<Vec<SelectOption>>,
	tooltip: Option<String>,
	tracks_hover: Option<HoverTracking>,
	tracks_context_menu: Option<bool>,
	slider: Option<SliderState>,
	progress: Option<Progress>,
	drawing: Option<Drawing>,
	aria: Option<Box<Aria>>,
	border_widths: Option<BorderWidths>,
	corner_radii: Option<crate::props::CornerRadii>,
	box_shadow: Option<crate::props::BoxShadow>,
	z_index: Option<i32>,
	theme_vars: Option<BTreeMap<String, String>>,
	transform: Option<Transform>,
	animation: Option<Box<crate::Animation>>,
	font_family: Option<FontFamily>,
	spans: Option<Vec<TextSpan>>,
	reveal: Option<RevealRequest>,
	overlay: Option<Overlay>,
	extra: BTreeMap<String, PropValue>,
	style: leptoskit_yoga::Style,
	rive_inputs: Option<BTreeMap<leptoskit_rive::Name, leptoskit_rive::Update>>,
	gesture: Option<crate::GestureSpec>,
	observes_layout: bool,
}

const F_CLASS: u32 = 1 << 0;
const F_TEXT: u32 = 1 << 1;
const F_SOURCE: u32 = 1 << 2;
const F_PLACEHOLDER: u32 = 1 << 3;
const F_VALUE: u32 = 1 << 4;
const F_ACCESSIBILITY_LABEL: u32 = 1 << 5;
const F_ID: u32 = 1 << 6;
const F_COLOR: u32 = 1 << 7;

const F_BACKGROUND: u32 = 1 << 8;
const F_BORDER_COLOR: u32 = 1 << 9;
const F_ENABLED: u32 = 1 << 10;
const F_HIDDEN: u32 = 1 << 11;
const F_CLIP: u32 = 1 << 12;
const F_ITALIC: u32 = 1 << 13;
const F_FOCUSED: u32 = 1 << 14;
const F_CHECKED: u32 = 1 << 15;
const F_RUNNING: u32 = 1 << 16;
const F_CORNER_RADIUS: u32 = 1 << 17;
const F_BORDER_WIDTH: u32 = 1 << 18;
const F_OPACITY: u32 = 1 << 19;
const F_FONT_SIZE: u32 = 1 << 20;
const F_FONT_WEIGHT: u32 = 1 << 21;
const F_TEXT_ALIGN: u32 = 1 << 22;
const F_DIRECTION: u32 = 1 << 23;
const F_LINE_HEIGHT: u32 = 1 << 24;
const F_SCROLL_OFFSET: u32 = 1 << 25;
const F_FOCUS_REQUEST: u32 = 1 << 26;
const F_APPEARANCE: u32 = 1 << 27;
const F_DEVTOOLS_SOURCE: u32 = 1 << 28;
const F_DEVTOOLS_COMPONENT: u32 = 1 << 29;
/// The style as packed bytes ([`WIRE_PACKED_STYLE`]).
const F_PACKED_STYLE: u32 = 1 << 30;
const F_REST_JSON: u32 = 1 << 31;

/// The ARIA properties as packed bytes ([`WIRE_PACKED_ARIA`]), in the second
/// presence word.
const X_ARIA: u32 = 1 << 0;

/// Marks the node that starts at `header` as [`BINARY_MAGIC_EXTENDED`] and
/// appends the second presence word and the fields it marks: for now,
/// `aria` packed.
///
/// Kept out of line, so the node encoder costs no more for the many nodes
/// without these fields inside the native guest's interpreter.
#[inline(never)]
fn write_extended(out: &mut Vec<u8>, header: usize, aria: &Aria) {
	out[header] = BINARY_MAGIC_EXTENDED;
	out.extend_from_slice(&X_ARIA.to_le_bytes());
	write_packed_aria(out, aria);
}

/// Returns `true` when any field outside the compact binary fast-path is set.
#[inline]
fn has_rest_fields(
	props: &NativeProps,
	packed_aria: bool,
	style: Option<&leptoskit_yoga::Style>,
	omit_rive: bool,
	rive_inputs: Option<&BTreeMap<leptoskit_rive::Name, leptoskit_rive::Update>>,
) -> bool {
	// Exhaustive destructure ensures any new `NativeProps` field is classified.
	let NativeProps {
		text: _,
		color: _,
		background: _,
		enabled: _,
		corner_radius: _,
		hidden: _,
		clip: _,
		font_size: _,
		font_weight: _,
		italic: _,
		text_align: _,
		direction: _,
		rare,
	} = props;

	if style.is_some() || rive_inputs.is_some() {
		return true;
	}
	// Most widgets set no rarely set prop: one check covers them all.
	let Some(rare) = rare.get_if_set() else {
		return false;
	};
	let crate::props::RareProps {
		source: _,
		accessibility_label: _,
		aria,
		id: _,
		border_width: _,
		border_color: _,
		opacity: _,
		line_height: _,
		font_family,
		rive,
		scene3d,
		canvas,
		video,
		camera,
		map,
		live_photo,
		canvist_editor,
		placeholder: _,
		autocomplete,
		keyboard,
		read_only,
		max_length,
		capitalize,
		backdrop,
		autocorrect,
		submit_label,
		value: _,
		checked: _,
		radio_group,
		select_options,
		tooltip,
		tracks_hover,
		tracks_context_menu,
		slider,
		progress,
		running: _,
		drawing,
		border_widths,
		// The host's surface works it out from the style.
		content_insets: _,
		corner_radii,
		box_shadow,
		z_index,
		theme_vars,
		transform,
		animation,
		spans,
		focused: _,
		focus_request: _,
		reveal,
		scroll_offset: _,
		overlay,
		motion: _,
		appearance: _,
		extra,
	} = rare;

	(aria.is_some() && !packed_aria)
		|| font_family.is_some()
		|| (!omit_rive && rive.is_some())
		|| scene3d.is_some()
		|| canvas.is_some()
		|| video.is_some()
		|| camera.is_some()
		|| map.is_some()
		|| live_photo.is_some()
		|| canvist_editor.is_some()
		|| autocomplete.is_some()
		|| keyboard.is_some()
		|| read_only.is_some()
		|| max_length.is_some()
		|| capitalize.is_some()
		|| backdrop.is_some()
		|| autocorrect.is_some()
		|| submit_label.is_some()
		|| radio_group.is_some()
		|| select_options.is_some()
		|| tooltip.is_some()
		|| tracks_hover.is_some()
		|| tracks_context_menu.is_some()
		|| slider.is_some()
		|| progress.is_some()
		|| drawing.is_some()
		|| border_widths.is_some()
		|| corner_radii.is_some()
		|| box_shadow.is_some()
		|| z_index.is_some()
		|| theme_vars.is_some()
		|| transform.is_some()
		|| animation.is_some()
		|| spans.is_some()
		|| reveal.is_some()
		|| overlay.is_some()
		|| !extra.is_empty()
}

#[inline]
fn put_str(out: &mut Vec<u8>, s: &str) {
	out.extend_from_slice(&(s.len() as u32).to_le_bytes());
	out.extend_from_slice(s.as_bytes());
}

/// Encodes a node into `out` using the compact `LKW1` binary wire format.
///
/// Hot widget properties (text, class, colors, fonts, booleans, layout hints)
/// are written directly with zero `serde_json` overhead and zero cloning of
/// `NativeProps`. Rarely-set structured fields are appended as a compact JSON
/// tail only when present.
#[allow(clippy::too_many_arguments)]
pub fn encode_binary_into(
	out: &mut Vec<u8>,
	props: &NativeProps,
	style: Option<&leptoskit_yoga::Style>,
	class: &str,
	omit_rive: bool,
	rive_inputs: Option<&BTreeMap<leptoskit_rive::Name, leptoskit_rive::Update>>,
	devtools_source: Option<&str>,
	devtools_component: Option<&str>,
) {
	encode_binary_with_interactions(
		out,
		props,
		style,
		class,
		omit_rive,
		rive_inputs,
		devtools_source,
		devtools_component,
		None,
		false,
	);
}

/// Encodes a node into `out` using the compact `LKW1` binary wire format,
/// including optional host-side gesture recognizer specs and layout observer
/// subscriptions.
#[allow(clippy::too_many_arguments)]
#[expect(
	clippy::too_many_lines,
	clippy::cognitive_complexity,
	reason = "flat binary wire encoder writes every hot NativeProps field sequentially without \
	          serde overhead"
)]
pub fn encode_binary_with_interactions(
	out: &mut Vec<u8>,
	props: &NativeProps,
	style: Option<&leptoskit_yoga::Style>,
	class: &str,
	omit_rive: bool,
	rive_inputs: Option<&BTreeMap<leptoskit_rive::Name, leptoskit_rive::Update>>,
	devtools_source: Option<&str>,
	devtools_component: Option<&str>,
	gesture: Option<&crate::GestureSpec>,
	observes_layout: bool,
) {
	// A style the host reads packed leaves the JSON tail, which a row that
	// sets only its place then does without.
	let packed = style.filter(|style| style.grid.is_none() && offered(WIRE_PACKED_STYLE));
	let style = if packed.is_some() { None } else { style };
	let aria = props.aria.as_deref().filter(|_| offered(WIRE_PACKED_ARIA));
	let rest = gesture.is_some()
		|| observes_layout
		|| has_rest_fields(props, aria.is_some(), style, omit_rive, rive_inputs);
	let rare = props.rare.get_if_set();
	// One pass writes each set field and its bit together, then fills in the
	// header: a second pass over every field to find which are set first
	// would cost as much as the writes inside the native guest's interpreter.
	let header = out.len();
	out.push(BINARY_MAGIC);
	out.extend_from_slice(&[0; 4]);

	let mut present: u32 = 0;

	if !class.is_empty() {
		present |= F_CLASS;
		put_str(out, class);
	}

	if let Some(s) = props.text.as_deref() {
		present |= F_TEXT;
		put_str(out, s);
	}

	if let Some(s) = props.source.as_deref() {
		present |= F_SOURCE;
		put_str(out, s);
	}

	if let Some(rare) = rare {
		if let Some(s) = rare.placeholder.as_deref() {
			present |= F_PLACEHOLDER;
			put_str(out, s);
		}

		if let Some(s) = rare.value.as_deref() {
			present |= F_VALUE;
			put_str(out, s);
		}
	}

	if let Some(s) = props.accessibility_label.as_deref() {
		present |= F_ACCESSIBILITY_LABEL;
		put_str(out, s);
	}

	if let Some(s) = props.id.as_deref() {
		present |= F_ID;
		put_str(out, s);
	}

	if let Some(c) = props.color {
		present |= F_COLOR;
		out.extend_from_slice(&c.0.to_le_bytes());
	}

	if let Some(c) = props.background {
		present |= F_BACKGROUND;
		out.extend_from_slice(&c.0.to_le_bytes());
	}

	if let Some(c) = props.border_color {
		present |= F_BORDER_COLOR;
		out.extend_from_slice(&c.0.to_le_bytes());
	}

	if let Some(b) = props.enabled {
		present |= F_ENABLED;
		out.push(u8::from(b));
	}

	if let Some(b) = props.hidden {
		present |= F_HIDDEN;
		out.push(u8::from(b));
	}

	if let Some(b) = props.clip {
		present |= F_CLIP;
		out.push(u8::from(b));
	}

	if let Some(b) = props.italic {
		present |= F_ITALIC;
		out.push(u8::from(b));
	}

	if let Some(rare) = rare {
		if let Some(b) = rare.focused {
			present |= F_FOCUSED;
			out.push(u8::from(b));
		}

		if let Some(b) = rare.checked {
			present |= F_CHECKED;
			out.push(u8::from(b));
		}

		if let Some(b) = rare.running {
			present |= F_RUNNING;
			out.push(u8::from(b));
		}
	}

	if let Some(v) = props.corner_radius {
		present |= F_CORNER_RADIUS;
		out.extend_from_slice(&v.to_le_bytes());
	}

	if let Some(v) = props.border_width {
		present |= F_BORDER_WIDTH;
		out.extend_from_slice(&v.to_le_bytes());
	}

	if let Some(v) = props.opacity {
		present |= F_OPACITY;
		out.extend_from_slice(&v.to_le_bytes());
	}

	if let Some(v) = props.font_size {
		present |= F_FONT_SIZE;
		out.extend_from_slice(&v.to_le_bytes());
	}

	if let Some(w) = props.font_weight {
		present |= F_FONT_WEIGHT;
		out.push(match w {
			FontWeight::Thin => 0,
			FontWeight::ExtraLight => 1,
			FontWeight::Light => 2,
			FontWeight::Regular => 3,
			FontWeight::Medium => 4,
			FontWeight::Semibold => 5,
			FontWeight::Bold => 6,
			FontWeight::ExtraBold => 7,
			FontWeight::Black => 8,
		});
	}

	if let Some(a) = props.text_align {
		present |= F_TEXT_ALIGN;
		out.push(match a {
			TextAlign::Start => 0,
			TextAlign::Center => 1,
			TextAlign::End => 2,
		});
	}

	// An inherited direction says nothing the host does not find itself.
	if let Some(d @ (Direction::Ltr | Direction::Rtl)) = props.direction {
		present |= F_DIRECTION;
		out.push(u8::from(d.is_rtl()));
	}

	if let Some(lh) = props.line_height {
		present |= F_LINE_HEIGHT;

		match lh {
			LineHeight::Relative(v) => {
				out.push(0);
				out.extend_from_slice(&v.to_le_bytes());
			}
			LineHeight::Fixed(v) => {
				out.push(1);
				out.extend_from_slice(&v.to_le_bytes());
			}
		}
	}

	if let Some(rare) = rare {
		if let Some(so) = rare.scroll_offset {
			present |= F_SCROLL_OFFSET;
			out.extend_from_slice(&so.x.to_le_bytes());
			out.extend_from_slice(&so.y.to_le_bytes());
			out.push(u8::from(so.animated));
		}

		if let Some(fr) = rare.focus_request {
			present |= F_FOCUS_REQUEST;
			out.extend_from_slice(&fr.to_le_bytes());
		}

		if let Some(ap) = rare.appearance {
			present |= F_APPEARANCE;
			out.push(match ap {
				Appearance::System => 0,
				Appearance::Light => 1,
				Appearance::Dark => 2,
			});
		}
	}

	if let Some(s) = devtools_source {
		present |= F_DEVTOOLS_SOURCE;
		put_str(out, s);
	}

	if let Some(s) = devtools_component {
		present |= F_DEVTOOLS_COMPONENT;
		put_str(out, s);
	}

	if let Some(style) = packed {
		present |= F_PACKED_STYLE;
		let written = style.write_packed(out);
		debug_assert!(written, "a style without grid properties packs");
	}

	if let Some(aria) = aria {
		write_extended(out, header, aria);
	}

	if rest {
		present |= F_REST_JSON;
	}

	out[header + 1..header + 5].copy_from_slice(&present.to_le_bytes());

	if rest {
		write_rest(
			out,
			props,
			omit_rive,
			aria.is_some(),
			style,
			rive_inputs,
			gesture,
			observes_layout,
		);
	}
}

/// Writes the JSON tail: every property the binary form has no field for.
///
/// It stays out of [`encode_binary_into`], which every element goes
/// through, because the interpreter translates a function whole the first
/// time it runs. Most elements set none of these properties, and a screen
/// whose elements set none never translates the serializer.
#[allow(clippy::too_many_arguments)]
#[inline(never)]
fn write_rest(
	out: &mut Vec<u8>,
	props: &NativeProps,
	omit_rive: bool,
	aria_packed: bool,
	style: Option<&leptoskit_yoga::Style>,
	rive_inputs: Option<&BTreeMap<leptoskit_rive::Name, leptoskit_rive::Update>>,
	gesture: Option<&crate::GestureSpec>,
	observes_layout: bool,
) {
	let tail = RestWireNode {
		rive: (!omit_rive).then_some(props.rive.as_deref()).flatten(),
		scene3d: props.scene3d,
		canvas: props.canvas,
		video: props.video,
		camera: props.camera,
		map: props.map,
		live_photo: props.live_photo,
		canvist_editor: props.canvist_editor,
		autocomplete: props.autocomplete.as_deref(),
		keyboard: props.keyboard,
		read_only: props.read_only,
		max_length: props.max_length,
		capitalize: props.capitalize,
		backdrop: props.backdrop,
		autocorrect: props.autocorrect,
		submit_label: props.submit_label,
		radio_group: props.radio_group.as_ref(),
		select_options: props.select_options.as_deref(),
		tooltip: props.tooltip.as_deref(),
		tracks_hover: props.tracks_hover,
		tracks_context_menu: props.tracks_context_menu,
		slider: props.slider,
		progress: props.progress,
		drawing: props.drawing.as_ref(),

		aria: if aria_packed {
			None
		} else {
			props.aria.as_deref()
		},

		border_widths: props.border_widths,
		corner_radii: props.corner_radii,
		box_shadow: props.box_shadow,
		z_index: props.z_index,
		theme_vars: props.theme_vars.as_ref(),
		transform: props.transform,
		animation: props.animation.as_deref(),
		font_family: props.font_family,
		spans: props.spans.as_deref(),
		reveal: props.reveal,
		overlay: props.overlay.as_ref(),
		extra: &props.extra,
		style,
		rive_inputs,
		gesture,
		observes_layout,
	};
	serde_json::to_writer(out, &tail).expect("native element properties serialize");
}

struct Cursor<'a> {
	bytes: &'a [u8],
	pos: usize,
}

impl<'a> Cursor<'a> {
	fn new(bytes: &'a [u8]) -> Self {
		Self { bytes, pos: 0 }
	}

	#[inline]
	fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
		let end = self
			.pos
			.checked_add(n)
			.ok_or_else(|| "binary wire payload truncated".to_owned())?;
		let slice = self
			.bytes
			.get(self.pos..end)
			.ok_or_else(|| "binary wire payload truncated".to_owned())?;
		self.pos = end;
		Ok(slice)
	}

	#[inline]
	fn u8(&mut self) -> Result<u8, String> {
		Ok(self.take(1)?[0])
	}

	#[inline]
	fn bool(&mut self) -> Result<bool, String> {
		match self.u8()? {
			0 => Ok(false),
			1 => Ok(true),
			other => Err(format!("invalid binary bool byte {other}")),
		}
	}

	#[inline]
	fn u32(&mut self) -> Result<u32, String> {
		let b = self.take(4)?;
		Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
	}

	#[inline]
	fn u64(&mut self) -> Result<u64, String> {
		let b = self.take(8)?;
		Ok(u64::from_le_bytes([
			b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
		]))
	}

	#[inline]
	fn f32(&mut self) -> Result<f32, String> {
		Ok(f32::from_bits(self.u32()?))
	}

	#[inline]
	fn f64(&mut self) -> Result<f64, String> {
		Ok(f64::from_bits(self.u64()?))
	}

	fn strings(&mut self) -> Result<Vec<String>, String> {
		let len = self.u32()? as usize;
		// Each string takes at least its length's four bytes.
		if len > self.rest().len() / 4 {
			return Err("binary wire payload truncated".to_owned());
		}

		(0..len).map(|_| self.string()).collect()
	}

	#[inline]
	fn str(&mut self) -> Result<&'a str, String> {
		let len = self.u32()? as usize;
		std::str::from_utf8(self.take(len)?)
			.map_err(|error| format!("invalid UTF-8 in binary wire string: {error}"))
	}

	#[inline]
	fn string(&mut self) -> Result<String, String> {
		let len = self.u32()? as usize;
		let slice = self.take(len)?;
		std::str::from_utf8(slice)
			.map(str::to_owned)
			.map_err(|error| format!("invalid UTF-8 in binary wire string: {error}"))
	}

	#[inline]
	fn rest(&self) -> &'a [u8] {
		&self.bytes[self.pos..]
	}
}

impl WireNode {
	/// Reads a node the guest sent, accepting either the compact `LKW1` binary
	/// format or a JSON object.
	///
	/// # Errors
	///
	/// Returns a JSON error for malformed JSON payloads or a custom error for
	/// malformed binary payloads.
	pub fn from_wire(bytes: &[u8]) -> serde_json::Result<Self> {
		if matches!(bytes.first(), Some(&(BINARY_MAGIC | BINARY_MAGIC_EXTENDED))) {
			let mut node = Self::default();
			node.read_binary(bytes).map_err(serde::de::Error::custom)?;
			Ok(node)
		} else {
			Self::from_json(bytes)
		}
	}

	/// Reads a node the guest sent into this one, replacing everything it
	/// held, as [`Self::from_wire`] reads a new node. Nodes are large: a host
	/// that decodes one per changed node every frame decodes them in place
	/// rather than moving each into place.
	///
	/// # Errors
	///
	/// As [`Self::from_wire`]. The node then holds a partly read node.
	pub fn read_wire(&mut self, bytes: &[u8]) -> serde_json::Result<()> {
		if matches!(bytes.first(), Some(&(BINARY_MAGIC | BINARY_MAGIC_EXTENDED))) {
			*self = Self::default();
			self.read_binary(bytes).map_err(serde::de::Error::custom)
		} else {
			*self = Self::from_json(bytes)?;
			Ok(())
		}
	}

	/// Reads a `LKW1` binary-encoded node into `node`, which is new.
	#[expect(
		clippy::too_many_lines,
		clippy::cognitive_complexity,
		reason = "flat binary wire decoder reads every hot NativeProps field sequentially without \
		          serde overhead"
	)]
	fn read_binary(&mut self, bytes: &[u8]) -> Result<(), String> {
		let node = self;
		let mut cursor = Cursor::new(bytes);
		let magic = cursor.u8()?;

		if magic != BINARY_MAGIC && magic != BINARY_MAGIC_EXTENDED {
			return Err(format!("unexpected binary wire magic {magic}"));
		}

		let present = cursor.u32()?;

		if present & F_CLASS != 0 {
			node.class = cursor.string()?;
		}

		if present & F_TEXT != 0 {
			node.props.text = Some(cursor.string()?);
		}

		if present & F_SOURCE != 0 {
			node.props.source = Some(cursor.string()?);
		}

		if present & F_PLACEHOLDER != 0 {
			node.props.placeholder = Some(cursor.string()?);
		}

		if present & F_VALUE != 0 {
			node.props.value = Some(cursor.string()?);
		}

		if present & F_ACCESSIBILITY_LABEL != 0 {
			node.props.accessibility_label = Some(cursor.string()?);
		}

		if present & F_ID != 0 {
			node.props.id = Some(cursor.string()?);
		}

		if present & F_COLOR != 0 {
			node.props.color = Some(Color(cursor.u32()?));
		}

		if present & F_BACKGROUND != 0 {
			node.props.background = Some(Color(cursor.u32()?));
		}

		if present & F_BORDER_COLOR != 0 {
			node.props.border_color = Some(Color(cursor.u32()?));
		}

		if present & F_ENABLED != 0 {
			node.props.enabled = Some(cursor.bool()?);
		}

		if present & F_HIDDEN != 0 {
			node.props.hidden = Some(cursor.bool()?);
		}

		if present & F_CLIP != 0 {
			node.props.clip = Some(cursor.bool()?);
		}

		if present & F_ITALIC != 0 {
			node.props.italic = Some(cursor.bool()?);
		}

		if present & F_FOCUSED != 0 {
			node.props.focused = Some(cursor.bool()?);
		}

		if present & F_CHECKED != 0 {
			node.props.checked = Some(cursor.bool()?);
		}

		if present & F_RUNNING != 0 {
			node.props.running = Some(cursor.bool()?);
		}

		if present & F_CORNER_RADIUS != 0 {
			node.props.corner_radius = Some(cursor.f32()?);
		}

		if present & F_BORDER_WIDTH != 0 {
			node.props.border_width = Some(cursor.f32()?);
		}

		if present & F_OPACITY != 0 {
			node.props.opacity = Some(cursor.f32()?);
		}

		if present & F_FONT_SIZE != 0 {
			node.props.font_size = Some(cursor.f32()?);
		}

		if present & F_FONT_WEIGHT != 0 {
			node.props.font_weight = Some(match cursor.u8()? {
				0 => FontWeight::Thin,
				1 => FontWeight::ExtraLight,
				2 => FontWeight::Light,
				3 => FontWeight::Regular,
				4 => FontWeight::Medium,
				5 => FontWeight::Semibold,
				6 => FontWeight::Bold,
				7 => FontWeight::ExtraBold,
				8 => FontWeight::Black,
				other => return Err(format!("invalid font_weight code {other}")),
			});
		}

		if present & F_TEXT_ALIGN != 0 {
			node.props.text_align = Some(match cursor.u8()? {
				0 => TextAlign::Start,
				1 => TextAlign::Center,
				2 => TextAlign::End,
				other => return Err(format!("invalid text_align code {other}")),
			});
		}

		if present & F_DIRECTION != 0 {
			node.props.direction = Some(match cursor.u8()? {
				0 => Direction::Ltr,
				1 => Direction::Rtl,
				other => return Err(format!("invalid direction code {other}")),
			});
		}

		if present & F_LINE_HEIGHT != 0 {
			let tag = cursor.u8()?;
			let val = cursor.f32()?;
			node.props.line_height = Some(match tag {
				0 => LineHeight::Relative(val),
				1 => LineHeight::Fixed(val),
				other => return Err(format!("invalid line_height tag {other}")),
			});
		}

		if present & F_SCROLL_OFFSET != 0 {
			let x = cursor.f32()?;
			let y = cursor.f32()?;
			let animated = cursor.bool()?;
			node.props.scroll_offset = Some(ScrollOffset { x, y, animated });
		}

		if present & F_FOCUS_REQUEST != 0 {
			node.props.focus_request = Some(cursor.u64()?);
		}

		if present & F_APPEARANCE != 0 {
			node.props.appearance = Some(match cursor.u8()? {
				0 => Appearance::System,
				1 => Appearance::Light,
				2 => Appearance::Dark,
				other => return Err(format!("invalid appearance code {other}")),
			});
		}

		if present & F_DEVTOOLS_SOURCE != 0 {
			node.source = Some(cursor.string()?);
		}

		if present & F_DEVTOOLS_COMPONENT != 0 {
			node.component = Some(cursor.string()?);
		}
		let packed = if present & F_PACKED_STYLE != 0 {
			let (style, len) = leptoskit_yoga::Style::read_packed(cursor.rest())
				.map_err(|error| format!("invalid packed style: {error}"))?;
			cursor.take(len)?;
			Some(style)
		} else {
			None
		};

		if magic == BINARY_MAGIC_EXTENDED {
			let extended = cursor.u32()?;

			if extended & !X_ARIA != 0 {
				return Err(format!("unknown extended wire fields {extended:#x}"));
			}

			if extended & X_ARIA != 0 {
				node.props.aria = Some(Box::new(read_packed_aria(&mut cursor)?));
			}
		}

		if present & F_REST_JSON != 0 {
			let rest: RestWireNodeOwned = serde_json::from_slice(cursor.rest())
				.map_err(|error| format!("invalid binary wire tail JSON: {error}"))?;
			// Only what the tail carries touches the rarely set props, so a
			// tail with just a style leaves them unallocated.
			macro_rules! set_carried {
				($($field:ident),* $(,)?) => {$(
					if rest.$field.is_some() {
						node.props.$field = rest.$field;
					}
				)*};
			}

			set_carried!(
				rive,
				scene3d,
				canvas,
				video,
				camera,
				map,
				live_photo,
				canvist_editor,
				autocomplete,
				keyboard,
				read_only,
				max_length,
				capitalize,
				backdrop,
				autocorrect,
				submit_label,
				radio_group,
				select_options,
				tooltip,
				tracks_hover,
				tracks_context_menu,
				slider,
				progress,
				drawing,
				border_widths,
				corner_radii,
				box_shadow,
				z_index,
				theme_vars,
				transform,
				animation,
				spans,
				reveal,
				overlay,
			);

			if rest.aria.is_some() {
				node.props.rare.get_mut().aria = rest.aria;
			}

			if rest.font_family.is_some() {
				node.props.rare.get_mut().font_family = rest.font_family;
			}

			if !rest.extra.is_empty() {
				node.props.extra = rest.extra;
			}

			node.style = crate::LayoutStyle::from(rest.style);
			node.rive_inputs = rest.rive_inputs;
			node.gesture = rest.gesture;
			node.observes_layout = rest.observes_layout;
		} else if !cursor.rest().is_empty() {
			return Err("trailing bytes in binary wire payload".to_owned());
		}

		if let Some(style) = packed {
			node.style = crate::LayoutStyle::from(style);
		}

		Ok(())
	}

	/// Reads a node the guest sent as JSON in a single pass.
	///
	/// Unlike `#[serde(flatten)]`, this never buffers values, so it remains
	/// compatible with `serde_json`'s `arbitrary_precision` feature while
	/// avoiding the cost of deserializing the payload twice.
	///
	/// # Errors
	///
	/// When the bytes are not a node's JSON object.
	pub fn from_json(bytes: &[u8]) -> serde_json::Result<Self> {
		let flat: FlatWireNode = serde_json::from_slice(bytes)?;
		Ok(flat.into())
	}
}
