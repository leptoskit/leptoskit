//! The guest's node JSON, read back by the host's decoder: every prop and
//! every kind must cross unchanged.
//!
//! These run in the workspace's suite and again under `serde_json`'s
//! `arbitrary_precision` (see `test:wire` in `devenv.nix`), which an app's
//! other dependencies can turn on for the whole build. Under it, a decoder
//! that buffers values (`#[serde(flatten)]`, `#[serde(untagged)]`) reads a
//! number with a fraction as a map; Reapers drew nothing on Android until
//! the host stopped buffering props.

use std::collections::BTreeMap;

use serde::de::Visitor;

use super::Host;
use super::Tree;
use super::kind_code;
use crate::Appearance;
use crate::Aria;
use crate::Backdrop;
use crate::BorderWidths;
use crate::ButtonType;
use crate::Capitalize;
use crate::Color;
use crate::Current;
use crate::Element;
use crate::FontWeight;
use crate::FormEnctype;
use crate::FormMethod;
use crate::HasPopup;
use crate::Invalid;
use crate::Keyboard;
use crate::LineHeight;
use crate::Live;
use crate::NativeKind;
use crate::NativeProps;
use crate::Orientation;
use crate::Progress;
use crate::ProgressValue;
use crate::RadioGroup;
use crate::Role;
use crate::SliderState;
use crate::SubmitLabel;
use crate::Transform;
use crate::Tristate;
use crate::animation::Animation;
use crate::animation::Easing;
use crate::animation::Keyframe;
use crate::animation::Keyframes;
use crate::animation::Transition;
use crate::props::PropValue;
use crate::props::ScrollOffset;
use crate::props::TextAlign;
use crate::props::TextSpan;
use crate::vector::Drawing;
use crate::vector::Paint;
use crate::vector::PathData;
use crate::vector::Stroke;
use crate::vector::VectorPath;
use crate::vector::ViewBox;
use crate::wire;
use crate::wire::WireNode;

/// A host that keeps the bytes the guest sends, as the Wasm host gets them.
#[derive(Default)]
struct Bytes {
	kinds: BTreeMap<i64, i32>,
	props: BTreeMap<i64, Vec<u8>>,
}

impl Host for Bytes {
	fn create(&mut self, id: i64, kind: i32) {
		self.kinds.insert(id, kind);
	}

	fn props(&mut self, id: i64, bytes: &[u8]) {
		self.props.insert(id, bytes.to_vec());
	}

	fn insert(&mut self, _parent: i64, _child: i64, _index: i32) {}

	fn delete(&mut self, id: i64) {
		self.kinds.remove(&id);
		self.props.remove(&id);
	}

	fn commit(&mut self) {}
}

