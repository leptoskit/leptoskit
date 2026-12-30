//! Widget kinds, properties, and events shared by every platform backend.
//!
//! The kinds are the native widget vocabulary: each maps to a real platform
//! widget (`UIView`/`UITextView` on iOS, an Android view, an `NSView` on macOS,
//! and so on), never to a web view.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use leptoskit_yoga::Direction;
use leptoskit_yoga::Size;

use crate::aria::Aria;
use crate::controls::Progress;
use crate::controls::RadioGroup;
use crate::controls::SliderState;
use crate::vector::Drawing;

/// The kind of native widget an element renders as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NativeKind {
	/// A plain container view.
	View,
	/// A text label; its content comes from the `text` prop.
	Text,
	/// An unstyled run of text inside a `Text` parent.
	TextRun,
	/// An image; its source comes from the `source` prop.
	Image,
	/// A scrollable container.
	ScrollView,
	/// A single-line editable field.
	TextInput,
	/// A pressable control.
	Button,
	/// A controlled on/off switch.
	Switch,
	/// A controlled boolean checkbox.
	Checkbox,
	/// A controlled radio option in an explicit group.
	Radio,
	/// A controlled numeric slider.
	Slider,
	/// A horizontal determinate or indeterminate progress bar.
	LinearProgressIndicator,
	/// An animated loading spinner.
	ActivityIndicator,
	/// A secure single-line editable field.
	PasswordInput,
	/// An accessible activation control containing decorative child widgets.
	Pressable,
	/// Filled and stroked vector paths; the drawing comes from the `drawing`
	/// prop.
	Vector,
	/// A native host-owned Rive player, displayed as an accessible image.
	Rive,
	/// A host-owned 3D scene drawn on the GPU, displayed as an accessible
	/// image; the scene comes from the `scene3d` prop.
	Scene3d,
	/// A host-owned video player surface; the player comes from the `video`
	/// prop.
	Video,
	/// A host-owned camera preview surface; the session comes from the
	/// `camera` prop.
	Camera,
	/// A host-owned map surface; the session comes from the `map` prop.
	Map,
	/// A host-owned Live Photo surface; the session comes from the `live_photo`
	/// prop.
	LivePhoto,
	/// A multi-line editable field, where Enter adds a new line.
	TextArea,
	/// Content above the screen that blocks it until dismissed; see
	/// [`Modal`](crate::components::Modal).
	Modal,
	/// Content above the screen that hangs from another element; see
	/// [`Popover`](crate::components::Popover).
	Popover,
	/// A host-owned canvist text editor surface; the editor comes from the
	/// `canvist_editor` prop.
	CanvistEditor,
	/// A form container that groups named controls and coordinates submission
	/// (`<form>` on web, submit-coordinating container on native).
	Form,
	/// A non-visual named form field (`<input type="hidden">` on web, hidden
	/// zero-size entry on native).
	HiddenInput,
	/// A controlled dropdown/picker selection control (`<select>` on web,
	/// native dropdown/picker on desktop, mobile, and terminal).
	Select,
	/// A numeric form input (`<input type="number">` on web, numeric text/stepper
	/// field on native and terminal).
	NumberInput,
	/// A file selection control (`<input type="file">` on web, document picker
	/// trigger on native and terminal).
	FileInput,
	/// A color selection control (`<input type="color">` on web, color picker on
	/// native and terminal).
	ColorPicker,
	/// A sanitized rich-text HTML fragment (`<div data-lk-rich-text>` on web,
	/// plain-text fallback on native and terminal).
	RichText,
	/// A host-owned 2D GPU canvas surface drawn with `leptoskit_canvas`,
	/// displayed as an accessible image; the canvas comes from the `canvas`
	/// prop.
	Canvas,
	/// A platform-defined widget referenced by registered name.
	Custom(&'static str),
}

#[cfg(feature = "serde")]
impl serde::Serialize for NativeKind {
	fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
	where
		S: serde::Serializer,
	{
		serializer.serialize_str(self.wire_name())
	}
}

impl NativeKind {
	/// Whether a person types text into the kind: `TextInput`,
	/// `PasswordInput`, `NumberInput`, and `TextArea`.
	#[must_use]
	pub const fn is_text_field(self) -> bool {
		matches!(
			self,
			Self::TextInput | Self::PasswordInput | Self::NumberInput | Self::TextArea
		)
	}

	/// The wire name of the kind, for serialization and tooling.
	pub fn wire_name(self) -> &'static str {
		match self {
			Self::View => "view",
			Self::Text => "text",
			Self::TextRun => "text_run",
			Self::Image => "image",
			Self::Rive => "rive",
			Self::ScrollView => "scroll_view",
			Self::TextInput => "text_input",
			Self::Button => "button",
			Self::Switch => "switch",
			Self::Checkbox => "checkbox",
			Self::Radio => "radio",
			Self::Slider => "slider",
			Self::LinearProgressIndicator => "linear_progress_indicator",
			Self::ActivityIndicator => "activity_indicator",
			Self::PasswordInput => "password_input",
			Self::Pressable => "pressable",
			Self::Vector => "vector",
			Self::Scene3d => "scene3d",
			Self::Canvas => "canvas",
			Self::Video => "video",
			Self::Camera => "camera",
			Self::Map => "map",
			Self::LivePhoto => "live_photo",
			Self::TextArea => "text_area",
			Self::Modal => "modal",
			Self::Popover => "popover",
			Self::CanvistEditor => "canvist_editor",
			Self::Form => "form",
			Self::HiddenInput => "hidden_input",
			Self::Select => "select",
			Self::NumberInput => "number_input",
			Self::FileInput => "file_input",
			Self::ColorPicker => "color_picker",
			Self::RichText => "rich_text",
			Self::Custom(name) => name,
		}
	}
}

#[cfg(feature = "serde")]
impl<'de> serde::Deserialize<'de> for NativeKind {
	fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
	where
		D: serde::Deserializer<'de>,
	{
		deserializer.deserialize_any(NativeKindVisitor)
	}
}

#[cfg(feature = "serde")]
struct NativeKindVisitor;

#[cfg(feature = "serde")]
impl<'de> serde::de::Visitor<'de> for NativeKindVisitor {
	type Value = NativeKind;

	fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str("a wire name, legacy kind name, or custom widget name")
	}

	fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
	where
		E: serde::de::Error,
	{
		match value {
			"view" | "View" => Ok(NativeKind::View),
			"text" | "Text" => Ok(NativeKind::Text),
			"text_run" | "TextRun" => Ok(NativeKind::TextRun),
			"image" | "Image" => Ok(NativeKind::Image),
			"rive" | "Rive" => Ok(NativeKind::Rive),
			"scene3d" | "Scene3d" => Ok(NativeKind::Scene3d),
			"canvas" | "Canvas" => Ok(NativeKind::Canvas),
			"video" | "Video" => Ok(NativeKind::Video),
			"camera" | "Camera" => Ok(NativeKind::Camera),
			"map" | "Map" => Ok(NativeKind::Map),
			"live_photo" | "LivePhoto" => Ok(NativeKind::LivePhoto),
			"scroll_view" | "ScrollView" => Ok(NativeKind::ScrollView),
			"text_input" | "TextInput" => Ok(NativeKind::TextInput),
			"text_area" | "TextArea" => Ok(NativeKind::TextArea),
			"modal" | "Modal" => Ok(NativeKind::Modal),
			"popover" | "Popover" => Ok(NativeKind::Popover),
			"canvist_editor" | "CanvistEditor" => Ok(NativeKind::CanvistEditor),
			"form" | "Form" => Ok(NativeKind::Form),
			"hidden_input" | "HiddenInput" => Ok(NativeKind::HiddenInput),
			"select" | "Select" => Ok(NativeKind::Select),
			"number_input" | "NumberInput" => Ok(NativeKind::NumberInput),
			"file_input" | "FileInput" => Ok(NativeKind::FileInput),
			"color_picker" | "ColorPicker" => Ok(NativeKind::ColorPicker),
			"rich_text" | "RichText" => Ok(NativeKind::RichText),
			"button" | "Button" => Ok(NativeKind::Button),
			"switch" | "Switch" => Ok(NativeKind::Switch),
			"checkbox" | "Checkbox" => Ok(NativeKind::Checkbox),
			"radio" | "Radio" => Ok(NativeKind::Radio),
			"slider" | "Slider" => Ok(NativeKind::Slider),
			"linear_progress_indicator" | "LinearProgressIndicator" => {
				Ok(NativeKind::LinearProgressIndicator)
			}
			"activity_indicator" | "ActivityIndicator" => Ok(NativeKind::ActivityIndicator),
			"password_input" | "PasswordInput" => Ok(NativeKind::PasswordInput),
			"pressable" | "Pressable" => Ok(NativeKind::Pressable),
			"vector" | "Vector" => Ok(NativeKind::Vector),

			other => Ok(NativeKind::Custom(Box::leak(
				other.to_owned().into_boxed_str(),
			))),
		}
	}

	fn visit_map<M>(self, mut map: M) -> Result<Self::Value, M::Error>
	where
		M: serde::de::MapAccess<'de>,
	{
		let Some((key, name)) = map.next_entry::<String, String>()? else {
			return Err(serde::de::Error::custom("empty legacy custom kind"));
		};

		if key != "Custom" || map.next_entry::<String, serde::de::IgnoredAny>()?.is_some() {
			return Err(serde::de::Error::custom(
				"expected a single legacy Custom kind",
			));
		}

		Ok(NativeKind::Custom(Box::leak(name.into_boxed_str())))
	}
}

impl fmt::Display for NativeKind {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(self.wire_name())
	}
}

/// An 8-bit-per-channel RGBA color.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Color(pub u32);

impl Color {
	const CHANNEL_BITS: u32 = 8;
	const GREEN_SHIFT: u32 = Self::CHANNEL_BITS * 2;
	const HEX_RADIX: u32 = 16;
	const RED_SHIFT: u32 = Self::CHANNEL_BITS * 3;
	const RGBA_HEX_DIGITS: usize = 8;
	const RGB_HEX_DIGITS: usize = 6;

	/// Builds a color from red, green, blue, and alpha bytes.
	pub const fn rgba(red: u8, green: u8, blue: u8, alpha: u8) -> Self {
		Self(
			((red as u32) << Self::RED_SHIFT)
				| ((green as u32) << Self::GREEN_SHIFT)
				| ((blue as u32) << Self::CHANNEL_BITS)
				| (alpha as u32),
		)
	}

	/// Parses a `#rrggbb` or `#rrggbbaa` hex string.
	#[must_use]
	pub fn hex(value: &str) -> Option<Self> {
		let digits = value.strip_prefix('#')?;

		match digits.len() {
			Self::RGB_HEX_DIGITS => {
				let packed = u32::from_str_radix(digits, Self::HEX_RADIX).ok()?;
				Some(Self((packed << Self::CHANNEL_BITS) | 0xff))
			}
			Self::RGBA_HEX_DIGITS => u32::from_str_radix(digits, Self::HEX_RADIX).ok().map(Self),
			_ => None,
		}
	}

	/// The red channel.
	#[must_use]
	pub fn red(self) -> u8 {
		(self.0 >> Self::RED_SHIFT) as u8
	}

	/// The green channel.
	#[must_use]
	pub fn green(self) -> u8 {
		(self.0 >> Self::GREEN_SHIFT) as u8
	}

	/// The blue channel.
	#[must_use]
	pub fn blue(self) -> u8 {
		(self.0 >> Self::CHANNEL_BITS) as u8
	}

	/// The alpha channel.
	#[must_use]
	pub fn alpha(self) -> u8 {
		self.0 as u8
	}
}

/// A platform-neutral property value.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum PropValue {
	/// A string.
	Str(String),
	/// A number.
	Number(f64),
	/// A boolean.
	Bool(bool),
	/// A color.
	Color(Color),
}

impl From<&str> for PropValue {
	fn from(value: &str) -> Self {
		Self::Str(value.to_owned())
	}
}

impl From<String> for PropValue {
	fn from(value: String) -> Self {
		Self::Str(value)
	}
}

impl From<f64> for PropValue {
	fn from(value: f64) -> Self {
		Self::Number(value)
	}
}

impl From<bool> for PropValue {
	fn from(value: bool) -> Self {
		Self::Bool(value)
	}
}

impl From<Color> for PropValue {
	fn from(value: Color) -> Self {
		Self::Color(value)
	}
}

