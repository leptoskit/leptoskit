//! The binary render transaction the generated iOS and Android apps read.
//!
//! Decoding the JSON transaction cost the platforms more than some of the
//! work it describes: Swift's `JSONDecoder` took 30 ms for the 6,000
//! mutations that create 1,000 cards, and Android parsed every batch into a
//! tree of `JSONObject`s, then looked each property up by name. This form is
//! read with a cursor and fixed-width loads instead. It carries exactly what
//! the JSON transaction does: properties the renderers apply on every view
//! are typed fields, and any other property that is set travels in the
//! JSON form, inside the record.
//!
//! Little endian throughout:
//!
//! ```text
//! transaction = "LKB1" root:i64 (-1 for none) count:u32 mutation{count}
//! mutation    = 1 id:u32 kind:str8 props          create
//!             | 2 id:u32 props                    update props
//!             | 3 id:u32 x:f32 y:f32 w:f32 h:f32  update layout
//!             | 4 parent:u32 child:u32 index:u32  insert child
//!             | 5 parent:u32 child:u32            remove child
//!             | 6 id:u32                          delete
//! props       = present:u32, then each present field in bit order:
//!                0 text str             1 source str
//!                2 placeholder str      3 value str
//!                4 accessibility_label str
//!                5 color u32            6 background u32
//!                7 border_color u32     8 enabled u8
//!                9 hidden u8           10 clip u8
//!               11 corner_radius f32   12 border_width f32
//!               13 opacity f32         14 font_size f32
//!               15 font_weight u8 (0 regular, 1 medium, 2 semibold, 3 bold,
//!                  4 thin, 5 extra_light, 6 light, 7 extra_bold, 8 black)
//!               16 text_align u8 (0 start, 1 center, 2 end)
//!               17 transform
//!               18 animation
//!               19 direction u8 (0 Ltr, 1 Rtl)
//!               20 italic u8
//!               21 line_height (0 relative:f32 | 1 fixed:f32)
//!               22 font_family (0 system | 1 declared:u32)
//!               23 checked u8
//!               24 running u8
//!               25 border_widths (top:f32 right:f32 bottom:f32 left:f32)
//!               26 spans (count:u16 span{count})
//!               27 id str
//!               28 scroll_offset (x:f32 y:f32 animated:u8)
//!               29 focused u8
//!               30 ext: present_ext:u32, then each present extended field in
//!                  bit order:
//!                   0 focus_request u64
//!                   1 overlay (open:u8 flags:u8 (1 anchor, 2 placement,
//!                     4 initial_focus) [anchor:str] [placement:u8]
//!                     [initial_focus:str])
//!                   2 slider (min:f64 max:f64 value:f64 has_step:u8
//!                     [step:f64])
//!                   3 progress (0 indeterminate | 1 determinate:f64)
//!                   4 read_only u8
//!                   5 max_length u32
//!                   6 autocorrect u8
//!                   7 autocomplete str
//!                   8 keyboard u8 (0 text, 1 email, 2 number, 3 decimal,
//!                     4 phone, 5 url, 6 search, 7 date, 8 time, 9 date_time)
//!                   9 capitalize u8 (0 none, 1 words, 2 sentences, 3 characters)
//!                  10 submit_label u8 (0 done, 1 go, 2 next, 3 search, 4 send)
//!                  11 aria (mask:u32, then each present field in bit order:
//!                     0 role:str8, 1 aria_level:u32, 2 aria_hidden:u8,
//!                     3 aria_live:u8, 4 aria_live_text:str, 5 aria_expanded:u8,
//!                     6 aria_selected:u8, 7 aria_checked:u8, 8 aria_pressed:u8,
//!                     9 aria_busy:u8, 10 aria_invalid:u8, 11 aria_required:u8,
//!                     12 aria_read_only:u8, 13 aria_modal:u8,
//!                     14 aria_current:u8, 15 aria_pos_in_set:u32,
//!                     16 aria_set_size:u32, 17 aria_description:str,
//!                     18 aria_role_description:str, 19 aria_value_text:str,
//!                     20 tab_index:i32)
//!                  12 content_insets (top:f32 right:f32 bottom:f32 left:f32)
//!               31 rest str: every other set property, as the JSON object
//!                  the JSON transaction sends for props
//! str8        = length:u8 utf8
//! str         = length:u32 utf8
//! span        = text:str flags:u8 (1 color, 2 background, 4 font_weight,
//!               8 italic) [color:u32] [background:u32] [font_weight:u8]
//!               [italic:u8]
//! transform   = translate_x:offset translate_y:offset scale_x:f32 scale_y:f32
//!               rotate:f32 (clockwise degrees)
//! offset      = points:f32 percent:f32 (of the widget's own size)
//! animation   = parts:u8, then each present part in bit order:
//!               0 transition = properties:u8 (1 opacity, 2 transform,
//!                 4 colors) delay:f32 curve
//!               1 keyframes  = duration:f32 delay:f32 iterations:f32
//!                 (+inf plays forever) alternate:u8 easing count:u8
//!                 keyframe{count}
//!               2 entering   = presence
//!               3 exiting    = presence
//!               4 layout     = curve
//! keyframe    = offset:f32 visual easing_set:u8 [easing]
//! presence    = visual delay:f32 curve
//! visual      = present:u8 (1 opacity, 2 transform) [opacity:f32] [transform]
//! curve       = 0 duration:f32 easing | 1 mass:f32 stiffness:f32 damping:f32
//! easing      = 0 (linear) | 1 x1:f32 y1:f32 x2:f32 y2:f32 (cubic Bézier)
//! ```
//!
//! Durations and delays are milliseconds. Every animation value arrives
//! already sanitized: finite, bounded, and at most sixteen keyframes.

