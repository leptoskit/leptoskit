//! Deterministic scoped CSS generation, motion keyframes, and inline SVG
//! rendering for `leptoskit_native::Element` without Tachys.

use std::collections::BTreeMap;
use std::collections::HashSet;
use std::fmt::Write as _;
use std::hash::BuildHasherDefault;
use std::hash::Hasher;
use std::sync::LazyLock;
use std::time::Duration;

use leptoskit_native::Animation;
use leptoskit_native::Color;
use leptoskit_native::Element;
use leptoskit_native::NativeKind;
use leptoskit_native::NativeProps;
use leptoskit_native::TextSpan;
use leptoskit_native::TextStyle;
use leptoskit_native::Theme;
use leptoskit_native::element::DEFAULT_PRESSED_OPACITY;
use leptoskit_native::element::is_pressable;
use leptoskit_native::motion::Easing;
use leptoskit_native::motion::Motion;
use leptoskit_native::motion::MotionProps;
use leptoskit_native::motion::Pose;
use leptoskit_native::motion::Spring;
use leptoskit_native::motion::Trigger;
use leptoskit_native::motion::ViewPhase;
use leptoskit_native::motion::ViewRange;
use leptoskit_native::tailwind::Tailwind;
use leptoskit_native::tailwind::keyword;
use leptoskit_native::vector::Drawing;
use leptoskit_native::vector::FillRule;
use leptoskit_native::vector::LineCap;
use leptoskit_native::vector::LineJoin;
use leptoskit_native::vector::Paint;
use leptoskit_native::vector::Stroke;
use leptoskit_native::vector::StrokeScaling;
use leptoskit_native::vector::VectorPath;
use leptoskit_native::vector::VectorScaling;
use leptoskit_yoga::BoxSizing;
use leptoskit_yoga::Dimension;
use leptoskit_yoga::Display;
use leptoskit_yoga::FlexDirection;
use leptoskit_yoga::FlexWrap;
use leptoskit_yoga::GridStyle;
use leptoskit_yoga::JustifyContent;
use leptoskit_yoga::Overflow;
use leptoskit_yoga::PositionType;
use leptoskit_yoga::Rect;
use leptoskit_yoga::TrackSizing;

use crate::html::HtmlElement;
use crate::html::path as svg_path;
use crate::html::svg as svg_el;
use crate::semantics;

/// Placeholder replaced by the element's scoped selector in motion rules.
pub const MOTION_SELECTOR: char = '\u{1}';

/// Deterministic, allocation-free 64-bit FNV-1a + `SplitMix64` hasher for CSS
/// scope identifiers.
///
/// Server rendering and browser hydration hash identical inputs to identical
/// scopes without pulling a cryptographic hash crate into Wasm bundles.
struct ScopeHasher(u64);

impl ScopeHasher {
	const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
	const PRIME: u64 = 0x0000_0100_0000_01b3;

	#[inline]
	const fn new() -> Self {
		Self(Self::OFFSET)
	}

	#[inline]
	fn update(&mut self, bytes: &[u8]) {
		let mut state = self.0;

		for &byte in bytes {
			state ^= u64::from(byte);
			state = state.wrapping_mul(Self::PRIME);
		}

		self.0 = state;
	}

	#[inline]
	const fn finish(self) -> u64 {
		let mut z = self.0;
		z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
		z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
		z ^ (z >> 31)
	}
}

/// A set of scope identifiers, hashed with [`ScopeHasher`]: the identifiers
/// are short and already hashes, so `SipHash` only adds work.
pub(crate) type ScopeSet = HashSet<String, BuildHasherDefault<KeyHasher>>;

/// [`ScopeHasher`] as a [`Hasher`], for [`ScopeSet`].
pub(crate) struct KeyHasher(u64);

impl Default for KeyHasher {
	fn default() -> Self {
		Self(ScopeHasher::OFFSET)
	}
}

impl Hasher for KeyHasher {
	fn write(&mut self, bytes: &[u8]) {
		let mut hasher = ScopeHasher(self.0);
		hasher.update(bytes);
		self.0 = hasher.0;
	}

	fn finish(&self) -> u64 {
		ScopeHasher(self.0).finish()
	}
}

/// Computes the deterministic 64-bit scope hash of `bytes`.
#[inline]
#[must_use]
pub fn scope_hash(bytes: &[u8]) -> u64 {
	let mut hasher = ScopeHasher::new();
	hasher.update(bytes);
	hasher.finish()
}

fn short_scope(prefix: &str, digest: u64) -> String {
	let mut scope = String::with_capacity(prefix.len() + 16);
	scope.push_str(prefix);
	push_hex(&mut scope, digest);
	scope
}

fn push_hex(out: &mut String, digest: u64) {
	const HEX: &[u8; 16] = b"0123456789abcdef";

	for shift in (0..16).rev() {
		out.push(char::from(HEX[(digest >> (shift * 4)) as usize & 0xf]));
	}
}

fn control_discriminant(kind: NativeKind, styles_active: bool) -> u8 {
	match kind {
		NativeKind::Button => u8::from(!styles_active),
		NativeKind::Pressable => {
			if styles_active {
				2
			} else {
				3
			}
		}
		NativeKind::Vector => 4,
		NativeKind::Modal => 5,
		NativeKind::Popover => 6,
		NativeKind::Switch => 7,
		NativeKind::ActivityIndicator => 8,
		NativeKind::HiddenInput => 9,
		_ => 0,
	}
}

/// Deterministic CSS scope identifier for one element's base delta + classes +
/// control decoration.
#[must_use]
pub fn style_scope(base: &str, classes: &str, kind: NativeKind, styles_active: bool) -> String {
	let mut scope = String::with_capacity(SCOPE_LEN);
	push_style_scope(&mut scope, base, classes, kind, styles_active);
	scope
}

/// The length of a [`style_scope`]: `lk-` and 16 hex digits.
pub const SCOPE_LEN: usize = 3 + 16;

/// Appends [`style_scope`] to `out`, so a caller can write the scope straight
/// into the class attribute.
pub fn push_style_scope(
	out: &mut String,
	base: &str,
	classes: &str,
	kind: NativeKind,
	styles_active: bool,
) {
	let mut hasher = ScopeHasher::new();
	hasher.update(base.as_bytes());
	hasher.update(b"\0");
	hasher.update(classes.as_bytes());
	hasher.update(b"\0");
	hasher.update(&[control_discriminant(kind, styles_active)]);
	out.push_str("lk-");
	push_hex(out, hasher.finish());
}

/// Deterministic CSS scope identifier for a root render's collected sheets.
#[must_use]
pub fn root_scope(sheets: &BTreeMap<String, String>) -> String {
	let mut hasher = ScopeHasher::new();

	for scope in sheets.keys() {
		hasher.update(scope.as_bytes());
		hasher.update(b"\0");
	}

	short_scope("lk-r", hasher.finish())
}

/// Deterministic CSS scope identifier for one motion rule set.
#[must_use]
pub fn motion_scope(rules: &str) -> String {
	short_scope("lk-m", scope_hash(rules.as_bytes()))
}

/// Builds the scoped stylesheet for a single style scope.
#[must_use]
pub fn scoped_sheet(
	scope: &str,
	base: &str,
	classes: &Tailwind,
	kind: NativeKind,
	styles_active: bool,
	motion: &str,
) -> String {
	scoped_sheet_with_tailwind(scope, base, classes, kind, styles_active, motion, false)
}