/// The common properties every backend understands.
///
/// Layout lives in the yoga [`Style`](leptoskit_yoga::Style); these are the
/// widget's own values. Anything platform-specific rides in `extra`.
#[derive(Clone, PartialEq, Default)]
#[cfg_attr(
	feature = "serde",
	derive(serde::Serialize, serde::Deserialize),
	serde(default)
)]
pub struct NativeProps {
	/// The text content of `Text`, `TextRun`, `TextInput`, and `Button`.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub text: Option<String>,
	/// The foreground color.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub color: Option<Color>,
	/// The background color.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub background: Option<Color>,
	/// Whether the widget accepts interaction.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub enabled: Option<bool>,
	/// The radius of the widget's rounded corners, in layout units.
	///
	/// Content is clipped to the rounded shape, so an image inside a rounded
	/// view gets rounded corners too.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub corner_radius: Option<f32>,
	/// Whether the widget and its descendants are hidden. Unset means visible.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub hidden: Option<bool>,
	/// Whether content is clipped to the widget's bounds. Rounded corners
	/// also clip content, even when this is unset or `false`.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub clip: Option<bool>,
	/// The font size of `Text`, `TextInput`, and `Button`, in layout units.
	///
	/// Unset means [`TextStyle::DEFAULT_FONT_SIZE`].
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub font_size: Option<f32>,
	/// The font weight of `Text`, `TextInput`, and `Button`.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub font_weight: Option<FontWeight>,
	/// Whether text draws in the font's italic style. Unset means upright.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub italic: Option<bool>,
	/// The horizontal alignment of text within the widget.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub text_align: Option<TextAlign>,
	/// The resolved writing direction for native text. The renderer derives
	/// this from the element's layout direction before committing props.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub direction: Option<Direction>,
	/// The props few widgets set: image sources, IDs, accessibility, borders,
	/// opacity, line height, declared font families, media sessions, text input
	/// options, controls, drawings, motion, requests, overlays, and `extra`.
	/// They are kept behind one pointer that stays unset until one is set, so
	/// the common widget stays small and cheap to compare, copy, and drop.
	/// [`NativeProps`] reaches each by its own name, as `props.checked`,
	/// through `Deref`.
	#[cfg_attr(feature = "serde", serde(flatten))]
	pub rare: Rare,
}

/// Where the caret goes in a text field the app writes `new` into while
/// someone types in it: before the same text as it was, or as far along as
/// the new text reaches.
///
/// A field that picks a suggestion puts its caret behind it, and one that
/// groups the digits of a number keeps it at the digit being typed. The
/// texts are slices of the units the platform counts its caret in.
#[must_use]
pub fn caret_in_new_text<T: PartialEq>(old: &[T], caret: usize, new: &[T]) -> usize {
	let caret = caret.min(old.len());
	let after = &old[caret..];

	if new.ends_with(after) {
		new.len() - after.len()
	} else {
		caret.min(new.len())
	}
}

/// The props few widgets set, which [`NativeProps`] keeps in [`Rare`] and
/// reaches by name through `Deref`: `props.checked` reads
/// `props.rare.checked`.
#[derive(Debug, Clone, PartialEq, Default)]
#[cfg_attr(
	feature = "serde",
	derive(serde::Serialize, serde::Deserialize),
	serde(default)
)]
pub struct RareProps {
	/// The image or content source URI.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub source: Option<String>,
	/// An accessibility label read by screen readers; the accessible name
	/// when visible text does not name the widget.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub accessibility_label: Option<String>,
	/// The ARIA properties beyond the name: roles, states, values, live
	/// region, and relationships. Serialized as one nested `aria` object and
	/// omitted entirely while unset, so traffic without accessibility stays
	/// byte-for-byte what it was. Boxed, because the recursive tree passes
	/// keep whole elements on their stacks and a deep tree must render inside
	/// a default thread stack.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub aria: Option<Box<Aria>>,
	/// A stable identifier unique within the tree, for ARIA relationships and
	/// the DOM `id` attribute.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub id: Option<String>,
	/// The width of the border stroke drawn inside the widget's bounds.
	///
	/// This is purely visual: the layout border lives in the yoga
	/// [`Style`](leptoskit_yoga::Style) and is set separately when the stroke
	/// should take space.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub border_width: Option<f32>,
	/// The color of the border stroke.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub border_color: Option<Color>,
	/// The widget's opacity, from `0.0` (transparent) to `1.0` (opaque),
	/// applied to the widget and everything inside it.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub opacity: Option<f32>,
	/// The height of each line of a `Text` or `Button` label. Unset keeps
	/// the font's own line height. Native text fields keep their platform's
	/// single-line height.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub line_height: Option<LineHeight>,
	/// The family text draws in, set by the `font-*` family utilities and
	/// inherited like the other font properties. Unset means the system
	/// font.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub font_family: Option<FontFamily>,
	/// Rive content and controlled input updates. Rendering stays in the host.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub rive: Option<Box<leptoskit_rive::Playback>>,
	/// The scene a `Scene3d` shows, by its id. The host owns the scene; the
	/// guest changes it with ops, never through props.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub scene3d: Option<u32>,
	/// The 2D GPU canvas a `Canvas` shows, by its id. The host owns the canvas;
	/// the guest changes it with `LK2D` ops, never through props.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub canvas: Option<u32>,
	/// The player a `Video` shows, by its id. The host owns the player; the
	/// guest changes it through the `video` plugin, never through props.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub video: Option<u32>,
	/// The session a `Camera` shows, by its id. The host owns the session; the
	/// guest changes it through the `camera` plugin, never through props.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub camera: Option<u32>,
	/// The session a `Map` shows, by its id. The host owns the session; the
	/// guest changes it through the `maps` plugin, never through props.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub map: Option<u32>,
	/// The session a `LivePhoto` shows, by its id. The host owns the session;
	/// the guest changes it through the `live-photo` plugin, never through
	/// props.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub live_photo: Option<u32>,
	/// The editor a `CanvistEditor` shows, by its id. The app owns the editor
	/// through its state handle; the element only says where it shows, and the
	/// document never travels through props.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub canvist_editor: Option<u32>,
	/// The placeholder for `TextInput`.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub placeholder: Option<String>,
	/// What a browser may suggest for `TextInput`, as HTML's `autocomplete`,
	/// such as `email`, or `username webauthn`, which offers saved
	/// passkeys. Native platforms read the account and password tokens
	/// through [`text_content`](NativeProps::text_content).
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub autocomplete: Option<String>,
	/// Which keyboard a `TextInput` asks its platform for, set by
	/// [`Element::keyboard`](crate::Element::keyboard). Platforms without a
	/// shaped keyboard leave the field as it is.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub keyboard: Option<Keyboard>,
	/// Whether a `TextInput` refuses edits but stays selectable and
	/// copyable, set by [`Element::read_only`](crate::Element::read_only).
	/// Also announced as `aria-readonly`.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub read_only: Option<bool>,
	/// The longest value a `TextInput` accepts, in characters, set by
	/// [`Element::max_length`](crate::Element::max_length). Typing past it
	/// inserts nothing, the way HTML's `maxlength` behaves.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub max_length: Option<usize>,
	/// How typing is capitalized in a `TextInput`, set by
	/// [`Element::capitalize`](crate::Element::capitalize). The platforms'
	/// keyboards apply it; text the app sets is never rewritten.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub capitalize: Option<Capitalize>,
	/// The material a view shows behind its content, set by
	/// [`Element::backdrop`](crate::Element::backdrop): what is behind the
	/// view, blurred and brightened, or the platform's own glass.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub backdrop: Option<Backdrop>,
	/// Whether a `TextInput` corrects spelling while typing, set by
	/// [`Element::autocorrect`](crate::Element::autocorrect). `Some(false)`
	/// turns off suggestions and spelling marks; unset or `Some(true)` keeps
	/// the platform's default.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub autocorrect: Option<bool>,
	/// What a `TextInput`'s return key is named, set by
	/// [`Element::submit_label`](crate::Element::submit_label).
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub submit_label: Option<SubmitLabel>,
	/// The current value of `TextInput`.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub value: Option<String>,
	/// The controlled selected state of a switch, checkbox, or radio.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub checked: Option<bool>,
	/// The explicit group of a radio option.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub radio_group: Option<RadioGroup>,
	/// The validated controlled slider configuration.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub slider: Option<SliderState>,
	/// The completion state of a progress bar.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub progress: Option<Progress>,
	/// Whether an activity indicator should animate while visible.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub running: Option<bool>,
	/// The paths a `Vector` draws. A drawing is one shared pointer, so
	/// cloning and diffing props never copies its paths.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub drawing: Option<Drawing>,
	/// Per-edge border widths, set by the edge utilities (`border-l-2`,
	/// `border-t`, …). Unset means every edge uses
	/// [`border_width`](NativeProps::border_width); read both through
	/// [`border_edges`](NativeProps::border_edges).
	///
	/// Backends without per-edge strokes leave a per-edge border undrawn
	/// rather than boxing the whole widget.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub border_widths: Option<BorderWidths>,
	/// The space between a text widget's edges and its text: the padding and
	/// borders of the element's own layout style, in layout units.
	///
	/// [`NativeSurface`](crate::NativeSurface) sets it on labels and text
	/// fields as it resolves them, since a backend is given only the border
	/// box. Setting it on an element has no effect. Percentage padding still
	/// takes its space in layout but is left out here.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub content_insets: Option<leptoskit_yoga::Rect<f32>>,
	/// Per-corner border radii (`rounded-t-*`, `rounded-tl-*`, …). Unset means
	/// every corner uses [`corner_radius`](NativeProps::corner_radius).
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub corner_radii: Option<CornerRadii>,
	/// Drop shadow rendered behind the widget (`shadow-*`).
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub box_shadow: Option<BoxShadow>,
	/// Stacking order (`z-*`).
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub z_index: Option<i32>,
	/// Scoped CSS custom property overrides attached by [`ThemeScope`](crate::ThemeScope).
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub theme_vars: Option<BTreeMap<String, String>>,
	/// Moves, scales, and rotates the widget's drawing around its center,
	/// without changing its layout. Platforms apply it on their compositor.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub transform: Option<crate::Transform>,
	/// How the widget animates: transitions between property values,
	/// keyframes, entering and exiting, and layout changes. The platform
	/// runs every animation itself, so the guest does no work per frame.
	/// Boxed, like [`aria`](NativeProps::aria), so widgets without animation
	/// stay small.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub animation: Option<Box<crate::Animation>>,
	/// Styled runs of a `Text`, in reading order, set by
	/// [`Element::spans`](crate::Element::spans).
	///
	/// [`text`](NativeProps::text) always holds the runs joined together, so
	/// measurement, accessibility, and backends that draw one style per label
	/// see the same characters the styled runs paint.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub spans: Option<Vec<TextSpan>>,
	/// Whether the widget should hold keyboard focus, set by
	/// [`Element::focused`](crate::Element::focused). While this is `true`,
	/// a backend that owns focus moves it here after each commit, the way a
	/// controlled value overrides what the user typed.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub focused: Option<bool>,
	/// The serial of the latest one-shot focus request this widget holds,
	/// set by [`Element::focus_on`](crate::Element::focus_on) from a
	/// [`FocusRequest`](crate::FocusRequest). Serials grow with every
	/// request in the process. [`NativeSurface`](crate::NativeSurface) sends
	/// a serial to its backend only with the commit that first carries it,
	/// so a backend moves focus to
	/// [`MutationList::focus_target`](crate::MutationList::focus_target)
	/// after each batch and leaves focus alone otherwise.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub focus_request: Option<u64>,
	/// The latest one-shot request to scroll this widget into view, set by
	/// [`Element::reveal_on`](crate::Element::reveal_on) from a
	/// [`Reveal`](crate::Reveal). [`NativeSurface`](crate::NativeSurface)
	/// answers it itself, by giving the scroll view that holds the widget a
	/// [`scroll_offset`](Self::scroll_offset), and never sends it to a
	/// backend. The web renderer hands it to the browser.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub reveal: Option<crate::RevealRequest>,
	/// Where a scroll view's content is scrolled to, set by
	/// [`Element::scroll_offset`](crate::Element::scroll_offset). A backend
	/// scrolls there when the value changes, and leaves the person's own
	/// scrolling alone while it stays the same.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub scroll_offset: Option<ScrollOffset>,
	/// Whether a `Modal` or `Popover` is showing, and where; see
	/// [`Overlay`](crate::Overlay).
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub overlay: Option<crate::Overlay>,
	/// How the element moves, set by
	/// [`Element::motion`](crate::Element::motion),
	/// [`Element::timeline`](crate::Element::timeline), and
	/// [`Element::stagger`](crate::Element::stagger). Motion is a web feature
	/// today: native hosts show the resting pose, so it is never serialized
	/// for them. Boxed, as [`aria`](NativeProps::aria) is, so trees without
	/// motion stay small.
	#[cfg_attr(feature = "serde", serde(skip))]
	pub motion: Option<Box<crate::motion::MotionProps>>,
	/// The app's light or dark choice, which overrides the device's for the
	/// whole surface. Only the root's counts:
	/// [`appearance::set`](crate::appearance::set) puts it there in a native
	/// guest, and [`NativeSurface`](crate::NativeSurface) reads it on each
	/// commit. Unset leaves the surface's appearance as it was.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub appearance: Option<crate::Appearance>,
	/// The choices offered by a `Select` control, in display order.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub select_options: Option<Vec<SelectOption>>,
	/// A short hint a desktop window shows while the pointer rests over the
	/// widget, set by [`Element::tooltip`](crate::Element::tooltip).
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub tooltip: Option<String>,
	/// Why the backend reports the pointer entering and leaving this widget.
	/// Unset, it reports nothing: see [`HoverTracking`].
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub tracks_hover: Option<HoverTracking>,
	/// Whether the backend reports a secondary click on this widget as
	/// [`NativeEvent::ContextMenu`], set by
	/// [`Element::on_context_menu`](crate::Element::on_context_menu).
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub tracks_context_menu: Option<bool>,
	/// Platform-specific properties, keyed by name.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "BTreeMap::is_empty"))]
	pub extra: BTreeMap<String, PropValue>,
}

