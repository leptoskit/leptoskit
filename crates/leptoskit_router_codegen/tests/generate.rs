//! Generating `routes.rs` from route trees on disk.

use std::path::Path;
use std::path::PathBuf;

use leptoskit_router_codegen::ExportStyle;
use leptoskit_router_codegen::RouteKind;
use leptoskit_router_codegen::Status;
use leptoskit_router_codegen::WriteError;

/// A routes directory in a temporary project.
struct Tree {
	project: tempfile::TempDir,
}

impl Tree {
	fn new(files: &[(&str, &str)]) -> Self {
		let project = tempfile::tempdir().expect("temp dir");

		for (path, source) in files {
			let path = project.path().join("routes").join(path);
			std::fs::create_dir_all(path.parent().expect("a parent")).expect("create dirs");
			std::fs::write(path, source).expect("write route file");
		}

		Self { project }
	}

	fn dir(&self) -> PathBuf {
		self.project.path().join("routes")
	}

	fn output(&self) -> PathBuf {
		leptoskit_router_codegen::output_path(&self.dir())
	}
}

const PAGE: &str = "pub fn page() {}";

#[test]
fn optional_server_paths_compile_and_document_inside_a_private_module() {
	let tree = Tree::new(&[("index.rs", PAGE)]);
	let generated = leptoskit_router_codegen::generate(&tree.dir()).expect("valid tree");
	let syntax = syn::parse_file(&generated.source).expect("generated Rust");
	let helper = syntax
		.items
		.iter()
		.find(
			|item| matches!(item, syn::Item::Fn(function) if function.sig.ident == "axum_route_list"),
		)
		.expect("server paths helper");
	let helper = quote::quote!(#helper).to_string();
	let mut failures = Vec::new();

	for (name, caller) in [
		("csr", ""),
		(
			"ssr",
			"pub fn server_paths() -> Vec<String> { routes::axum_route_list() }",
		),
	] {
		let directory = tree.project.path().join(name);
		std::fs::create_dir(&directory).unwrap();
		let source = directory.join("lib.rs");
		// Only the optional helper is under test. Its runtime's root-pattern
		// API is enough to compile it without building a complete app. The
		// rest of the generated router has its own snapshots and tests.
		std::fs::write(
			&source,
			format!(
				r#"
extern crate self as leptoskit_router;
pub struct Pattern;
impl Pattern {{
    pub fn new(_: &[()]) -> Self {{ Self }}
    pub fn axum_path(&self) -> String {{ "/".to_owned() }}
}}
mod routes {{ {helper} }}
{caller}
"#
			),
		)
		.unwrap();

		for tool in ["rustc", "rustdoc"] {
			let mut command = std::process::Command::new(tool);
			command.args(["--edition=2024", "--crate-type=lib", "-Dwarnings"]);

			if tool == "rustdoc" {
				command
					.arg("--document-private-items")
					.arg("-o")
					.arg(directory.join("docs"));
			} else {
				command.arg("--out-dir").arg(&directory);
			}

			let output = command.arg(&source).output().expect("Rust toolchain");

			if !output.status.success() {
				failures.push(format!(
					"{name} {tool}: {}",
					String::from_utf8_lossy(&output.stderr)
				));
			}
		}
	}
	assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn generates_the_module_and_route_table() {
	let tree = Tree::new(&[
		(
			"index.rs",
			"#[derive(Route, Clone, Debug, PartialEq)]\npub struct Today;\npub fn page(route: \
			 &Today) {}",
		),
		(
			"_layout.rs",
			"pub fn layout(children: Children, route: &Route) {}",
		),
		("+html.rs", "pub fn html() {}"),
		(
			"+not-found.rs",
			"pub fn load() {}\npub fn page(route: &NotFound, navigation: &Navigation) {}",
		),
		(
			"welcome.rs",
			"#[derive(Route, Clone, Debug, PartialEq)]\npub struct Welcome;\npub fn page(route: \
			 Welcome) {}",
		),
		(".editor-backup.rs", "not Rust at all {"),
		(
			"notes/index.rs",
			"pub fn load() {}\npub fn page(navigation: Navigation) {}",
		),
		(
			"notes/_layout.rs",
			"#[component]\npub fn Layout(navigation: &Navigation, route: Route, children: \
			 Children) {}",
		),
		("notes/_card.rs", "pub fn card() {}"),
		(
			"notes/[note].rs",
			"#[derive(Route, Clone, Debug, PartialEq)]\npub struct Note {\n\tpub note: \
			 u64,\n\tpub highlight: Option<u32>,\n}\n\n#[component]\npub fn Page(route: Note, \
			 navigation: &Navigation) {}\n\n#[component]\npub fn Loading() {}",
		),
		("(auth)/sign-in.rs", PAGE),
		("README.md", "Only Rust files are routes."),
	]);
	let generated = leptoskit_router_codegen::generate(&tree.dir()).expect("valid tree");
	insta::assert_snapshot!(generated.source);

	let table: Vec<_> = generated
		.routes
		.iter()
		.map(|route| {
			(
				route.pattern.as_str(),
				route.name.as_str(),
				route.file.clone(),
				route.kind,
				route.page,
			)
		})
		.collect();
	assert_eq!(
		table,
		[
			(
				"/",
				"Today",
				"index.rs".to_owned(),
				RouteKind::Page,
				ExportStyle::Function
			),
			(
				"/notes",
				"Notes",
				"notes/index.rs".to_owned(),
				RouteKind::Page,
				ExportStyle::Function
			),
			(
				"/sign-in",
				"SignIn",
				"(auth)/sign-in.rs".to_owned(),
				RouteKind::Page,
				ExportStyle::Function
			),
			(
				"/welcome",
				"Welcome",
				"welcome.rs".to_owned(),
				RouteKind::Page,
				ExportStyle::Function
			),
			(
				"/notes/:note",
				"Note",
				"notes/[note].rs".to_owned(),
				RouteKind::Page,
				ExportStyle::Component
			),
			(
				"/*path?",
				"NotFound",
				"+not-found.rs".to_owned(),
				RouteKind::NotFound,
				ExportStyle::Function
			),
		]
	);
}

#[test]
fn reports_every_problem_with_its_file_and_line() {
	let tree = Tree::new(&[
		("index.rs", PAGE),
		// A dynamic route needs a struct.
		("[slug].rs", PAGE),
		// The struct must name every path parameter, as the right kind.
		(
			"users/[id]/posts/[...rest].rs",
			"#[derive(Route)]\npub struct Post {\n\tpub id: Option<u64>,\n}\npub fn page() {}",
		),
		// Capitalised exports need `#[component]`; one spelling only.
		("about.rs", "pub fn Page() {}"),
		(
			"contact.rs",
			"pub fn page() {}\n\n#[component]\npub fn Page() {}",
		),
		// A route file without a page, and a layout with one.
		("empty.rs", "pub fn helper() {}"),
		("(shop)/_layout.rs", "pub fn page() {}\npub fn layout() {}"),
		// Two files for the same URL.
		("(shop)/cart.rs", PAGE),
		("(store)/cart.rs", PAGE),
		// Names that are not routes.
		("_shared/util.rs", PAGE),
		("feed.web.rs", PAGE),
		("home.ios.rs", PAGE),
		("[self].rs", PAGE),
		("+layout.rs", PAGE),
		("news.rs", PAGE),
		("news/index.rs", PAGE),
		("broken.rs", "pub fn page( {"),
		// Exports in the wrong kind of file.
		(
			"misplaced.rs",
			"pub fn page() {}\npub fn layout() {}\npub fn navigator() {}",
		),
		(
			"(shop)/deep/_layout.rs",
			"#[derive(Route)]\npub struct Shop;\npub fn prerender() {}\n#[component]\npub fn \
			 Html() {}",
		),
		("(shop)/deep/+html.rs", "pub fn page() {}"),
		// Not-found pages under a parameter, with a struct, or a navigator.
		("teams/[team]/+not-found.rs", PAGE),
		(
			"help/+not-found.rs",
			"#[derive(Route)]\npub struct Missing;\npub fn navigator() {}\npub fn page() {}",
		),
		// Repeated parameters, a struct called `Route`, wrong field kinds.
		(
			"[id]/[id].rs",
			"#[derive(Route)]\npub struct Twice {\n\tpub id: u64,\n}\npub fn page() {}",
		),
		(
			"me.rs",
			"#[derive(Route)]\npub struct Route;\npub fn page() {}",
		),
		(
			"[[lang]]/about.rs",
			"#[derive(Route)]\npub struct About {\n\tpub lang: String,\n}\npub fn page() {}",
		),
		(
			"docs/[...path].rs",
			"#[derive(Route)]\npub struct Docs {\n\tpub path: String,\n}\npub fn page() {}",
		),
		// Pages and layouts ask only for props the router passes.
		("profile.rs", "pub fn page(user: &User) {}"),
		("plain.rs", "pub fn page(route: &Plain) {}"),
		(
			"(admin)/_layout.rs",
			"pub fn layout(children: &Children, theme: Theme) {}",
		),
		("(admin)/panel.rs", PAGE),
		(
			"nav.rs",
			"#[derive(Route)]\npub struct Navigation;\npub fn page() {}",
		),
		// A layout file without its layout, or with a private one.
		("account/_layout.rs", "pub fn loading() {}"),
		("account/index.rs", PAGE),
		("settings/_layout.rs", "fn layout(children: Children) {}"),
		("settings/index.rs", "fn page() {}"),
	]);
	let diagnostics = leptoskit_router_codegen::generate(&tree.dir()).expect_err("broken tree");
	let lines: Vec<String> = diagnostics
		.0
		.iter()
		.map(|diagnostic| diagnostic.relative_to(tree.project.path()))
		.collect();
	insta::assert_snapshot!(lines.join("\n"));
	// Display shows the full path, with the line when there is one.
	let display = diagnostics.to_string();
	assert!(
		display.contains("about.rs:1: `Page` is capitalised"),
		"{display}"
	);
}

#[test]
fn status_ignores_formatting_and_item_order() {
	let tree = Tree::new(&[
		("index.rs", PAGE),
		("notes/index.rs", PAGE),
		("about.rs", PAGE),
	]);
	let generated = leptoskit_router_codegen::generate(&tree.dir()).expect("valid tree");
	let output = tree.output();
	assert_eq!(
		leptoskit_router_codegen::status(&output, &generated).expect("status"),
		Status::Missing
	);
	assert!(leptoskit_router_codegen::write(&output, &generated).expect("write"));
	assert!(!leptoskit_router_codegen::write(&output, &generated).expect("write"));

	// rustfmt with hard tabs, and module declarations in another order.
	let mut reformatted = generated.source.replace("    ", "\t");
	let first = "#[path = \"routes/about.rs\"]\npub mod about;\n";
	assert!(reformatted.contains(first), "{reformatted}");
	reformatted = reformatted.replacen(first, "", 1);
	reformatted.push_str(first);
	std::fs::write(&output, &reformatted).expect("reformat");
	assert_eq!(
		leptoskit_router_codegen::status(&output, &generated).expect("status"),
		Status::Current
	);

	// rustfmt's braces around a closure body and a match arm.
	let braced = reformatted
		.replacen(
			"|_, _| ::core::option::Option::Some(Route::Notes)",
			"|_, _| { ::core::option::Option::Some(Route::Notes) }",
			1,
		)
		.replacen(
			"Self::Notes => PATTERNS[2].static_href(),",
			"Self::Notes => { PATTERNS[2].static_href() }",
			1,
		);
	assert_ne!(braced, reformatted, "the braces went in");
	std::fs::write(&output, &braced).expect("brace");
	assert_eq!(
		leptoskit_router_codegen::status(&output, &generated).expect("status"),
		Status::Current
	);

	let edited = reformatted.replace("Notes", "Changed");
	std::fs::write(&output, edited).expect("edit");
	assert_eq!(
		leptoskit_router_codegen::status(&output, &generated).expect("status"),
		Status::Stale
	);
	assert!(leptoskit_router_codegen::write(&output, &generated).expect("write"));
	assert_eq!(
		std::fs::read_to_string(&output).expect("read"),
		generated.source
	);
}

#[test]
fn never_overwrites_a_hand_written_module() {
	let tree = Tree::new(&[("index.rs", PAGE)]);
	let generated = leptoskit_router_codegen::generate(&tree.dir()).expect("valid tree");
	let output = tree.output();
	std::fs::write(&output, "// my routes\npub mod index;\n").expect("hand-written");
	let error = leptoskit_router_codegen::write(&output, &generated).expect_err("refuses");
	assert!(matches!(error, WriteError::NotGenerated(_)), "{error:?}");
	assert_eq!(
		std::fs::read_to_string(&output).expect("read"),
		"// my routes\npub mod index;\n"
	);
}

#[test]
fn an_empty_or_missing_directory_is_reported() {
	let tree = Tree::new(&[("notes.txt", "")]);
	let error = leptoskit_router_codegen::generate(&tree.dir()).expect_err("no routes");
	assert!(error.to_string().contains("no route files"), "{error}");
	let missing = tree.project.path().join("missing");
	let error = leptoskit_router_codegen::generate(&missing).expect_err("missing");
	assert!(error.to_string().contains("does not exist"), "{error}");
}

#[test]
fn names_that_are_not_identifiers_become_valid_rust() {
	let tree = Tree::new(&[
		("index.rs", PAGE),
		("404.rs", PAGE),
		("self.rs", PAGE),
		("gen.rs", PAGE),
		("2fa/index.rs", PAGE),
		(
			"crate/[type].rs",
			"#[derive(Route)]\npub struct Kind {\n\tpub r#type: String,\n}\npub fn page() {}",
		),
	]);
	let generated = leptoskit_router_codegen::generate(&tree.dir()).expect("every name is Rust");
	syn::parse_file(&generated.source).expect("routes.rs parses");
	for module in [
		"pub mod _404;",
		"pub mod self_;",
		"pub mod gen_;",
		"pub mod _2fa {",
		"pub mod crate_ {",
		"pub mod type_;",
	] {
		assert!(
			generated.source.contains(module),
			"{module}\n{}",
			generated.source
		);
	}
	let names: Vec<_> = generated
		.routes
		.iter()
		.map(|route| route.name.as_str())
		.collect();
	assert_eq!(names, ["Index", "_2fa", "_404", "Gen", "Self_", "Kind"]);
}

#[test]
fn private_helpers_with_export_names_are_ignored() {
	let tree = Tree::new(&[(
		"index.rs",
		"fn error() {}\nfn load() {}\nfn head() {}\nfn loading() {}\nfn layout() {}\npub fn \
		 page() {}",
	)]);
	leptoskit_router_codegen::generate(&tree.dir()).expect("the helpers are the file's own");
}

#[test]
fn routes_that_share_any_shape_are_reported_once() {
	// Both match `/x` and `/x/y`, once their optional segments are expanded.
	let tree = Tree::new(&[
		(
			"[[a]]/[b].rs",
			"#[derive(Route)]\npub struct A {\n\tpub a: Option<String>,\n\tpub b: String,\n}\npub \
			 fn page() {}",
		),
		(
			"[c]/[[d]].rs",
			"#[derive(Route)]\npub struct C {\n\tpub c: String,\n\tpub d: Option<String>,\n}\npub \
			 fn page() {}",
		),
	]);
	let diagnostics = leptoskit_router_codegen::generate(&tree.dir()).expect_err("they compete");
	let lines: Vec<String> = diagnostics
		.0
		.iter()
		.map(|diagnostic| diagnostic.relative_to(&tree.dir()))
		.collect();
	assert_eq!(
		lines,
		["[c]/[[d]].rs: this route and `[[a]]/[b].rs` match the same URLs, `/:b`"]
	);
}

#[test]
fn a_route_has_at_most_eight_optional_segments() {
	let names = ["a", "b", "c", "d", "e", "f", "g", "h", "i"];
	let path = names.map(|name| format!("[[{name}]]/")).concat() + "x.rs";
	let fields = names
		.map(|name| format!("\tpub {name}: Option<u8>,\n"))
		.concat();
	let source = format!("#[derive(Route)]\npub struct Deep {{\n{fields}}}\npub fn page() {{}}");
	let tree = Tree::new(&[(path.as_str(), source.as_str())]);
	let error = leptoskit_router_codegen::generate(&tree.dir()).expect_err("too many");
	assert!(
		error
			.to_string()
			.contains("this route has 9 optional segments"),
		"{error}"
	);
}

/// The example's committed `routes.rs` must match its route files, the same
/// check `leptoskit routes --check` runs.
#[test]
fn the_file_routes_example_is_current() {
	let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/file_routes/src/routes");
	let generated = leptoskit_router_codegen::generate(&dir).expect("the example is valid");
	assert_eq!(
		leptoskit_router_codegen::status(&leptoskit_router_codegen::output_path(&dir), &generated)
			.expect("status"),
		Status::Current,
		"run `leptoskit routes` in examples/file_routes"
	);
}

#[test]
fn reports_files_it_cannot_read_or_write() {
	let tree = Tree::new(&[("index.rs", PAGE)]);
	let generated = leptoskit_router_codegen::generate(&tree.dir()).expect("valid tree");

	// A directory where the module should be cannot be read as one.
	let output = tree.output();
	std::fs::create_dir(&output).expect("a directory in the way");
	let error = leptoskit_router_codegen::status(&output, &generated).expect_err("unreadable");
	assert!(matches!(error, WriteError::Io { .. }), "{error:?}");

	let missing = tree.project.path().join("missing/routes.rs");
	let error = leptoskit_router_codegen::write(&missing, &generated).expect_err("no directory");
	assert!(matches!(error, WriteError::Io { .. }), "{error:?}");
	assert!(error.to_string().contains("could not access"), "{error}");
}

#[test]
fn a_directory_without_a_name_is_reported() {
	let error = leptoskit_router_codegen::generate(Path::new("/")).expect_err("no name");
	assert!(error.to_string().contains("needs a name"), "{error}");
}

#[cfg(unix)]
#[test]
fn unreadable_files_and_directories_are_reported() {
	use std::os::unix::fs::PermissionsExt;

	let tree = Tree::new(&[
		("index.rs", PAGE),
		("locked.rs", PAGE),
		("vault/index.rs", PAGE),
	]);
	let locked = tree.dir().join("locked.rs");
	let vault = tree.dir().join("vault");
	let lock = |path: &Path, mode: u32| {
		std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("chmod");
	};
	lock(&locked, 0o000);
	lock(&vault, 0o000);
	let result = leptoskit_router_codegen::generate(&tree.dir());
	lock(&locked, 0o644);

	lock(&vault, 0o755);
	let messages: Vec<String> = result
		.expect_err("unreadable")
		.0
		.iter()
		.map(|diagnostic| diagnostic.relative_to(&tree.dir()))
		.collect();
	assert!(
		messages
			.iter()
			.any(|message| message.starts_with("locked.rs: could not read")),
		"{messages:?}"
	);
	assert!(
		messages
			.iter()
			.any(|message| message.starts_with("vault: could not read")),
		"{messages:?}"
	);
}

#[cfg(target_os = "linux")]
#[test]
fn names_that_are_not_utf8_are_reported() {
	use std::ffi::OsStr;
	use std::os::unix::ffi::OsStrExt;

	let tree = Tree::new(&[("index.rs", PAGE)]);
	std::fs::write(tree.dir().join(OsStr::from_bytes(b"caf\xe9.rs")), PAGE).expect("latin-1 name");
	let error = leptoskit_router_codegen::generate(&tree.dir()).expect_err("not UTF-8");
	assert!(error.to_string().contains("must be UTF-8"), "{error}");
}

#[test]
fn html_shell_emits_and_compiles_with_props_and_rejects_bad_props() {
	let tree = Tree::new(&[
		("index.rs", PAGE),
		(
			"+html.rs",
			"#[component]\npub fn Html(children: Children, route: &Route, navigation: &Navigation) \
			 {}",
		),
	]);
	let generated = leptoskit_router_codegen::generate(&tree.dir()).expect("valid tree");
	assert!(generated.source.contains("pub fn html_shell("));
	assert!(generated.source.contains("pub fn render_html("));
	assert!(
		generated.source.contains("html::Html("),
		"{}",
		generated.source
	);
	assert!(
		generated
			.source
			.contains("::leptoskit_router::__private::Fragment::new().with(view)"),
		"{}",
		generated.source
	);
	assert!(generated.source.contains("&route"), "{}", generated.source);

	// Verify the emitted `html_shell` and `render_html` items compile cleanly
	// under `rustc -Dwarnings` with both props-taking and 0-arg `+html.rs`.
	for (label, html_src, stub_sig) in [
		(
			"with_props",
			"#[component]\npub fn Html(children: Children, route: &Route, navigation: &Navigation) \
			 {}",
			"#[allow(non_snake_case)] pub fn Html(_c: super::Fragment, _r: &super::Route, _n: \
			 &super::Navigation) -> super::Element { super::Element }",
		),
		(
			"zero_args",
			"pub fn html() {}",
			"pub fn html() -> super::Element { super::Element }",
		),
	] {
		let case = Tree::new(&[("index.rs", PAGE), ("+html.rs", html_src)]);
		let out = leptoskit_router_codegen::generate(&case.dir()).expect("valid tree");
		let syntax = syn::parse_file(&out.source).expect("parse generated");
		let helpers: Vec<_> = syntax
			.items
			.iter()
			.filter(|item| {
				matches!(
					item,
					syn::Item::Fn(f) if f.sig.ident == "html_shell" || f.sig.ident == "render_html"
				)
			})
			.collect();
		assert_eq!(
			helpers.len(),
			2,
			"{label}: expected html_shell + render_html"
		);
		let helpers_code = quote::quote!(#(#helpers)*).to_string();

		let dir = case.project.path().join(label);
		std::fs::create_dir(&dir).unwrap();
		let src = dir.join("lib.rs");
		std::fs::write(
			&src,
			format!(
				r"
extern crate self as leptoskit_router;
pub struct Element;
pub struct Fragment;
impl Fragment {{
    pub fn new() -> Self {{ Self }}
    pub fn with(self, _: Element) -> Self {{ self }}
}}
pub trait IntoView {{ fn into_view(self) -> Element; }}
impl IntoView for Element {{ fn into_view(self) -> Element {{ self }} }}
pub mod __private {{
    pub use super::{{Element, Fragment, IntoView}};
}}
#[derive(Clone)]
pub struct Route;
pub struct Navigation;
impl Navigation {{
    pub fn current(&self) -> Route {{ Route }}
    pub fn render(&self) -> Element {{ Element }}
}}
mod html {{
    {stub_sig}
}}
{helpers_code}
pub fn use_shell(nav: &Navigation) -> Element {{ render_html(nav) }}
"
			),
		)
		.unwrap();
		let output = std::process::Command::new("rustc")
			.args(["--edition=2024", "--crate-type=lib", "-Dwarnings"])
			.arg("--out-dir")
			.arg(&dir)
			.arg(&src)
			.output()
			.expect("rustc");
		assert!(
			output.status.success(),
			"{label} failed to compile:\n{}",
			String::from_utf8_lossy(&output.stderr)
		);
	}

	// Invalid props on `+html.rs` produce clear diagnostics.
	let bad = Tree::new(&[
		("index.rs", PAGE),
		(
			"+html.rs",
			"pub fn html(children: &Children, theme: String) {}",
		),
	]);
	let messages: Vec<String> = leptoskit_router_codegen::generate(&bad.dir())
		.expect_err("invalid +html.rs props")
		.0
		.iter()
		.map(|d| d.relative_to(&bad.dir()))
		.collect();
	assert!(
		messages
			.iter()
			.any(|m| m.contains("takes `children` by reference")),
		"{messages:?}"
	);
	assert!(
		messages
			.iter()
			.any(|m| m.contains("takes `theme`, but `+html.rs` receives only")),
		"{messages:?}"
	);
}

#[test]
fn lazy_routes_emit_render_lazy_and_render_async_and_compile() {
	let tree = Tree::new(&[
		("index.rs", "pub fn page() {}"),
		(
			"reports/[id].rs",
			"#[derive(Route, Clone, Debug, PartialEq)]\npub struct Report { pub id: u64 }\n\
			 #[lazy]\npub fn page(route: Report, navigation: Navigation) {}\n\
			 #[component]\npub fn Loading(route: &Report) {}",
		),
		("settings.rs", "pub async fn page() {}"),
	]);
	let generated = leptoskit_router_codegen::generate(&tree.dir()).expect("valid lazy tree");
	assert!(
		generated
			.source
			.contains("::leptoskit_router::__private::render_lazy("),
		"{}",
		generated.source
	);
	assert!(
		generated
			.source
			.contains("pub const fn is_lazy(&self) -> bool"),
		"{}",
		generated.source
	);
	assert!(
		generated.source.contains("pub async fn render_async("),
		"{}",
		generated.source
	);
	assert!(
		generated.source.contains("reports::id::Loading(route)"),
		"{}",
		generated.source
	);

	// Verify the generated `Render` and `Route::{is_lazy, render_async}` items
	// compile cleanly under `rustc -Dwarnings`.
	let syntax = syn::parse_file(&generated.source).expect("parse generated");
	let impls: Vec<_> = syntax
		.items
		.iter()
		.filter(|item| matches!(item, syn::Item::Impl(_)))
		.collect();
	// Routable impl + Render impl + Route { is_lazy, render_async } impl = 3;
	// extract the last two (`Render` and `impl Route`).
	assert!(impls.len() >= 2, "expected Render and Route impls");
	let lazy_impls = &impls[impls.len() - 2..];
	let code = quote::quote!(#(#lazy_impls)*).to_string();

	let dir = tree.project.path().join("compile_lazy");
	std::fs::create_dir(&dir).unwrap();
	let src = dir.join("lib.rs");
	std::fs::write(
		&src,
		format!(
			r"
extern crate self as leptoskit_router;
use std::future::Future;
pub struct Element;
#[allow(non_snake_case)]
pub fn View() -> Element {{ Element }}
pub struct Href(&'static str);
impl Href {{ pub fn as_str(&self) -> &str {{ self.0 }} }}
pub trait Routable {{ fn href(&self) -> Href; }}
pub trait Render: Routable {{ fn render(&self, navigation: &Router<Self>) -> Element where Self: Sized; }}
#[derive(Clone)]
pub struct Router<R>(std::marker::PhantomData<R>);
pub trait IntoView {{ fn into_view(self) -> Element; }}
impl IntoView for Element {{ fn into_view(self) -> Element {{ self }} }}
pub mod __private {{
    use super::*;
    pub use super::{{Element, IntoView, View}};
    pub fn on_page(_index: usize, build: impl FnOnce() -> Element) -> Element {{ build() }}
    pub fn render_lazy<R, F, Fut>(
        _nav: &Router<R>,
        _key: &str,
        fallback: impl FnOnce() -> Element,
        load: F,
    ) -> Element
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Element> + 'static,
    {{
        let _ = load;
        fallback()
    }}
}}
#[derive(Clone)]
pub struct Report {{ pub id: u64 }}
#[derive(Clone)]
pub enum Route {{
    Index,
    Settings,
    Report(Report),
}}
pub type Navigation = Router<Route>;
impl Routable for Route {{
    fn href(&self) -> Href {{
        match self {{
            Self::Index => Href('/'.to_string().leak()),
            Self::Settings => Href('/'.to_string().leak()),
            Self::Report(_) => Href('/'.to_string().leak()),
        }}
    }}
}}
mod index {{ pub fn page() -> super::Element {{ super::Element }} }}
mod settings {{ pub async fn page() -> super::Element {{ super::Element }} }}
mod reports {{
    pub mod id {{
        pub async fn page(_r: super::super::Report, _n: super::super::Navigation) -> super::super::Element {{ super::super::Element }}
        #[allow(non_snake_case)]
        pub fn Loading(_r: &super::super::Report) -> super::super::Element {{ super::super::Element }}
    }}
}}
{code}
pub async fn check(r: &Route, n: &Navigation) -> (bool, Element, Element) {{
    (r.is_lazy(), r.render(n), r.render_async(n).await)
}}
"
		),
	)
	.unwrap();
	let output = std::process::Command::new("rustc")
		.args(["--edition=2024", "--crate-type=lib", "-Dwarnings"])
		.arg("--out-dir")
		.arg(&dir)
		.arg(&src)
		.output()
		.expect("rustc");
	assert!(
		output.status.success(),
		"lazy generated routes failed to compile:\n{}",
		String::from_utf8_lossy(&output.stderr)
	);
}

#[test]
fn lazy_pages_reject_borrowed_route_and_navigation() {
	let bad = Tree::new(&[(
		"reports/[id].rs",
		"#[derive(Route, Clone, Debug, PartialEq)]\npub struct Report { pub id: u64 }\n\
		 #[lazy]\npub fn page(route: &Report, navigation: &Navigation) {}",
	)]);
	let messages: Vec<String> = leptoskit_router_codegen::generate(&bad.dir())
		.expect_err("borrowed params on lazy page")
		.0
		.iter()
		.map(|d| d.relative_to(&bad.dir()))
		.collect();
	assert!(
		messages
			.iter()
			.any(|m| m.contains("is lazy/async, so `route` must be taken by value")),
		"{messages:?}"
	);
	assert!(
		messages
			.iter()
			.any(|m| m.contains("is lazy/async, so `navigation` must be taken by value")),
		"{messages:?}"
	);
}