use std::collections::BTreeMap;
use std::io;

use leptoskit_native::Appearance;
use leptoskit_native::Backdrop;
use leptoskit_native::BorderWidths;
use leptoskit_native::BoxShadow;
use leptoskit_native::Capitalize;
use leptoskit_native::CornerRadii;
use leptoskit_native::Drawing;
use leptoskit_native::FontFamily;
use leptoskit_native::FontWeight;
use leptoskit_native::HoverTracking;
use leptoskit_native::Keyboard;
use leptoskit_native::LineHeight;
use leptoskit_native::Mutation;
use leptoskit_native::NativeProps;
use leptoskit_native::Overlay;
use leptoskit_native::Placement;
use leptoskit_native::Progress;
use leptoskit_native::PropValue;
use leptoskit_native::RadioGroup;
use leptoskit_native::RevealRequest;
use leptoskit_native::ScrollOffset;
use leptoskit_native::SelectOption;
use leptoskit_native::SliderState;
use leptoskit_native::SubmitLabel;
use leptoskit_native::TextAlign;
use leptoskit_native::TextSpan;
use leptoskit_native::animation::Animation;
use leptoskit_native::animation::Curve;
use leptoskit_native::animation::Easing;
use leptoskit_native::animation::Iterations;
use leptoskit_native::animation::Presence;
use leptoskit_native::animation::Transform;
use leptoskit_native::animation::Visual;
use leptoskit_native::aria::Aria;
use leptoskit_native::aria::Current;
use leptoskit_native::aria::Invalid;
use leptoskit_native::aria::Live;
use leptoskit_native::aria::Tristate;

/// The first four bytes of every binary transaction.
pub(super) const MAGIC: &[u8; 4] = b"LKB1";

const CREATE: u8 = 1;
const UPDATE_PROPS: u8 = 2;
const UPDATE_LAYOUT: u8 = 3;
const INSERT_CHILD: u8 = 4;
const REMOVE_CHILD: u8 = 5;
const DELETE: u8 = 6;

const TEXT: u32 = 1 << 0;
const SOURCE: u32 = 1 << 1;
const PLACEHOLDER: u32 = 1 << 2;
const VALUE: u32 = 1 << 3;
const ACCESSIBILITY_LABEL: u32 = 1 << 4;
const COLOR: u32 = 1 << 5;
const BACKGROUND: u32 = 1 << 6;
const BORDER_COLOR: u32 = 1 << 7;

const ENABLED: u32 = 1 << 8;
const HIDDEN: u32 = 1 << 9;
const CLIP: u32 = 1 << 10;
const CORNER_RADIUS: u32 = 1 << 11;
const BORDER_WIDTH: u32 = 1 << 12;
const OPACITY: u32 = 1 << 13;
const FONT_SIZE: u32 = 1 << 14;
const FONT_WEIGHT: u32 = 1 << 15;

const TEXT_ALIGN: u32 = 1 << 16;
const TRANSFORM: u32 = 1 << 17;
const ANIMATION: u32 = 1 << 18;
const DIRECTION: u32 = 1 << 19;
const ITALIC: u32 = 1 << 20;
const LINE_HEIGHT: u32 = 1 << 21;
const FONT_FAMILY: u32 = 1 << 22;
const CHECKED: u32 = 1 << 23;

const RUNNING: u32 = 1 << 24;
const BORDER_WIDTHS: u32 = 1 << 25;
const SPANS: u32 = 1 << 26;
const ID: u32 = 1 << 27;
const SCROLL_OFFSET: u32 = 1 << 28;
const FOCUSED: u32 = 1 << 29;
const EXT: u32 = 1 << 30;
const REST: u32 = 1 << 31;

const EXT_FOCUS_REQUEST: u32 = 1 << 0;
const EXT_OVERLAY: u32 = 1 << 1;
const EXT_SLIDER: u32 = 1 << 2;
const EXT_PROGRESS: u32 = 1 << 3;
const EXT_READ_ONLY: u32 = 1 << 4;
const EXT_MAX_LENGTH: u32 = 1 << 5;
const EXT_AUTOCORRECT: u32 = 1 << 6;
const EXT_AUTOCOMPLETE: u32 = 1 << 7;

const EXT_KEYBOARD: u32 = 1 << 8;
const EXT_CAPITALIZE: u32 = 1 << 9;
const EXT_SUBMIT_LABEL: u32 = 1 << 10;
const EXT_ARIA: u32 = 1 << 11;
const EXT_CONTENT_INSETS: u32 = 1 << 12;

const ARIA_ROLE: u32 = 1 << 0;
const ARIA_LEVEL: u32 = 1 << 1;
const ARIA_HIDDEN: u32 = 1 << 2;
const ARIA_LIVE: u32 = 1 << 3;
const ARIA_LIVE_TEXT: u32 = 1 << 4;
const ARIA_EXPANDED: u32 = 1 << 5;
const ARIA_SELECTED: u32 = 1 << 6;
const ARIA_CHECKED: u32 = 1 << 7;

const ARIA_PRESSED: u32 = 1 << 8;
const ARIA_BUSY: u32 = 1 << 9;
const ARIA_INVALID: u32 = 1 << 10;
const ARIA_REQUIRED: u32 = 1 << 11;
const ARIA_READ_ONLY: u32 = 1 << 12;
const ARIA_MODAL: u32 = 1 << 13;
const ARIA_CURRENT: u32 = 1 << 14;
const ARIA_POS_IN_SET: u32 = 1 << 15;
const ARIA_SET_SIZE: u32 = 1 << 16;
const ARIA_DESCRIPTION: u32 = 1 << 17;
const ARIA_ROLE_DESCRIPTION: u32 = 1 << 18;
const ARIA_VALUE_TEXT: u32 = 1 << 19;
const ARIA_TAB_INDEX: u32 = 1 << 20;