/// Why a widget wants to know that the pointer rests over it.
///
/// Reports cost a crossing each, so a backend sends them only for widgets
/// that carry this.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(
	feature = "serde",
	derive(serde::Serialize, serde::Deserialize),
	serde(rename_all = "snake_case")
)]
pub enum HoverTracking {
	/// Its classes use `hover:`. The surface restyles it, and the app is not
	/// told.
	Style,
	/// The app handles [`Element::on_hover`](crate::Element::on_hover), and
	/// the surface restyles it too when its classes use `hover:`.
	Handler,
}

/// One choice in a [`Select`](crate::components::Select) control.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct SelectOption {
	/// The submitted / controlled option value.
	pub value: String,
	/// The visible human-readable label.
	pub label: String,
	/// Optional `<optgroup label="...">` / section heading name.
	#[cfg_attr(
		feature = "serde",
		serde(default, skip_serializing_if = "Option::is_none")
	)]
	pub group: Option<String>,
	/// Whether this option cannot be chosen.
	#[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "is_false"))]
	pub disabled: bool,
}

#[cfg(feature = "serde")]
#[expect(
	clippy::trivially_copy_pass_by_ref,
	reason = "serde skip_serializing_if requires a shared reference"
)]
const fn is_false(value: &bool) -> bool {
	!*value
}

impl SelectOption {
	/// Builds an enabled, ungrouped option with `value` and visible `label`.
	#[must_use]
	pub fn new(value: impl Into<String>, label: impl Into<String>) -> Self {
		Self {
			value: value.into(),
			label: label.into(),
			group: None,
			disabled: false,
		}
	}

	/// Places this option under an `<optgroup>` / section named `group`.
	#[must_use]
	pub fn group(mut self, group: impl Into<String>) -> Self {
		let group = group.into();
		self.group = (!group.is_empty()).then_some(group);
		self
	}

	/// Marks this option as disabled.
	#[must_use]
	pub const fn disabled(mut self, disabled: bool) -> Self {
		self.disabled = disabled;
		self
	}
}

impl RareProps {
	/// Every rare prop unset.
	pub const EMPTY: Self = Self {
		source: None,
		accessibility_label: None,
		aria: None,
		id: None,
		border_width: None,
		border_color: None,
		opacity: None,
		line_height: None,
		font_family: None,
		rive: None,
		scene3d: None,
		canvas: None,
		video: None,
		camera: None,
		map: None,
		live_photo: None,
		canvist_editor: None,
		placeholder: None,
		autocomplete: None,
		keyboard: None,
		read_only: None,
		max_length: None,
		capitalize: None,
		backdrop: None,
		autocorrect: None,
		submit_label: None,
		value: None,
		checked: None,
		radio_group: None,
		slider: None,
		progress: None,
		running: None,
		drawing: None,
		border_widths: None,
		content_insets: None,
		corner_radii: None,
		box_shadow: None,
		z_index: None,
		theme_vars: None,
		transform: None,
		animation: None,
		spans: None,
		focused: None,
		focus_request: None,
		reveal: None,
		scroll_offset: None,
		overlay: None,
		motion: None,
		appearance: None,
		select_options: None,
		tooltip: None,
		tracks_hover: None,
		tracks_context_menu: None,
		extra: BTreeMap::new(),
	};
}

/// The shared all-unset rare props, so an unset [`Rare`] needs no
/// allocation to read.
static EMPTY_RARE: RareProps = RareProps::EMPTY;

/// Where [`NativeProps`] keeps its [`RareProps`]: unset, allocating nothing,
/// until one is set. An unset slot and one holding only unset props are
/// equal.
#[derive(Clone, Default)]
pub struct Rare(Option<Box<RareProps>>);

impl Rare {
	/// The rare props, all unset when none was ever set.
	#[must_use]
	pub fn get(&self) -> &RareProps {
		self.0.as_deref().unwrap_or(&EMPTY_RARE)
	}

	/// The rare props to change, allocated on first use.
	pub fn get_mut(&mut self) -> &mut RareProps {
		self.0.get_or_insert_with(Box::default)
	}

	/// The rare props, only when some were set: code that reads several
	/// of them checks once for widgets that set none.
	#[must_use]
	pub fn get_if_set(&self) -> Option<&RareProps> {
		self.0.as_deref()
	}

	/// The rare props to change, only when some were set: changes that
	/// clear props have nothing to clear in an unset slot.
	pub fn get_mut_if_set(&mut self) -> Option<&mut RareProps> {
		self.0.as_deref_mut()
	}

	/// The rare props, taken out of their box: what code that owns the
	/// props reads once it has read everything else.
	#[must_use]
	pub fn into_props(self) -> RareProps {
		self.0.map(|props| *props).unwrap_or_default()
	}

	/// Whether no rare prop was ever set here. A set slot may still hold
	/// only unset props.
	#[must_use]
	pub fn is_unset(&self) -> bool {
		self.0.is_none()
	}
}

impl From<RareProps> for Rare {
	/// Keeps `props`, or nothing when every prop is unset.
	fn from(props: RareProps) -> Self {
		if props == RareProps::EMPTY {
			Self(None)
		} else {
			Self(Some(Box::new(props)))
		}
	}
}

impl PartialEq for Rare {
	fn eq(&self, other: &Self) -> bool {
		match (&self.0, &other.0) {
			(None, None) => true,
			_ => self.get() == other.get(),
		}
	}
}

impl fmt::Debug for NativeProps {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		let rare = self.rare.get();
		formatter
			.debug_struct("NativeProps")
			.field("text", &self.text)
			.field("source", &rare.source)
			.field("color", &self.color)
			.field("background", &self.background)
			.field("enabled", &self.enabled)
			.field("accessibility_label", &rare.accessibility_label)
			.field("aria", &rare.aria)
			.field("id", &rare.id)
			.field("corner_radius", &self.corner_radius)
			.field("border_width", &rare.border_width)
			.field("border_color", &rare.border_color)
			.field("opacity", &rare.opacity)
			.field("hidden", &self.hidden)
			.field("clip", &self.clip)
			.field("font_size", &self.font_size)
			.field("font_weight", &self.font_weight)
			.field("line_height", &rare.line_height)
			.field("italic", &self.italic)
			.field("font_family", &rare.font_family)
			.field("text_align", &self.text_align)
			.field("direction", &self.direction)
			.field("rare", &self.rare)
			.finish()
	}
}

impl fmt::Debug for Rare {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		let rare = self.get();
		formatter
			.debug_struct("RareProps")
			.field("rive", &rare.rive)
			.field("scene3d", &rare.scene3d)
			.field("canvas", &rare.canvas)
			.field("video", &rare.video)
			.field("camera", &rare.camera)
			.field("map", &rare.map)
			.field("live_photo", &rare.live_photo)
			.field("canvist_editor", &rare.canvist_editor)
			.field("placeholder", &rare.placeholder)
			.field("autocomplete", &rare.autocomplete)
			.field("keyboard", &rare.keyboard)
			.field("read_only", &rare.read_only)
			.field("max_length", &rare.max_length)
			.field("capitalize", &rare.capitalize)
			.field("backdrop", &rare.backdrop)
			.field("autocorrect", &rare.autocorrect)
			.field("submit_label", &rare.submit_label)
			.field("value", &rare.value)
			.field("checked", &rare.checked)
			.field("radio_group", &rare.radio_group)
			.field("slider", &rare.slider)
			.field("progress", &rare.progress)
			.field("running", &rare.running)
			.field("drawing", &rare.drawing)
			.field("border_widths", &rare.border_widths)
			.field("content_insets", &rare.content_insets)
			.field("corner_radii", &rare.corner_radii)
			.field("box_shadow", &rare.box_shadow)
			.field("z_index", &rare.z_index)
			.field("theme_vars", &rare.theme_vars)
			.field("transform", &rare.transform)
			.field("animation", &rare.animation)
			.field("spans", &rare.spans)
			.field("focused", &rare.focused)
			.field("focus_request", &rare.focus_request)
			.field("reveal", &rare.reveal)
			.field("scroll_offset", &rare.scroll_offset)
			.field("overlay", &rare.overlay)
			.field("motion", &rare.motion)
			.field("appearance", &rare.appearance)
			.field("select_options", &rare.select_options)
			.field("tooltip", &rare.tooltip)
			.field("tracks_hover", &rare.tracks_hover)
			.field("tracks_context_menu", &rare.tracks_context_menu)
			.field("extra", &rare.extra)
			.finish()
	}
}

#[cfg(feature = "serde")]
impl serde::Serialize for Rare {
	fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		self.get().serialize(serializer)
	}
}

#[cfg(feature = "serde")]
impl<'de> serde::Deserialize<'de> for Rare {
	fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
		RareProps::deserialize(deserializer).map(Self::from)
	}
}

impl std::ops::Deref for NativeProps {
	type Target = RareProps;

	fn deref(&self) -> &RareProps {
		self.rare.get()
	}
}

impl std::ops::DerefMut for NativeProps {
	/// Allocates the rare props on first use, so code that may only clear
	/// one should check [`Rare::get_mut_if_set`] first.
	fn deref_mut(&mut self) -> &mut RareProps {
		self.rare.get_mut()
	}
}

/// The shared all-unset ARIA group, so `None` needs no allocation. A static
/// rather than the const, because a group with collections cannot promote.
static EMPTY_ARIA: Aria = Aria::EMPTY;

/// Restricts navigation before a raw prop can reach an anchor attribute.
#[must_use]
pub fn is_safe_href(href: &str) -> bool {
	// Browsers remove leading controls and embedded tabs/newlines before
	// interpreting schemes. Reject them rather than validating a different URL.
	if href.is_empty()
		|| href.chars().any(|character| {
			character.is_control() || character.is_whitespace() || character == '\\'
		}) {
		return false;
	}

	// A scheme can only appear before the first path/query/fragment delimiter.
	// Keep the original encoding: percent-encoded colons are ordinary path
	// data.
	let prefix = href
		.split_once(['/', '?', '#'])
		.map_or(href, |(prefix, _)| prefix);
	let Some((scheme, _)) = prefix.split_once(':') else {
		return true;
	};

	["http", "https", "mailto", "tel", "sms"]
		.iter()
		.any(|allowed| scheme.eq_ignore_ascii_case(allowed))
}

/// Whether a file name can be suggested to a browser as it stands: one path
/// segment with no controls.
fn is_safe_file_name(name: &str) -> bool {
	!name.is_empty()
		&& name != "."
		&& name != ".."
		&& !name
			.chars()
			.any(|character| character.is_control() || matches!(character, '/' | '\\'))
}

/// When a control's drawn focus indicator shows, set with
/// [`Element::focus_indicator`](crate::Element::focus_indicator).
///
/// The indicator is a child of the control (or of the frame that holds a
/// text field) that the app draws itself, such as a hand-drawn outline in a
/// focus colour. It stands in for the ring the platform would draw, which
/// [`Element::draws_own_focus`](crate::Element::draws_own_focus) turns off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FocusIndicator {
	/// Whenever focus is inside the parent, however it got there. Text fields
	/// use this: a person typing needs to see where the text goes.
	WhileFocused,
	/// While focus is inside the parent and the platform would show a focus
	/// ring: after keyboard navigation, not after a mouse click. Buttons and
	/// other pressable controls use this, as CSS `:focus-visible` does.
	WhileFocusVisible,
}

impl FocusIndicator {
	/// The name stored in [`RareProps::extra`].
	const fn wire_name(self) -> &'static str {
		match self {
			Self::WhileFocused => "focused",
			Self::WhileFocusVisible => "focus_visible",
		}
	}
}

