//! Finding the code that there's no use changing: what this machine doesn't
//! build, and what only tests use.
//!
//! The walk starts at each target's root file and follows its modules, the way
//! rustc does, so a file is left out along with the `mod` that names it,
//! however many levels up.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::fs;
use std::ops::RangeInclusive;
use std::path::Path;
use std::path::PathBuf;

use syn::Attribute;
use syn::Expr;
use syn::ExprLit;
use syn::ImplItem;
use syn::Item;
use syn::ItemMod;
use syn::Lit;
use syn::Meta;
use syn::TraitItem;
use syn::spanned::Spanned;
use syn::visit;
use syn::visit::Visit;

use crate::predicate::Target;

/// The attributes of a syntax node whose kind is one of those listed. Only
/// kinds that hold code, or that stand as a statement of their own, matter: a
/// `cfg` anywhere else covers nothing that a mutant could change.
macro_rules! attributes_of {
	($node:expr, $kind:ident: $($variant:ident)|+) => {
		match $node {
			$($kind::$variant(node) => node.attrs.as_slice(),)+
			_ => &[],
		}
	};
}

/// The code of one package that isn't worth changing here.
#[derive(Debug, Default)]
pub struct LeftOut {
	built: BTreeSet<PathBuf>,
	files: BTreeSet<PathBuf>,
	lines: BTreeMap<PathBuf, Vec<RangeInclusive<usize>>>,
}

impl LeftOut {
	/// Follows the modules of a target from its root file, such as
	/// `src/lib.rs`.
	pub fn add_target(&mut self, root: &Path, target: &Target) {
		let Some(directory) = root.parent() else {
			return;
		};
		self.add_file(
			&Module {
				file: root.to_owned(),
				children: directory.to_owned(),
				built: true,
			},
			target,
		);
	}

	/// Whether this line is left out. A file that several modules share stays
	/// when any of them does.
	pub fn contains(&self, file: &Path, line: usize) -> bool {
		if self.files.contains(file) && !self.built.contains(file) {
			return true;
		}

		self.lines
			.get(file)
			.is_some_and(|ranges| ranges.iter().any(|range| range.contains(&line)))
	}

	fn add_file(&mut self, module: &Module, target: &Target) {
		let seen = if module.built {
			&mut self.built
		} else {
			&mut self.files
		};

		if !seen.insert(module.file.clone()) {
			return;
		}

		// A module can name a file that a build generates, or that only exists
		// for another platform. cargo-mutants skips what it can't read too.
		let Ok(source) = fs::read_to_string(&module.file) else {
			return;
		};
		let Ok(file) = syn::parse_file(&source) else {
			return;
		};

		if module.built && target.leaves_out(&file.attrs) {
			self.built.remove(&module.file);
			self.add_file(
				&Module {
					built: false,
					..module.clone()
				},
				target,
			);

			return;
		}

		let mut walk = Walk {
			target,
			file_directory: module.file.parent().unwrap_or(Path::new("")).to_owned(),
			children: module.children.clone(),
			inline: false,
			built: module.built,
			lines: Vec::new(),
			modules: Vec::new(),
		};
		walk.visit_file(&file);
		let Walk { lines, modules, .. } = walk;

		if module.built {
			self.lines.insert(module.file.clone(), lines);
		}

		for child in modules {
			self.add_file(&child, target);
		}
	}
}

/// A module in a file of its own.
#[derive(Debug, Clone)]
struct Module {
	file: PathBuf,
	/// Where the files of the modules inside it are.
	children: PathBuf,
	built: bool,
}

/// One file's syntax tree, on the way down.
struct Walk<'a> {
	target: &'a Target,
	file_directory: PathBuf,
	children: PathBuf,
	/// Whether the walk is inside a `mod name { ... }`, where `#[path]` counts
	/// from the module's directory and not from the file's.
	inline: bool,
	built: bool,
	lines: Vec<RangeInclusive<usize>>,
	modules: Vec<Module>,
}

