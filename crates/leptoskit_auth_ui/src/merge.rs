//! Combining a part's default classes with the app's, so the app's win.
//!
//! Utilities of equal rank that set the same property apply in a fixed
//! order that has nothing to do with the order they're written in, so
//! adding `bg-violet-600` to a button that already has a default background
//! may or may not change it. Rather than make apps reach for `!important`,
//! a default class gives way to an app class that sets every property it
//! sets, under the app class's variants or narrower ones: `bg-violet-600`
//! replaces the default `bg-…`, `dark:bg-…`, and `hover:bg-…`, and
//! `dark:bg-violet-900` replaces only the default `dark:bg-…`.
//!
//! An app class that sets only some of a default's properties leaves it:
//! `px-6` refines the default `p-4` (axes outrank all sides), while `p-6`
//! replaces it.

use std::collections::BTreeSet;

use leptoskit_native::Tailwind;

use crate::variables::split_variants;

/// One class, as far as conflicts go: its variants and the properties it
/// sets.
struct Utility<'a> {
	class: &'a str,
	variants: BTreeSet<&'a str>,
	properties: BTreeSet<String>,
}

impl<'a> Utility<'a> {
	fn new(class: &'a str) -> Self {
		let (variants, _) = split_variants(class);
		let variants = variants
			.split(':')
			.filter(|variant| !variant.is_empty())
			.collect();
		// A class the compiler rejects sets nothing here; the element
		// reports it when it renders.
		let properties = Tailwind::parse(class)
			.map(|tailwind| properties(&tailwind.css()))
			.unwrap_or_default();

		Self {
			class,
			variants,
			properties,
		}
	}

	/// Whether `self`, from the app, takes over everything `default` does.
	fn covers(&self, default: &Self) -> bool {
		!self.properties.is_empty()
			&& self.variants.is_subset(&default.variants)
			&& default.properties.is_subset(&self.properties)
	}
}

/// The properties a stylesheet's declarations set.
fn properties(css: &str) -> BTreeSet<String> {
	let mut found = BTreeSet::new();
	let mut rest = css;

	// Declarations sit between a `{` and the next `}` with no `{` between.
	while let Some(close) = rest.find('}') {
		let block = &rest[..close];

		if let Some(open) = block.rfind('{') {
			for declaration in block[open + 1..].split(';') {
				if let Some((property, _)) = declaration.split_once(':') {
					let property = property.trim();

					if !property.is_empty() {
						found.insert(property.to_owned());
					}
				}
			}
		}

		rest = &rest[close + 1..];
	}

	found
}

/// `defaults` without the classes `extra` takes over, then `extra`.
pub(crate) fn merge(defaults: &str, extra: &str) -> String {
	let extra: Vec<Utility<'_>> = extra.split_whitespace().map(Utility::new).collect();
	let mut out: Vec<&str> = Vec::new();

	for class in defaults.split_whitespace() {
		let default = Utility::new(class);

		if !extra.iter().any(|utility| utility.covers(&default)) && !out.contains(&class) {
			out.push(class);
		}
	}

	for utility in &extra {
		if !out.contains(&utility.class) {
			out.push(utility.class);
		}
	}

	out.join(" ")
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn an_app_class_replaces_the_defaults_it_takes_over() {
		assert_eq!(
			merge(
				"p-4 bg-red-500 dark:bg-red-900 hover:bg-red-400 text-sm",
				"bg-violet-600"
			),
			"p-4 text-sm bg-violet-600"
		);
		assert_eq!(
			merge("bg-red-500 dark:bg-red-900", "dark:bg-violet-900"),
			"bg-red-500 dark:bg-violet-900"
		);
	}

	#[test]
	fn a_narrower_class_refines_a_broader_default() {
		assert_eq!(merge("p-4", "px-6"), "p-4 px-6");
		assert_eq!(merge("px-4 py-2", "p-6"), "p-6");
	}

	#[test]
	fn the_border_colour_leaves_the_border() {
		assert_eq!(
			merge(
				"border border-red-500 rounded-lg",
				"border-violet-500 rounded-full"
			),
			"border border-violet-500 rounded-full"
		);
	}

	#[test]
	fn unknown_classes_pass_through() {
		assert_eq!(merge("p-4", "not-a-utility"), "p-4 not-a-utility");
		assert_eq!(merge("p-4 p-4", "p-4"), "p-4");
	}
}