/// Encodes one commit's mutations, failing once the transaction would pass
/// `limit` bytes.
pub(super) fn encode(
	root: Option<usize>,
	mutations: &[Mutation],
	limit: usize,
) -> io::Result<Vec<u8>> {
	let mut writer = Writer {
		bytes: Vec::with_capacity(16 + mutations.len() * 24),
		limit,
	};
	writer.put(MAGIC)?;

	let root = match root {
		Some(root) => i64::try_from(root).map_err(|_| too_large("root id"))?,
		None => -1,
	};

	writer.put(&root.to_le_bytes())?;
	writer.u32(u32::try_from(mutations.len()).map_err(|_| too_large("mutation count"))?)?;

	for mutation in mutations {
		match mutation {
			Mutation::Create { id, kind, props } => {
				writer.put(&[CREATE])?;
				writer.id(id.index())?;
				let name = kind.wire_name();
				writer.put(&[u8::try_from(name.len()).map_err(|_| too_large("kind name"))?])?;
				writer.put(name.as_bytes())?;
				writer.props(props)?;
			}
			Mutation::UpdateProps { id, props } => {
				writer.put(&[UPDATE_PROPS])?;
				writer.id(id.index())?;
				writer.props(props)?;
			}
			Mutation::UpdateLayout {
				id,
				x,
				y,
				width,
				height,
			} => {
				writer.put(&[UPDATE_LAYOUT])?;
				writer.id(id.index())?;

				for value in [x, y, width, height] {
					writer.put(&value.to_le_bytes())?;
				}
			}
			Mutation::InsertChild {
				parent,
				child,
				index,
			} => {
				writer.put(&[INSERT_CHILD])?;
				writer.id(parent.index())?;
				writer.id(child.index())?;
				writer.id(*index)?;
			}
			Mutation::RemoveChild { parent, child } => {
				writer.put(&[REMOVE_CHILD])?;
				writer.id(parent.index())?;
				writer.id(child.index())?;
			}
			Mutation::Delete { id } => {
				writer.put(&[DELETE])?;
				writer.id(id.index())?;
			}
		}
	}

	Ok(writer.bytes)
}

fn too_large(what: &str) -> io::Error {
	io::Error::other(format!("render transaction {what} out of range"))
}

fn font_weight_code(weight: FontWeight) -> u8 {
	// The weights added later follow the first four, so a renderer
	// built before them still reads those.
	match weight {
		FontWeight::Regular => 0,
		FontWeight::Medium => 1,
		FontWeight::Semibold => 2,
		FontWeight::Bold => 3,
		FontWeight::Thin => 4,
		FontWeight::ExtraLight => 5,
		FontWeight::Light => 6,
		FontWeight::ExtraBold => 7,
		FontWeight::Black => 8,
	}
}

struct Writer {
	bytes: Vec<u8>,
	limit: usize,
}

impl Writer {
	fn put(&mut self, bytes: &[u8]) -> io::Result<()> {
		if bytes.len() > self.limit - self.bytes.len() {
			return Err(io::Error::other("render transaction byte limit exceeded"));
		}

		self.bytes.extend_from_slice(bytes);
		Ok(())
	}

	fn u16(&mut self, value: u16) -> io::Result<()> {
		self.put(&value.to_le_bytes())
	}

	fn u32(&mut self, value: u32) -> io::Result<()> {
		self.put(&value.to_le_bytes())
	}

	fn u64(&mut self, value: u64) -> io::Result<()> {
		self.put(&value.to_le_bytes())
	}

	fn f64(&mut self, value: f64) -> io::Result<()> {
		self.put(&value.to_le_bytes())
	}

	fn id(&mut self, value: usize) -> io::Result<()> {
		self.u32(u32::try_from(value).map_err(|_| too_large("id"))?)
	}

	fn str8(&mut self, value: &str) -> io::Result<()> {
		self.put(&[u8::try_from(value.len()).map_err(|_| too_large("str8"))?])?;
		self.put(value.as_bytes())
	}

	fn string(&mut self, value: &str) -> io::Result<()> {
		self.u32(u32::try_from(value.len()).map_err(|_| too_large("string"))?)?;
		self.put(value.as_bytes())
	}