/// Every prop set, each to something other than its default.
///
/// A struct literal without `..`, so a new prop does not compile until it
/// is set here, and so crosses the wire in these tests.
#[expect(
	clippy::too_many_lines,
	reason = "exhaustive NativeProps literal covers every wire-serialized field"
)]
fn every_prop() -> NativeProps {
	let mut rive = leptoskit_rive::Playback::new(
		leptoskit_rive::Asset::new(b"RIVE\x07\x00\x00\x00scene").expect("a Rive header"),
	);
	rive.set_input(
		leptoskit_rive::Name::new("level").expect("an input name"),
		leptoskit_rive::Input::Number(0.75),
		1,
	)
	.expect("a number input");
	let drawing = Drawing::new(ViewBox::new(0.0, -2.5, 100.0, 50.25).expect("a view box"))
		.path(
			VectorPath::new(PathData::parse("M 108 5 C 55 2 2 20 -6 52").expect("a path"))
				.stroke(Stroke::new(Color(0xE9E4_D82E), 1.4).expect("a stroke")),
		)
		.path(
			VectorPath::new(PathData::parse("M4 13 L9 18 L20 6 Z").expect("a path"))
				.fill(Paint::CurrentColor),
		);
	let transform = Transform::translate(12.5, -3.0).scaled(1.5, 0.75);

	NativeProps {
		text: Some("Take the oath".into()),
		color: Some(Color(0xE9E4_D8FF)),
		background: Some(Color(0x0708_0BFF)),
		enabled: Some(false),
		corner_radius: Some(8.5),
		hidden: Some(true),
		clip: Some(true),
		font_size: Some(13.5),
		font_weight: Some(FontWeight::Semibold),
		italic: Some(true),
		text_align: Some(TextAlign::Center),
		direction: Some(leptoskit_yoga::Direction::Rtl),
		rare: crate::props::Rare::from(crate::props::RareProps {
			source: Some("nfts/degenApes_1.webp".into()),
			accessibility_label: Some("Oath".into()),
			aria: Some(Box::new(Aria {
				labelled_by: vec!["title".into()],
				description: Some("Be bound to a reaper".into()),
				described_by: vec!["subtitle".into()],
				role_description: Some("pact".into()),
				role: Some(Role::Slider),
				level: Some(2),
				pos_in_set: Some(1),
				set_size: Some(3),
				orientation: Some(Orientation::Vertical),
				hidden: Some(true),
				busy: Some(true),
				checked: Some(Tristate::Mixed),
				pressed: Some(Tristate::True),
				selected: Some(true),
				expanded: Some(true),
				current: Some(Current::Page),
				modal: Some(true),
				required: Some(true),
				invalid: Some(Invalid::True),
				read_only: Some(true),
				multiline: Some(true),
				has_popup: Some(HasPopup::Menu),
				value_now: Some(2.5),
				value_min: Some(-1.25),
				value_max: Some(10.0),
				value_text: Some("two and a half".into()),
				live: Some(Live::Polite),
				atomic: Some(true),
				live_text: Some("Bound".into()),
				controls: vec!["panel".into()],
				tab_index: Some(-1),
				extra: BTreeMap::from([("aria-keyshortcuts".into(), "Alt+O".into())]),
			})),
			id: Some("oath".into()),
			border_width: Some(1.25),
			border_color: Some(Color(0x3A35_2EFF)),
			opacity: Some(0.6),
			font_family: Some(crate::FontFamily::Declared(2)),
			line_height: Some(LineHeight::Relative(1.375)),
			rive: Some(Box::new(rive)),
			scene3d: Some(3),
			canvas: Some(9),
			video: Some(4),
			camera: Some(5),
			map: Some(6),
			live_photo: Some(7),
			canvist_editor: Some(8),
			placeholder: Some("Your name".into()),
			autocomplete: Some("username webauthn".into()),
			keyboard: Some(Keyboard::Email),
			read_only: Some(true),
			max_length: Some(9),
			capitalize: Some(Capitalize::Characters),
			backdrop: Some(Backdrop::clear().tint(Color::rgba(255, 107, 74, 200))),
			autocorrect: Some(false),
			submit_label: Some(SubmitLabel::Go),
			value: Some("Ifiok".into()),
			checked: Some(true),
			radio_group: Some(RadioGroup::new("class").expect("a radio group")),
			select_options: Some(vec![
				crate::SelectOption::new("us", "United States").group("Americas"),
				crate::SelectOption::new("eu", "Europe").disabled(true),
			]),
			slider: Some(SliderState::new(0.0, 10.0, 2.5, Some(0.5)).expect("a slider")),
			progress: Some(Progress::Determinate(
				ProgressValue::new(0.375).expect("a progress value"),
			)),
			running: Some(true),
			drawing: Some(drawing),
			tooltip: Some("Take the oath".into()),
			tracks_hover: Some(crate::HoverTracking::Handler),
			tracks_context_menu: Some(true),
			border_widths: Some(BorderWidths {
				top: 1.0,
				right: 2.5,
				bottom: 0.0,
				left: 4.0,
			}),
			// Never sent: the host's surface works it out from the style.
			content_insets: None,
			corner_radii: Some(crate::CornerRadii {
				top_left: 8.0,
				top_right: 8.0,
				bottom_right: 0.0,
				bottom_left: 4.0,
			}),
			box_shadow: Some(crate::BoxShadow::new(
				0.0,
				4.0,
				6.0,
				-1.0,
				Color::rgba(0, 0, 0, 31),
			)),
			z_index: Some(20),
			theme_vars: Some(BTreeMap::from([(
				"--brand".to_owned(),
				"#2563ebff".to_owned(),
			)])),
			transform: Some(transform),
			animation: Some(Box::new(Animation {
				transition: Some(Transition::timing(150.0, Easing::Linear).delay(20.0)),
				keyframes: Some(
					Keyframes::new(
						1000.0,
						[
							Keyframe::at(0.0).opacity(0.0),
							Keyframe::at(0.5)
								.transform(transform)
								.easing(Easing::Linear),
							Keyframe::at(1.0).opacity(1.0),
						],
					)
					.forever(),
				),
				..Animation::default()
			})),
			spans: Some(vec![
				TextSpan::new("The dead market ")
					.color(Color(0xFFFF_FFFF))
					.font_size(18.0)
					.underline(),
				TextSpan::new("did not stay dead.")
					.background(Color(0x0000_00FF))
					.href("https://leptoskit.dev"),
			]),
			focused: Some(true),
			focus_request: Some(11),
			reveal: Some(crate::RevealRequest {
				serial: 12,
				align: crate::ScrollAlign::Center,
			}),
			overlay: Some(crate::Overlay {
				open: true,
				anchor: Some("me".into()),
				placement: crate::Placement::BelowEnd,
				initial_focus: Some("first".into()),
			}),
			scroll_offset: Some(ScrollOffset::new(0.0, 640.5).animated()),
			// Never sent: the guest runs motion itself.
			motion: None,
			appearance: Some(Appearance::Dark),
			extra: BTreeMap::from([
				("tint".into(), PropValue::Color(Color(0x1122_33FF))),
				("weight".into(), PropValue::Number(0.125)),
				("label".into(), PropValue::Str("x".into())),
				("on".into(), PropValue::Bool(true)),
			]),
		}),
	}
}

