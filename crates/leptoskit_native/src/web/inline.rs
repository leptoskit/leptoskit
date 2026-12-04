//! Which nodes write their typed styles in their own `style` attribute.
//!
//! A node's typed styles are part of its scope, so every value makes a
//! scope of its own: each row of a list placed at its own offset, or drawn
//! in its own colour, adds new rules to the document's sheets as it scrolls
//! into view, and each new sheet costs the browser a pass over the whole
//! page. React Native for Web writes such styles inline. An inline style
//! costs the browser a parse for each node, where nodes that look alike
//! share a scope's parsed rules, so this renderer writes a node's typed
//! styles inline only once nodes of its shape (its classes, its kind, and
//! the properties its typed styles set) have shown more than
//! [`SCOPED_VALUES`] different values.
//!
//! An inline declaration beats every rule, where a typed style loses to the
//! node's classes ([`crate::Element::class`]). So a shape goes inline only
//! when no rule of its scope (its classes in every variant, and its
//! control's decoration) sets a property that its typed styles set, or a
//! shorthand or longhand of one. Its scope then holds only those rules,
//! which many nodes share.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::Hash;
use std::hash::Hasher;

use crate::NativeKind;
use crate::hash::FastHash;
use crate::hash::FastHasher;
use crate::tailwind::Tailwind;

/// How many different typed styles nodes of one shape keep in scopes before
/// the rest write theirs inline.
const SCOPED_VALUES: usize = 8;

/// What the renderer knows of one shape of node.
#[derive(Default)]
struct Shape {
	/// The hashes of the typed styles seen, while there are few.
	values: Vec<u64>,
	/// Whether the shape writes its typed styles inline, once it varies.
	inline: Option<bool>,
}

thread_local! {
	static SHAPES: RefCell<HashMap<u64, Shape, FastHash>> =
		RefCell::new(HashMap::with_hasher(FastHash::default()));
}

/// Whether the node's typed styles `base` go in its `style` attribute:
/// nodes of its shape vary, and no rule its classes or its control's
/// decoration write could override one of them.
pub(super) fn inline(
	base: &str,
	classes: &Tailwind,
	kind: NativeKind,
	styles_active: bool,
) -> bool {
	if base.is_empty() {
		return false;
	}

	let mut shape = FastHasher::default();
	shape.write(classes.classes().as_bytes());
	kind.hash(&mut shape);
	shape.write_u8(u8::from(styles_active));

	for name in properties(base) {
		shape.write(name.as_bytes());
	}

	let mut value = FastHasher::default();
	value.write(base.as_bytes());
	let value = value.finish();

	SHAPES.with_borrow_mut(|shapes| {
		let shape = shapes.entry(shape.finish()).or_default();

		if let Some(inline) = shape.inline {
			return inline;
		}

		if !shape.values.contains(&value) {
			shape.values.push(value);
		}

		if shape.values.len() <= SCOPED_VALUES {
			return false;
		}

		let inline = unopposed(base, classes, kind, styles_active);
		shape.values = Vec::new();
		shape.inline = Some(inline);
		inline
	})
}

/// Whether no rule of the node's scope, or outside it, sets a property of
/// `base`'s families.
fn unopposed(base: &str, classes: &Tailwind, kind: NativeKind, styles_active: bool) -> bool {
	let selector = ".s";
	let mut css = classes.css_scoped(selector);
	css.push_str(&super::styles::control(selector, kind, styles_active));
	let families: Vec<&'static str> = properties(&css).map(family).collect();

	!families.contains(&ANY)
		&& properties(base).map(family).all(|own| {
			// Rules outside the scope must keep winning too: an ancestor
			// pressable's `pointer-events:none`, and the hidden focus
			// indicator's `visibility`.
			!KEPT.contains(&own) && !families.contains(&own)
		})
}

/// Families that stay in the scope whatever its rules set, because a rule
/// outside it sets them too.
const KEPT: &[&str] = &[ANY, "pointer-events", "visibility"];

/// The family of a property no other family covers: a vendor property,
/// whose shorthands this doesn't know.
const ANY: &str = "*";

/// Every property `css` declares: a name right after a `{` or a `;`, before
/// its `:`. A selector or a value can read as one too, which only makes a
/// node keep its typed styles in its scope.
fn properties(css: &str) -> impl Iterator<Item = &str> {
	let bytes = css.as_bytes();

	(0..bytes.len())
		.filter(move |&at| at == 0 || matches!(bytes[at - 1], b'{' | b';'))
		.filter_map(move |at| {
			let rest = css[at..].trim_start();
			let name_len = rest
				.bytes()
				.take_while(|byte| byte.is_ascii_lowercase() || *byte == b'-')
				.count();
			let (name, after) = rest.split_at(name_len);

			(!name.is_empty() && after.trim_start().starts_with(':')).then_some(name)
		})
}

/// The group of properties `property` shares a value with: a shorthand and
/// its longhands, and a physical property and its logical ones, have one
/// family, so a rule that sets one overrides an inline style that sets
/// another. Families are coarse: two unrelated properties in one only keep
/// a node's typed styles in its scope.
fn family(property: &str) -> &'static str {
	const SIZES: &[&str] = &["width", "height", "inline-size", "block-size"];

	if property.starts_with('-') {
		return ANY;
	}

	if property == "pointer-events" {
		return "pointer-events";
	}

	if matches!(property, "top" | "right" | "bottom" | "left") || property.starts_with("inset") {
		return "inset";
	}

	if property.ends_with("gap") {
		return "gap";
	}

	if property == "line-height" || property.starts_with("font") {
		return "font";
	}

	if property == "word-wrap" || property == "overflow-wrap" {
		return "overflow";
	}

	if property == "columns" {
		return "column";
	}

	if property.starts_with("white-space") || property.starts_with("text-wrap") {
		return "white-space";
	}

	if ["align-", "justify-", "place-"]
		.iter()
		.any(|prefix| property.starts_with(prefix))
	{
		return "place";
	}

	let unbounded = property
		.strip_prefix("min-")
		.or_else(|| property.strip_prefix("max-"))
		.unwrap_or(property);

	if SIZES.contains(&unbounded) {
		return "size";
	}

	let first = property.split('-').next().unwrap_or(property);

	FAMILIES_BY_NAME
		.iter()
		.copied()
		.find(|known| *known == first)
		.unwrap_or(OTHER)
}