	fn props(&mut self, props: &NativeProps) -> io::Result<()> {
		let rest = encode_rest(props)?;
		let ext = ext_mask(props);

		let mut present = 0;
		for (bit, set) in [
			(TEXT, props.text.is_some()),
			(SOURCE, props.source.is_some()),
			(PLACEHOLDER, props.placeholder.is_some()),
			(VALUE, props.value.is_some()),
			(ACCESSIBILITY_LABEL, props.accessibility_label.is_some()),
			(COLOR, props.color.is_some()),
			(BACKGROUND, props.background.is_some()),
			(BORDER_COLOR, props.border_color.is_some()),
			(ENABLED, props.enabled.is_some()),
			(HIDDEN, props.hidden.is_some()),
			(CLIP, props.clip.is_some()),
			(CORNER_RADIUS, props.corner_radius.is_some()),
			(BORDER_WIDTH, props.border_width.is_some()),
			(OPACITY, props.opacity.is_some()),
			(FONT_SIZE, props.font_size.is_some()),
			(FONT_WEIGHT, props.font_weight.is_some()),
			(TEXT_ALIGN, props.text_align.is_some()),
			(TRANSFORM, props.transform.is_some()),
			(ANIMATION, props.animation.is_some()),
			(DIRECTION, props.direction.is_some()),
			(ITALIC, props.italic.is_some()),
			(LINE_HEIGHT, props.line_height.is_some()),
			(FONT_FAMILY, props.font_family.is_some()),
			(CHECKED, props.checked.is_some()),
			(RUNNING, props.running.is_some()),
			(BORDER_WIDTHS, props.border_widths.is_some()),
			(SPANS, spans_use_binary(props.spans.as_deref())),
			(ID, props.id.is_some()),
			(SCROLL_OFFSET, props.scroll_offset.is_some()),
			(FOCUSED, props.focused.is_some()),
			(EXT, ext != 0),
			(REST, rest.is_some()),
		] {
			if set {
				present |= bit;
			}
		}
		self.u32(present)?;

		for value in [
			&props.text,
			&props.source,
			&props.placeholder,
			&props.value,
			&props.accessibility_label,
		]
		.into_iter()
		.flatten()
		{
			self.string(value)?;
		}

		for value in [props.color, props.background, props.border_color]
			.into_iter()
			.flatten()
		{
			self.u32(value.0)?;
		}

		for value in [props.enabled, props.hidden, props.clip]
			.into_iter()
			.flatten()
		{
			self.put(&[u8::from(value)])?;
		}

		for value in [
			props.corner_radius,
			props.border_width,
			props.opacity,
			props.font_size,
		]
		.into_iter()
		.flatten()
		{
			self.put(&value.to_le_bytes())?;
		}

		if let Some(weight) = props.font_weight {
			self.put(&[font_weight_code(weight)])?;
		}

		if let Some(align) = props.text_align {
			self.put(&[match align {
				TextAlign::Start => 0,
				TextAlign::Center => 1,
				TextAlign::End => 2,
			}])?;
		}

		if let Some(transform) = &props.transform {
			self.transform(transform)?;
		}

		if let Some(animation) = props.animation.as_deref() {
			self.animation(animation)?;
		}

		self.props_extended(props, ext, rest.as_deref())
	}

	fn props_extended(
		&mut self,
		props: &NativeProps,
		ext: u32,
		rest: Option<&str>,
	) -> io::Result<()> {
		if let Some(direction) = props.direction {
			self.put(&[u8::from(direction.is_rtl())])?;
		}

		if let Some(italic) = props.italic {
			self.put(&[u8::from(italic)])?;
		}

		if let Some(line_height) = props.line_height {
			self.line_height(line_height)?;
		}

		if let Some(family) = props.font_family {
			self.font_family(family)?;
		}

		if let Some(checked) = props.checked {
			self.put(&[u8::from(checked)])?;
		}

		if let Some(running) = props.running {
			self.put(&[u8::from(running)])?;
		}

		if let Some(widths) = props.border_widths {
			self.border_widths(widths)?;
		}

		if let Some(spans) = props.spans.as_deref()
			&& spans_use_binary(Some(spans))
		{
			self.spans(spans)?;
		}

		if let Some(id) = props.id.as_deref() {
			self.string(id)?;
		}

		if let Some(offset) = props.scroll_offset {
			self.scroll_offset(offset)?;
		}

		if let Some(focused) = props.focused {
			self.put(&[u8::from(focused)])?;
		}

		if ext != 0 {
			self.u32(ext)?;
			self.props_ext(props, ext)?;
		}

		if let Some(rest) = rest {
			self.string(rest)?;
		}

		Ok(())
	}

	fn props_ext(&mut self, props: &NativeProps, ext: u32) -> io::Result<()> {
		if ext & EXT_FOCUS_REQUEST != 0
			&& let Some(request) = props.focus_request
		{
			self.u64(request)?;
		}

		if ext & EXT_OVERLAY != 0
			&& let Some(overlay) = props.overlay.as_ref()
		{
			self.overlay(overlay)?;
		}

		if ext & EXT_SLIDER != 0
			&& let Some(slider) = props.slider
		{
			self.slider(slider)?;
		}

		if ext & EXT_PROGRESS != 0
			&& let Some(progress) = props.progress
		{
			self.progress(progress)?;
		}

		if ext & EXT_READ_ONLY != 0
			&& let Some(read_only) = props.read_only
		{
			self.put(&[u8::from(read_only)])?;
		}

		if ext & EXT_MAX_LENGTH != 0
			&& let Some(max_length) = props.max_length.and_then(|v| u32::try_from(v).ok())
		{
			self.u32(max_length)?;
		}

		if ext & EXT_AUTOCORRECT != 0
			&& let Some(autocorrect) = props.autocorrect
		{
			self.put(&[u8::from(autocorrect)])?;
		}

		if ext & EXT_AUTOCOMPLETE != 0
			&& let Some(autocomplete) = props.autocomplete.as_deref()
		{
			self.string(autocomplete)?;
		}

		if ext & EXT_KEYBOARD != 0
			&& let Some(keyboard) = props.keyboard
		{
			self.put(&[keyboard_code(keyboard)])?;
		}

		if ext & EXT_CAPITALIZE != 0
			&& let Some(capitalize) = props.capitalize
		{
			self.put(&[capitalize_code(capitalize)])?;
		}

		if ext & EXT_SUBMIT_LABEL != 0
			&& let Some(submit_label) = props.submit_label
		{
			self.put(&[submit_label_code(submit_label)])?;
		}

		if ext & EXT_ARIA != 0
			&& let Some(aria) = props.aria.as_deref()
		{
			self.aria(aria)?;
		}

		if ext & EXT_CONTENT_INSETS != 0
			&& let Some(insets) = props.content_insets
		{
			self.f32s(&[insets.top, insets.right, insets.bottom, insets.left])?;
		}

		Ok(())
	}