/// The keys `NativeProps` reads: the rarely set props' from their own
/// `Deserialize`, and the rest from `every_prop`, whose literal names each.
fn prop_keys() -> Vec<String> {
	struct Keys<'a>(&'a mut &'static [&'static str]);

	impl<'de> serde::Deserializer<'de> for Keys<'_> {
		type Error = serde::de::value::Error;

		serde::forward_to_deserialize_any! {
			bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
			bytes byte_buf option unit unit_struct newtype_struct seq tuple
			tuple_struct map enum identifier ignored_any
		}

		fn deserialize_any<V: Visitor<'de>>(self, _: V) -> Result<V::Value, Self::Error> {
			Err(serde::de::Error::custom("only a struct names its keys"))
		}

		fn deserialize_struct<V: Visitor<'de>>(
			self,
			_: &'static str,
			fields: &'static [&'static str],
			_: V,
		) -> Result<V::Value, Self::Error> {
			*self.0 = fields;
			Err(serde::de::Error::custom("keys read"))
		}
	}

	let mut rare: &'static [&'static str] = &[];
	let _ = <crate::props::RareProps as serde::Deserialize>::deserialize(Keys(&mut rare));
	assert!(!rare.is_empty(), "RareProps deserializes as a struct");

	let common = NativeProps {
		rare: crate::props::Rare::default(),
		..every_prop()
	};
	let serde_json::Value::Object(common) = serde_json::to_value(common).expect("props encode")
	else {
		panic!("props encode as an object");
	};

	common
		.keys()
		.cloned()
		.chain(rare.iter().map(|key| (*key).to_owned()))
		// The host's surface works these out from the style; no guest sends them.
		.filter(|key| key != "content_insets")
		.collect()
}

/// The guest's own binary encoding of a node, as `Tree` sends it.
fn encode(props: &NativeProps, style: &leptoskit_yoga::Style, class: &str) -> Vec<u8> {
	let mut out = Vec::new();
	wire::encode_binary_into(
		&mut out,
		props,
		super::sent_style(style, style.is_default()),
		class,
		false,
		None,
		#[cfg(feature = "devtools")]
		Some("src/oath.rs:12:5"),
		#[cfg(not(feature = "devtools"))]
		None,
		#[cfg(feature = "devtools")]
		Some("Oath"),
		#[cfg(not(feature = "devtools"))]
		None,
	);
	out
}

/// JSON encoding of a node for host JSON compatibility tests.
fn encode_json(props: &NativeProps, style: &leptoskit_yoga::Style, class: &str) -> Vec<u8> {
	#[derive(serde::Serialize)]
	struct JsonWire<'a> {
		#[serde(flatten)]
		props: &'a NativeProps,
		#[serde(skip_serializing_if = "Option::is_none")]
		style: Option<&'a leptoskit_yoga::Style>,
		#[serde(skip_serializing_if = "str::is_empty")]
		class: &'a str,
		#[cfg(feature = "devtools")]
		#[serde(rename = "source_location", skip_serializing_if = "Option::is_none")]
		source: Option<&'static str>,
		#[cfg(feature = "devtools")]
		#[serde(skip_serializing_if = "Option::is_none")]
		component: Option<&'static str>,
	}

	serde_json::to_vec(&JsonWire {
		props,
		style: super::sent_style(style, style.is_default()),
		class,
		#[cfg(feature = "devtools")]
		source: Some("src/oath.rs:12:5"),
		#[cfg(feature = "devtools")]
		component: Some("Oath"),
	})
	.expect("a node serializes")
}

