//! What a change of classes means, in words a designer would use.

use std::collections::BTreeMap;

/// The classes a person wrote. The web renderer adds one of its own to each
/// element it styles, named after the style.
pub fn own(classes: &[String]) -> impl Iterator<Item = &String> {
	classes.iter().filter(|class| !class.starts_with("lk-"))
}

/// How alike two sets of classes are, of 1. The same property with another
/// value counts for something, so an element that was restyled is still
/// alike. Two without any classes are the same.
#[must_use]
pub fn alike(one: &[String], other: &[String]) -> f64 {
	let total = own(one).count() + own(other).count();

	if total == 0 {
		return 1.0;
	}

	let set: Vec<_> = own(other).map(|class| read(class)).collect();
	let shared: f64 = own(one)
		.map(|class| {
			if other.contains(class) {
				return 1.0;
			}

			let (condition, property, value) = read(class);

			if property == "style" {
				return 0.0;
			}

			set.iter()
				.find(|(other, sets, _)| *other == condition && *sets == property)
				.map_or(0.0, |(.., other)| nearness(&value, other))
		})
		.sum();
	2.0 * shared / total as f64
}

/// How near two values of one property are, of 1. Only sizes of text have an
/// order to tell by: a heading that grew is nearer to itself than to the
/// caption above it.
fn nearness(value: &str, other: &str) -> f64 {
	let step = |value: &str| TEXT_SIZES.iter().position(|size| *size == value);

	match (step(value), step(other)) {
		(Some(one), Some(other)) => (0.9 - 0.1 * one.abs_diff(other) as f64).max(0.2),
		_ => 0.5,
	}
}

/// What one property was set to, and what it is set to now.
#[derive(Default)]
struct Values {
	gone: Vec<String>,
	new: Vec<String>,
}

/// What the classes changed between two versions of an element, such as
/// `background: blue-500 → green-600`. Empty when they mean the same.
#[must_use]
pub fn restyled(before: &[String], after: &[String]) -> Vec<String> {
	let gone = own(before).filter(|class| !after.contains(class));
	let new = own(after).filter(|class| !before.contains(class));
	let mut changes: BTreeMap<(&str, String), Values> = BTreeMap::new();

	for class in gone {
		let (condition, property, value) = read(class);
		changes
			.entry((property, condition))
			.or_default()
			.gone
			.push(value);
	}

	for class in new {
		let (condition, property, value) = read(class);
		changes
			.entry((property, condition))
			.or_default()
			.new
			.push(value);
	}

	changes
		.into_iter()
		.map(|((property, condition), Values { gone, new })| {
			let when = if condition.is_empty() {
				String::new()
			} else {
				format!(" on {condition}")
			};
			let from = or_none(&gone);
			let to = or_none(&new);
			format!("{property}{when}: {from} → {to}")
		})
		.collect()
}

fn or_none(values: &[String]) -> String {
	if values.is_empty() {
		"none".into()
	} else {
		values.join(" ")
	}
}

/// A class as its condition (`hover`, `dark md`), the property it sets, and
/// the value. A class this doesn't know is a `style` with itself as the value.
fn read(class: &str) -> (String, &'static str, String) {
	let (conditions, utility) = split_conditions(class);
	let utility = utility.trim_start_matches('!');
	let utility = utility.strip_suffix('!').unwrap_or(utility);
	let (property, value) = property(utility);
	(conditions.join(" "), property, value)
}

/// Splits at every `:` outside brackets, so `bg-[url(a:b)]` stays whole.
fn split_conditions(class: &str) -> (Vec<&str>, &str) {
	let mut conditions = Vec::new();
	let mut depth = 0_u32;
	let mut from = 0;

	for (at, character) in class.char_indices() {
		match character {
			'[' | '(' => depth += 1,
			']' | ')' => depth = depth.saturating_sub(1),
			':' if depth == 0 => {
				conditions.push(&class[from..at]);
				from = at + 1;
			}
			_ => {}
		}
	}

	(conditions, &class[from..])
}