/// Builds the scoped stylesheet for a single style scope, optionally omitting
/// inline Tailwind utility rules when a static build-time stylesheet
/// (`/pkg/leptoskit-tailwind.css`) already provides them.
#[must_use]
pub(crate) fn scoped_sheet_with_tailwind(
	scope: &str,
	base: &str,
	classes: &Tailwind,
	kind: NativeKind,
	styles_active: bool,
	motion: &str,
	omit_tailwind: bool,
) -> String {
	#[cfg(all(
		any(
			leptoskit_static_tailwind,
			all(target_arch = "wasm32", feature = "static-tailwind")
		),
		not(test)
	))]
	{
		let _ = (classes, omit_tailwind);
		scoped_sheet_without_tailwind(scope, base, kind, styles_active, motion)
	}

	#[cfg(not(all(
		any(
			leptoskit_static_tailwind,
			all(target_arch = "wasm32", feature = "static-tailwind")
		),
		not(test)
	)))]
	{
		if omit_tailwind {
			return scoped_sheet_without_tailwind(scope, base, kind, styles_active, motion);
		}

		// Elements carry their scope as a class.
		let selector = format!(".{scope}");
		let base_rule = if base.is_empty() {
			String::new()
		} else {
			format!(":where({selector}){{{base}}}")
		};

		format!(
			"{base_rule}{}{}{motion}",
			classes.css_scoped(&selector),
			control(&selector, kind, styles_active),
		)
	}
}

fn scoped_sheet_without_tailwind(
	scope: &str,
	base: &str,
	kind: NativeKind,
	styles_active: bool,
	motion: &str,
) -> String {
	if base.is_empty() && motion.is_empty() && control_discriminant(kind, styles_active) == 0 {
		return String::new();
	}

	let selector = format!(".{scope}");
	let base_rule = if base.is_empty() {
		String::new()
	} else {
		format!(":where({selector}){{{base}}}")
	};

	format!(
		"{base_rule}{}{motion}",
		control(&selector, kind, styles_active),
	)
}

/// Assembles the full document stylesheet for a rendered `Element` tree:
/// active `Theme::css()`, scoped base defaults, and every deduplicated element
/// / motion / keyframe sheet.
#[must_use]
pub fn assemble_stylesheet(sheets: &BTreeMap<String, String>) -> (String, String) {
	let scope = root_scope(sheets);
	let sheets_len: usize = sheets.values().map(String::len).sum();
	let mut css = base_stylesheet(&scope, sheets_len);

	for sheet in sheets.values() {
		css.push_str(sheet);
	}

	(scope, css)
}

/// The active `Theme::css()` and the base defaults of every node under the
/// root marked `scope`, with room for `extra` more bytes.
pub(crate) fn base_stylesheet(scope: &str, extra: usize) -> String {
	let mut css = Theme::css();
	let base_defaults = defaults();
	css.reserve(base_defaults.len() + extra + 96);
	let _ = write!(
		css,
		":where([data-lk-root=\"{scope}\"],[data-lk-root=\"{scope}\"] \
		 [data-lk-style]){{{base_defaults}}}"
	);
	css
}

#[cfg(any(test, all(target_arch = "wasm32", feature = "csr")))]
fn is_lower_hex(bytes: &[u8]) -> bool {
	bytes.iter().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[cfg(any(test, all(target_arch = "wasm32", feature = "csr")))]
fn is_css_ident_char(byte: u8) -> bool {
	byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')
}

#[cfg(any(test, all(target_arch = "wasm32", feature = "csr")))]
fn extract_root_scope(css: &str) -> Option<String> {
	const PREFIX: &str = "data-lk-root=\"";
	const ROOT_LEN: usize = 4 + 16;

	let idx = css.find(PREFIX)?;
	let tail = css.get(idx + PREFIX.len()..)?;
	let bytes = tail.as_bytes();

	if bytes.len() > ROOT_LEN
		&& bytes.starts_with(b"lk-r")
		&& is_lower_hex(&bytes[4..ROOT_LEN])
		&& bytes[ROOT_LEN] == b'"'
	{
		Some(tail[..ROOT_LEN].to_owned())
	} else {
		None
	}
}

#[cfg(any(test, all(target_arch = "wasm32", feature = "csr")))]
fn insert_scope(scopes: &mut ScopeSet, candidate: &str) {
	if !scopes.contains(candidate) {
		scopes.insert(candidate.to_owned());
	}
}

/// Extracts the root scope and every scoped sheet key already emitted inside
/// an SSR `<style data-lk-styles>` tag so hydration can skip recompiling and
/// duplicating them.
#[cfg(any(test, all(target_arch = "wasm32", feature = "csr")))]
pub(crate) fn extract_ssr_scopes(css: &str) -> (Option<String>, ScopeSet) {
	const MOTION_PREFIX: &str = "[data-lk-motion=\"";
	const MOTION_LEN: usize = 4 + 16;
	const KEYFRAMES_PREFIX: &str = "@keyframes ";

	let root_scope = extract_root_scope(css);
	let mut scopes = ScopeSet::default();

	// 1. Element scopes: `.lk-<16 hex>`
	let mut rest = css;

	while let Some(idx) = rest.find(".lk-") {
		let tail = &rest[idx + 1..];
		let bytes = tail.as_bytes();

		if bytes.len() >= SCOPE_LEN
			&& is_lower_hex(&bytes[3..SCOPE_LEN])
			&& !bytes.get(SCOPE_LEN).copied().is_some_and(is_css_ident_char)
		{
			insert_scope(&mut scopes, &tail[..SCOPE_LEN]);
		}
		rest = &tail[3..];
	}

	// 2. Motion rule scopes: `[data-lk-motion="lk-m<16 hex>"]`
	let mut rest = css;

	while let Some(idx) = rest.find(MOTION_PREFIX) {
		let tail = &rest[idx + MOTION_PREFIX.len()..];
		let bytes = tail.as_bytes();

		if bytes.len() >= MOTION_LEN + 2
			&& bytes.starts_with(b"lk-m")
			&& is_lower_hex(&bytes[4..MOTION_LEN])
			&& &bytes[MOTION_LEN..MOTION_LEN + 2] == b"\"]"
		{
			insert_scope(&mut scopes, &tail[..MOTION_LEN]);
		}
		rest = tail;
	}

	// 3. Motion keyframes: `@keyframes lk-m-<12 hex>[-<replay_key>]{`
	let mut rest = css;

	while let Some(idx) = rest.find(KEYFRAMES_PREFIX) {
		let tail = &rest[idx + KEYFRAMES_PREFIX.len()..];

		if let Some(brace) = tail.find('{') {
			let name = &tail[..brace];
			let bytes = name.as_bytes();

			if bytes.len() >= 17
				&& bytes.starts_with(b"lk-m-")
				&& is_lower_hex(&bytes[5..17])
				&& (bytes.len() == 17 || bytes[17] == b'-')
				&& !bytes.iter().any(|b| b.is_ascii_whitespace() || *b == b'}')
			{
				insert_scope(&mut scopes, name);
			}
			rest = &tail[brace + 1..];
		} else {
			break;
		}
	}

	// 4. Drawn focus stylesheet.
	if css.contains("[data-lk-focus-ring=drawn]") {
		insert_scope(&mut scopes, DRAWN_FOCUS_SCOPE);
	}

	(root_scope, scopes)
}

/// Formats an RGBA [`Color`] as an 8-digit CSS hex string (`#rrggbbaa`).
#[must_use]
pub fn color_css(color: Color) -> String {
	format!("#{:08x}", color.0)
}

/// Typed base CSS declarations of a plain unstyled `View`, written once per
/// rendered root stylesheet.
#[must_use]
pub fn defaults() -> &'static str {
	static DEFAULTS: LazyLock<String> = LazyLock::new(|| base(&Element::view(), false));
	&DEFAULTS
}