/// What the guest sends for `element` through its tree, as the host gets it.
fn sent(element: Element) -> (i32, Vec<u8>, NativeProps) {
	let mut tree = Tree::default();
	let mut host = Bytes::default();
	tree.update(element, &mut host);
	let root = tree.root.expect("a root");
	let props = tree.nodes[&root].element.props.clone();
	(host.kinds[&root], host.props[&root].clone(), props)
}

#[test]
fn every_prop_crosses_from_guest_to_host() {
	let props = every_prop();
	let style = leptoskit_yoga::Style {
		flex_grow: 1.5,
		..leptoskit_yoga::Style::default()
	};

	wire::offer_features(wire::READ_FEATURES);
	let packed = encode(&props, &style, "p-2 rounded-lg");
	wire::offer_features(0);

	for (label, bytes) in [
		("binary", encode(&props, &style, "p-2 rounded-lg")),
		("binary, packed where the host reads it", packed),
		("json", encode_json(&props, &style, "p-2 rounded-lg")),
	] {
		let node = WireNode::from_wire(&bytes)
			.unwrap_or_else(|error| panic!("the host can't read {label}: {error}"));

		assert_eq!(node.props, props, "the props changed on the way ({label})");
		assert_eq!(node.style, style);
		assert_eq!(node.class, "p-2 rounded-lg");
		#[cfg(feature = "devtools")]
		{
			assert_eq!(node.source.as_deref(), Some("src/oath.rs:12:5"));
			assert_eq!(node.component.as_deref(), Some("Oath"));
		}
		#[cfg(not(feature = "devtools"))]
		assert_eq!(
			node.source, None,
			"an image source is never a DevTools location"
		);
	}
}

#[test]
fn a_node_read_in_place_reads_as_a_new_one_and_forgets_the_last() {
	let props = every_prop();
	let style = leptoskit_yoga::Style {
		flex_grow: 1.5,
		..leptoskit_yoga::Style::default()
	};
	let bare = encode(
		&NativeProps::default(),
		&leptoskit_yoga::Style::default(),
		"",
	);

	for (label, bytes) in [
		("binary", encode(&props, &style, "p-2 rounded-lg")),
		("json", encode_json(&props, &style, "p-2 rounded-lg")),
	] {
		let same = |read: &WireNode, new: &WireNode| {
			assert_eq!(read.props, new.props, "{label}");
			assert_eq!(read.style, new.style, "{label}");
			assert_eq!(read.class, new.class, "{label}");
			assert_eq!(read.source, new.source, "{label}");
			assert_eq!(read.component, new.component, "{label}");
			assert_eq!(
				read.rive_inputs.is_none(),
				new.rive_inputs.is_none(),
				"{label}"
			);
		};
		let mut node = WireNode::default();
		node.read_wire(&bytes)
			.unwrap_or_else(|error| panic!("the host can't read {label}: {error}"));
		same(&node, &WireNode::from_wire(&bytes).expect("a node"));

		// Nothing of the full node outlives reading a bare one over it.
		node.read_wire(&bare).expect("a bare node");
		same(&node, &WireNode::from_wire(&bare).expect("a bare node"));
	}
}