/// Utilities that are a whole word: the property each sets, and the value.
const WORDS: &[(&str, &str, &str)] = &[
	("flex", "layout", "flex"),
	("inline-flex", "layout", "inline-flex"),
	("grid", "layout", "grid"),
	("inline-grid", "layout", "inline-grid"),
	("block", "layout", "block"),
	("inline-block", "layout", "inline-block"),
	("inline", "layout", "inline"),
	("hidden", "layout", "hidden"),
	("contents", "layout", "contents"),
	("absolute", "position", "absolute"),
	("relative", "position", "relative"),
	("fixed", "position", "fixed"),
	("sticky", "position", "sticky"),
	("static", "position", "static"),
	("flex-row", "direction", "row"),
	("flex-row-reverse", "direction", "row reversed"),
	("flex-col", "direction", "column"),
	("flex-col-reverse", "direction", "column reversed"),
	("flex-wrap", "wrapping", "wrap"),
	("flex-nowrap", "wrapping", "nowrap"),
	("italic", "text style", "italic"),
	("not-italic", "text style", "upright"),
	("underline", "text decoration", "underline"),
	("no-underline", "text decoration", "none"),
	("line-through", "text decoration", "line-through"),
	("uppercase", "letter case", "uppercase"),
	("lowercase", "letter case", "lowercase"),
	("capitalize", "letter case", "capitalize"),
	("normal-case", "letter case", "as written"),
	("truncate", "overflow", "truncate"),
	("rounded", "corners", "default"),
	("border", "border width", "default"),
	("shadow", "shadow", "default"),
	("text-left", "text alignment", "left"),
	("text-center", "text alignment", "center"),
	("text-right", "text alignment", "right"),
	("text-start", "text alignment", "start"),
	("text-end", "text alignment", "end"),
	("text-justify", "text alignment", "justify"),
	("font-thin", "font weight", "thin"),
	("font-extralight", "font weight", "extralight"),
	("font-light", "font weight", "light"),
	("font-normal", "font weight", "normal"),
	("font-medium", "font weight", "medium"),
	("font-semibold", "font weight", "semibold"),
	("font-bold", "font weight", "bold"),
	("font-extrabold", "font weight", "extrabold"),
	("font-black", "font weight", "black"),
];

/// Utilities by what they start with. The first that fits wins, so longer
/// ones come before the shorter ones they start with.
const PREFIXES: &[(&str, &str)] = &[
	("bg-", "background"),
	("from-", "gradient start"),
	("via-", "gradient middle"),
	("to-", "gradient end"),
	("font-", "font"),
	("leading-", "line height"),
	("tracking-", "letter spacing"),
	("line-clamp-", "lines shown"),
	("rounded-", "corners"),
	("shadow-", "shadow"),
	("opacity-", "opacity"),
	("px-", "padding left and right"),
	("py-", "padding top and bottom"),
	("pt-", "padding top"),
	("pb-", "padding bottom"),
	("pl-", "padding left"),
	("pr-", "padding right"),
	("ps-", "padding start"),
	("pe-", "padding end"),
	("p-", "padding"),
	("mx-", "margin left and right"),
	("my-", "margin top and bottom"),
	("mt-", "margin top"),
	("mb-", "margin bottom"),
	("ml-", "margin left"),
	("mr-", "margin right"),
	("ms-", "margin start"),
	("me-", "margin end"),
	("m-", "margin"),
	("gap-x-", "gap across"),
	("gap-y-", "gap down"),
	("gap-", "gap"),
	("space-x-", "gap across"),
	("space-y-", "gap down"),
	("min-w-", "smallest width"),
	("max-w-", "largest width"),
	("min-h-", "smallest height"),
	("max-h-", "largest height"),
	("w-", "width"),
	("h-", "height"),
	("size-", "size"),
	("grid-cols-", "columns"),
	("grid-rows-", "rows"),
	("col-span-", "columns taken"),
	("row-span-", "rows taken"),
	("basis-", "base size"),
	("grow", "growing"),
	("shrink", "shrinking"),
	("flex-", "growing"),
	("items-", "alignment"),
	("justify-", "distribution"),
	("content-", "line alignment"),
	("self-", "own alignment"),
	("z-", "stacking"),
	("inset-", "offset"),
	("top-", "offset from the top"),
	("bottom-", "offset from the bottom"),
	("left-", "offset from the left"),
	("right-", "offset from the right"),
	("rotate-", "rotation"),
	("scale-", "scale"),
	("translate-", "shift"),
	("overflow-", "overflow"),
	("cursor-", "pointer"),
	("ring", "ring"),
	("outline", "outline"),
	("divide-", "dividers"),
	("fill-", "fill"),
	("stroke-", "stroke"),
	("aspect-", "shape"),
	("animate-", "animation"),
	("transition", "transition"),
	("duration-", "transition time"),
	("ease-", "transition curve"),
	("backdrop-", "backdrop"),
	("blur", "blur"),
];