/// Emits only the typed base declarations of `element` that differ from
/// [`defaults`].
///
/// For plain `View` / `Text` nodes styled only with Tailwind utilities, this
/// returns an empty `String` with zero heap allocations.
#[must_use]
pub fn delta_for(element: &Element, root: bool) -> String {
	let mut css = String::new();
	delta_into(&mut css, element, root);
	css
}

/// Appends what [`delta_for`] returns to `css`, so a caller compiling many
/// elements can reuse one buffer.
pub fn delta_into(css: &mut String, element: &Element, root: bool) {
	let tag = semantics::tag(
		element.kind,
		element.props.aria(),
		element.props.names_itself(),
		element.children.is_empty(),
	);
	delta_into_with_tag(css, element, root, tag);
}

/// Like [`delta_into`], reusing an already-computed semantic [`semantics::Tag`].
#[expect(
	clippy::too_many_lines,
	clippy::cognitive_complexity,
	reason = "flat exhaustive emission of non-default base CSS declarations keeps hot-path \
	          zero-allocation"
)]
pub(crate) fn delta_into_with_tag(
	css: &mut String,
	element: &Element,
	root: bool,
	tag: semantics::Tag,
) {
	let props = &element.props;
	let style = &element.style;
	let default_style = style.is_default();
	let has_rare = !props.rare.is_unset();

	if matches!(tag, semantics::Tag::List | semantics::Tag::ListItem) {
		css.push_str("list-style:none;");
	}

	if matches!(
		element.kind,
		NativeKind::Checkbox
			| NativeKind::Radio
			| NativeKind::Slider
			| NativeKind::LinearProgressIndicator
			| NativeKind::Select
			| NativeKind::FileInput
			| NativeKind::ColorPicker
	) {
		css.push_str("appearance:auto;accent-color:currentColor;");
	}

	if element.kind == NativeKind::Switch {
		if props.corner_radius.is_none() {
			css.push_str("border-radius:999px;");
		}

		if props.background.is_none() {
			css.push_str("background-color:#777;");
		}

		css.push_str(
			"background-image:radial-gradient(circle,#fff 68%,transparent \
			 72%);background-size:20px 20px;background-repeat:no-repeat;background-position:2px \
			 center;",
		);

		if let Some(color) = props.background {
			write_color(css, "--lk-switch-active", color);
		}
	}

	if root {
		css.push_str("font-family:system-ui,sans-serif;");

		if props.font_size.is_none() {
			font_size(css, TextStyle::DEFAULT_FONT_SIZE);
		}

		if props.font_weight.is_none() {
			css.push_str("font-weight:400;");
		}

		if props.text_align.is_none() && element.kind != NativeKind::Button {
			css.push_str("text-align:start;");
		}
	}

	let has_spans = has_rare && props.spans.is_some();
	let final_display = if props.hidden == Some(true) {
		"none"
	} else if (default_style || style.display == Display::Flex)
		&& (has_spans || text_block(element))
	{
		"block"
	} else if default_style {
		"flex"
	} else {
		keyword::display(style.display)
	};

	if final_display != "flex" {
		property(css, "display", final_display);
	}

	if default_style {
		let final_overflow = if props.clip == Some(true) && element.kind != NativeKind::ScrollView {
			"hidden"
		} else if element.kind == NativeKind::ScrollView {
			"auto"
		} else {
			"visible"
		};

		if final_overflow != "visible" {
			property(css, "overflow", final_overflow);
		}

		if has_rare && let Some(z) = props.z_index {
			let _ = write!(css, "z-index:{z};");
		}
	} else {
		if style.box_sizing != BoxSizing::BorderBox {
			property(css, "box-sizing", keyword::box_sizing(style.box_sizing));
		}

		if style.position != PositionType::Relative {
			property(css, "position", keyword::position(style.position));
		}

		if style.flex_direction != FlexDirection::Column {
			property(
				css,
				"flex-direction",
				keyword::flex_direction(style.flex_direction),
			);
		}

		if style.flex_wrap != FlexWrap::NoWrap {
			property(css, "flex-wrap", keyword::flex_wrap(style.flex_wrap));
		}

		if style.justify_content != JustifyContent::FlexStart {
			property(
				css,
				"justify-content",
				keyword::justify_content(style.justify_content),
			);
		}

		if style.align_items != leptoskit_yoga::Align::Stretch {
			property(css, "align-items", keyword::align(style.align_items));
		}

		if style.align_self != leptoskit_yoga::Align::Auto {
			property(css, "align-self", keyword::align(style.align_self));
		}

		if style.align_content != leptoskit_yoga::Align::Auto {
			property(css, "align-content", keyword::align(style.align_content));
		}

		let final_overflow = if props.clip == Some(true)
			&& element.kind != NativeKind::ScrollView
			&& style.overflow_x.is_none()
			&& style.overflow_y.is_none()
		{
			"hidden"
		} else {
			overflow(element.kind, style.overflow)
		};

		if final_overflow != "visible" {
			property(css, "overflow", final_overflow);
		}

		if let Some(ox) = style.overflow_x {
			property(css, "overflow-x", overflow(element.kind, ox));
		}

		if let Some(oy) = style.overflow_y {
			property(css, "overflow-y", overflow(element.kind, oy));
		}

		if let Some(z) = style
			.z_index
			.or(if has_rare { props.z_index } else { None })
		{
			let _ = write!(css, "z-index:{z};");
		}

		if style.flex_grow != 0.0 {
			css.push_str("flex-grow:");
			write_css_f32(css, style.flex_grow);
			css.push(';');
		}

		if style.flex_shrink != 0.0 {
			css.push_str("flex-shrink:");
			write_css_f32(css, style.flex_shrink);
			css.push(';');
		}

		if style.flex_basis != Dimension::Auto {
			write_dimension(css, "flex-basis", style.flex_basis, "auto");
		}

		if style.width != Dimension::Auto {
			write_dimension(css, "width", style.width, "auto");
		}

		if style.height != Dimension::Auto {
			write_dimension(css, "height", style.height, "auto");
		}

		if !matches!(style.min_width, Dimension::Auto) && style.min_width != Dimension::Points(0.0)
		{
			write_dimension(css, "min-width", style.min_width, "0px");
		}

		if !matches!(style.min_height, Dimension::Auto)
			&& style.min_height != Dimension::Points(0.0)
		{
			write_dimension(css, "min-height", style.min_height, "0px");
		}

		if style.max_width != Dimension::Auto {
			write_dimension(css, "max-width", style.max_width, "none");
		}

		if style.max_height != Dimension::Auto {
			write_dimension(css, "max-height", style.max_height, "none");
		}

		if !matches!(style.gap.top, Dimension::Auto) && style.gap.top != Dimension::Points(0.0) {
			write_dimension(css, "row-gap", style.gap.top, "0px");
		}

		if !matches!(style.gap.left, Dimension::Auto) && style.gap.left != Dimension::Points(0.0) {
			write_dimension(css, "column-gap", style.gap.left, "0px");
		}

		for (name, value) in [
			("margin-top", style.margin.top),
			("margin-right", style.margin.right),
			("margin-bottom", style.margin.bottom),
			("margin-left", style.margin.left),
		] {
			if value != Dimension::Points(0.0) {
				write_dimension(css, name, value, "auto");
			}
		}

		for (name, value) in [
			("padding-top", style.padding.top),
			("padding-right", style.padding.right),
			("padding-bottom", style.padding.bottom),
			("padding-left", style.padding.left),
		] {
			if !matches!(value, Dimension::Auto) && value != Dimension::Points(0.0) {
				write_dimension(css, name, value, "0px");
			}
		}

		for (edge, inset, border) in [
			("top", style.inset.top, style.border.top),
			("right", style.inset.right, style.border.right),
			("bottom", style.inset.bottom, style.border.bottom),
			("left", style.inset.left, style.border.left),
		] {
			if inset != Dimension::Auto {
				write_dimension(css, edge, inset, "auto");
			}

			if border != 0.0 {
				let _ = write!(css, "border-{edge}-width:");
				write_css_f32(css, border);
				css.push_str("px;");
			}
		}

		if let Some(ratio) = style.aspect_ratio {
			css.push_str("aspect-ratio:");
			write_css_f32(css, ratio);
			css.push(';');
		}

		if let Some(grid) = &style.grid {
			grid_layout(css, grid);
		}
	}

	paints(css, props);
	corners(css, props);

	if has_rare {
		motion_decl(css, props);
	}

	text(css, element);
}