#[test]
fn a_style_sends_only_its_changed_fields() {
	use leptoskit_yoga::Dimension;
	use leptoskit_yoga::FlexDirection;
	use leptoskit_yoga::PositionType;
	use leptoskit_yoga::Rect;

	let style = leptoskit_yoga::Style {
		position: PositionType::Absolute,
		flex_direction: FlexDirection::Row,
		aspect_ratio: Some(1.5),
		inset: Rect {
			top: Dimension::Points(4.0),
			..Rect::default()
		},
		padding: Rect {
			top: Dimension::Percent(0.5),
			right: Dimension::Points(3.0),
			bottom: Dimension::Points(3.0),
			left: Dimension::Points(3.0),
		},
		grid: Some(Box::default()),
		..leptoskit_yoga::Style::default()
	};
	let bytes = encode_json(&NativeProps::default(), &style, "");
	let sent: serde_json::Value = serde_json::from_slice(&bytes).expect("a JSON object");
	let serde_json::Value::Object(fields) = &sent["style"] else {
		panic!("the guest sends the style as an object: {sent}");
	};

	let mut keys: Vec<_> = fields.keys().map(String::as_str).collect();
	keys.sort_unstable();
	assert_eq!(
		keys,
		[
			"aspect_ratio",
			"flex_direction",
			"grid",
			"inset",
			"padding",
			"position"
		],
		"a default field crossed"
	);

	for (label, bytes) in [
		("binary", encode(&NativeProps::default(), &style, "")),
		("json", bytes),
	] {
		let node = WireNode::from_wire(&bytes)
			.unwrap_or_else(|error| panic!("the host can't read {label}: {error}"));
		assert_eq!(node.style, style, "the style changed on the way ({label})");
	}
	assert_eq!(
		serde_json::to_string(&leptoskit_yoga::Style::default()).expect("a style serializes"),
		"{}"
	);
}

#[test]
fn a_date_field_crosses_with_its_kind_bounds_and_value() {
	for keyboard in [Keyboard::Date, Keyboard::Time, Keyboard::DateTime] {
		let (min, max, value) = match keyboard {
			Keyboard::Date => ("2026-12-02", "2027-01-31", "2026-12-24"),
			Keyboard::Time => ("09:00", "17:30", "09:30"),
			_ => ("2026-12-02T09:00", "2026-12-31T23:59", "2026-12-24T18:30"),
		};
		let (_, bytes, props) = sent(
			Element::text_input()
				.keyboard(keyboard)
				.min(min)
				.max(max)
				.value(value),
		);

		let node = WireNode::from_wire(&bytes).expect("the host reads a date field");

		assert_eq!(node.props, props, "{keyboard:?} changed on the way");
		assert_eq!(node.props.keyboard, Some(keyboard));
		assert_eq!(node.props.min(), Some(min));
		assert_eq!(node.props.max(), Some(max));
		assert_eq!(node.props.value.as_deref(), Some(value));
		assert_eq!(
			node.props.placeholder.as_deref(),
			keyboard.date_time_format()
		);
	}
}

#[test]
fn form_and_hidden_input_cross_with_their_wire_contract() {
	let (code, bytes, props) = sent(
		Element::form()
			.action("/projects/update")
			.method(FormMethod::Post)
			.enctype(FormEnctype::Multipart)
			.novalidate(true),
	);
	let node = WireNode::from_wire(&bytes).expect("the host reads a Form");
	assert_eq!(wire::kind(code), Some(NativeKind::Form));
	assert_eq!(node.props, props);
	assert_eq!(node.props.form_action(), Some("/projects/update"));
	assert_eq!(node.props.form_method(), Some(FormMethod::Post));
	assert_eq!(node.props.form_enctype(), Some(FormEnctype::Multipart));
	assert!(node.props.form_novalidate());

	let (code, bytes, props) = sent(Element::hidden_input("csrf", "token-123"));
	let node = WireNode::from_wire(&bytes).expect("the host reads a HiddenInput");
	assert_eq!(wire::kind(code), Some(NativeKind::HiddenInput));
	assert_eq!(node.props, props);
	assert_eq!(node.props.name(), Some("csrf"));
	assert_eq!(node.props.value.as_deref(), Some("token-123"));
	assert_eq!(node.props.hidden, Some(true));
	assert_eq!(node.style.display, leptoskit_yoga::Display::None);

	let (code, bytes, props) = sent(Element::button("Save").submit());
	let node = WireNode::from_wire(&bytes).expect("the host reads a submit Button");
	assert_eq!(wire::kind(code), Some(NativeKind::Button));
	assert_eq!(node.props, props);
	assert_eq!(node.props.button_type(), ButtonType::Submit);

	let (code, bytes, props) = sent(
		Element::text_input()
			.placeholder("Email")
			.name("email")
			.required(true)
			.pattern(r"^[^@]+@[^@]+$"),
	);
	let node = WireNode::from_wire(&bytes).expect("the host reads a named TextInput");
	assert_eq!(wire::kind(code), Some(NativeKind::TextInput));
	assert_eq!(node.props, props);
	assert_eq!(node.props.name(), Some("email"));
	assert!(node.props.required());
	assert_eq!(node.props.pattern(), Some(r"^[^@]+@[^@]+$"));
}