impl Walk<'_> {
	/// Notes a node that is left out. Its modules still have to be followed,
	/// because their files are left out with it.
	fn enter(&mut self, attributes: &[Attribute], node: &impl Spanned) -> bool {
		let was_built = self.built;

		if was_built && self.target.leaves_out(attributes) {
			let span = node.span();
			self.lines.push(span.start().line..=span.end().line);
			self.built = false;
		}

		was_built
	}

	fn module(&mut self, module: &ItemMod) {
		let name = module.ident.to_string();
		let name = name.trim_start_matches("r#");
		let base = if self.inline {
			&self.children
		} else {
			&self.file_directory
		};
		let named = path_attribute(&module.attrs).map(|path| base.join(path));

		if module.content.is_none() {
			self.modules.push(self.outside_module(name, named));

			return;
		}

		let children = named.unwrap_or_else(|| self.children.join(name));
		let children = std::mem::replace(&mut self.children, children);
		let inline = std::mem::replace(&mut self.inline, true);
		visit::visit_item_mod(self, module);
		self.children = children;
		self.inline = inline;
	}

	/// The file of a `mod name;`.
	fn outside_module(&self, name: &str, named: Option<PathBuf>) -> Module {
		let directory = self.children.join(name);
		// A file that `#[path]` names keeps its modules beside it, as
		// `mod.rs` does.
		let (file, children) = if let Some(file) = named {
			let beside = file.parent().unwrap_or(Path::new("")).to_owned();
			(file, beside)
		} else if directory.join("mod.rs").is_file() {
			(directory.join("mod.rs"), directory)
		} else {
			(self.children.join(format!("{name}.rs")), directory)
		};

		Module {
			file,
			children,
			built: self.built,
		}
	}
}

impl<'ast> Visit<'ast> for Walk<'_> {
	fn visit_item(&mut self, item: &'ast Item) {
		let attributes =
			attributes_of!(item, Item: Const | Fn | Impl | Macro | Mod | Static | Trait);
		let was_built = self.enter(attributes, item);

		if let Item::Mod(module) = item {
			self.module(module);
		} else {
			visit::visit_item(self, item);
		}

		self.built = was_built;
	}

	fn visit_impl_item(&mut self, item: &'ast ImplItem) {
		let was_built = self.enter(attributes_of!(item, ImplItem: Const | Fn | Macro), item);
		visit::visit_impl_item(self, item);
		self.built = was_built;
	}

	fn visit_trait_item(&mut self, item: &'ast TraitItem) {
		let was_built = self.enter(attributes_of!(item, TraitItem: Const | Fn | Macro), item);
		visit::visit_trait_item(self, item);
		self.built = was_built;
	}

	fn visit_local(&mut self, local: &'ast syn::Local) {
		let was_built = self.enter(&local.attrs, local);
		visit::visit_local(self, local);
		self.built = was_built;
	}

	fn visit_arm(&mut self, arm: &'ast syn::Arm) {
		let was_built = self.enter(&arm.attrs, arm);
		visit::visit_arm(self, arm);
		self.built = was_built;
	}

	fn visit_field_value(&mut self, field: &'ast syn::FieldValue) {
		let was_built = self.enter(&field.attrs, field);
		visit::visit_field_value(self, field);
		self.built = was_built;
	}

	fn visit_expr(&mut self, expression: &'ast Expr) {
		let attributes = attributes_of!(
			expression,
			Expr: Assign | Await | Binary | Block | Break | Call | ForLoop | If | Loop | Macro
				| Match | MethodCall | Return | Struct | Try | Unsafe | While
		);
		let was_built = self.enter(attributes, expression);
		visit::visit_expr(self, expression);
		self.built = was_built;
	}
}