fn base(element: &Element, root: bool) -> String {
	let mut css = String::from(
		"appearance:none;margin:0;border:0 solid \
		 transparent;--lk-border-color:currentColor;background:transparent;font:inherit;color:\
		 inherit;text-align:inherit;white-space:pre-wrap;text-decoration:none;",
	);
	if matches!(
		semantics::tag(
			element.kind,
			element.props.aria(),
			element.props.names_itself(),
			element.children.is_empty(),
		),
		semantics::Tag::List | semantics::Tag::ListItem
	) {
		css.push_str("list-style:none;");
	}

	if root {
		css.push_str("font-family:system-ui,sans-serif;");
		font_size(&mut css, TextStyle::DEFAULT_FONT_SIZE);
		css.push_str("font-weight:400;text-align:start;");
	}

	box_layout(&mut css, element);

	if let Some(grid) = &element.style.grid {
		grid_layout(&mut css, grid);
	}

	paints(&mut css, &element.props);
	corners(&mut css, &element.props);
	motion_decl(&mut css, &element.props);
	text(&mut css, element);

	if element.props.clip == Some(true)
		&& element.kind != NativeKind::ScrollView
		&& element.style.overflow_x.is_none()
		&& element.style.overflow_y.is_none()
	{
		property(&mut css, "overflow", "hidden");
	}

	if element.props.hidden == Some(true) {
		property(&mut css, "display", "none");
	}

	css
}

/// Whether `element` is a `Text` holding only its own words that lays out
/// as a block rather than as a flex container. As a flex container its words
/// sit in an anonymous flex item, one more layout object for every label,
/// which a screen of changing labels lays out again on every frame. Nothing
/// that arranges children may act on it: then that item stretches across
/// the label as a block's lines do, and the two lay out the same.
fn text_block(element: &Element) -> bool {
	if element.kind != NativeKind::Text || !element.children.is_empty() {
		return false;
	}

	let style = &element.style;

	if !style.is_default() {
		let no_gap =
			|gap: Dimension| matches!(gap, Dimension::Auto) || gap == Dimension::Points(0.0);

		if style.flex_direction != FlexDirection::Column
			|| style.flex_wrap != FlexWrap::NoWrap
			|| style.justify_content != JustifyContent::FlexStart
			|| style.align_items != leptoskit_yoga::Align::Stretch
			|| style.align_content != leptoskit_yoga::Align::Auto
			|| !no_gap(style.gap.top)
			|| !no_gap(style.gap.left)
			|| style.grid.is_some()
		{
			return false;
		}
	}

	!element.classes().arranges_children()
}

fn box_layout(css: &mut String, element: &Element) {
	let style = &element.style;

	let display = match style.display {
		Display::Flex if element.props.spans.is_some() || text_block(element) => "block",
		display => keyword::display(display),
	};
	for (name, value) in [
		("display", display),
		("box-sizing", keyword::box_sizing(style.box_sizing)),
		("position", keyword::position(style.position)),
		(
			"flex-direction",
			keyword::flex_direction(style.flex_direction),
		),
		("flex-wrap", keyword::flex_wrap(style.flex_wrap)),
		(
			"justify-content",
			keyword::justify_content(style.justify_content),
		),
		("align-items", keyword::align(style.align_items)),
		("align-self", keyword::align(style.align_self)),
		("align-content", keyword::align(style.align_content)),
		("overflow", overflow(element.kind, style.overflow)),
	] {
		property(css, name, value);
	}

	if let Some(ox) = style.overflow_x {
		property(css, "overflow-x", overflow(element.kind, ox));
	}

	if let Some(oy) = style.overflow_y {
		property(css, "overflow-y", overflow(element.kind, oy));
	}

	if let Some(z) = style.z_index.or(element.props.z_index) {
		let _ = write!(css, "z-index:{z};");
	}

	css.push_str("flex-grow:");
	write_css_f32(css, style.flex_grow);
	css.push_str(";flex-shrink:");
	write_css_f32(css, style.flex_shrink);
	css.push(';');
	for (name, value, auto) in [
		("flex-basis", style.flex_basis, "auto"),
		("width", style.width, "auto"),
		("height", style.height, "auto"),
		("min-width", style.min_width, "0px"),
		("min-height", style.min_height, "0px"),
		("max-width", style.max_width, "none"),
		("max-height", style.max_height, "none"),
		("row-gap", style.gap.top, "0px"),
		("column-gap", style.gap.left, "0px"),
	] {
		write_dimension(css, name, value, auto);
	}
	edges(css, "margin", style.margin, "auto");
	edges(css, "padding", style.padding, "0px");
	for (edge, value, border) in [
		("top", style.inset.top, style.border.top),
		("right", style.inset.right, style.border.right),
		("bottom", style.inset.bottom, style.border.bottom),
		("left", style.inset.left, style.border.left),
	] {
		write_dimension(css, edge, value, "auto");
		let _ = write!(css, "border-{edge}-width:");
		write_css_f32(css, border);
		css.push_str("px;");
	}

	if let Some(ratio) = style.aspect_ratio {
		css.push_str("aspect-ratio:");
		write_css_f32(css, ratio);
		css.push(';');
	}
}

fn grid_layout(css: &mut String, grid: &GridStyle) {
	property(
		css,
		"grid-template-columns",
		&tracks(&grid.template_columns),
	);
	property(css, "grid-template-rows", &tracks(&grid.template_rows));
	property(css, "grid-auto-columns", &track(&grid.auto_columns));
	property(css, "grid-auto-rows", &track(&grid.auto_rows));
	property(
		css,
		"grid-auto-flow",
		keyword::grid_auto_flow(grid.auto_flow),
	);
	property(css, "justify-items", keyword::align(grid.justify_items));
	property(css, "justify-self", keyword::align(grid.justify_self));
	for (name, line) in [
		("grid-column-start", grid.column.start),
		("grid-column-end", grid.column.end),
		("grid-row-start", grid.row.start),
		("grid-row-end", grid.row.end),
	] {
		property(css, name, &keyword::grid_line(line));
	}
}

fn motion_decl(css: &mut String, props: &NativeProps) {
	if let Some(transform) = props.transform {
		css.push_str(&transform.css());
	}

	let Some(animation) = props.animation.as_deref() else {
		return;
	};

	if let Some(transition) = animation.transition {
		css.push_str(&transition.css());
	}

	let animations = animation_keyframes(animation)
		.into_iter()
		.map(|(_, value)| value)
		.collect::<Vec<_>>();

	if !animations.is_empty() {
		property(css, "animation", &animations.join(","));
	}
}