	fn scroll_offset(&mut self, offset: ScrollOffset) -> io::Result<()> {
		self.f32s(&[offset.x, offset.y])?;
		self.put(&[u8::from(offset.animated)])
	}

	fn overlay(&mut self, overlay: &Overlay) -> io::Result<()> {
		self.put(&[u8::from(overlay.open)])?;
		let has_placement = overlay.placement != Placement::default();
		let flags = u8::from(overlay.anchor.is_some())
			| (u8::from(has_placement) << 1)
			| (u8::from(overlay.initial_focus.is_some()) << 2);
		self.put(&[flags])?;

		if let Some(anchor) = overlay.anchor.as_deref() {
			self.string(anchor)?;
		}

		if has_placement {
			self.put(&[placement_code(overlay.placement)])?;
		}

		if let Some(focus) = overlay.initial_focus.as_deref() {
			self.string(focus)?;
		}

		Ok(())
	}

	fn slider(&mut self, slider: SliderState) -> io::Result<()> {
		self.f64(slider.min())?;
		self.f64(slider.max())?;
		self.f64(slider.value())?;

		if let Some(step) = slider.step() {
			self.put(&[1])?;
			self.f64(step)
		} else {
			self.put(&[0])
		}
	}

	fn progress(&mut self, progress: Progress) -> io::Result<()> {
		match progress {
			Progress::Indeterminate => self.put(&[0]),
			Progress::Determinate(value) => {
				self.put(&[1])?;
				self.f64(f64::from(value))
			}
		}
	}

	fn aria(&mut self, aria: &Aria) -> io::Result<()> {
		let mut mask = 0u32;
		for (bit, set) in [
			(ARIA_ROLE, aria.role.is_some()),
			(ARIA_LEVEL, aria.level.is_some()),
			(ARIA_HIDDEN, aria.hidden.is_some()),
			(ARIA_LIVE, aria.live.is_some()),
			(ARIA_LIVE_TEXT, aria.live_text.is_some()),
			(ARIA_EXPANDED, aria.expanded.is_some()),
			(ARIA_SELECTED, aria.selected.is_some()),
			(ARIA_CHECKED, aria.checked.is_some()),
			(ARIA_PRESSED, aria.pressed.is_some()),
			(ARIA_BUSY, aria.busy.is_some()),
			(ARIA_INVALID, aria.invalid.is_some()),
			(ARIA_REQUIRED, aria.required.is_some()),
			(ARIA_READ_ONLY, aria.read_only.is_some()),
			(ARIA_MODAL, aria.modal.is_some()),
			(ARIA_CURRENT, aria.current.is_some()),
			(ARIA_POS_IN_SET, aria.pos_in_set.is_some()),
			(ARIA_SET_SIZE, aria.set_size.is_some()),
			(ARIA_DESCRIPTION, aria.description.is_some()),
			(ARIA_ROLE_DESCRIPTION, aria.role_description.is_some()),
			(ARIA_VALUE_TEXT, aria.value_text.is_some()),
			(ARIA_TAB_INDEX, aria.tab_index.is_some()),
		] {
			if set {
				mask |= bit;
			}
		}
		self.u32(mask)?;

		if let Some(role) = aria.role {
			self.str8(role.wire_name())?;
		}

		if let Some(level) = aria.level {
			self.u32(level)?;
		}

		if let Some(hidden) = aria.hidden {
			self.put(&[u8::from(hidden)])?;
		}

		if let Some(live) = aria.live {
			self.put(&[live_code(live)])?;
		}

		if let Some(live_text) = aria.live_text.as_deref() {
			self.string(live_text)?;
		}

		if let Some(expanded) = aria.expanded {
			self.put(&[u8::from(expanded)])?;
		}

		if let Some(selected) = aria.selected {
			self.put(&[u8::from(selected)])?;
		}

		if let Some(checked) = aria.checked {
			self.put(&[tristate_code(checked)])?;
		}

		if let Some(pressed) = aria.pressed {
			self.put(&[tristate_code(pressed)])?;
		}

		if let Some(busy) = aria.busy {
			self.put(&[u8::from(busy)])?;
		}

		if let Some(invalid) = aria.invalid {
			self.put(&[invalid_code(invalid)])?;
		}

		if let Some(required) = aria.required {
			self.put(&[u8::from(required)])?;
		}

		if let Some(read_only) = aria.read_only {
			self.put(&[u8::from(read_only)])?;
		}

		if let Some(modal) = aria.modal {
			self.put(&[u8::from(modal)])?;
		}

		if let Some(current) = aria.current {
			self.put(&[current_code(current)])?;
		}

		if let Some(pos_in_set) = aria.pos_in_set {
			self.u32(pos_in_set)?;
		}

		if let Some(set_size) = aria.set_size {
			self.u32(set_size)?;
		}

		if let Some(description) = aria.description.as_deref() {
			self.string(description)?;
		}

		if let Some(role_description) = aria.role_description.as_deref() {
			self.string(role_description)?;
		}

		if let Some(value_text) = aria.value_text.as_deref() {
			self.string(value_text)?;
		}

		if let Some(tab_index) = aria.tab_index {
			self.put(&tab_index.to_le_bytes())?;
		}

		Ok(())
	}

	fn line_height(&mut self, height: LineHeight) -> io::Result<()> {
		match height {
			LineHeight::Relative(value) => {
				self.put(&[0])?;
				self.f32s(&[value])
			}
			LineHeight::Fixed(value) => {
				self.put(&[1])?;
				self.f32s(&[value])
			}
		}
	}

