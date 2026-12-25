//! Evaluating `cfg` predicates for the build that runs the tests.

use std::collections::BTreeSet;

use syn::Attribute;
use syn::Expr;
use syn::ExprLit;
use syn::Lit;
use syn::Meta;
use syn::MetaList;
use syn::Token;
use syn::punctuated::Punctuated;

/// Flags that the repository's own build tools pass and a test run never does:
/// `cargo fuzz`, and `leptoskit build` for the web.
const NEVER_SET: [&str; 2] = ["fuzzing", "leptoskit_static_tailwind"];

/// Flags that rustc sets itself, so that `rustc --print cfg` leaving one out
/// means that it's off.
const FROM_RUSTC: [&str; 5] = ["debug_assertions", "panic", "proc_macro", "unix", "windows"];

/// Whether a predicate holds in the build that runs the tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holds {
	Yes,
	No,
	/// It holds in one part of the build and not in another, like `test`, or
	/// it's set by something that this crate doesn't know about.
	Unknown,
}

impl Holds {
	fn from_bool(holds: bool) -> Self {
		if holds { Self::Yes } else { Self::No }
	}

	fn not(self) -> Self {
		match self {
			Self::Yes => Self::No,
			Self::No => Self::Yes,
			Self::Unknown => Self::Unknown,
		}
	}

	/// The result of `all(...)`: one `No` decides it.
	fn all(parts: impl IntoIterator<Item = Self>) -> Self {
		let mut result = Self::Yes;

		for part in parts {
			match part {
				Self::No => return Self::No,
				Self::Unknown => result = Self::Unknown,
				Self::Yes => {}
			}
		}

		result
	}

	/// The result of `any(...)`: one `Yes` decides it.
	fn any(parts: impl IntoIterator<Item = Self>) -> Self {
		Self::all(parts.into_iter().map(Self::not)).not()
	}
}

/// What `rustc --print cfg` says about the target. Every Cargo feature counts
/// as on, because the tests run with `--all-features`.
#[derive(Debug, Clone, Default)]
pub struct Target {
	flags: BTreeSet<String>,
	values: BTreeSet<(String, String)>,
}

impl Target {
	/// Reads the output of `rustc --print cfg`: `unix`, `target_os="linux"`.
	pub fn parse(printed: &str) -> Self {
		let mut target = Self::default();

		for line in printed
			.lines()
			.map(str::trim)
			.filter(|line| !line.is_empty())
		{
			match line.split_once('=') {
				Some((key, value)) => {
					target
						.values
						.insert((key.to_owned(), value.trim_matches('"').to_owned()));
				}
				None => {
					target.flags.insert(line.to_owned());
				}
			}
		}

		target
	}

	/// Whether an item with these attributes has nothing to test here: this
	/// target doesn't build it, or it's a test itself. Several `cfg`
	/// attributes on one item must all hold.
	pub fn leaves_out(&self, attributes: &[Attribute]) -> bool {
		attributes
			.iter()
			.filter(|attribute| attribute.path().is_ident("cfg"))
			.filter_map(|attribute| attribute.parse_args::<Meta>().ok())
			.any(|predicate| self.holds(&predicate) == Holds::No || needs_test(&predicate))
	}

	pub fn holds(&self, predicate: &Meta) -> Holds {
		match predicate {
			Meta::Path(path) => path
				.get_ident()
				.map_or(Holds::Unknown, |flag| self.flag(&flag.to_string())),
			Meta::NameValue(pair) => match (pair.path.get_ident(), &pair.value) {
				(
					Some(key),
					Expr::Lit(ExprLit {
						lit: Lit::Str(value),
						..
					}),
				) => self.value(&key.to_string(), &value.value()),
				_ => Holds::Unknown,
			},
			Meta::List(list) => {
				let Ok(parts) = parts(list) else {
					return Holds::Unknown;
				};
				let parts = parts.iter().map(|part| self.holds(part));

				if list.path.is_ident("all") {
					Holds::all(parts)
				} else if list.path.is_ident("any") {
					Holds::any(parts)
				} else if list.path.is_ident("not") {
					Holds::all(parts).not()
				} else {
					Holds::Unknown
				}
			}
		}
	}

	fn flag(&self, name: &str) -> Holds {
		if self.flags.contains(name) {
			Holds::Yes
		} else if NEVER_SET.contains(&name) || FROM_RUSTC.contains(&name) {
			Holds::No
		} else {
			Holds::Unknown
		}
	}

	fn value(&self, key: &str, value: &str) -> Holds {
		if key == "feature" {
			Holds::Yes
		} else if key.starts_with("target_") || FROM_RUSTC.contains(&key) {
			Holds::from_bool(self.values.contains(&(key.to_owned(), value.to_owned())))
		} else {
			Holds::Unknown
		}
	}
}