/// Emits `@keyframes` rules required by `props.animation`.
#[must_use]
pub fn motion_rules(props: &NativeProps) -> String {
	if props.rare.is_unset() {
		return String::new();
	}

	props
		.animation
		.as_deref()
		.map(|animation| {
			animation_keyframes(animation)
				.into_iter()
				.map(|(rule, _)| rule)
				.collect()
		})
		.unwrap_or_default()
}

fn animation_keyframes(animation: &Animation) -> Vec<(String, String)> {
	let mut keyframes = Vec::new();

	if let Some(sequence) = &animation.keyframes {
		let (rule, _) = sequence.css("_");
		keyframes.push(sequence.css(&keyframes_name("k", &rule)));
	}

	if let Some(entering) = animation.entering {
		let body = format!("from{{{}}}", entering.visual.css());
		let name = keyframes_name("e", &body);
		let (duration, easing) = entering.curve.css();

		keyframes.push((
			format!("@keyframes {name}{{{body}}}"),
			format!(
				"{name} {duration}ms {easing} {}ms backwards",
				entering.delay_ms
			),
		));
	}

	keyframes
}

fn keyframes_name(kind: &str, rule: &str) -> String {
	format!("lk-{kind}{:016x}", scope_hash(rule.as_bytes()))
}

fn paints(css: &mut String, props: &NativeProps) {
	if let Some(color) = props.color {
		write_color(css, "color", color);
	}

	if let Some(color) = props.background {
		write_color(css, "background-color", color);
	}

	if props.rare.is_unset() {
		return;
	}

	if let Some(color) = props.border_color {
		write_color(css, "--lk-border-color", color);
	}

	let mut shadows = Vec::new();

	if let Some(widths) = props.border_widths {
		for (width, x, y) in [
			(widths.top, 0.0, 1.0),
			(widths.right, -1.0, 0.0),
			(widths.bottom, 0.0, -1.0),
			(widths.left, 1.0, 0.0),
		] {
			if width > 0.0 {
				shadows.push(format!(
					"inset {}px {}px 0 0 var(--lk-border-color)",
					fmt_css_f32(x * width),
					fmt_css_f32(y * width)
				));
			}
		}
	} else if let Some(width) = props.border_width {
		shadows.push(format!(
			"inset 0 0 0 {}px var(--lk-border-color)",
			fmt_css_f32(width)
		));
	}

	if let Some(shadow) = props.box_shadow {
		shadows.push(shadow.to_css());
	}

	if !shadows.is_empty() {
		property(css, "box-shadow", &shadows.join(","));
	}

	if let Some(vars) = props.theme_vars.as_ref() {
		for (name, value) in vars {
			if leptoskit_native::tailwind::is_valid_css_var_name(name)
				&& leptoskit_native::tailwind::is_valid_css_var_value(value)
			{
				let _ = write!(css, "{name}:{value};");
			}
		}
	}

	if let Some(backdrop) = props.backdrop {
		backdrop_filter(css, backdrop);
	}
}

/// Blurs and saturates what is behind the element. Safari before 18 reads
/// only the prefixed property.
fn backdrop_filter(css: &mut String, backdrop: leptoskit_native::Backdrop) {
	let (blur, saturation) = backdrop.clamped();

	for name in ["-webkit-backdrop-filter", "backdrop-filter"] {
		css.push_str(name);
		css.push_str(":blur(");
		write_css_number(css, blur);
		css.push_str("px) saturate(");
		write_css_number(css, saturation);
		css.push_str(");");
	}
}

fn corners(css: &mut String, props: &NativeProps) {
	let has_rare = !props.rare.is_unset();

	if has_rare && let Some(radii) = props.corner_radii {
		let tl = fmt_css_f32(radii.top_left);
		let tr = fmt_css_f32(radii.top_right);
		let br = fmt_css_f32(radii.bottom_right);
		let bl = fmt_css_f32(radii.bottom_left);
		let _ = write!(css, "border-radius:{tl}px {tr}px {br}px {bl}px;");
		property(
			css,
			"clip-path",
			&if radii.any() {
				format!("inset(0 round {tl}px {tr}px {br}px {bl}px)")
			} else {
				"none".to_owned()
			},
		);
	} else if let Some(radius) = props.corner_radius {
		let formatted = fmt_css_f32(radius);
		let _ = write!(css, "border-radius:{formatted}px;");
		property(
			css,
			"clip-path",
			&if radius > 0.0 {
				format!("inset(0 round {formatted}px)")
			} else {
				"none".to_owned()
			},
		);
	}

	if has_rare && let Some(opacity) = props.opacity {
		css.push_str("opacity:");
		write_css_f32(css, opacity.clamp(0.0, 1.0));
		css.push(';');
	}
}

/// Writes a text size in `rem`, as Tailwind does, so text grows with the font
/// size people set in their browser.
fn font_size(css: &mut String, size: f32) {
	css.push_str("font-size:");
	write_css_f32(css, size / keyword::REM);
	css.push_str("rem;");
}

fn text(css: &mut String, element: &Element) {
	let props = &element.props;

	if let Some(italic) = props.italic {
		property(css, "font-style", keyword::font_style(italic));
	}

	if let Some(size) = props.font_size {
		font_size(css, size);
	}

	if let Some(weight) = props.font_weight {
		property(css, "font-weight", keyword::font_weight(weight));
	}

	if !props.rare.is_unset()
		&& let Some(line_height) = props.line_height
	{
		property(css, "line-height", &keyword::line_height(line_height));
	}

	if let Some(alignment) = props.text_align {
		let value = keyword::text_align(alignment);
		property(css, "text-align", value);
		property(css, "--lk-text-align", value);
	} else if element.kind == NativeKind::Button {
		property(css, "text-align", "var(--lk-text-align,center)");
	}

	if element.kind == NativeKind::Image {
		property(css, "object-fit", "contain");
	}
}

/// Control-specific CSS rules scoped under `selector`.
#[must_use]
pub fn control(selector: &str, kind: NativeKind, styles_active: bool) -> String {
	let pressed = if is_pressable(kind) && !styles_active {
		format!(
			":where({selector}:active:not([aria-disabled=true])){{filter:opacity({DEFAULT_PRESSED_OPACITY});}}"
		)
	} else {
		String::new()
	};

	match kind {
		NativeKind::Button => pressed,
		NativeKind::Pressable => format!("{selector} *{{pointer-events:none;}}{pressed}"),
		NativeKind::Vector => format!(
			"{selector}>svg{{position:absolute;inset:0;width:100%;height:100%;overflow:\
			 visible;pointer-events:none;}}"
		),
		NativeKind::Modal => format!(
			"{selector}{{position:fixed!important;inset:0!important;width:100%!important;\
			 height:100%!important;max-width:none!important;max-height:none!important;margin:\
			 0!important;}}{selector}:not([open]){{display:none!important;}}"
		),
		NativeKind::Popover => format!(
			"{selector}{{position:fixed!important;inset:auto;margin:0!important;\
			 }}{selector}:not(:popover-open){{display:none!important;}}"
		),
		NativeKind::Switch => format!(
			":where({selector}:dir(rtl)){{background-position:right 2px \
			 center;}}:where({selector}:checked){{background-color:var(--lk-switch-active,\
			 #2563eb);background-position:right 2px \
			 center;}}:where({selector}:checked:dir(rtl)){{background-position:2px \
			 center;}}:where({selector}:focus-visible){{outline:2px solid \
			 Highlight;outline-offset:2px;}}:where({selector}:disabled){{opacity:.5;}}"
		),
		NativeKind::ActivityIndicator => format!(
			"{selector}::before{{content:\"\";box-sizing:border-box;width:100%;height:100%;\
			 border:2px solid \
			 currentColor;border-right-color:transparent;border-radius:50%;\
			 }}{selector}[data-lk-running=false]{{visibility:hidden;\
			 }}{selector}[data-lk-running=true]::before{{animation:lk-spinner .8s linear \
			 infinite;}}@keyframes \
			 lk-spinner{{to{{transform:rotate(360deg);}}}}@media(prefers-reduced-motion:\
			 reduce){{{selector}[data-lk-running=true]::before{{animation-duration:2s;}}}}"
		),
		NativeKind::HiddenInput => format!("{selector}{{display:none!important;}}"),
		_ => String::new(),
	}
}