/// Where a link opens, set with [`Element::target`](crate::Element::target).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LinkTarget {
	/// In place of the page the link is on. This is what a link does when
	/// nothing is set.
	#[default]
	SameTab,
	/// In a new browser tab, leaving the page as it is (`target="_blank"`).
	NewTab,
	/// In the parent browsing context (`target="_parent"`).
	Parent,
	/// In the topmost browsing context (`target="_top"`).
	Top,
}

impl LinkTarget {
	/// The name stored in [`RareProps::extra`].
	const fn wire_name(self) -> &'static str {
		match self {
			Self::SameTab => "same_tab",
			Self::NewTab => "new_tab",
			Self::Parent => "_parent",
			Self::Top => "_top",
		}
	}

	/// The HTML `target` attribute value, or `None` for the default same-tab
	/// navigation.
	#[must_use]
	pub const fn html_attr(self) -> Option<&'static str> {
		match self {
			Self::SameTab => None,
			Self::NewTab => Some("_blank"),
			Self::Parent => Some("_parent"),
			Self::Top => Some("_top"),
		}
	}
}

/// The HTTP method a [`Form`](crate::components::Form) submits with on the web.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum FormMethod {
	/// `method="get"` — encodes fields into the URL query string.
	#[default]
	Get,
	/// `method="post"` — sends fields in the HTTP request body.
	Post,
	/// `method="dialog"` — closes an enclosing modal dialog on submit.
	Dialog,
}

impl FormMethod {
	/// Lowercase HTML attribute / wire name.
	#[must_use]
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::Get => "get",
			Self::Post => "post",
			Self::Dialog => "dialog",
		}
	}

	/// Parses a wire/HTML form method name.
	#[must_use]
	pub fn from_name(name: &str) -> Option<Self> {
		match name {
			"get" | "GET" => Some(Self::Get),
			"post" | "POST" => Some(Self::Post),
			"dialog" | "DIALOG" => Some(Self::Dialog),
			_ => None,
		}
	}
}

/// The encoding type a [`Form`](crate::components::Form) uses when submitting
/// with [`FormMethod::Post`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum FormEnctype {
	/// `application/x-www-form-urlencoded` (HTML default).
	#[default]
	UrlEncoded,
	/// `multipart/form-data` (required for file uploads).
	Multipart,
	/// `text/plain`.
	TextPlain,
}

impl FormEnctype {
	/// HTML `enctype` attribute value.
	#[must_use]
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::UrlEncoded => "application/x-www-form-urlencoded",
			Self::Multipart => "multipart/form-data",
			Self::TextPlain => "text/plain",
		}
	}

	/// Parses an HTML `enctype` value.
	#[must_use]
	pub fn from_name(name: &str) -> Option<Self> {
		match name {
			"application/x-www-form-urlencoded" => Some(Self::UrlEncoded),
			"multipart/form-data" => Some(Self::Multipart),
			"text/plain" => Some(Self::TextPlain),
			_ => None,
		}
	}
}

/// The behavior of a [`Button`](crate::components::Button) inside a form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ButtonType {
	/// An ordinary action button (`type="button"`, the default).
	#[default]
	Button,
	/// Submits the enclosing [`Form`](crate::components::Form) (`type="submit"`).
	Submit,
	/// Resets the enclosing [`Form`](crate::components::Form) (`type="reset"`).
	Reset,
}

impl ButtonType {
	/// HTML `type` attribute value.
	#[must_use]
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::Button => "button",
			Self::Submit => "submit",
			Self::Reset => "reset",
		}
	}

	/// Parses a wire/HTML button type name.
	#[must_use]
	pub fn from_name(name: &str) -> Option<Self> {
		match name {
			"button" => Some(Self::Button),
			"submit" => Some(Self::Submit),
			"reset" => Some(Self::Reset),
			_ => None,
		}
	}
}

impl NativeProps {
	/// What a screen reader says of a text: the app's label for it, or else
	/// what it shows.
	#[must_use]
	pub fn spoken_text(&self) -> Option<&str> {
		self.accessibility_label
			.as_deref()
			.or(self.text.as_deref())
			.filter(|words| !words.is_empty())
	}

	/// The key in [`extra`](RareProps::extra) that holds accepted file MIME
	/// types or extensions for a `FileInput` (e.g. `".png,.jpg,image/*"`).
	pub const ACCEPT: &'static str = "accept";
	/// The key in [`extra`](RareProps::extra) that holds a button's form type.
	pub const BUTTON_TYPE: &'static str = "button_type";
	/// The key in [`extra`](RareProps::extra) that holds the file name of a
	/// download link.
	pub const DOWNLOAD: &'static str = "download";
	/// The key in [`extra`](RareProps::extra) that marks a control whose app
	/// draws its focus indicator, set by
	/// [`Element::draws_own_focus`](crate::Element::draws_own_focus).
	pub const FOCUS_RING: &'static str = "focus_ring";
	/// The key in [`extra`](RareProps::extra) that marks a drawn focus
	/// indicator, set by
	/// [`Element::focus_indicator`](crate::Element::focus_indicator).
	pub const FOCUS_INDICATOR: &'static str = "focus_indicator";
	/// The key in [`extra`](RareProps::extra) that holds a `Form`'s submission
	/// action URL.
	pub const FORM_ACTION: &'static str = "form_action";
	/// The key in [`extra`](RareProps::extra) that holds a `Form`'s encoding
	/// type.
	pub const FORM_ENCTYPE: &'static str = "form_enctype";
	/// The key in [`extra`](RareProps::extra) that holds a `Form`'s HTTP method.
	pub const FORM_METHOD: &'static str = "form_method";
	/// The key in [`extra`](RareProps::extra) that marks a `Form` as skipping
	/// browser constraint validation (`novalidate`).
	pub const FORM_NOVALIDATE: &'static str = "form_novalidate";
	/// The key in [`extra`](RareProps::extra) that holds a link target.
	pub const HREF: &'static str = "href";
	/// The key in [`extra`](RareProps::extra) that marks a `Checkbox` as mixed /
	/// indeterminate.
	pub const INDETERMINATE: &'static str = "indeterminate";
	/// The key in [`extra`](RareProps::extra) that holds the language of an
	/// element and everything inside it, set by
	/// [`Element::language`](crate::Element::language).
	pub const LANGUAGE: &'static str = "lang";
	/// The key in [`extra`](RareProps::extra) that holds link relation tokens
	/// (`rel="..."`) set by [`Element::rel`](crate::Element::rel).
	pub const LINK_REL: &'static str = "link_rel";
	/// The key in [`extra`](RareProps::extra) that holds where a link opens.
	pub const LINK_TARGET: &'static str = "link_target";
	/// The key in [`extra`](RareProps::extra) that holds a date, time, or numeric
	/// field's maximum value, set by [`Element::max`](crate::Element::max).
	pub const MAX: &'static str = "max";
	/// The key in [`extra`](RareProps::extra) that holds a date, time, or numeric
	/// field's minimum value, set by [`Element::min`](crate::Element::min).
	pub const MIN: &'static str = "min";
	/// The key in [`extra`](RareProps::extra) that holds what a screen reader
	/// without a word for it calls a mixed state.
	pub const MIXED_LABEL: &'static str = "mixed_label";
	/// The key in [`extra`](RareProps::extra) that marks a `Select` or file
	/// input as allowing multiple selections.
	pub const MULTIPLE: &'static str = "multiple";
	/// The key in [`extra`](RareProps::extra) that holds a form control's field
	/// name (such as `"email"` or `"repositories[]"`).
	pub const NAME: &'static str = "name";
	/// The key in [`extra`](RareProps::extra) that holds a text field's regex
	/// validation pattern.
	pub const PATTERN: &'static str = "pattern";
	/// The key in [`extra`](RareProps::extra) that marks a form control as
	/// required.
	pub const REQUIRED: &'static str = "required";
	/// The key in [`extra`](RareProps::extra) that holds the sanitized HTML
	/// fragment of a [`RichText`](crate::components::RichText) element.
	pub const RICH_HTML: &'static str = "rich_html";
	/// The key in [`extra`](RareProps::extra) that holds the app's word for the
	/// element's role, for a screen reader without one.
	pub const ROLE_LABEL: &'static str = "role_label";
	/// The key in [`extra`](RareProps::extra) that holds a numeric or date/time
	/// field's step increment (such as `"0.5"`, `"1"`, or `"any"`).
	pub const STEP: &'static str = "step";
	/// The key in [`extra`](RareProps::extra) that holds a test identifier.
	pub const TEST_ID: &'static str = "test_id";
	/// The prefix of the keys in [`extra`](RareProps::extra) that hold the
	/// `data-*` attributes set by [`Element::data`](crate::Element::data).
	pub const DATA_PREFIX: &'static str = "data-";

	/// The widget's animation, created empty if it has none.
	pub fn animation_mut(&mut self) -> &mut crate::Animation {
		self.animation.get_or_insert_default()
	}

	/// Keeps a guest's transform and animation within what platforms can
	/// run: finite values, bounded durations, and a capped keyframe count.
	/// An animation that animates nothing is dropped.
	pub(crate) fn sanitize_motion(&mut self) {
		let Some(rare) = self.rare.get_mut_if_set() else {
			return;
		};
		rare.transform = rare
			.transform
			.map(|transform| transform.sanitized())
			.filter(|transform| !transform.is_identity());

		if let Some(animation) = rare.animation.as_deref() {
			let animation = animation.sanitized();
			rare.animation = (!animation.is_empty()).then(|| Box::new(animation));
		}
	}

	/// Builds a `Text` value's props with the given content.
	#[must_use]
	pub fn text(content: impl Into<String>) -> Self {
		Self {
			text: Some(content.into()),
			..Self::default()
		}
	}

	/// The text the app gives a text field, or `None` for a field that
	/// belongs to the person typing in it.
	#[must_use]
	pub fn field_text(&self) -> Option<&str> {
		self.value.as_deref().or(self.text.as_deref())
	}

	/// What a backend writes into a text field when these props replace
	/// `before`: the app's text, or nothing where the app had a text and
	/// takes it away. `None` leaves what the person typed.
	#[must_use]
	pub fn field_text_after(&self, before: &Self) -> Option<&str> {
		self.field_text()
			.or_else(|| before.field_text().map(|_| ""))
	}

	/// The link target set by [`Element::href`](crate::Element::href), when
	/// it is a relative reference or uses HTTP(S), mailto, tel, or sms.
	/// Empty targets, whitespace, controls, backslashes, and other schemes
	/// return `None`, including when supplied through
	/// [`extra`](RareProps::extra) or deserialization.
	#[must_use]
	pub fn href(&self) -> Option<&str> {
		match self.extra.get(Self::HREF) {
			Some(PropValue::Str(href)) if is_safe_href(href) => Some(href),
			_ => None,
		}
	}

	/// Where the link opens, as set by
	/// [`Element::target`](crate::Element::target). Anything else in
	/// [`extra`](RareProps::extra) reads as [`LinkTarget::SameTab`].
	#[must_use]
	pub fn link_target(&self) -> LinkTarget {
		match self.extra.get(Self::LINK_TARGET) {
			Some(PropValue::Str(target)) => match target.as_str() {
				"new_tab" | "_blank" => LinkTarget::NewTab,
				"_parent" => LinkTarget::Parent,
				"_top" => LinkTarget::Top,
				_ => LinkTarget::SameTab,
			},

			_ => LinkTarget::SameTab,
		}
	}

	/// The HTML `target` attribute value to emit on a web anchor, supporting
	/// both [`LinkTarget`] variants and custom browsing-context names set via
	/// [`Element::target_name`](crate::Element::target_name).
	#[must_use]
	pub fn link_target_attr(&self) -> Option<&str> {
		match self.extra.get(Self::LINK_TARGET) {
			Some(PropValue::Str(target)) => match target.as_str() {
				"" | "same_tab" | "_self" => None,
				"new_tab" | "_blank" => Some("_blank"),
				"_parent" => Some("_parent"),
				"_top" => Some("_top"),
				other
					if !other.starts_with('_')
						&& other
							.bytes()
							.all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') =>
				{
					Some(other)
				}
				_ => None,
			},

			_ => None,
		}
	}

	/// The language tag set by [`Element::language`](crate::Element::language),
	/// when it is made of letters, digits and hyphens as language tags are.
	#[must_use]
	pub fn language(&self) -> Option<&str> {
		match self.extra.get(Self::LANGUAGE) {
			Some(PropValue::Str(tag))
				if !tag.is_empty()
					&& tag
						.bytes()
						.all(|byte| byte.is_ascii_alphanumeric() || byte == b'-') =>
			{
				Some(tag)
			}

			_ => None,
		}
	}

	/// The space-separated link relation tokens set by
	/// [`Element::rel`](crate::Element::rel), when valid.
	#[must_use]
	pub fn link_rel(&self) -> Option<&str> {
		match self.extra.get(Self::LINK_REL) {
			Some(PropValue::Str(rel)) => {
				let trimmed = rel.trim();
				if !trimmed.is_empty()
					&& trimmed.split_whitespace().all(|token| {
						token
							.bytes()
							.all(|b| b.is_ascii_alphanumeric() || b == b'-')
					}) {
					Some(trimmed)
				} else {
					None
				}
			}
			_ => None,
		}
	}