#[test]
fn each_prop_crosses_alone() {
	let bytes = encode_json(&every_prop(), &leptoskit_yoga::Style::default(), "");
	let serde_json::Value::Object(sent) = serde_json::from_slice(&bytes).expect("a JSON object")
	else {
		panic!("the guest sends an object");
	};

	for key in prop_keys() {
		let value = sent
			.get(&key)
			.unwrap_or_else(|| panic!("every_prop() leaves `{key}` unsent: set it"));
		let alone = serde_json::json!({ key.as_str(): value });
		let node = WireNode::from_json(alone.to_string().as_bytes())
			.unwrap_or_else(|error| panic!("the host can't read `{key}` alone: {error}"));
		// Through text, as the guest writes it: a `Value` made from an `f32`
		// keeps its widened digits.
		let back: serde_json::Value =
			serde_json::from_slice(&serde_json::to_vec(&node.props).expect("props serialize"))
				.expect("JSON");

		assert_eq!(back, alone, "`{key}` changed on the way");
		assert_ne!(node.props, NativeProps::default(), "`{key}` was dropped");
	}
}

/// Props every kind takes, with numbers in them.
fn common_props(kind: NativeKind) -> Element {
	let transform = Transform::translate(1.5, -2.0).scaled(1.25, 1.25);
	let element = Element::new(kind)
		.class("p-2 rounded-lg")
		.with_props(|props| {
			props.color = Some(Color(0xE9E4_D8FF));
			props.background = Some(Color(0x0708_0BFF));
			props.opacity = Some(0.6);
			props.corner_radius = Some(8.5);
			props.border_width = Some(1.25);
			props.transform = Some(transform);
			props.animation = Some(Box::new(Animation {
				transition: Some(Transition::timing(150.0, Easing::Linear)),
				keyframes: Some(Keyframes::new(
					900.0,
					[
						Keyframe::at(0.0).opacity(0.0),
						Keyframe::at(1.0).opacity(1.0),
					],
				)),
				..Animation::default()
			}));
			props.accessibility_label = Some(format!("{kind}"));
		});

	// What each kind shows, from the same values `every_prop` sends.
	let all = every_prop();
	element.with_props(|props| match kind {
		NativeKind::Rive => props.rive = all.rive.clone(),
		NativeKind::Radio => props.radio_group = all.radio_group.clone(),
		NativeKind::Scene3d => props.scene3d = all.scene3d,
		NativeKind::Canvas => props.canvas = all.canvas,
		NativeKind::Video => props.video = all.video,
		NativeKind::Camera => props.camera = all.camera,
		NativeKind::Map => props.map = all.map,
		NativeKind::LivePhoto => props.live_photo = all.live_photo,
		NativeKind::CanvistEditor => props.canvist_editor = all.canvist_editor,
		NativeKind::Image => props.source = all.source.clone(),
		NativeKind::Vector => props.drawing = all.drawing.clone(),
		NativeKind::Slider => props.slider = all.slider,
		NativeKind::LinearProgressIndicator => props.progress = all.progress,
		NativeKind::Text | NativeKind::TextRun | NativeKind::Button => props.text = all.text,
		NativeKind::Form => {
			props.extra.insert(
				NativeProps::FORM_ACTION.to_owned(),
				PropValue::Str("/submit".to_owned()),
			);
			props.extra.insert(
				NativeProps::FORM_METHOD.to_owned(),
				PropValue::Str(FormMethod::Post.as_str().to_owned()),
			);
			props.extra.insert(
				NativeProps::FORM_ENCTYPE.to_owned(),
				PropValue::Str(FormEnctype::Multipart.as_str().to_owned()),
			);
			props.extra.insert(
				NativeProps::FORM_NOVALIDATE.to_owned(),
				PropValue::Bool(true),
			);
		}
		NativeKind::HiddenInput => {
			props.hidden = Some(true);
			props.value = all.value.clone();
			props.extra.insert(
				NativeProps::NAME.to_owned(),
				PropValue::Str("csrf".to_owned()),
			);
		}
		_ => {}
	})
}