/// Drawn focus: a control marked with `Element::draws_own_focus` shows no
/// browser outline, and its `Element::focus_indicator` child shows only while
/// focus is where the indicator says. `!important` because the app declared
/// that it draws the ring, so a page-wide `:focus-visible` rule must not
/// draw a second one around it.
pub(crate) const DRAWN_FOCUS: &str = "[data-lk-focus-ring=drawn],[data-lk-focus-ring=drawn]:focus,\
	[data-lk-focus-ring=drawn]:focus-visible{outline:none!important;}\
	[data-lk-focus-indicator]{visibility:hidden;}\
	:focus-within>[data-lk-focus-indicator=focused],\
	:focus-visible [data-lk-focus-indicator=focus-visible]{visibility:visible;}";

/// The key of [`DRAWN_FOCUS`] among a render's sheets.
pub(crate) const DRAWN_FOCUS_SCOPE: &str = "lk-drawn-focus";

/// The scope of a run that looks like `css`, the declarations of [`span_css`].
/// Runs that look the same share it.
pub(crate) fn span_scope(css: &str) -> String {
	let mut hasher = ScopeHasher::new();
	hasher.update(b"span\0");
	hasher.update(css.as_bytes());
	short_scope("lk-", hasher.finish())
}

/// The rule of a run's `scope`. It has the weight of a class, so that a page's
/// rule for every link doesn't win over the colour of one run.
pub(crate) fn span_sheet(scope: &str, css: &str) -> String {
	format!(".{scope}{{{css}}}")
}

/// CSS declarations for one styled [`TextSpan`] run, empty for a plain one.
#[must_use]
pub fn span_css(span: &TextSpan) -> String {
	let mut css = String::new();

	if let Some(color) = span.color {
		write_color(&mut css, "color", color);
	}

	if let Some(background) = span.background {
		write_color(&mut css, "background-color", background);
	}

	if let Some(size) = span.font_size {
		font_size(&mut css, size);
	}

	if let Some(weight) = span.font_weight {
		property(&mut css, "font-weight", keyword::font_weight(weight));
	}

	if let Some(italic) = span.italic {
		property(&mut css, "font-style", keyword::font_style(italic));
	}

	if let Some(underline) = span.underline {
		property(
			&mut css,
			"text-decoration",
			if underline { "underline" } else { "none" },
		);
	}

	css
}

/// Generated CSS rules and optional `@keyframes` for [`MotionProps`].
#[derive(Debug, Default, PartialEq, Eq)]
pub struct MotionCss {
	/// Scoped rules containing [`MOTION_SELECTOR`] as the selector placeholder.
	pub rules: String,
	/// Optional `(keyframe_name, @keyframes css)` pair.
	pub keyframes: Option<(String, String)>,
}

/// Compiles [`MotionProps`] with stagger `offset` into CSS rules and keyframes.
#[must_use]
pub fn motion_css(props: &MotionProps, offset: Duration) -> MotionCss {
	let mut out = MotionCss::default();

	if let Some(name) = &props.timeline {
		let _ = write!(
			out.rules,
			"@supports (animation-timeline:view()){{{MOTION_SELECTOR}{{view-timeline:{} block}}}}",
			timeline_name(name)
		);
	}

	let Some(motion) = &props.motion else {
		return out;
	};
	let Some((name, keyframes)) = motion_keyframes(motion) else {
		return out;
	};
	let easing = motion_easing(motion.easing_curve());

	let fill = if motion.holds_last_pose() {
		"both"
	} else {
		"backwards"
	};

	match motion.trigger() {
		Trigger::Appear => {
			let _ = write!(
				out.rules,
				"@media (prefers-reduced-motion:no-preference){{{MOTION_SELECTOR}{{animation:{name} {}ms \
				 {easing} {}ms 1 normal {fill}}}}}",
				motion.resolved_duration().as_millis(),
				(motion.start_delay() + offset).as_millis(),
			);
		}
		Trigger::InView(range) => {
			write_scrolled(&mut out.rules, &name, &easing, fill, "view()", *range);
		}
		Trigger::Timeline {
			name: timeline,
			range,
		} => {
			write_scrolled(
				&mut out.rules,
				&name,
				&easing,
				fill,
				&timeline_name(timeline),
				*range,
			);
		}
	}

	out.keyframes = Some((name, keyframes));
	out
}

fn write_scrolled(
	rules: &mut String,
	name: &str,
	easing: &str,
	fill: &str,
	timeline: &str,
	range: ViewRange,
) {
	let _ = write!(
		rules,
		"@supports (animation-timeline:view()){{@media \
		 (prefers-reduced-motion:no-preference){{{MOTION_SELECTOR}{{animation:{name} {easing} \
		 {fill};animation-timeline:{timeline};animation-range:{} {}% {} {}%}}}}}}",
		phase(range.start),
		css_number(fraction(range.start_at) * 100.0),
		phase(range.end),
		css_number(fraction(range.end_at) * 100.0),
	);
}

fn timeline_name(name: &str) -> String {
	let safe: String = name
		.chars()
		.map(|c| {
			if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
				c
			} else {
				'-'
			}
		})
		.collect();
	format!("--lk-{safe}")
}

const fn phase(phase: ViewPhase) -> &'static str {
	match phase {
		ViewPhase::Cover => "cover",
		ViewPhase::Contain => "contain",
		ViewPhase::Entry => "entry",
		ViewPhase::Exit => "exit",
	}
}

#[expect(
	clippy::struct_excessive_bools,
	reason = "independent per-property animation bit flags"
)]
#[derive(Clone, Copy, Default)]
struct Animated {
	opacity: bool,
	translate: bool,
	scale: bool,
	rotate: bool,
	clip: bool,
	blur: bool,
}

impl Animated {
	fn of(poses: &[(f32, Pose)]) -> Self {
		let mut animated = Self::default();

		for (_, pose) in poses.iter().filter(|(_, pose)| *pose != Pose::REST) {
			animated.opacity |= pose.opacity.is_some();
			animated.translate |= pose.x.is_some() || pose.y.is_some();
			animated.scale |= pose.scale.is_some();
			animated.rotate |= pose.rotate.is_some();
			animated.clip |= pose.clip.is_some();
			animated.blur |= pose.blur.is_some();
		}

		animated
	}

	const fn any(self) -> bool {
		self.opacity || self.translate || self.scale || self.rotate || self.clip || self.blur
	}
}

fn motion_keyframes(motion: &Motion) -> Option<(String, String)> {
	let animated = Animated::of(motion.poses());

	if !animated.any() {
		return None;
	}

	let mut body = String::new();

	for (at, pose) in motion.poses() {
		let decls = pose_declarations(pose, animated);

		if !decls.is_empty() {
			let _ = write!(body, "{}%{{{decls}}}", css_number(at * 100.0));
		}
	}

	if animated.clip {
		let clipped = |at_end: fn(f32) -> bool| {
			motion
				.poses()
				.iter()
				.any(|(at, pose)| at_end(*at) && pose.clip.is_some())
		};
		let shown = "clip-path:inset(0% 0% 0% 0%);";

		if !clipped(|at| at <= 0.0) {
			body.insert_str(0, &format!("0%{{{shown}}}"));
		}

		if !clipped(|at| at >= 1.0) {
			let _ = write!(body, "100%{{{shown}}}");
		}
	}

	let digest = scope_hash(body.as_bytes());
	let mut name = format!("lk-m-{:012x}", digest >> 16);

	if let Some(key) = motion.replay_key() {
		let _ = write!(name, "-{key}");
	}

	let css = format!("@keyframes {name}{{{body}}}");
	Some((name, css))
}