	/// The sanitized HTML fragment of a `RichText` element. Always re-runs the
	/// sanitizer so untrusted wire payloads cannot bypass it.
	#[must_use]
	pub fn rich_html(&self) -> Option<String> {
		match self.extra.get(Self::RICH_HTML) {
			Some(PropValue::Str(html)) => Some(crate::rich_text::sanitize_html(html)),
			_ => None,
		}
	}

	/// Records where the link opens. The default leaves no entry behind.
	pub(crate) fn set_link_target(&mut self, target: LinkTarget) {
		if target == LinkTarget::SameTab {
			self.extra.remove(Self::LINK_TARGET);
		} else {
			self.extra.insert(
				Self::LINK_TARGET.to_owned(),
				PropValue::Str(target.wire_name().to_owned()),
			);
		}
	}

	/// The file name set by [`Element::download`](crate::Element::download),
	/// when it is a plain name. An empty name, one with a `/`, a `\\` or a
	/// control character, and `.` or `..` return `None`, and the link is
	/// then an ordinary link.
	#[must_use]
	pub fn download(&self) -> Option<&str> {
		match self.extra.get(Self::DOWNLOAD) {
			Some(PropValue::Str(name)) if is_safe_file_name(name) => Some(name),
			_ => None,
		}
	}

	/// The form control field name set by [`Element::name`](crate::Element::name),
	/// when non-empty.
	#[must_use]
	pub fn name(&self) -> Option<&str> {
		match self.extra.get(Self::NAME) {
			Some(PropValue::Str(name)) if !name.is_empty() => Some(name),
			_ => None,
		}
	}

	/// Whether this control allows multiple selections (such as a multi-select).
	#[must_use]
	pub fn multiple(&self) -> bool {
		matches!(self.extra.get(Self::MULTIPLE), Some(PropValue::Bool(true)))
	}

	/// Whether this form control is marked required.
	#[must_use]
	pub fn required(&self) -> bool {
		matches!(self.extra.get(Self::REQUIRED), Some(PropValue::Bool(true)))
	}

	/// The validation regex pattern set by [`Element::pattern`](crate::Element::pattern).
	#[must_use]
	pub fn pattern(&self) -> Option<&str> {
		match self.extra.get(Self::PATTERN) {
			Some(PropValue::Str(pattern)) if !pattern.is_empty() => Some(pattern),
			_ => None,
		}
	}

	/// Whether a `Checkbox` is in the mixed / indeterminate state.
	#[must_use]
	pub fn indeterminate(&self) -> bool {
		matches!(
			self.extra.get(Self::INDETERMINATE),
			Some(PropValue::Bool(true))
		)
	}

	/// The form behavior of a `Button`, defaulting to [`ButtonType::Button`].
	#[must_use]
	pub fn button_type(&self) -> ButtonType {
		match self.extra.get(Self::BUTTON_TYPE) {
			Some(PropValue::Str(kind)) => ButtonType::from_name(kind).unwrap_or_default(),
			_ => ButtonType::Button,
		}
	}

	/// The submission action URL of a `Form`, validated with the same safe-URL
	/// policy as [`href`](Self::href).
	#[must_use]
	pub fn form_action(&self) -> Option<&str> {
		match self.extra.get(Self::FORM_ACTION) {
			Some(PropValue::Str(action)) if is_safe_href(action) => Some(action),
			_ => None,
		}
	}

	/// The HTTP method of a `Form`, if explicitly configured.
	#[must_use]
	pub fn form_method(&self) -> Option<FormMethod> {
		match self.extra.get(Self::FORM_METHOD) {
			Some(PropValue::Str(method)) => FormMethod::from_name(method),
			_ => None,
		}
	}

	/// The encoding type of a `Form`, if explicitly configured.
	#[must_use]
	pub fn form_enctype(&self) -> Option<FormEnctype> {
		match self.extra.get(Self::FORM_ENCTYPE) {
			Some(PropValue::Str(enctype)) => FormEnctype::from_name(enctype),
			_ => None,
		}
	}

	/// Whether a `Form` disables native browser constraint validation.
	#[must_use]
	pub fn form_novalidate(&self) -> bool {
		matches!(
			self.extra.get(Self::FORM_NOVALIDATE),
			Some(PropValue::Bool(true))
		)
	}

	/// The earliest value of a date or time field, set by
	/// [`Element::min`](crate::Element::min), when its
	/// [`keyboard`](RareProps::keyboard) is a date or time kind and the bound
	/// has that kind's shape. Anything else is no bound, as a browser
	/// ignores a `min` it can't read.
	#[must_use]
	pub fn min(&self) -> Option<&str> {
		self.date_time_bound(Self::MIN)
	}

	/// The latest value of a date or time field, set by
	/// [`Element::max`](crate::Element::max), read as [`min`](Self::min) is.
	#[must_use]
	pub fn max(&self) -> Option<&str> {
		self.date_time_bound(Self::MAX)
	}

	fn date_time_bound(&self, key: &str) -> Option<&str> {
		let keyboard = self.keyboard?;

		match self.extra.get(key) {
			Some(PropValue::Str(bound)) if keyboard.is_well_formed(bound) => Some(bound),
			_ => None,
		}
	}

	/// The numeric lower bound of a `NumberInput`, set by
	/// [`Element::min`](crate::Element::min), when it parses as a finite number.
	#[must_use]
	pub fn numeric_min(&self) -> Option<&str> {
		self.numeric_bound(Self::MIN)
	}

	/// The numeric upper bound of a `NumberInput`, set by
	/// [`Element::max`](crate::Element::max), when it parses as a finite number.
	#[must_use]
	pub fn numeric_max(&self) -> Option<&str> {
		self.numeric_bound(Self::MAX)
	}

	fn numeric_bound(&self, key: &str) -> Option<&str> {
		match self.extra.get(key) {
			Some(PropValue::Str(bound))
				if bound.trim().parse::<f64>().is_ok_and(f64::is_finite) =>
			{
				Some(bound.trim())
			}
			_ => None,
		}
	}

	/// The step increment of a numeric or date/time field (either `"any"` or a
	/// positive finite number), set by [`Element::step`](crate::Element::step).
	#[must_use]
	pub fn step(&self) -> Option<&str> {
		match self.extra.get(Self::STEP) {
			Some(PropValue::Str(step)) => {
				let trimmed = step.trim();
				if trimmed.eq_ignore_ascii_case("any")
					|| trimmed
						.parse::<f64>()
						.is_ok_and(|value| value.is_finite() && value > 0.0)
				{
					Some(trimmed)
				} else {
					None
				}
			}
			_ => None,
		}
	}

	/// The accepted file MIME types or extensions of a `FileInput`, set by
	/// [`Element::accept`](crate::Element::accept).
	#[must_use]
	pub fn accept(&self) -> Option<&str> {
		match self.extra.get(Self::ACCEPT) {
			Some(PropValue::Str(accept)) if !accept.trim().is_empty() => Some(accept.trim()),
			_ => None,
		}
	}

	/// Whether the app draws this control's focus indicator itself, as
	/// [`Element::draws_own_focus`](crate::Element::draws_own_focus) records,
	/// so the platform draws no focus ring of its own around it.
	#[must_use]
	pub fn draws_own_focus(&self) -> bool {
		matches!(
			self.extra.get(Self::FOCUS_RING),
			Some(PropValue::Str(ring)) if ring == "drawn"
		)
	}

	/// When this element shows as a drawn focus indicator, as
	/// [`Element::focus_indicator`](crate::Element::focus_indicator) records.
	#[must_use]
	pub fn focus_indicator(&self) -> Option<FocusIndicator> {
		match self.extra.get(Self::FOCUS_INDICATOR) {
			Some(PropValue::Str(name)) => [
				FocusIndicator::WhileFocused,
				FocusIndicator::WhileFocusVisible,
			]
			.into_iter()
			.find(|shows| shows.wire_name() == name),
			_ => None,
		}
	}

	/// Records when this element shows as a drawn focus indicator.
	pub(crate) fn set_focus_indicator(&mut self, shows: FocusIndicator) {
		self.extra.insert(
			Self::FOCUS_INDICATOR.to_owned(),
			PropValue::Str(shows.wire_name().to_owned()),
		);
	}

	/// The identifier set by [`Element::test_id`](crate::Element::test_id),
	/// which tests find an element by.
	#[must_use]
	pub fn test_id(&self) -> Option<&str> {
		match self.extra.get(Self::TEST_ID) {
			Some(PropValue::Str(id)) => Some(id),
			_ => None,
		}
	}

	/// The `data-*` attributes set by [`Element::data`](crate::Element::data),
	/// as full attribute names and values.
	pub fn data_attributes(&self) -> impl Iterator<Item = (&str, &str)> {
		self.extra
			.range::<str, _>((
				std::ops::Bound::Included(Self::DATA_PREFIX),
				std::ops::Bound::Unbounded,
			))
			.take_while(|(key, _)| key.starts_with(Self::DATA_PREFIX))
			.filter_map(|(key, value)| match value {
				PropValue::Str(value) => Some((key.as_str(), value.as_str())),
				_ => None,
			})
	}

	/// Whether the element runs from right to left: its rows, its text, and
	/// the way a slider or a progress bar fills.
	#[must_use]
	pub fn is_rtl(&self) -> bool {
		self.direction.is_some_and(Direction::is_rtl)
	}

	/// The font these props measure and draw text with, resolving unset
	/// fields to their defaults.
	///
	/// The renderer measures with exactly this style and backends draw with
	/// it, so the two always agree.
	#[must_use]
	pub fn text_style(&self) -> TextStyle {
		let font_weight = self.font_weight.unwrap_or_default();
		let italic = self.italic.unwrap_or(false);

		TextStyle {
			font_size: self.font_size.unwrap_or(TextStyle::DEFAULT_FONT_SIZE),
			font_weight,
			text_align: self.text_align.unwrap_or_default(),
			direction: self.direction.unwrap_or_default().resolve(Direction::Ltr),
			line_height: self.line_height.and_then(|line_height| {
				line_height.points(self.font_size.unwrap_or(TextStyle::DEFAULT_FONT_SIZE))
			}),
			italic,
			face: self.font_face(font_weight.value(), italic),
		}
	}

	/// The declared face that draws this node's text at `weight` and
	/// `italic`: the one a styled run of that weight and style uses. `None`
	/// when the node draws the system font, or no fonts are installed.
	#[must_use]
	pub fn font_face(&self, weight: u16, italic: bool) -> Option<crate::fonts::Face> {
		let Some(FontFamily::Declared(family)) = self.font_family else {
			return None;
		};

		crate::fonts::installed()?.select(family, weight, italic)
	}

	/// What a text field holds, read from the first
	/// [`autocomplete`](RareProps::autocomplete) token a password manager
	/// understands on every platform, so a native field can say what to fill.
	#[must_use]
	pub fn text_content(&self) -> Option<TextContent> {
		self.autocomplete
			.as_deref()?
			.split_ascii_whitespace()
			.find_map(|token| match token.to_ascii_lowercase().as_str() {
				"username" => Some(TextContent::Username),
				"email" => Some(TextContent::Email),
				"current-password" => Some(TextContent::CurrentPassword),
				"new-password" => Some(TextContent::NewPassword),
				_ => None,
			})
	}

	/// The ARIA group, allocated only once a property is set; `None` is the
	/// shared all-unset group, so trees without accessibility never allocate.
	#[must_use]
	pub fn aria(&self) -> &Aria {
		self.aria.as_deref().unwrap_or(&EMPTY_ARIA)
	}

	/// The ARIA group for mutation, allocating the shared empty group once.
	pub fn aria_mut(&mut self) -> &mut Aria {
		self.aria.get_or_insert_with(|| Box::new(Aria::EMPTY))
	}

	/// The name assistive technology announces: the accessible label, else
	/// the visible text.
	#[must_use]
	pub fn accessible_name(&self) -> Option<&str> {
		self.accessibility_label.as_deref().or(self.text.as_deref())
	}

	/// Whether a media prop is set, which only its own kind may carry.
	pub(crate) fn has_media(&self) -> bool {
		self.rive.is_some()
			|| self.scene3d.is_some()
			|| self.canvas.is_some()
			|| self.video.is_some()
			|| self.camera.is_some()
			|| self.map.is_some()
			|| self.live_photo.is_some()
			|| self.canvist_editor.is_some()
	}

	/// Whether this element names itself, for merge and validation rules:
	/// a non-whitespace label or a labelling reference.
	#[must_use]
	pub fn names_itself(&self) -> bool {
		self.accessibility_label
			.as_deref()
			.is_some_and(|label| !label.trim().is_empty())
			|| !self.aria().labelled_by.is_empty()
	}