	fn font_family(&mut self, family: FontFamily) -> io::Result<()> {
		match family {
			FontFamily::System => self.put(&[0]),
			FontFamily::Declared(index) => {
				self.put(&[1])?;
				self.u32(u32::from(index))
			}
		}
	}

	fn border_widths(&mut self, widths: BorderWidths) -> io::Result<()> {
		self.f32s(&[widths.top, widths.right, widths.bottom, widths.left])
	}

	fn spans(&mut self, spans: &[TextSpan]) -> io::Result<()> {
		self.u16(u16::try_from(spans.len()).map_err(|_| too_large("span count"))?)?;

		for span in spans {
			self.string(&span.text)?;
			let flags = u8::from(span.color.is_some())
				| (u8::from(span.background.is_some()) << 1)
				| (u8::from(span.font_weight.is_some()) << 2)
				| (u8::from(span.italic.is_some()) << 3);
			self.put(&[flags])?;

			if let Some(color) = span.color {
				self.u32(color.0)?;
			}

			if let Some(background) = span.background {
				self.u32(background.0)?;
			}

			if let Some(weight) = span.font_weight {
				self.put(&[font_weight_code(weight)])?;
			}

			if let Some(italic) = span.italic {
				self.put(&[u8::from(italic)])?;
			}
		}

		Ok(())
	}

	fn f32s(&mut self, values: &[f32]) -> io::Result<()> {
		for value in values {
			self.put(&value.to_le_bytes())?;
		}

		Ok(())
	}

	fn transform(&mut self, transform: &Transform) -> io::Result<()> {
		self.f32s(&[
			transform.translate_x.points,
			transform.translate_x.percent,
			transform.translate_y.points,
			transform.translate_y.percent,
			transform.scale_x,
			transform.scale_y,
			transform.rotate,
		])
	}

	fn animation(&mut self, animation: &Animation) -> io::Result<()> {
		let parts = [
			animation.transition.is_some(),
			animation.keyframes.is_some(),
			animation.entering.is_some(),
			animation.exiting.is_some(),
			animation.layout.is_some(),
		]
		.into_iter()
		.enumerate()
		.fold(0_u8, |parts, (bit, set)| parts | (u8::from(set) << bit));
		self.put(&[parts])?;

		if let Some(transition) = animation.transition {
			self.put(&[transition.properties.bits()])?;
			self.f32s(&[transition.delay_ms])?;
			self.curve(transition.curve)?;
		}

		if let Some(keyframes) = &animation.keyframes {
			self.f32s(&[
				keyframes.duration_ms,
				keyframes.delay_ms,
				match keyframes.iterations {
					Iterations::Count(count) => count,
					Iterations::Infinite => f32::INFINITY,
				},
			])?;
			self.put(&[u8::from(keyframes.alternate)])?;
			self.easing(keyframes.easing)?;
			let frames = &keyframes.frames;
			// The record counts at most 255 keyframes. Of more, it carries that
			// many evenly chosen ones, from the first to the last.
			let count = u8::try_from(frames.len()).unwrap_or(u8::MAX);
			self.put(&[count])?;

			for index in 0..usize::from(count) {
				let frame = &frames[if frames.len() > usize::from(count) {
					index * (frames.len() - 1) / usize::from(count - 1)
				} else {
					index
				}];
				self.f32s(&[frame.offset])?;
				self.visual(&frame.visual)?;
				self.put(&[u8::from(frame.easing.is_some())])?;

				if let Some(easing) = frame.easing {
					self.easing(easing)?;
				}
			}
		}

		for presence in [animation.entering, animation.exiting]
			.into_iter()
			.flatten()
		{
			self.presence(&presence)?;
		}

		if let Some(curve) = animation.layout {
			self.curve(curve)?;
		}

		Ok(())
	}

	fn presence(&mut self, presence: &Presence) -> io::Result<()> {
		self.visual(&presence.visual)?;
		self.f32s(&[presence.delay_ms])?;
		self.curve(presence.curve)
	}

	fn visual(&mut self, visual: &Visual) -> io::Result<()> {
		self.put(&[
			u8::from(visual.opacity.is_some()) | (u8::from(visual.transform.is_some()) << 1)
		])?;

		if let Some(opacity) = visual.opacity {
			self.f32s(&[opacity])?;
		}

		if let Some(transform) = &visual.transform {
			self.transform(transform)?;
		}

		Ok(())
	}

	fn curve(&mut self, curve: Curve) -> io::Result<()> {
		match curve {
			Curve::Timing {
				duration_ms,
				easing,
			} => {
				self.put(&[0])?;
				self.f32s(&[duration_ms])?;
				self.easing(easing)
			}
			Curve::Spring(spring) => {
				self.put(&[1])?;
				self.f32s(&[spring.mass, spring.stiffness, spring.damping])
			}
		}
	}

	fn easing(&mut self, easing: Easing) -> io::Result<()> {
		match easing {
			Easing::Linear => self.put(&[0]),
			Easing::CubicBezier(points) => {
				self.put(&[1])?;
				self.f32s(&points)
			}
		}
	}
}

/// Whether this host's window has a pointer to rest or right-click with. A
/// phone or watch is never sent tooltips, nor asked to track the pointer.
const POINTER_HOST: bool = !cfg!(any(
	target_os = "ios",
	target_os = "watchos",
	target_os = "android",
	target_env = "ohos"
));