fn pose_declarations(pose: &Pose, animated: Animated) -> String {
	let mut css = String::new();
	let finite = |value: Option<f32>| value.filter(|v| v.is_finite());

	if animated.opacity
		&& let Some(opacity) = finite(pose.opacity)
	{
		let _ = write!(css, "opacity:{};", css_number(opacity.clamp(0.0, 1.0)));
	}

	if animated.translate && (pose.x.is_some() || pose.y.is_some()) {
		let x = finite(pose.x).unwrap_or(0.0);
		let y = finite(pose.y).unwrap_or(0.0);

		let _ = write!(css, "translate:{}px {}px;", css_number(x), css_number(y));
	}

	if animated.scale
		&& let Some(scale) = finite(pose.scale)
	{
		let _ = write!(css, "scale:{};", css_number(scale));
	}

	if animated.rotate
		&& let Some(rotate) = finite(pose.rotate)
	{
		let _ = write!(css, "rotate:{}deg;", css_number(rotate));
	}

	if animated.clip
		&& let Some(clip) = pose.clip
	{
		let _ = write!(
			css,
			"clip-path:inset({}% {}% {}% {}%);",
			css_number(fraction(clip.top) * 100.0),
			css_number(fraction(clip.right) * 100.0),
			css_number(fraction(clip.bottom) * 100.0),
			css_number(fraction(clip.left) * 100.0),
		);
	}

	if animated.blur
		&& let Some(blur) = finite(pose.blur)
	{
		let _ = write!(css, "filter:blur({}px);", css_number(blur.max(0.0)));
	}
	css
}

fn motion_easing(easing: Easing) -> String {
	match easing {
		Easing::Linear => "linear".to_owned(),
		Easing::Out => "cubic-bezier(.2,.8,.2,1)".to_owned(),
		Easing::In => "cubic-bezier(.5,0,.9,.3)".to_owned(),
		Easing::InOut => "cubic-bezier(.65,0,.35,1)".to_owned(),
		Easing::Bezier(x1, y1, x2, y2) => {
			let y = |v: f32| if v.is_finite() { v } else { 0.0 };
			format!(
				"cubic-bezier({},{},{},{})",
				css_number(fraction(x1)),
				css_number(y(y1)),
				css_number(fraction(x2)),
				css_number(y(y2)),
			)
		}
		Easing::Steps(steps) => format!("steps({})", steps.max(1)),
		Easing::Spring(spring) => spring_easing(spring),
	}
}

fn spring_easing(spring: Spring) -> String {
	const SAMPLES: u32 = 48;
	let settle = spring.settle_duration().as_secs_f32();

	if settle <= 0.0 {
		return "linear".to_owned();
	}

	let mut points = String::from("linear(0");

	for sample in 1..SAMPLES {
		let at = settle * sample as f32 / SAMPLES as f32;
		let _ = write!(points, ",{}", css_number(spring.position(at)));
	}

	points.push_str(",1)");
	points
}

fn fraction(value: f32) -> f32 {
	if value.is_finite() {
		value.clamp(0.0, 1.0)
	} else {
		0.0
	}
}

fn write_css_number(out: &mut String, value: f32) {
	let start = out.len();
	let rounded = (value * 1000.0).round() / 1000.0;
	let _ = write!(out, "{rounded:.3}");

	while out.len() > start && out.as_bytes()[out.len() - 1] == b'0' {
		out.pop();
	}

	if out.len() > start && out.as_bytes()[out.len() - 1] == b'.' {
		out.pop();
	}

	if &out[start..] == "-0" {
		out.truncate(start);
		out.push('0');
	}
}

fn css_number(value: f32) -> String {
	let mut out = String::with_capacity(12);
	write_css_number(&mut out, value);
	out
}

/// Formats a CSS float cleanly to at most 4 decimal places, stripping
/// `f32` representation noise (such as `20.080000162124634` -> `20.08`),
/// trailing fractional zeroes (`100.0` -> `100`), and `-0`.
fn write_css_f64(out: &mut String, value: f64) {
	if !value.is_finite() {
		out.push('0');
		return;
	}

	let start = out.len();
	let rounded = (value * 10_000.0).round() / 10_000.0;
	let _ = write!(out, "{rounded:.4}");

	while out.len() > start && out.as_bytes()[out.len() - 1] == b'0' {
		out.pop();
	}

	if out.len() > start && out.as_bytes()[out.len() - 1] == b'.' {
		out.pop();
	}

	if &out[start..] == "-0" {
		out.truncate(start);
		out.push('0');
	}
}

fn write_css_f32(out: &mut String, value: f32) {
	write_css_f64(out, f64::from(value));
}

fn fmt_css_f32(value: f32) -> String {
	let mut out = String::with_capacity(16);
	write_css_f32(&mut out, value);
	out
}

fn fmt_css_f64(value: f64) -> String {
	let mut out = String::with_capacity(16);
	write_css_f64(&mut out, value);
	out
}

/// Renders a vector [`Drawing`] as an inline `<svg>` [`HtmlElement`] with the
/// same geometry and stroke rules native backends draw.
#[must_use]
pub fn vector_svg(drawing: Option<&Drawing>) -> HtmlElement {
	let default = Drawing::default();
	let drawing = drawing.unwrap_or(&default);
	let alignment = drawing.alignment().svg_keyword();

	let aspect = match drawing.vector_scaling() {
		VectorScaling::Fit => format!("{alignment} meet"),
		VectorScaling::Fill => format!("{alignment} slice"),
		VectorScaling::Stretch => "none".to_owned(),
	};

	svg_el()
		.attr("viewBox", drawing.view_box().to_string())
		.attr("preserveAspectRatio", aspect)
		.attr("aria-hidden", "true")
		.attr("focusable", "false")
		.children(drawing.paths().iter().map(vector_path))
}

fn vector_path(path: &VectorPath) -> HtmlElement {
	let stroke = path.stroke_style();
	let dashes = stroke.filter(|s| !s.dash_lengths().is_empty()).map(|s| {
		s.dash_lengths()
			.iter()
			.map(|&v| fmt_css_f32(v))
			.collect::<Vec<_>>()
			.join(" ")
	});

	svg_path()
		.attr("d", path.data().canonical().to_owned())
		.attr(
			"fill",
			path.fill_paint()
				.map_or_else(|| "none".to_owned(), paint_css),
		)
		.attr_opt(
			"fill-rule",
			(path.rule() == FillRule::Evenodd).then_some("evenodd"),
		)
		.attr_opt("stroke", stroke.map(|s| paint_css(s.paint())))
		.attr_opt("stroke-width", stroke.map(|s| fmt_css_f32(s.width())))
		.attr_opt("stroke-linecap", stroke.map(line_cap))
		.attr_opt("stroke-linejoin", stroke.map(line_join))
		.attr_opt("stroke-miterlimit", stroke.map(|s| fmt_css_f32(s.miter())))
		.attr_opt("stroke-dasharray", dashes)
		.attr_opt(
			"stroke-dashoffset",
			stroke
				.filter(|s| s.dash_offset() != 0.0)
				.map(|s| fmt_css_f32(s.dash_offset())),
		)
		.attr_opt(
			"vector-effect",
			stroke
				.filter(|s| s.stroke_scaling() == StrokeScaling::Fixed)
				.map(|_| "non-scaling-stroke"),
		)
}