	/// Whether these props draw the control's own background, border, or
	/// corners, which replace a text field's or button's native chrome.
	#[must_use]
	pub fn is_custom_drawn(&self) -> bool {
		self.background.is_some()
			|| self.border_width.is_some()
			|| self.border_widths.is_some()
			|| self.corner_radius.is_some()
			|| self.corner_radii.is_some()
			|| self.box_shadow.is_some()
	}

	/// The border width of each edge: the per-edge widths when set, else
	/// [`border_width`](Self::border_width) on every edge.
	#[must_use]
	pub fn border_edges(&self) -> BorderWidths {
		self.border_widths
			.unwrap_or_else(|| BorderWidths::uniform(self.border_width.unwrap_or(0.0)))
	}

	/// The corner radius of each corner: per-corner radii when set, else
	/// [`corner_radius`](Self::corner_radius) on all four corners.
	#[must_use]
	pub fn resolved_corner_radii(&self) -> CornerRadii {
		self.corner_radii
			.unwrap_or_else(|| CornerRadii::uniform(self.corner_radius.unwrap_or(0.0)))
	}
}

/// The border width of each edge of a widget, in layout units.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct BorderWidths {
	/// The top edge.
	pub top: f32,
	/// The right edge.
	pub right: f32,
	/// The bottom edge.
	pub bottom: f32,
	/// The left edge.
	pub left: f32,
}

impl BorderWidths {
	/// The same width on every edge.
	#[must_use]
	pub const fn uniform(width: f32) -> Self {
		Self {
			top: width,
			right: width,
			bottom: width,
			left: width,
		}
	}

	/// Whether any edge draws a stroke.
	#[must_use]
	pub fn any(self) -> bool {
		self.top > 0.0 || self.right > 0.0 || self.bottom > 0.0 || self.left > 0.0
	}
}

/// Per-corner border radii of a widget, in layout units.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct CornerRadii {
	/// Top-left corner radius.
	pub top_left: f32,
	/// Top-right corner radius.
	pub top_right: f32,
	/// Bottom-right corner radius.
	pub bottom_right: f32,
	/// Bottom-left corner radius.
	pub bottom_left: f32,
}

impl CornerRadii {
	/// The same radius on all four corners.
	#[must_use]
	pub const fn uniform(radius: f32) -> Self {
		Self {
			top_left: radius,
			top_right: radius,
			bottom_right: radius,
			bottom_left: radius,
		}
	}

	/// Whether any corner has a positive radius.
	#[must_use]
	pub fn any(self) -> bool {
		self.top_left > 0.0
			|| self.top_right > 0.0
			|| self.bottom_right > 0.0
			|| self.bottom_left > 0.0
	}
}

/// A drop shadow rendered behind a widget (`shadow-*` utilities).
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct BoxShadow {
	/// Horizontal offset in layout units.
	pub offset_x: f32,
	/// Vertical offset in layout units.
	pub offset_y: f32,
	/// Blur radius in layout units (non-negative).
	pub blur: f32,
	/// Spread radius in layout units.
	pub spread: f32,
	/// Shadow color and alpha.
	pub color: Color,
}

impl Default for BoxShadow {
	fn default() -> Self {
		Self::new(0.0, 0.0, 0.0, 0.0, Color(0))
	}
}

impl BoxShadow {
	/// Constructs a drop shadow with finite, non-negative blur.
	#[must_use]
	pub const fn new(offset_x: f32, offset_y: f32, blur: f32, spread: f32, color: Color) -> Self {
		Self {
			offset_x,
			offset_y,
			blur,
			spread,
			color,
		}
	}

	/// Formats this shadow as a CSS `box-shadow` value.
	#[must_use]
	pub fn to_css(self) -> String {
		let r = (self.color.0 >> 24) & 0xff;
		let g = (self.color.0 >> 16) & 0xff;
		let b = (self.color.0 >> 8) & 0xff;
		let a = f32::from((self.color.0 & 0xff) as u8) / 255.0;
		format!(
			"{}px {}px {}px {}px rgba({r},{g},{b},{a:.3})",
			self.offset_x,
			self.offset_y,
			self.blur.max(0.0),
			self.spread
		)
	}
}

/// Where a scroll view's content is scrolled to: the content point at the
/// view's top corner where a line starts, in layout units. That is the left
/// corner, or the right one in a right-to-left language.
///
/// Platforms keep the offset inside the scrollable range, so a target past
/// the end stops at the end.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ScrollOffset {
	/// The horizontal offset, from where a line starts.
	pub x: f32,
	/// The vertical offset.
	pub y: f32,
	/// Whether the platform's own scroll animation carries the content there.
	#[cfg_attr(
		feature = "serde",
		serde(default, skip_serializing_if = "std::ops::Not::not")
	)]
	pub animated: bool,
}

impl ScrollOffset {
	/// An offset the content jumps to.
	#[must_use]
	pub const fn new(x: f32, y: f32) -> Self {
		Self {
			x,
			y,
			animated: false,
		}
	}

	/// The same offset, reached with the platform's scroll animation.
	#[must_use]
	pub const fn animated(self) -> Self {
		Self {
			animated: true,
			..self
		}
	}

	/// Whether both coordinates are finite numbers.
	#[must_use]
	pub fn is_finite(self) -> bool {
		self.x.is_finite() && self.y.is_finite()
	}
}

/// One styled run of a `Text`: syntax-highlighted code, a bold word inside a
/// sentence, an inline link, or a colored key hint.
///
/// Unset fields inherit the `Text`'s own style. Runs flow and wrap together
/// as one paragraph.
#[derive(Debug, Clone, PartialEq, Default)]
#[cfg_attr(
	feature = "serde",
	derive(serde::Serialize, serde::Deserialize),
	serde(default)
)]
pub struct TextSpan {
	/// The run's characters.
	pub text: String,
	/// The glyph color.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub color: Option<Color>,
	/// The color behind the run's glyphs.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub background: Option<Color>,
	/// The font weight.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub font_weight: Option<FontWeight>,
	/// Whether the run draws italic.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub italic: Option<bool>,
	/// Optional font size override in layout units.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub font_size: Option<f32>,
	/// Whether the run draws underlined.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub underline: Option<bool>,
	/// Optional safe navigation target URL (`http`, `https`, `mailto`, `tel`,
	/// `sms`, or relative path). Unsafe schemes are rejected.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub href: Option<String>,
}

impl TextSpan {
	/// An unstyled run.
	#[must_use]
	pub fn new(text: impl Into<String>) -> Self {
		Self {
			text: text.into(),
			..Self::default()
		}
	}

	/// Sets the glyph color.
	#[must_use]
	pub const fn color(mut self, color: Color) -> Self {
		self.color = Some(color);
		self
	}

	/// Sets the color behind the glyphs.
	#[must_use]
	pub const fn background(mut self, color: Color) -> Self {
		self.background = Some(color);
		self
	}

	/// Sets the font weight.
	#[must_use]
	pub const fn weight(mut self, weight: FontWeight) -> Self {
		self.font_weight = Some(weight);
		self
	}

	/// Draws the run bold.
	#[must_use]
	pub const fn bold(self) -> Self {
		self.weight(FontWeight::Bold)
	}

	/// Draws the run italic.
	#[must_use]
	pub const fn italic(mut self) -> Self {
		self.italic = Some(true);
		self
	}

	/// Overrides the run's font size in layout units when finite and positive.
	#[must_use]
	pub fn font_size(mut self, size: f32) -> Self {
		if size.is_finite() && size > 0.0 {
			self.font_size = Some(size);
		}

		self
	}

	/// Draws the run underlined.
	#[must_use]
	pub const fn underline(mut self) -> Self {
		self.underline = Some(true);
		self
	}

	/// Attaches a link destination to this inline run if the URL passes
	/// [`is_safe_href`]; unsafe schemes (such as `javascript:`) are ignored.
	#[must_use]
	pub fn href(mut self, href: impl Into<String>) -> Self {
		let href = href.into();

		if is_safe_href(&href) {
			self.href = Some(href);
		}

		self
	}
}

impl<T: Into<String>> From<T> for TextSpan {
	fn from(text: T) -> Self {
		Self::new(text)
	}
}

/// The family a node's text draws in.
///
/// `font-[var(--hand)]` chooses the family an app declares as
/// `[theme.fonts.hand]` in `leptoskit.toml`, once the host has
/// [installed](crate::fonts::install) the app's fonts. `font-sans`,
/// `font-serif`, and `font-mono` choose [`System`](Self::System): the
/// platform's own face, which is what natively draws all three.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(
	feature = "serde",
	derive(serde::Serialize, serde::Deserialize),
	serde(rename_all = "snake_case")
)]
pub enum FontFamily {
	/// The platform's system font.
	System,
	/// The declared family at this position in the installed
	/// [`Fonts`](crate::fonts::Fonts).
	Declared(u16),
}

/// The weight of a font, from the platform's system font family.
///
/// The nine weights are CSS's and Tailwind's, from `font-thin` (100) to
/// `font-black` (900). A platform whose system font lacks a weight draws the
/// nearest one it has, as browsers do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[cfg_attr(
	feature = "serde",
	derive(serde::Serialize, serde::Deserialize),
	serde(rename_all = "snake_case")
)]
pub enum FontWeight {
	/// The lightest weight, 100.
	Thin,
	/// 200, between thin and light.
	ExtraLight,
	/// 300, lighter than body text.
	Light,
	/// The body weight, 400.
	#[default]
	Regular,
	/// 500, slightly heavier than regular, for emphasis inside body text.
	Medium,
	/// 600, between medium and bold, for titles and labels.
	Semibold,
	/// 700, for headlines and figures.
	Bold,
	/// 800, heavier than bold.
	ExtraBold,
	/// The heaviest weight, 900.
	Black,
}

impl FontWeight {
	/// Every weight, from lightest to heaviest.
	pub const ALL: [Self; 9] = [
		Self::Thin,
		Self::ExtraLight,
		Self::Light,
		Self::Regular,
		Self::Medium,
		Self::Semibold,
		Self::Bold,
		Self::ExtraBold,
		Self::Black,
	];

	/// The numeric weight CSS and OpenType give it, from 100 to 900.
	#[must_use]
	pub const fn value(self) -> u16 {
		match self {
			Self::Thin => 100,
			Self::ExtraLight => 200,
			Self::Light => 300,
			Self::Regular => 400,
			Self::Medium => 500,
			Self::Semibold => 600,
			Self::Bold => 700,
			Self::ExtraBold => 800,
			Self::Black => 900,
		}
	}
}

/// How tall each line of text is, set by the `leading-*` utilities.
///
/// Every line takes exactly this height and centers its glyphs in it, as
/// CSS's `line-height` does: the extra space (or the overlap, when it is
/// smaller than the font's own line) is split evenly above and below.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(
	feature = "serde",
	derive(serde::Serialize, serde::Deserialize),
	serde(rename_all = "snake_case")
)]
pub enum LineHeight {
	/// A multiple of the font size, as a unitless CSS `line-height`:
	/// `leading-tight` is `1.25`. Descendants that inherit it multiply their
	/// own font size.
	Relative(f32),
	/// A height in layout units, as `leading-6` (24) is.
	Fixed(f32),
}

impl LineHeight {
	/// The height in layout units for text set at `font_size`, or `None`
	/// when the value is not a positive finite number.
	#[must_use]
	pub fn points(self, font_size: f32) -> Option<f32> {
		let points = match self {
			Self::Relative(multiple) => multiple * font_size,
			Self::Fixed(points) => points,
		};

		(points.is_finite() && points > 0.0).then_some(points)
	}
}

/// The horizontal alignment of text inside its widget.
///
/// `Start` and `End` follow the writing direction, so they flip under
/// right-to-left layouts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[cfg_attr(
	feature = "serde",
	derive(serde::Serialize, serde::Deserialize),
	serde(rename_all = "snake_case")
)]
pub enum TextAlign {
	/// Aligned to the leading edge.
	#[default]
	Start,
	/// Centered.
	Center,
	/// Aligned to the trailing edge.
	End,
}