/// Whether only a test build can satisfy the predicate. cargo-mutants knows
/// `cfg(test)`, but not `cfg(all(test, feature = "server"))`.
fn needs_test(predicate: &Meta) -> bool {
	match predicate {
		Meta::Path(path) => path.is_ident("test"),
		Meta::List(list) => {
			let Ok(parts) = parts(list) else {
				return false;
			};

			if list.path.is_ident("all") {
				parts.iter().any(needs_test)
			} else {
				list.path.is_ident("any") && !parts.is_empty() && parts.iter().all(needs_test)
			}
		}
		Meta::NameValue(_) => false,
	}
}

/// The predicates between the parentheses of `all(...)`.
fn parts(list: &MetaList) -> syn::Result<Punctuated<Meta, Token![,]>> {
	list.parse_args_with(Punctuated::parse_terminated)
}

#[cfg(test)]
mod tests {
	use super::*;

	fn linux() -> Target {
		Target::parse(
			"debug_assertions\npanic=\"unwind\"\ntarget_arch=\"x86_64\"\ntarget_env=\"gnu\"\n\
			 target_family=\"unix\"\ntarget_has_atomic\ntarget_has_atomic=\"64\"\n\
			 target_os=\"linux\"\nunix\n",
		)
	}

	fn holds(predicate: &str) -> Holds {
		linux().holds(&syn::parse_str(predicate).unwrap())
	}

	#[test]
	fn the_target_decides_platform_predicates() {
		for (predicate, expected) in [
			("unix", Holds::Yes),
			("windows", Holds::No),
			("debug_assertions", Holds::Yes),
			(r#"target_os = "linux""#, Holds::Yes),
			(r#"target_os = "macos""#, Holds::No),
			(r#"target_arch = "wasm32""#, Holds::No),
			(r#"panic = "abort""#, Holds::No),
			(r#"not(target_arch = "wasm32")"#, Holds::Yes),
			(r#"any(target_os = "ios", target_os = "linux")"#, Holds::Yes),
			(r#"any(target_os = "ios", target_os = "macos")"#, Holds::No),
			(
				r#"all(target_os = "linux", not(target_env = "ohos"))"#,
				Holds::Yes,
			),
		] {
			assert_eq!(holds(predicate), expected, "{predicate}");
		}
	}

	#[test]
	fn every_feature_is_on() {
		assert_eq!(holds(r#"feature = "guest""#), Holds::Yes);
		assert_eq!(holds(r#"not(feature = "guest")"#), Holds::No);
	}

	#[test]
	fn test_is_on_in_only_part_of_the_build() {
		assert_eq!(holds("test"), Holds::Unknown);
		assert_eq!(holds("not(test)"), Holds::Unknown);
		// Unit tests build this one, so it has to stay.
		assert_eq!(holds("any(windows, test)"), Holds::Unknown);
		// Nothing on Linux builds this one.
		assert_eq!(holds("all(windows, test)"), Holds::No);
		assert_eq!(holds("any(unix, test)"), Holds::Yes);
	}

	#[test]
	fn a_flag_that_nothing_here_knows_stays_open() {
		assert_eq!(holds("set_by_a_build_script"), Holds::Unknown);
		assert_eq!(holds(r#"set_by_a_build_script = "yes""#), Holds::Unknown);
		assert_eq!(holds("accessible(std::mem)"), Holds::Unknown);
		assert_eq!(holds("fuzzing"), Holds::No);
	}

	fn left_out(source: &str) -> bool {
		let item: syn::ItemFn = syn::parse_str(source).unwrap();

		linux().leaves_out(&item.attrs)
	}

	#[test]
	fn code_that_only_tests_build_is_left_out() {
		assert!(left_out("#[cfg(test)] fn helper() {}"));
		assert!(left_out(
			r#"#[cfg(all(test, feature = "server"))] fn helper() {}"#
		));
		assert!(left_out(
			"#[cfg(any(test, all(unix, test)))] fn helper() {}"
		));
		// Windows builds this one for its users, and the tests here check it.
		assert!(!left_out("#[cfg(any(windows, test))] fn shared() {}"));
		assert!(!left_out("#[cfg(not(test))] fn product() {}"));
	}

	#[test]
	fn every_cfg_on_an_item_has_to_hold() {
		assert!(left_out("#[cfg(unix)] #[cfg(windows)] fn both() {}"));
		assert!(!left_out("#[cfg(unix)] #[inline] fn one() {}"));
		// `cfg_attr` changes an item's attributes, not whether it's built.
		assert!(!left_out("#[cfg_attr(windows, inline)] fn kept() {}"));
	}
}