fn paint_css(paint: Paint) -> String {
	match paint {
		Paint::Color(color) => color_css(color),
		Paint::CurrentColor => "currentColor".to_owned(),
	}
}

const fn line_cap(stroke: &Stroke) -> &'static str {
	match stroke.line_cap() {
		LineCap::Butt => "butt",
		LineCap::Round => "round",
		LineCap::Square => "square",
	}
}

const fn line_join(stroke: &Stroke) -> &'static str {
	match stroke.line_join() {
		LineJoin::Miter => "miter",
		LineJoin::Round => "round",
		LineJoin::Bevel => "bevel",
	}
}

fn property(css: &mut String, name: &str, value: &str) {
	let _ = write!(css, "{name}:{value};");
}

fn write_dimension(css: &mut String, name: &str, value: Dimension, auto: &str) {
	match value {
		Dimension::Auto => {
			let _ = write!(css, "{name}:{auto};");
		}
		Dimension::Points(v) => {
			let _ = write!(css, "{name}:");
			write_css_f32(css, v);
			css.push_str("px;");
		}
		Dimension::Percent(v) => {
			let _ = write!(css, "{name}:");
			write_css_f64(css, f64::from(v) * 100.0);
			css.push_str("%;");
		}
	}
}

fn write_color(css: &mut String, name: &str, color: Color) {
	let _ = write!(css, "{name}:#{:08x};", color.0);
}

fn edges(css: &mut String, name: &str, rect: Rect<Dimension>, auto: &str) {
	for (edge, value) in [
		("top", rect.top),
		("right", rect.right),
		("bottom", rect.bottom),
		("left", rect.left),
	] {
		match value {
			Dimension::Auto => {
				let _ = write!(css, "{name}-{edge}:{auto};");
			}
			Dimension::Points(v) => {
				let _ = write!(css, "{name}-{edge}:");
				write_css_f32(css, v);
				css.push_str("px;");
			}
			Dimension::Percent(v) => {
				let _ = write!(css, "{name}-{edge}:");
				write_css_f64(css, f64::from(v) * 100.0);
				css.push_str("%;");
			}
		}
	}
}

fn tracks(values: &[TrackSizing]) -> String {
	if values.is_empty() {
		return "none".to_owned();
	}

	values.iter().map(track).collect::<Vec<_>>().join(" ")
}

fn track(value: &TrackSizing) -> String {
	match value {
		TrackSizing::Auto => "auto".to_owned(),
		TrackSizing::Points(v) => format!("{}px", fmt_css_f32(*v)),
		TrackSizing::Percent(v) => format!("{}%", fmt_css_f64(f64::from(*v) * 100.0)),
		TrackSizing::Fraction(v) => format!("{}fr", fmt_css_f32(*v)),
		TrackSizing::MinMax(bounds) => {
			format!("minmax({},{})", track(&bounds.min), track(&bounds.max))
		}
	}
}

const fn overflow(kind: NativeKind, value: Overflow) -> &'static str {
	match (kind, value) {
		(_, Overflow::Hidden) => "hidden",
		(NativeKind::ScrollView, _) | (_, Overflow::Scroll) => "auto",
		_ => "visible",
	}
}

#[cfg(test)]
mod tests {
	use std::collections::BTreeMap;

	use super::*;

	#[test]
	fn extract_ssr_scopes_recovers_root_element_motion_and_drawn_focus() {
		let mut sheets = BTreeMap::new();
		let el_scope = "lk-0123456789abcdef".to_owned();
		sheets.insert(
			el_scope.clone(),
			format!(":where(.{el_scope}){{display:block;}}.{el_scope}:hover{{opacity:.8;}}"),
		);
		let m_scope = "lk-mfedcba9876543210".to_owned();
		sheets.insert(
			m_scope.clone(),
			format!(
				"@media (prefers-reduced-motion:no-preference){{[data-lk-motion=\"{m_scope}\"]{{animation:lk-m-0123456789ab 200ms linear 0ms 1 normal both}}}}"
			),
		);
		let kf_plain = "lk-m-0123456789ab".to_owned();
		sheets.insert(
			kf_plain.clone(),
			format!("@keyframes {kf_plain}{{0%{{opacity:0;}}100%{{opacity:1;}}}}"),
		);
		let kf_replay = "lk-m-abcdef012345-7".to_owned();

		sheets.insert(
			kf_replay.clone(),
			format!("@keyframes {kf_replay}{{0%{{opacity:0;}}100%{{opacity:1;}}}}"),
		);
		sheets.insert(DRAWN_FOCUS_SCOPE.to_owned(), DRAWN_FOCUS.to_owned());

		let (expected_root, css) = assemble_stylesheet(&sheets);
		let (root_scope, extracted) = extract_ssr_scopes(&css);

		assert_eq!(root_scope.as_deref(), Some(expected_root.as_str()));
		assert!(extracted.contains(&el_scope));
		assert!(extracted.contains(&m_scope));
		assert!(extracted.contains(&kf_plain));
		assert!(extracted.contains(&kf_replay));
		assert!(extracted.contains(DRAWN_FOCUS_SCOPE));
		assert_eq!(extracted.len(), 5);
	}

	#[test]
	fn css_f32_formatting_strips_precision_noise_and_negative_zero() {
		assert_eq!(fmt_css_f32(100.0), "100");
		assert_eq!(fmt_css_f32(-0.0), "0");
		assert_eq!(fmt_css_f32(-0.000_01), "0");
		assert_eq!(fmt_css_f32(15.0 / 16.0), "0.9375");
		assert_eq!(fmt_css_f32(14.0 / 16.0), "0.875");
		assert_eq!(fmt_css_f32(f32::NAN), "0");
		assert_eq!(fmt_css_f64(20.080_000_162_124_634), "20.08");

		assert_eq!(track(&TrackSizing::Percent(0.2008)), "20.08%");
		assert_eq!(track(&TrackSizing::Percent(0.14)), "14%");
		assert_eq!(track(&TrackSizing::Percent(1.0)), "100%");
		assert_eq!(track(&TrackSizing::Points(-0.0)), "0px");
		assert_eq!(track(&TrackSizing::Fraction(1.0)), "1fr");

		let mut css = String::new();
		write_dimension(&mut css, "width", Dimension::Percent(0.2008), "auto");
		write_dimension(&mut css, "height", Dimension::Points(100.0), "auto");
		assert_eq!(css, "width:20.08%;height:100px;");
	}

	#[test]
	fn scoped_sheet_with_tailwind_omits_utilities_only_when_requested() {
		let element = Element::view().class("p-4 rounded-xl");
		let scope = "lk-0123456789abcdef";

		let inline = scoped_sheet_with_tailwind(
			scope,
			"width:20px;",
			element.classes(),
			NativeKind::View,
			false,
			"",
			false,
		);
		assert!(inline.contains(":where(.lk-0123456789abcdef){width:20px;}"));
		assert!(inline.contains("padding-top:1rem;"));

		let static_tw = scoped_sheet_with_tailwind(
			scope,
			"width:20px;",
			element.classes(),
			NativeKind::View,
			false,
			"",
			true,
		);
		assert_eq!(static_tw, ":where(.lk-0123456789abcdef){width:20px;}");

		let empty_static = scoped_sheet_with_tailwind(
			scope,
			"",
			element.classes(),
			NativeKind::View,
			false,
			"",
			true,
		);
		assert!(empty_static.is_empty());
	}
}