const TEXT_SIZES: &[&str] = &[
	"xs", "sm", "base", "lg", "xl", "2xl", "3xl", "4xl", "5xl", "6xl", "7xl", "8xl", "9xl",
];

fn property(utility: &str) -> (&'static str, String) {
	if let Some((_, property, value)) = WORDS.iter().find(|(word, ..)| *word == utility) {
		return (property, (*value).to_owned());
	}

	if let Some(value) = utility.strip_prefix("text-") {
		let property = if is_text_size(value) {
			"text size"
		} else {
			"text color"
		};
		return (property, value.to_owned());
	}

	if let Some(value) = utility.strip_prefix("border-") {
		let (property, value) = border(value);
		return (property, value.to_owned());
	}

	// `-mt-2` is a margin of -2, so the sign stays with the value.
	let (sign, positive) = utility
		.strip_prefix('-')
		.map_or(("", utility), |positive| ("-", positive));

	for (prefix, property) in PREFIXES {
		if let Some(value) = positive.strip_prefix(prefix) {
			let value = value.strip_prefix('-').unwrap_or(value);
			let value = if value.is_empty() { "default" } else { value };
			return (property, format!("{sign}{value}"));
		}
	}

	("style", utility.to_owned())
}

fn is_text_size(value: &str) -> bool {
	let size = value.split('/').next().unwrap_or(value);
	TEXT_SIZES.contains(&size)
		|| size
			.strip_prefix('[')
			.is_some_and(|size| size.starts_with(|first: char| first.is_ascii_digit()))
}

/// `border-2` is a width, `border-t` a side, and `border-red-500` a color.
fn border(value: &str) -> (&'static str, &str) {
	let sides = [
		("t", "top border"),
		("b", "bottom border"),
		("l", "left border"),
		("r", "right border"),
		("s", "start border"),
		("e", "end border"),
		("x", "side borders"),
		("y", "top and bottom borders"),
	];

	for (side, property) in sides {
		if value == side {
			return (property, "default");
		}

		if let Some(value) = value
			.strip_prefix(side)
			.and_then(|value| value.strip_prefix('-'))
		{
			return (property, value);
		}
	}

	if value.starts_with(|first: char| first.is_ascii_digit()) {
		return ("border width", value);
	}

	match value {
		"solid" | "dashed" | "dotted" | "double" | "none" => ("border style", value),
		_ => ("border color", value),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn change(before: &str, after: &str) -> Vec<String> {
		let classes = |text: &str| {
			text.split_whitespace()
				.map(str::to_owned)
				.collect::<Vec<_>>()
		};
		restyled(&classes(before), &classes(after))
	}

	#[test]
	fn a_replaced_value_reads_as_one_change() {
		assert_eq!(
			change("p-4 bg-blue-500 text-sm", "p-4 text-lg bg-green-600"),
			["background: blue-500 → green-600", "text size: sm → lg"]
		);
	}

	#[test]
	fn something_new_or_gone_says_none() {
		assert_eq!(change("", "shadow"), ["shadow: none → default"]);
		assert_eq!(change("rounded-lg", ""), ["corners: lg → none"]);
		assert_eq!(change("p-4 flex", "flex p-4"), Vec::<String>::new());
	}

	#[test]
	fn conditions_stay_with_their_property() {
		assert_eq!(
			change("hover:bg-red-500", "dark:hover:bg-red-500"),
			[
				"background on dark hover: none → red-500",
				"background on hover: red-500 → none"
			]
		);
		assert_eq!(
			change("bg-[url(a:b)]", "bg-white"),
			["background: [url(a:b)] → white"]
		);
	}

	#[test]
	fn the_same_word_can_mean_several_things() {
		assert_eq!(
			change(
				"text-red-500 text-left text-xs",
				"text-blue-500 text-center text-[13px]"
			),
			[
				"text alignment: left → center",
				"text color: red-500 → blue-500",
				"text size: xs → [13px]"
			]
		);
		assert_eq!(
			change(
				"border border-red-500",
				"border-2 border-t-4 border-blue-500"
			),
			[
				"border color: red-500 → blue-500",
				"border width: default → 2",
				"top border: none → 4"
			]
		);
		assert_eq!(
			change("font-bold mt-2 flex-row", "font-mono -mt-2 flex-col"),
			[
				"direction: row → column",
				"font: none → mono",
				"font weight: bold → none",
				"margin top: 2 → -2"
			]
		);
	}

	#[test]
	fn an_unknown_class_is_shown_as_it_is() {
		assert_eq!(change("", "snap-x"), ["style: none → snap-x"]);
	}
}