/// Borrowing view of the non-typed fields of [`NativeProps`] that ride in the
/// JSON `rest` payload, matching [`leptoskit_native::RareProps`]'s exact serde
/// field names, declaration order, and `skip_serializing_if` behavior without
/// cloning.
#[derive(serde::Serialize)]
struct RestPropsRef<'a, R> {
	#[serde(skip_serializing_if = "Option::is_none")]
	aria: Option<&'a Aria>,
	#[serde(skip_serializing_if = "Option::is_none")]
	rive: Option<&'a R>,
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
	max_length: Option<usize>,
	#[serde(skip_serializing_if = "Option::is_none")]
	backdrop: Option<&'a Backdrop>,
	#[serde(skip_serializing_if = "Option::is_none")]
	radio_group: Option<&'a RadioGroup>,
	#[serde(skip_serializing_if = "Option::is_none")]
	drawing: Option<&'a Drawing>,
	#[serde(skip_serializing_if = "Option::is_none")]
	corner_radii: Option<&'a CornerRadii>,
	#[serde(skip_serializing_if = "Option::is_none")]
	box_shadow: Option<&'a BoxShadow>,
	#[serde(skip_serializing_if = "Option::is_none")]
	z_index: Option<i32>,
	#[serde(skip_serializing_if = "Option::is_none")]
	theme_vars: Option<&'a BTreeMap<String, String>>,
	#[serde(skip_serializing_if = "Option::is_none")]
	spans: Option<&'a [TextSpan]>,
	#[serde(skip_serializing_if = "Option::is_none")]
	reveal: Option<&'a RevealRequest>,
	#[serde(skip_serializing_if = "Option::is_none")]
	appearance: Option<&'a Appearance>,
	#[serde(skip_serializing_if = "Option::is_none")]
	select_options: Option<&'a [SelectOption]>,
	#[serde(skip_serializing_if = "Option::is_none")]
	tooltip: Option<&'a str>,
	#[serde(skip_serializing_if = "Option::is_none")]
	tracks_hover: Option<&'a HoverTracking>,
	#[serde(skip_serializing_if = "Option::is_none")]
	tracks_context_menu: Option<bool>,
	#[serde(skip_serializing_if = "Option::is_none")]
	extra: Option<&'a BTreeMap<String, PropValue>>,
}

/// Encodes any property outside the typed `LKB1` bitset as JSON without
/// cloning [`NativeProps`], returning `None` with zero JSON allocation when
/// only typed fields are present.
fn encode_rest(props: &NativeProps) -> io::Result<Option<String>> {
	let NativeProps {
		// Typed fields sent directly in the binary record.
		text: _,
		color: _,
		background: _,
		enabled: _,
		hidden: _,
		clip: _,
		corner_radius: _,
		font_size: _,
		font_weight: _,
		text_align: _,
		direction: _,
		italic: _,
		rare,
	} = props;
	let Some(rare) = rare.get_if_set() else {
		return Ok(None);
	};
	let leptoskit_native::RareProps {
		// Typed fields sent directly in the binary record.
		source: _,
		accessibility_label: _,
		id: _,
		border_width: _,
		border_color: _,
		opacity: _,
		line_height: _,
		font_family: _,
		placeholder: _,
		value: _,
		transform: _,
		animation: _,
		checked: _,
		running: _,
		border_widths: _,
		scroll_offset: _,
		focused: _,
		focus_request: _,
		overlay: _,
		slider: _,
		progress: _,
		read_only: _,
		autocorrect: _,
		autocomplete: _,
		keyboard: _,
		capitalize: _,
		submit_label: _,
		content_insets: _,
		// Conditionally typed fields.
		aria,
		spans,
		max_length,
		// `motion` is `#[serde(skip)]`, so it never serializes.
		motion: _,
		// Non-typed fields that ride in the JSON `rest` payload.
		rive,
		scene3d,
		canvas,
		video,
		camera,
		map,
		live_photo,
		canvist_editor,
		backdrop,
		radio_group,
		select_options,
		drawing,
		reveal,
		appearance,
		corner_radii,
		box_shadow,
		z_index,
		theme_vars,
		tooltip,
		tracks_hover,
		tracks_context_menu,
		extra,
	} = rare;

	let pointer_hints = POINTER_HOST
		&& (tooltip.is_some() || tracks_hover.is_some() || tracks_context_menu.is_some());
	let spans_in_binary = spans_use_binary(spans.as_deref());
	let max_length_in_binary = max_length_uses_binary(*max_length);
	let aria_in_binary = aria_uses_binary(aria.as_deref());
	let has_rest = rive.is_some()
		|| scene3d.is_some()
		|| canvas.is_some()
		|| video.is_some()
		|| camera.is_some()
		|| map.is_some()
		|| live_photo.is_some()
		|| canvist_editor.is_some()
		|| backdrop.is_some()
		|| radio_group.is_some()
		|| select_options.is_some()
		|| drawing.is_some()
		|| reveal.is_some()
		|| appearance.is_some()
		|| corner_radii.is_some()
		|| box_shadow.is_some()
		|| z_index.is_some()
		|| theme_vars.is_some()
		|| pointer_hints
		|| (spans.is_some() && !spans_in_binary)
		|| (max_length.is_some() && !max_length_in_binary)
		|| (aria.is_some() && !aria_in_binary)
		|| !extra.is_empty();

	if !has_rest {
		return Ok(None);
	}

	let rest = RestPropsRef {
		aria: (!aria_in_binary).then_some(aria.as_deref()).flatten(),
		rive: rive.as_deref(),
		scene3d: *scene3d,
		canvas: *canvas,
		video: *video,
		camera: *camera,
		map: *map,
		live_photo: *live_photo,
		canvist_editor: *canvist_editor,
		max_length: (!max_length_in_binary).then_some(*max_length).flatten(),
		backdrop: backdrop.as_ref(),
		radio_group: radio_group.as_ref(),
		drawing: drawing.as_ref(),
		corner_radii: corner_radii.as_ref(),
		box_shadow: box_shadow.as_ref(),
		z_index: *z_index,
		theme_vars: theme_vars.as_ref(),
		spans: (!spans_in_binary).then_some(spans.as_deref()).flatten(),
		reveal: reveal.as_ref(),
		appearance: appearance.as_ref(),
		select_options: select_options.as_deref(),
		tooltip: POINTER_HOST.then_some(tooltip.as_deref()).flatten(),
		tracks_hover: POINTER_HOST.then_some(tracks_hover.as_ref()).flatten(),
		tracks_context_menu: POINTER_HOST.then_some(*tracks_context_menu).flatten(),
		extra: (!extra.is_empty()).then_some(extra),
	};

	serde_json::to_string(&rest)
		.map(Some)
		.map_err(io::Error::other)
}