/// Which keyboard a text field asks its platform for, set by
/// [`Element::keyboard`](crate::Element::keyboard).
///
/// The platforms shape the keyboard differently: the web gets a matching
/// `type` (and an `inputmode` where HTML has no type), iOS and Android pick
/// a keyboard layout, and GTK hints at the field's purpose. A platform with
/// no keyboard of its own, such as macOS, shows the ordinary field.
///
/// [`Date`](Self::Date), [`Time`](Self::Time), and
/// [`DateTime`](Self::DateTime) make a date or time field. Its value is the
/// ISO 8601 text a browser's own picker produces, which
/// [`date_time_format`](Self::date_time_format) names and
/// [`check`](Self::check) checks. The web shows the browser's picker; every
/// other platform shows a text field with the format as its placeholder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[cfg_attr(
	feature = "serde",
	derive(serde::Serialize, serde::Deserialize),
	serde(rename_all = "snake_case")
)]
pub enum Keyboard {
	/// The ordinary text keyboard.
	#[default]
	Text,
	/// An email address: `@` and `.com` within reach.
	Email,
	/// Digits only.
	Number,
	/// Digits with a decimal separator.
	Decimal,
	/// A telephone number.
	Phone,
	/// A web address.
	Url,
	/// Searching, as inside one screen.
	Search,
	/// A calendar date, `YYYY-MM-DD`, such as `2026-12-24`. The web shows
	/// `<input type="date">`.
	Date,
	/// A time of day in hours and minutes, `HH:MM` on a 24-hour clock, such
	/// as `18:30`. The web shows `<input type="time">`.
	Time,
	/// A date and a time on the wall, `YYYY-MM-DDTHH:MM`, such as
	/// `2026-12-24T18:30`, with no offset and no time zone: the app picks
	/// the zone separately. The web shows `<input type="datetime-local">`.
	DateTime,
}

/// How typing is capitalized in a text field, set by
/// [`Element::capitalize`](crate::Element::capitalize).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[cfg_attr(
	feature = "serde",
	derive(serde::Serialize, serde::Deserialize),
	serde(rename_all = "snake_case")
)]
pub enum Capitalize {
	/// No capitalization at all, such as for a username.
	#[default]
	None,
	/// The first letter of every word.
	Words,
	/// The first letter of every sentence.
	Sentences,
	/// Every letter.
	Characters,
}

/// The material a view shows behind its content, set by
/// [`Element::backdrop`](crate::Element::backdrop).
///
/// A backdrop blurs and brightens whatever is behind the view, the frosted
/// glass under toolbars, sidebars, and floating controls. The view's own
/// background colour, if it has one, sits on top of the material as a tint,
/// so a translucent background reads as frost.
///
/// | Platform | What it draws |
/// | -------- | ------------- |
/// | Web | CSS `backdrop-filter: blur(…) saturate(…)` |
/// | macOS 26, iOS 26 and later | The system's Liquid Glass (`NSGlassEffectView` / `UIGlassEffect`) in the backdrop's style and tint |
/// | Earlier macOS and iOS | A system blur material (`NSVisualEffectView` / `UIBlurEffect`) |
/// | Android, Linux, Windows, terminal | Nothing yet: only the view's background shows, so give it one that reads alone |
///
/// ```
/// use leptoskit_native::Backdrop;
/// use leptoskit_native::components::View;
///
/// let toolbar = View().backdrop(Backdrop::glass());
/// assert_eq!(toolbar.props.backdrop, Some(Backdrop::glass()));
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(
	feature = "serde",
	derive(serde::Serialize, serde::Deserialize),
	serde(default)
)]
pub struct Backdrop {
	/// The blur radius (a Gaussian standard deviation), in layout units.
	/// Platforms that draw their own glass choose their own.
	pub blur: f32,
	/// How much the colours behind are saturated: `1.0` leaves them as they
	/// are, and larger values make them glow through.
	pub saturation: f32,
	/// Which of the platform's glass styles to use.
	pub style: BackdropStyle,
	/// A colour the platform's glass is tinted with, when it tints.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub tint: Option<Color>,
}

impl Backdrop {
	/// Frosted glass: a soft blur that makes the colours behind glow.
	pub const fn glass() -> Self {
		Self {
			blur: 12.0,
			saturation: 1.7,
			style: BackdropStyle::Regular,
			tint: None,
		}
	}

	/// Clear glass: a light blur for panes over rich media, where the
	/// content behind should stay legible through them.
	pub const fn clear() -> Self {
		Self {
			blur: 4.0,
			saturation: 1.3,
			style: BackdropStyle::Clear,
			tint: None,
		}
	}

	/// This backdrop with a blur radius of `blur` layout units.
	#[must_use]
	pub const fn blur(self, blur: f32) -> Self {
		Self { blur, ..self }
	}

	/// This backdrop saturating the colours behind by `saturation`.
	#[must_use]
	pub const fn saturation(self, saturation: f32) -> Self {
		Self { saturation, ..self }
	}

	/// This backdrop with the platform's glass tinted `tint`.
	#[must_use]
	pub const fn tint(self, tint: Color) -> Self {
		Self {
			tint: Some(tint),
			..self
		}
	}

	/// The blur radius and saturation, clamped to values every platform can
	/// draw: a blur from 0 to 100 and a saturation from 0 to 4. A value that
	/// is not finite is treated as none.
	pub fn clamped(self) -> (f32, f32) {
		let blur = if self.blur.is_finite() {
			self.blur.clamp(0.0, 100.0)
		} else {
			0.0
		};
		let saturation = if self.saturation.is_finite() {
			self.saturation.clamp(0.0, 4.0)
		} else {
			1.0
		};

		(blur, saturation)
	}
}

impl Default for Backdrop {
	fn default() -> Self {
		Self::glass()
	}
}

/// Which of the platform's glass styles a [`Backdrop`] uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[cfg_attr(
	feature = "serde",
	derive(serde::Serialize, serde::Deserialize),
	serde(rename_all = "snake_case")
)]
pub enum BackdropStyle {
	/// Frosted glass that suits most bars and panels.
	#[default]
	Regular,
	/// More transparent glass, for panes over photos and video.
	Clear,
}

/// What a field's return key is named, set by
/// [`Element::submit_label`](crate::Element::submit_label).
///
/// The label is a hint, not a promise: platforms draw their own key. It only
/// names the key; the field's [`Submit`](crate::NativeEvent::Submit) event
/// fires the same way whatever it shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[cfg_attr(
	feature = "serde",
	derive(serde::Serialize, serde::Deserialize),
	serde(rename_all = "snake_case")
)]
pub enum SubmitLabel {
	/// The field's platform default, drawn as its return key.
	#[default]
	Done,
	/// An action that moves on, such as opening a result.
	Go,
	/// Moving to the next field of a form.
	Next,
	/// Starting a search.
	Search,
	/// Sending what the field holds, such as a message.
	Send,
}

impl SubmitLabel {
	/// The `enterkeyhint` value HTML reads for this label.
	#[must_use]
	pub const fn wire_name(self) -> &'static str {
		match self {
			Self::Done => "done",
			Self::Go => "go",
			Self::Next => "next",
			Self::Search => "search",
			Self::Send => "send",
		}
	}
}

/// What a text field holds, as password managers and the platforms'
/// content types describe it: iOS's and macOS's `textContentType`,
/// Android's autofill hints, and HTML's `autocomplete`.
///
/// Read with [`NativeProps::text_content`], from the `autocomplete` hint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextContent {
	/// The account name a password belongs to (`username`).
	Username,
	/// An email address, which is also the account name on many sites
	/// (`email`).
	Email,
	/// The password the person already has, to sign in
	/// (`current-password`).
	CurrentPassword,
	/// A password the person is choosing, which a password manager may
	/// generate and save (`new-password`).
	NewPassword,
}

/// How a text node is set: everything about its props that can change the
/// size a platform needs to draw the text.
///
/// The font is the obvious part. Alignment is here because some text systems
/// reserve different space for it: on macOS, an `NSTextField` label needs a
/// little more width for centered text than for the same text aligned to the
/// start.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextStyle {
	/// The font size, in layout units.
	pub font_size: f32,
	/// The font weight.
	pub font_weight: FontWeight,
	/// The horizontal alignment.
	pub text_align: TextAlign,
	/// The writing direction used for shaping and logical alignment.
	pub direction: Direction,
	/// The height of every line in layout units, resolved from
	/// [`NativeProps::line_height`]; `None` keeps the font's own line height.
	pub line_height: Option<f32>,
	/// Whether the text is italic.
	pub italic: bool,
	/// The declared face the text draws with, chosen from
	/// [`NativeProps::font_family`], the weight, and the style; `None` draws
	/// the system font.
	pub face: Option<crate::fonts::Face>,
}

impl TextStyle {
	/// The font size used when a node does not set one.
	pub const DEFAULT_FONT_SIZE: f32 = 14.0;

	/// A start-aligned style with the given size and weight, and the font's
	/// own line height.
	pub const fn new(font_size: f32, font_weight: FontWeight) -> Self {
		Self {
			font_size,
			font_weight,
			text_align: TextAlign::Start,
			direction: Direction::Ltr,
			line_height: None,
			italic: false,
			face: None,
		}
	}

	/// Converts a size measured at the font's own line height into the size
	/// at [`line_height`](Self::line_height), given the height of one line
	/// of the font, so a measurer whose platform cannot set line height
	/// still reserves what the platform draws once each line is that tall.
	///
	/// The line count is the measured height in whole natural lines, and
	/// is at least one. Without a line height, or without a positive
	/// natural line, `size` is returned unchanged.
	#[must_use]
	pub fn fit_line_height(&self, size: Size<f32>, natural_line: f32) -> Size<f32> {
		match self.line_height {
			Some(line_height) if natural_line > 0.0 && natural_line.is_finite() => {
				let lines = (size.height / natural_line).round().max(1.0);
				Size::new(size.width, lines * line_height)
			}

			_ => size,
		}
	}
}

impl Default for TextStyle {
	fn default() -> Self {
		Self::new(Self::DEFAULT_FONT_SIZE, FontWeight::Regular)
	}
}

/// The events a native widget can emit.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum NativeEvent {
	/// The widget was activated (tap, click, primary action).
	Press,
	/// A `Button` or `Pressable` started showing its platform's pressed
	/// state: a pointer, finger, or key is holding it down.
	///
	/// Hosts pass it to
	/// [`NativeSurface::press_in`](crate::NativeSurface::press_in),
	/// which applies the control's `active:` utilities until the matching
	/// [`PressOut`](Self::PressOut). Event handlers never receive it.
	PressIn,
	/// A held control was released, cancelled, or left behind by the
	/// pointer, ending the pressed state [`PressIn`](Self::PressIn) started.
	/// When a release activates the control, [`Press`](Self::Press) may
	/// arrive before or after it.
	PressOut,
	/// An editable field's content changed.
	Change {
		/// The new content.
		value: String,
	},
	/// A boolean control proposed a new checked state.
	Toggle {
		/// The proposed selection.
		checked: bool,
	},
	/// A numeric control proposed a new finite value.
	ValueChange {
		/// The proposed value on the configured step grid.
		value: f64,
	},
	/// An editable field submitted (enter, done).
	Submit {
		/// The submitted content.
		value: String,
	},
	/// The widget gained focus.
	Focus,
	/// The widget lost focus.
	Blur,
	/// The person asked to close an open `Modal` or `Popover`: Escape, a
	/// press outside it, Android's Back, or a swipe down on an iOS sheet.
	/// The overlay stays open until the app rebuilds it closed.
	Dismiss,
	/// A scrollable view scrolled.
	Scroll {
		/// The horizontal scroll offset.
		offset_x: f32,
		/// The vertical scroll offset.
		offset_y: f32,
	},
	/// A key was pressed while focus was inside the widget, before the
	/// focused widget acts on it. A handler that returns
	/// [`EventOutcome::Handled`] keeps the key from the widget, the way a
	/// command palette takes ctrl+p from a text field.
	Key(KeyPress),
	/// A raw pointer contact went down, moved, lifted, or was cancelled.
	Pointer(PointerEvent),
	/// A pointer entered (`entered == true`) or left (`entered == false`) the
	/// widget's bounds. Does not bubble.
	Hover {
		/// Whether the pointer is now inside the widget.
		entered: bool,
	},
	/// A mouse wheel or trackpad scroll gesture occurred over the widget.
	Wheel(WheelEvent),
	/// A secondary click or long-press context menu was requested.
	ContextMenu {
		/// Viewport x coordinate in layout units.
		x: f32,
		/// Viewport y coordinate in layout units.
		y: f32,
	},
	/// The widget's laid-out rectangle changed. Does not bubble.
	Layout(LayoutRect),
	/// A host gesture recognizer fired for a serialized [`GestureSpec`](crate::GestureSpec).
	Gesture(GestureCallbackEvent),
}

/// One raw pointer contact event delivered to [`Element::on_pointer`](crate::Element::on_pointer).
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct PointerEvent {
	/// Down, move, up, or cancel.
	pub phase: crate::gesture::PointerPhase,
	/// Viewport x coordinate in layout units.
	pub x: f32,
	/// Viewport y coordinate in layout units.
	pub y: f32,
	/// Target-local x coordinate in layout units.
	#[cfg_attr(feature = "serde", serde(default))]
	pub local_x: f32,
	/// Target-local y coordinate in layout units.
	#[cfg_attr(feature = "serde", serde(default))]
	pub local_y: f32,
	/// Stable contact identifier (`0` for primary mouse).
	#[cfg_attr(feature = "serde", serde(default))]
	pub pointer_id: u64,
	/// Input device kind (touch, mouse, pen).
	#[cfg_attr(feature = "serde", serde(default = "default_pointer_kind"))]
	pub kind: crate::gesture::PointerKind,
	/// Mouse button index (`0` primary, `1` middle, `2` secondary).
	#[cfg_attr(feature = "serde", serde(default))]
	pub button: u8,
	/// Normalized stylus/touch pressure (`0.0..=1.0`).
	#[cfg_attr(feature = "serde", serde(default))]
	pub pressure: f32,
}