/// The file or directory that `#[path = "..."]` names.
fn path_attribute(attributes: &[Attribute]) -> Option<String> {
	attributes
		.iter()
		.find_map(|attribute| match &attribute.meta {
			Meta::NameValue(pair) if pair.path.is_ident("path") => match &pair.value {
				Expr::Lit(ExprLit {
					lit: Lit::Str(path),
					..
				}) => Some(path.value()),
				_ => None,
			},
			_ => None,
		})
}

#[cfg(test)]
mod tests {
	use tempfile::TempDir;

	use super::*;

	/// A package's source on disk, walked for Linux.
	struct Fixture {
		directory: TempDir,
		left_out: LeftOut,
	}

	impl Fixture {
		fn new(files: &[(&str, &str)]) -> Self {
			let directory = TempDir::new().unwrap();

			for (name, source) in files {
				let path = directory.path().join(name);
				fs::create_dir_all(path.parent().unwrap()).unwrap();
				fs::write(path, source).unwrap();
			}

			let target = Target::parse("target_arch=\"x86_64\"\ntarget_os=\"linux\"\nunix\n");
			let mut left_out = LeftOut::default();
			left_out.add_target(&directory.path().join(files[0].0), &target);

			Self {
				directory,
				left_out,
			}
		}

		fn leaves_out(&self, file: &str, line: usize) -> bool {
			self.left_out
				.contains(&self.directory.path().join(file), line)
		}

		/// The lines of `file` that the build leaves out.
		fn lines(&self, file: &str) -> Vec<usize> {
			let source = fs::read_to_string(self.directory.path().join(file)).unwrap();

			(1..=source.lines().count())
				.filter(|line| self.leaves_out(file, *line))
				.collect()
		}
	}

	#[test]
	fn an_item_goes_with_its_whole_body() {
		let fixture = Fixture::new(&[(
			"src/lib.rs",
			"#[cfg(windows)]\nfn windows() -> u8 {\n\t1 + 1\n}\n\n#[cfg(unix)]\nfn unix() -> u8 {\n\t1 + 1\n}\n",
		)]);

		assert_eq!(fixture.lines("src/lib.rs"), [1, 2, 3, 4]);
	}

	#[test]
	fn methods_statements_arms_and_fields_go_on_their_own() {
		let fixture = Fixture::new(&[(
			"src/lib.rs",
			"impl Window {\n\
			 #[cfg(windows)]\n\
			 fn handle(&self) -> u8 { 1 }\n\
			 fn open(&self, key: Key) -> Options {\n\
			 #[cfg(target_os = \"macos\")]\n\
			 let shown = 1 + 1;\n\
			 #[cfg(target_os = \"macos\")]\n\
			 { self.activate(1 + 1); }\n\
			 #[cfg(target_os = \"macos\")]\n\
			 self.activate(1 + 1);\n\
			 match key {\n\
			 #[cfg(windows)]\n\
			 Key::Win => 1 + 1,\n\
			 _ => 2,\n\
			 };\n\
			 Options {\n\
			 #[cfg(windows)]\n\
			 frame: 1 + 1,\n\
			 size: 1 + 1,\n\
			 }\n\
			 }\n\
			 }\n\
			 trait Host {\n\
			 #[cfg(windows)]\n\
			 fn frame(&self) -> u8 { 1 }\n\
			 }\n",
		)]);

		assert_eq!(
			fixture.lines("src/lib.rs"),
			[2, 3, 5, 6, 7, 8, 9, 10, 12, 13, 17, 18, 24, 25]
		);
	}