#[test]
fn every_kind_crosses_from_guest_to_host() {
	for kind in wire::KINDS {
		// The tree refuses Rive content without the feature; the workspace's
		// suite runs with it, and `every_prop_crosses_from_guest_to_host`
		// sends the content either way.
		if kind == NativeKind::Rive && !cfg!(feature = "rive") {
			continue;
		}

		let (code, bytes, props) = sent(common_props(kind));
		let node = WireNode::from_wire(&bytes)
			.unwrap_or_else(|error| panic!("{kind}: the host can't read wire bytes: {error}"));

		assert_eq!(wire::kind(code), Some(kind), "{kind}'s code reads back");
		assert_eq!(node.props, props, "{kind}: the props changed on the way");
		assert_eq!(node.class, "p-2 rounded-lg", "{kind}'s classes");
	}
}

#[test]
fn no_prop_shares_a_key_with_what_is_sent_beside_the_props() {
	// `source` was both the image source and the DevTools location, and the
	// location won: native images never got their source.
	for key in prop_keys() {
		assert!(
			!wire::ENVELOPE_KEYS.contains(&key.as_str()),
			"the prop `{key}` would be read as the node's own `{key}`"
		);
	}

	let node = WireNode::from_json(br#"{"source":"a.webp","source_location":"a.rs:1:2"}"#)
		.expect("a node");
	assert_eq!(node.props.source.as_deref(), Some("a.webp"));
	assert_eq!(node.source.as_deref(), Some("a.rs:1:2"));
}

#[test]
fn every_kind_has_the_code_both_sides_read() {
	for (code, kind) in wire::KINDS.into_iter().enumerate() {
		let code = i32::try_from(code).expect("a small code");
		assert_eq!(kind_code(kind), code, "the guest's code for {kind}");
		assert_eq!(wire::kind(code), Some(kind), "the host's kind for {code}");
	}

	// A match without a wildcard: a new kind does not compile until it has
	// a code.
	for kind in wire::KINDS {
		match kind {
			NativeKind::View
			| NativeKind::Text
			| NativeKind::TextRun
			| NativeKind::Image
			| NativeKind::ScrollView
			| NativeKind::TextInput
			| NativeKind::TextArea
			| NativeKind::Button
			| NativeKind::Switch
			| NativeKind::Checkbox
			| NativeKind::Radio
			| NativeKind::Slider
			| NativeKind::LinearProgressIndicator
			| NativeKind::ActivityIndicator
			| NativeKind::PasswordInput
			| NativeKind::Pressable
			| NativeKind::Vector
			| NativeKind::Rive
			| NativeKind::Scene3d
			| NativeKind::Canvas
			| NativeKind::Video
			| NativeKind::Camera
			| NativeKind::Map
			| NativeKind::LivePhoto
			| NativeKind::Modal
			| NativeKind::Popover
			| NativeKind::CanvistEditor
			| NativeKind::Form
			| NativeKind::HiddenInput
			| NativeKind::Select
			| NativeKind::NumberInput
			| NativeKind::FileInput
			| NativeKind::ColorPicker
			| NativeKind::RichText => {}
			NativeKind::Custom(name) => panic!("custom widget `{name}` has a code"),
		}
	}

	assert_eq!(wire::kind(-1), None);
	assert_eq!(wire::kind(wire::KINDS.len() as i32), None);
	assert_eq!(wire::kind_code(NativeKind::Custom("chart")), None);
}

#[test]
fn numbers_in_buffered_positions_read_back() {
	// What failed on the Seeker: the numbers of a vector's view box.
	let json = br#"{"drawing":{"view_box":{"min_x":0.0,"min_y":0.0,"width":100.0,"height":100.0},"scaling":"stretch","paths":[{"data":"M 108 5 C 55 2 2 20 -6 52","stroke":{"color":3924087854,"width":1.0,"cap":"butt","join":"miter"}}]},"aria":{"aria_hidden":true},"class":"absolute inset-0 transition-opacity"}"#;
	let node = WireNode::from_json(json).expect("the Seeker's vector");
	let drawing = node.props.drawing.clone().expect("a drawing");
	assert_eq!(
		drawing.paths()[0].stroke_style().map(Stroke::paint),
		Some(Paint::Color(Color(3_924_087_854)))
	);
	assert_eq!(node.class, "absolute inset-0 transition-opacity");
}

#[test]
fn a_host_that_offers_packed_styles_reads_them_packed() {
	use leptoskit_yoga::Dimension;
	use leptoskit_yoga::PositionType;

	let style = leptoskit_yoga::Style {
		position: PositionType::Absolute,
		height: Dimension::Points(72.0),
		inset: leptoskit_yoga::Rect {
			top: Dimension::Points(144.0),
			..leptoskit_yoga::Rect::default()
		},
		..leptoskit_yoga::Style::default()
	};
	let grid = leptoskit_yoga::Style {
		grid: Some(Box::default()),
		..style.clone()
	};
	let labelled = NativeProps {
		rare: crate::props::RareProps {
			font_family: Some(crate::FontFamily::Declared(2)),
			..crate::props::RareProps::default()
		}
		.into(),
		..NativeProps::default()
	};
	let plain = encode(&NativeProps::default(), &style, "row");

	// Features this version does not know are ignored.
	wire::offer_features(wire::READ_FEATURES | 1 << 40);
	let packed = encode(&NativeProps::default(), &style, "row");
	let packed_with_tail = encode(&labelled, &style, "row");
	let with_grid = encode(&NativeProps::default(), &grid, "row");
	wire::offer_features(0);
	let withdrawn = encode(&NativeProps::default(), &style, "row");

	assert!(
		!packed.contains(&b'{'),
		"a packed style leaves no JSON tail behind"
	);
	assert!(packed.len() < plain.len());
	assert_eq!(
		withdrawn, plain,
		"without the offer the style is JSON again"
	);

	for (label, bytes, props, expected) in [
		("plain", &plain, &NativeProps::default(), &style),
		("packed", &packed, &NativeProps::default(), &style),
		(
			"packed with a JSON tail",
			&packed_with_tail,
			&labelled,
			&style,
		),
		(
			"grid, which has no packed form",
			&with_grid,
			&NativeProps::default(),
			&grid,
		),
	] {
		let node = WireNode::from_wire(bytes)
			.unwrap_or_else(|error| panic!("the host can't read {label}: {error}"));
		assert_eq!(
			node.style, *expected,
			"the style changed on the way ({label})"
		);
		assert_eq!(
			node.props.font_family, props.font_family,
			"the tail changed on the way ({label})"
		);
		assert_eq!(node.class, "row");
	}
}

#[test]
fn a_host_that_offers_packed_aria_reads_it_packed() {
	let mut row = NativeProps::text("Row 12");
	row.aria = Some(Box::new(Aria {
		role: Some(Role::ListItem),
		pos_in_set: Some(13),
		set_size: Some(10_000),
		..Aria::default()
	}));
	let every = NativeProps {
		rare: crate::props::RareProps {
			aria: every_prop().rare.into_props().aria,
			..crate::props::RareProps::default()
		}
		.into(),
		..NativeProps::default()
	};
	let style = leptoskit_yoga::Style::default();

	wire::offer_features(wire::READ_FEATURES);
	let packed_row = encode(&row, &style, "row");
	let packed_every = encode(&every, &style, "");
	wire::offer_features(wire::WIRE_PACKED_STYLE);
	let withdrawn = encode(&row, &style, "row");
	wire::offer_features(0);
	let plain = encode(&row, &style, "row");

	assert_eq!(packed_row[0], wire::BINARY_MAGIC_EXTENDED);
	assert!(
		!packed_row.contains(&b'{'),
		"packed ARIA leaves a row no JSON tail"
	);
	assert!(packed_row.len() < plain.len());
	assert_eq!(withdrawn, plain, "without the offer ARIA is JSON again");
	assert_eq!(plain[0], wire::BINARY_MAGIC);

	for (label, bytes, props) in [
		("packed row", &packed_row, &row),
		("packed, every field", &packed_every, &every),
		("plain row", &plain, &row),
	] {
		let node = WireNode::from_wire(bytes)
			.unwrap_or_else(|error| panic!("the host can't read {label}: {error}"));
		assert_eq!(node.props, *props, "the props changed on the way ({label})");
	}

	// A field the second presence word does not define is refused, and so is
	// packed ARIA cut short.
	let mut unknown = packed_row.clone();
	// The row ends with the second word, the ARIA mask, the role, and two
	// numbers.
	let word = unknown.len() - (4 + 4 + 4 + Role::ListItem.wire_name().len() + 4 + 4);
	unknown[word] |= 1 << 1;
	assert!(WireNode::from_wire(&unknown).is_err());
	assert!(WireNode::from_wire(&packed_every[..packed_every.len() - 1]).is_err());
}