fn ext_mask(props: &NativeProps) -> u32 {
	let mut ext = 0u32;
	for (bit, set) in [
		(EXT_FOCUS_REQUEST, props.focus_request.is_some()),
		(EXT_OVERLAY, props.overlay.is_some()),
		(EXT_SLIDER, props.slider.is_some()),
		(EXT_PROGRESS, props.progress.is_some()),
		(EXT_READ_ONLY, props.read_only.is_some()),
		(EXT_MAX_LENGTH, max_length_uses_binary(props.max_length)),
		(EXT_AUTOCORRECT, props.autocorrect.is_some()),
		(EXT_AUTOCOMPLETE, props.autocomplete.is_some()),
		(EXT_KEYBOARD, props.keyboard.is_some()),
		(EXT_CAPITALIZE, props.capitalize.is_some()),
		(EXT_SUBMIT_LABEL, props.submit_label.is_some()),
		(EXT_ARIA, aria_uses_binary(props.aria.as_deref())),
		(EXT_CONTENT_INSETS, props.content_insets.is_some()),
	] {
		if set {
			ext |= bit;
		}
	}
	ext
}

const fn placement_code(placement: Placement) -> u8 {
	match placement {
		Placement::BelowStart => 0,
		Placement::Below => 1,
		Placement::BelowEnd => 2,
		Placement::AboveStart => 3,
		Placement::Above => 4,
		Placement::AboveEnd => 5,
	}
}

const fn keyboard_code(keyboard: Keyboard) -> u8 {
	match keyboard {
		Keyboard::Text => 0,
		Keyboard::Email => 1,
		Keyboard::Number => 2,
		Keyboard::Decimal => 3,
		Keyboard::Phone => 4,
		Keyboard::Url => 5,
		Keyboard::Search => 6,
		Keyboard::Date => 7,
		Keyboard::Time => 8,
		Keyboard::DateTime => 9,
	}
}

const fn capitalize_code(capitalize: Capitalize) -> u8 {
	match capitalize {
		Capitalize::None => 0,
		Capitalize::Words => 1,
		Capitalize::Sentences => 2,
		Capitalize::Characters => 3,
	}
}

const fn submit_label_code(label: SubmitLabel) -> u8 {
	match label {
		SubmitLabel::Done => 0,
		SubmitLabel::Go => 1,
		SubmitLabel::Next => 2,
		SubmitLabel::Search => 3,
		SubmitLabel::Send => 4,
	}
}

const fn live_code(live: Live) -> u8 {
	match live {
		Live::Off => 0,
		Live::Polite => 1,
		Live::Assertive => 2,
	}
}

const fn tristate_code(state: Tristate) -> u8 {
	match state {
		Tristate::False => 0,
		Tristate::True => 1,
		Tristate::Mixed => 2,
	}
}

const fn invalid_code(invalid: Invalid) -> u8 {
	match invalid {
		Invalid::False => 0,
		Invalid::True => 1,
		Invalid::Grammar => 2,
		Invalid::Spelling => 3,
	}
}

const fn current_code(current: Current) -> u8 {
	match current {
		Current::False => 0,
		Current::True => 1,
		Current::Page => 2,
		Current::Step => 3,
		Current::Location => 4,
		Current::Date => 5,
		Current::Time => 6,
	}
}

fn max_length_uses_binary(max_length: Option<usize>) -> bool {
	max_length.is_some_and(|value| u32::try_from(value).is_ok())
}

/// Returns true when `aria` is present and sets only the 21 fields encoded in
/// the `LKB1` binary `EXT_ARIA` record (covering every platform-rendered ARIA
/// attribute, including virtual list roles/positions, headings, live regions,
/// states, and descriptions).
fn aria_uses_binary(aria: Option<&Aria>) -> bool {
	aria.is_some_and(|aria| {
		aria.labelled_by.is_empty()
			&& aria.described_by.is_empty()
			&& aria.orientation.is_none()
			&& aria.multiline.is_none()
			&& aria.has_popup.is_none()
			&& aria.value_now.is_none()
			&& aria.value_min.is_none()
			&& aria.value_max.is_none()
			&& aria.atomic.is_none()
			&& aria.controls.is_empty()
			&& aria.extra.is_empty()
	})
}

/// Returns true when `spans` is present and every span uses only the four
/// attributes encoded directly in the `LKB1` binary `SPANS` record. Spans
/// carrying `font_size`, `underline`, or `href`, and more spans than the record
/// can count, ride in the JSON `rest` payload so older native binary decoders
/// stay backward-compatible.
fn spans_use_binary(spans: Option<&[TextSpan]>) -> bool {
	spans.is_some_and(|list| {
		u16::try_from(list.len()).is_ok()
			&& list.iter().all(|span| {
				span.font_size.is_none() && span.underline.is_none() && span.href.is_none()
			})
	})
}

#[cfg(test)]
mod tests;