	#[test]
	fn a_module_takes_its_files_with_it() {
		let fixture = Fixture::new(&[
			(
				"src/lib.rs",
				"#[cfg(windows)]\nmod windows;\n#[doc = \"Shared.\"]\nmod shared;\n#[cfg(windows)]\nmod inline {\n\tmod inner;\n}\n",
			),
			("src/windows/mod.rs", "mod menu;\nfn one() -> u8 { 1 }\n"),
			("src/windows/menu.rs", "fn two() -> u8 { 2 }\n"),
			("src/shared.rs", "mod part;\nfn three() -> u8 { 3 }\n"),
			(
				"src/shared/part.rs",
				"#[cfg(windows)]\nfn four() -> u8 { 4 }\nfn six() -> u8 { 6 }\n",
			),
			("src/inline/inner.rs", "fn five() -> u8 { 5 }\n"),
		]);

		assert!(fixture.leaves_out("src/windows/mod.rs", 2));
		assert!(fixture.leaves_out("src/windows/menu.rs", 1));
		assert!(fixture.leaves_out("src/inline/inner.rs", 1));
		assert!(!fixture.leaves_out("src/shared.rs", 2));
		assert_eq!(fixture.lines("src/shared/part.rs"), [1, 2]);
	}

	#[test]
	fn the_code_of_tests_is_left_out() {
		let fixture = Fixture::new(&[
			(
				"src/lib.rs",
				"#[cfg(all(test, feature = \"server\"))]\nmod recovery_tests;\nfn one() -> u8 { 1 }\n",
			),
			("src/recovery_tests.rs", "fn two() -> u8 { 2 }\n"),
		]);

		assert!(fixture.leaves_out("src/recovery_tests.rs", 1));
		assert!(!fixture.leaves_out("src/lib.rs", 3));
	}

	#[test]
	fn a_file_can_leave_itself_out() {
		let fixture = Fixture::new(&[
			("src/lib.rs", "mod browser;\n"),
			(
				"src/browser.rs",
				"#![cfg(target_arch = \"wasm32\")]\nmod events;\nfn one() -> u8 { 1 }\n",
			),
			("src/browser/events.rs", "fn two() -> u8 { 2 }\n"),
		]);

		assert!(fixture.leaves_out("src/browser.rs", 3));
		assert!(fixture.leaves_out("src/browser/events.rs", 1));
	}

	#[test]
	fn a_path_names_a_file_or_a_directory() {
		let fixture = Fixture::new(&[
			(
				"src/lib.rs",
				"#[cfg(windows)]\n#[path = \"platform/win.rs\"]\nmod platform;\nmod routes;\n",
			),
			("src/platform/win.rs", "mod beside;\n"),
			("src/platform/beside.rs", "fn one() -> u8 { 1 }\n"),
			// The shape of generated routes.
			(
				"src/routes.rs",
				"#[path = \"routes/(console)\"]\nmod console {\n\t#[cfg(windows)]\n\t#[path = \"[org].rs\"]\n\tmod org;\n}\n",
			),
			("src/routes/(console)/[org].rs", "fn two() -> u8 { 2 }\n"),
		]);

		assert!(fixture.leaves_out("src/platform/win.rs", 1));
		assert!(fixture.leaves_out("src/platform/beside.rs", 1));
		assert!(fixture.leaves_out("src/routes/(console)/[org].rs", 1));
	}

	#[test]
	fn a_file_with_two_modules_is_built_when_either_is() {
		let fixture = Fixture::new(&[
			(
				"src/lib.rs",
				"#[cfg(windows)]\n#[path = \"shared.rs\"]\nmod windows;\n#[cfg(unix)]\n#[path = \"shared.rs\"]\nmod unix;\n",
			),
			("src/shared.rs", "fn one() -> u8 { 1 }\n"),
		]);

		assert!(!fixture.leaves_out("src/shared.rs", 1));
	}

	#[test]
	fn missing_and_unreadable_modules_are_passed_over() {
		let fixture = Fixture::new(&[
			(
				"src/lib.rs",
				"mod generated;\nmod template;\n#[cfg(windows)]\nfn one() {}\n",
			),
			("src/template.rs", "fn {{ name }}() {}\n"),
		]);

		assert_eq!(fixture.lines("src/lib.rs"), [3, 4]);
		assert!(!fixture.leaves_out("src/template.rs", 1));
	}
}