/// Families named by a property's first word.
const FAMILIES_BY_NAME: &[&str] = &[
	"animation",
	"aspect",
	"backdrop",
	"background",
	"border",
	"box",
	"caret",
	"clip",
	"color",
	"column",
	"contain",
	"container",
	"content",
	"cursor",
	"display",
	"fill",
	"filter",
	"flex",
	"float",
	"grid",
	"isolation",
	"list",
	"margin",
	"mask",
	"mix",
	"object",
	"opacity",
	"order",
	"outline",
	"overflow",
	"overscroll",
	"padding",
	"perspective",
	"position",
	"resize",
	"rotate",
	"scale",
	"scroll",
	"shape",
	"stroke",
	"tab",
	"table",
	"text",
	"touch",
	"transform",
	"transition",
	"translate",
	"user",
	"vertical",
	"view",
	"visibility",
	"will",
	"word",
	"writing",
	"z",
];

/// The family of a property this module doesn't name: it overlaps every
/// other unnamed one, so an unknown pair keeps typed styles in the scope.
const OTHER: &str = "?";

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn finds_the_properties_a_sheet_declares() {
		let css = "@media (width>=40rem){:where(.s).sm\\:p-2{padding:0.5rem;}}:where(.s).w-10{width:2.5rem;\
		           margin-right:0.75rem}.s *{pointer-events:none;}";
		assert_eq!(
			properties(css).collect::<Vec<_>>(),
			["padding", "width", "margin-right", "pointer-events"]
		);
		assert_eq!(
			properties("top:6480px;height:72px;background-image:url(data:x;base64,AA)")
				.collect::<Vec<_>>(),
			["top", "height", "background-image"]
		);
	}

	#[test]
	fn shorthands_longhands_and_logical_properties_share_a_family() {
		for (one, other) in [
			("padding", "padding-top"),
			("margin-inline-start", "margin"),
			("inset", "left"),
			("inset-inline-end", "top"),
			("gap", "row-gap"),
			("font", "line-height"),
			("white-space", "text-wrap-mode"),
			("place-items", "align-items"),
			("width", "inline-size"),
			("min-height", "min-block-size"),
			("border-radius", "border-top-left-radius"),
			("background", "background-color"),
			("flex", "flex-shrink"),
			("overflow", "overflow-x"),
			("word-wrap", "overflow-wrap"),
			("columns", "column-count"),
		] {
			assert_eq!(family(one), family(other), "{one} and {other}");
		}

		assert_ne!(family("width"), family("margin-right"));
		assert_ne!(family("background-color"), family("color"));
		assert_eq!(family("-webkit-line-clamp"), ANY);
		assert_eq!(family("unheard-of"), family("also-unheard-of"));
	}

	#[test]
	fn typed_styles_go_inline_only_where_no_class_overrides_them() {
		let classes = |text: &str| crate::components::View().class(text).classes().clone();
		let kind = NativeKind::View;

		// A swatch: its colour is its own, its size the classes'.
		assert!(unopposed(
			"background-color:#80cc33;",
			&classes("w-10 h-10 mr-3 shrink-0"),
			kind,
			false
		));
		// A class sets the same property, in any variant.
		assert!(!unopposed(
			"background-color:#80cc33;",
			&classes("hover:bg-red-500"),
			kind,
			false
		));
		assert!(!unopposed("padding-top:4px;", &classes("p-2"), kind, false));
		assert!(!unopposed("top:4px;", &classes("inset-0"), kind, false));
		// A list's row, placed at its offset, with no classes at all.
		assert!(unopposed(
			"list-style:none;position:absolute;height:72px;top:6480px;right:0px;left:0px;",
			&Tailwind::default(),
			kind,
			false
		));
		// A property a rule outside the scope must keep.
		assert!(!unopposed(
			"pointer-events:auto;",
			&Tailwind::default(),
			kind,
			false
		));
		assert!(!unopposed(
			"visibility:hidden;",
			&Tailwind::default(),
			kind,
			false
		));
	}

	#[test]
	fn only_shapes_that_vary_go_inline() {
		let none = Tailwind::default();
		let kind = NativeKind::Image;
		let row = |top: usize| format!("position:absolute;top:{top}px;height:31px;");

		// Nothing to write, and nodes that look alike keep sharing a scope.
		assert!(!inline("", &none, kind, false));
		for _ in 0..100 {
			assert!(!inline(&row(0), &none, kind, false));
		}

		// Rows at their own offsets: the first few keep scopes, the rest,
		// and every one after, go inline.
		for top in 1..SCOPED_VALUES {
			assert!(!inline(&row(top), &none, kind, false));
		}
		assert!(inline(&row(SCOPED_VALUES), &none, kind, false));
		assert!(inline(&row(0), &none, kind, false));

		// A shape a class overrides never does.
		let padded = crate::components::View().class("pt-2").classes().clone();
		for top in 0..=SCOPED_VALUES * 2 {
			assert!(!inline(
				&format!("padding-top:{top}px;"),
				&padded,
				kind,
				false
			));
		}
	}
}