#[cfg(feature = "serde")]
fn default_pointer_kind() -> crate::gesture::PointerKind {
	crate::gesture::PointerKind::Mouse
}

/// One wheel / trackpad scroll delta event delivered to
/// [`Element::on_wheel`](crate::Element::on_wheel).
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[allow(clippy::struct_excessive_bools)]
pub struct WheelEvent {
	/// Horizontal scroll delta in logical pixels.
	pub delta_x: f32,
	/// Vertical scroll delta in logical pixels.
	pub delta_y: f32,
	/// Whether control was held (also set for pinch-to-zoom trackpad wheel events on web).
	#[cfg_attr(feature = "serde", serde(default))]
	pub ctrl: bool,
	/// Whether shift was held.
	#[cfg_attr(feature = "serde", serde(default))]
	pub shift: bool,
	/// Whether alt/option was held.
	#[cfg_attr(feature = "serde", serde(default))]
	pub alt: bool,
	/// Whether command/meta was held.
	#[cfg_attr(feature = "serde", serde(default))]
	pub meta: bool,
}

/// A widget's laid-out bounds reported by [`NativeEvent::Layout`].
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct LayoutRect {
	/// Left offset relative to parent (or viewport for root) in layout units.
	pub x: f32,
	/// Top offset relative to parent (or viewport for root) in layout units.
	pub y: f32,
	/// Width in layout units.
	pub width: f32,
	/// Height in layout units.
	pub height: f32,
}

/// A gesture recognizer callback delivered across the Wasm ABI.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct GestureCallbackEvent {
	/// Deterministic pre-order leaf recognizer id within the node's [`Gesture`](crate::Gesture).
	pub recognizer_id: u32,
	/// The gesture state and kinematics.
	pub event: crate::gesture::GestureEvent,
}

/// One key press: the key's name and the modifiers held with it.
///
/// Names follow the web's `KeyboardEvent.key`: a printable key is its
/// character (`"p"`, `"P"`, `"/"`), and the others are `"Enter"`,
/// `"Escape"`, `"Tab"`, `"Backspace"`, `"Delete"`, `"ArrowUp"`,
/// `"ArrowDown"`, `"ArrowLeft"`, `"ArrowRight"`, `"Home"`, `"End"`,
/// `"PageUp"`, `"PageDown"`, and `"F1"` to `"F12"`.
///
/// A shortcut that should follow the platform asks [`KeyPress::is_primary`]:
/// ⌘ on Apple platforms and control everywhere else.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
// One flag for each modifier key, as the platforms report them.
#[allow(clippy::struct_excessive_bools)]
pub struct KeyPress {
	/// The key's name.
	pub key: String,
	/// Whether control was held.
	pub ctrl: bool,
	/// Whether alt (option) was held.
	pub alt: bool,
	/// Whether shift was held.
	pub shift: bool,
	/// Whether the command key (⌘) was held, or the Windows key on a
	/// keyboard that has one.
	#[cfg_attr(feature = "serde", serde(default))]
	pub meta: bool,
}

impl KeyPress {
	/// A key pressed with no modifiers.
	#[must_use]
	pub fn new(key: impl Into<String>) -> Self {
		Self {
			key: key.into(),
			ctrl: false,
			alt: false,
			shift: false,
			meta: false,
		}
	}

	/// The same key with control held.
	#[must_use]
	pub fn ctrl(mut self) -> Self {
		self.ctrl = true;
		self
	}

	/// The same key with alt held.
	#[must_use]
	pub fn alt(mut self) -> Self {
		self.alt = true;
		self
	}

	/// The same key with shift held.
	#[must_use]
	pub fn shift(mut self) -> Self {
		self.shift = true;
		self
	}

	/// The same key with the command key (⌘) held.
	#[must_use]
	pub fn meta(mut self) -> Self {
		self.meta = true;
		self
	}

	/// Whether this is `key` with exactly the given modifiers held, and
	/// without the command key. Letters compare without case, so
	/// ctrl+shift+p matches `"p"`.
	#[must_use]
	pub fn is(&self, key: &str, ctrl: bool, alt: bool, shift: bool) -> bool {
		self.key.eq_ignore_ascii_case(key)
			&& self.ctrl == ctrl
			&& self.alt == alt
			&& self.shift == shift
			&& !self.meta
	}

	/// Whether the platform's shortcut modifier was held, and the other one
	/// was not: ⌘ on a Mac, an iPhone or an iPad, and control everywhere
	/// else. On the web this follows the device the browser runs on.
	///
	/// ```
	/// use leptoskit_native::KeyPress;
	///
	/// fn saves(key: &KeyPress) -> bool {
	/// 	key.is_primary() && key.key == "Enter"
	/// }
	///
	/// // Neither alone, nor with both modifiers held.
	/// assert!(!saves(&KeyPress::new("Enter")));
	/// assert!(!saves(&KeyPress::new("Enter").ctrl().meta()));
	/// ```
	///
	/// A terminal never hears ⌘, so in a terminal app control is the
	/// modifier on a Mac too.
	#[must_use]
	pub fn is_primary(&self) -> bool {
		if primary_is_command() {
			self.meta && !self.ctrl
		} else {
			self.ctrl && !self.meta
		}
	}
}

static PRIMARY_IS_COMMAND_HOOK: std::sync::OnceLock<fn() -> bool> = std::sync::OnceLock::new();

/// Registers a platform hook that reports whether primary shortcuts use ⌘
/// instead of Control (used by `leptoskit_web` on `wasm32`).
pub fn register_primary_is_command_hook(hook: fn() -> bool) {
	let _ = PRIMARY_IS_COMMAND_HOOK.set(hook);
}

/// Whether shortcuts on this device use ⌘ rather than control, as
/// [`KeyPress::is_primary`] asks.
#[must_use]
pub fn primary_is_command() -> bool {
	if let Some(hook) = PRIMARY_IS_COMMAND_HOOK.get() {
		return hook();
	}

	cfg!(target_vendor = "apple") || HOST_USES_COMMAND.get()
}

thread_local! {
	/// Whether the host of this WebAssembly app uses ⌘. The app is the same
	/// everywhere, so the host says so with each key.
	#[cfg_attr(target_os = "android", expect(clippy::missing_const_for_thread_local, reason = "Android fallback TLS: rust-clippy#13422"))]
	static HOST_USES_COMMAND: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Reads the [`KeyPress`] a host sent as JSON, and whether that host uses ⌘.
#[cfg(feature = "guest")]
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub(crate) fn key_from_host(payload: &[u8]) -> Option<KeyPress> {
	#[derive(serde::Deserialize)]
	struct Sent {
		#[serde(default)]
		command: bool,
		#[serde(flatten)]
		press: KeyPress,
	}

	let Sent { command, press } = serde_json::from_slice(payload).ok()?;
	HOST_USES_COMMAND.set(command);

	Some(press)
}

/// Whether a browser's `navigator.platform` names an Apple device.
#[must_use]
pub fn is_apple_platform(platform: &str) -> bool {
	["Mac", "iPhone", "iPad", "iPod"]
		.iter()
		.any(|name| platform.starts_with(name))
}

/// Whether an event was handled during dispatch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventOutcome {
	/// A handler consumed the event; bubbling stops.
	Handled,
	/// No handler consumed the event.
	Unhandled,
}

/// A handler for one event on one element.
pub type EventHandler = Arc<dyn Fn(&NativeEvent) -> EventOutcome + Send + Sync>;

/// Measures intrinsic text size for layout.
///
/// Backends with real platform text systems supply their own implementation;
/// the default is the fixed-cell approximation below.
///
/// The renderer calls [`measure`](TextMeasurer::measure) with the node's
/// [`TextStyle`] and re-measures whenever the text or the style changes.
/// Results must be pure functions of the inputs: layout caches them, by the
/// available width alone, since text wraps to a width and only then takes
/// the height it needs.
pub trait TextMeasurer: Send + Sync {
	/// Measures `text`, set in `style`, under the given available space.
	///
	/// The returned size is the content box the widget needs to draw the text
	/// without clipping it.
	fn measure(
		&self,
		text: &str,
		style: TextStyle,
		available: Size<leptoskit_yoga::AvailableSpace>,
	) -> Size<f32>;

	/// Measures a button title, including platform chrome when requested.
	///
	/// Layout adds caller padding and borders separately. Existing measurers
	/// retain their text behavior; platform implementations may reserve the
	/// native single-line control's intrinsic size without constructing a view.
	fn measure_button(
		&self,
		text: &str,
		style: TextStyle,
		available: Size<leptoskit_yoga::AvailableSpace>,
		_native_chrome: bool,
	) -> Size<f32> {
		self.measure(text, style, available)
	}
}

/// The default text measurer: a fixed 8×16 cell per character at
/// [`TextStyle::DEFAULT_FONT_SIZE`], scaled linearly with the font size and
/// wrapping at word boundaries when width is bounded. Explicit newlines start
/// a new line, including consecutive and trailing empty lines.
///
/// The font weight and the alignment do not change the approximation; a
/// [`TextStyle::line_height`] replaces the cell's height.
#[derive(Debug, Clone, Copy)]
pub struct ApproxTextMeasurer {
	/// The character cell width at the default font size.
	pub char_width: f32,
	/// The line height at the default font size.
	pub line_height: f32,
}

impl ApproxTextMeasurer {
	/// A measurer with an 8×16 cell at the default font size.
	pub const fn new() -> Self {
		Self {
			char_width: 8.0,
			line_height: 16.0,
		}
	}
}

impl Default for ApproxTextMeasurer {
	fn default() -> Self {
		Self::new()
	}
}

impl TextMeasurer for ApproxTextMeasurer {
	fn measure(
		&self,
		text: &str,
		style: TextStyle,
		available: Size<leptoskit_yoga::AvailableSpace>,
	) -> Size<f32> {
		let scale = style.font_size.max(0.0) / TextStyle::DEFAULT_FONT_SIZE;
		let cell = Size::new(
			self.char_width * scale,
			style.line_height.unwrap_or(self.line_height * scale),
		);

		let max_width = match available.width {
			leptoskit_yoga::AvailableSpace::Definite(width) => Some(width.max(0.0)),
			_ => None,
		};

		text.split('\n')
			.map(|line| measure_line(line, cell, max_width))
			.fold(Size::new(0.0, 0.0), |total, line| {
				Size::new(total.width.max(line.width), total.height + line.height)
			})
	}
}

/// Keeps indivisible words clamped consistently and reports the widest wrapped
/// line.
fn measure_line(text: &str, cell: Size<f32>, max_width: Option<f32>) -> Size<f32> {
	let Some(max) = max_width else {
		return Size::new(cell.width * text.chars().count() as f32, cell.height);
	};
	let mut lines = 1usize;
	let mut current = 0.0f32;
	let mut widest = 0.0f32;

	for word in text.split(' ') {
		let word_width = (cell.width * word.chars().count() as f32).min(max);
		let space = if current > 0.0 { cell.width } else { 0.0 };

		if current > 0.0 && current + space + word_width > max {
			widest = widest.max(current);
			lines += 1;
			current = word_width;
		} else {
			current += space + word_width;
		}
	}

	Size::new(widest.max(current), cell.height * lines as f32)
}

/// A shared, cloneable text measurer.
pub type SharedTextMeasurer = Arc<dyn TextMeasurer>;

#[cfg(test)]
mod tests {
	use super::KeyPress;
	use super::is_apple_platform;

	#[test]
	fn apple_devices_are_told_from_the_browsers_platform_name() {
		for apple in ["MacIntel", "MacPPC", "iPhone", "iPad", "iPod touch"] {
			assert!(is_apple_platform(apple), "{apple}");
		}

		for other in ["Win32", "Linux x86_64", "Linux armv81", "Android", ""] {
			assert!(!is_apple_platform(other), "{other}");
		}
	}

	#[test]
	fn the_primary_modifier_is_command_on_apple_and_control_elsewhere() {
		let command = KeyPress::new("k").meta();
		let control = KeyPress::new("k").ctrl();

		assert_eq!(command.is_primary(), cfg!(target_vendor = "apple"));
		assert_eq!(control.is_primary(), !cfg!(target_vendor = "apple"));
		assert!(!KeyPress::new("k").is_primary());
		assert!(!KeyPress::new("k").ctrl().meta().is_primary());
	}
}
