//! Build-time static Tailwind stylesheet extraction for release web and browser
//! extension builds.
//!
//! When a release web or extension client uses statically discoverable Tailwind
//! utility strings, `leptoskit build` extracts all valid utility classes from
//! the client's reachable UI crates, compiles one deduplicated stylesheet into
//! `pkg/leptoskit-tailwind.css`, links it into `index.html` (and extension
//! pages), and passes `--cfg leptoskit_static_tailwind` to the `wasm32` build
//! so LLVM/LTO strips the runtime Tailwind parser, palette tables, and CSS
//! emitter from the `.wasm` binary.
//!
//! Builds that depend on runtime Tailwind parsing (`leptoskit_agent_ui`,
//! `leptoskit_auth_ui`, `.try_class(...)`, `Tailwind::parse(...)`, or
//! `.class(format!(...))`), or whose `RUSTFLAGS` override the CLI's target
//! flags, automatically fall back to the runtime stylesheet path.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::HashSet;
use std::ffi::OsString;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;

use anyhow::Context;
use anyhow::Result;
use leptoskit_config::LeptoskitConfig;
use leptoskit_config::Platform;
use leptoskit_config::ThemeConfig;
use leptoskit_native::tailwind::Tailwind;
use leptoskit_native::tailwind::Theme;
use leptoskit_native::tailwind::ThemeOverrides;
use serde::Deserialize;

/// The static utility stylesheet written inside `pkg/`.
pub const STYLESHEET: &str = "leptoskit-tailwind.css";

/// The `rustc` `--cfg` name that disables runtime Tailwind parsing and CSS
/// emission on `wasm32` web builds.
pub const CFG_NAME: &str = "leptoskit_static_tailwind";

/// The `rustc` flag pair passed via `target.wasm32-unknown-unknown.rustflags`.
pub const RUSTFLAGS: [&str; 2] = ["--cfg", CFG_NAME];

/// Dependency crates that intentionally parse dynamic Tailwind strings at
/// runtime (e.g. agent-generated documents or runtime class-override merging).
const DYNAMIC_TAILWIND_CRATES: &[&str] = &["leptoskit_agent_ui", "leptoskit_auth_ui"];

/// Patterns in non-test workspace code that indicate dynamic Tailwind parsing
/// at runtime.
const BAILOUT_PATTERNS: &[&str] = &[
	".try_class(",
	".try_add_class(",
	"Tailwind::parse(",
	"Tailwind::css(",
	"Tailwind::css_scoped(",
	".class(format!",
	".class(&format!",
	".class(format_args!",
	".add_class(format!",
	".add_class(&format!",
];

/// The decision and compiled stylesheet for one build.
#[derive(Debug, Clone, Default)]
pub struct StaticTailwindPlan {
	/// Whether `--cfg leptoskit_static_tailwind` is active for this build.
	pub enabled: bool,
	/// The compiled CSS written to `pkg/leptoskit-tailwind.css` when `enabled`.
	pub css: String,
}

impl StaticTailwindPlan {
	/// A disabled plan that keeps runtime Tailwind intact.
	#[must_use]
	pub const fn disabled() -> Self {
		Self {
			enabled: false,
			css: String::new(),
		}
	}
}

/// One source tree scanned for utility classes.
#[derive(Debug, Clone)]
pub struct SourceRoot {
	/// Directory containing `.rs` files (typically `<pkg>/src`).
	pub path: PathBuf,
	/// Workspace crates are audited for dynamic-class bailouts; external/SDK
	/// dependency crates are scanned for their literal classes only.
	pub check_bailouts: bool,
	/// Subdirectory inside `path` to skip (used to skip `leptoskit_native`'s
	/// internal Tailwind parser/test tables).
	pub skip_subdir: Option<PathBuf>,
}

/// Computes whether static Tailwind extraction can safely run for this build
/// and, when eligible, compiles the deduplicated stylesheet.
pub fn plan(
	config: &LeptoskitConfig,
	client_manifest: Option<&Path>,
	client_package: Option<&str>,
	no_default_features: bool,
	features: &[String],
	platform: Platform,
	release: bool,
) -> Result<StaticTailwindPlan> {
	if !release || !matches!(platform, Platform::Web | Platform::Extension) {
		return Ok(StaticTailwindPlan::disabled());
	}

	let (Some(client_manifest), Some(client_package)) = (client_manifest, client_package) else {
		return Ok(StaticTailwindPlan::disabled());
	};

	if !rustflags_reach_cargo(&|name| std::env::var_os(name)) {
		return Ok(StaticTailwindPlan::disabled());
	}

	let Some(roots) = resolve_ui_source_roots(
		client_manifest,
		client_package,
		no_default_features,
		features,
	)?
	else {
		return Ok(StaticTailwindPlan::disabled());
	};

	let Some(css) = extract_stylesheet_from_roots(&roots, config.theme.as_ref())? else {
		return Ok(StaticTailwindPlan::disabled());
	};

	Ok(StaticTailwindPlan { enabled: true, css })
}

/// Extracts a standalone static Tailwind stylesheet for `client_package`
/// directly from its resolved `wasm32-unknown-unknown` dependency graph.
///
/// Returns `Ok(None)` when the client depends on runtime Tailwind parsing.
pub fn extract_for_package(
	client_manifest: &Path,
	client_package: &str,
	no_default_features: bool,
	features: &[String],
	theme: Option<&ThemeConfig>,
) -> Result<Option<String>> {
	let Some(roots) = resolve_ui_source_roots(
		client_manifest,
		client_package,
		no_default_features,
		features,
	)?
	else {
		return Ok(None);
	};
	extract_stylesheet_from_roots(&roots, theme)
}

/// Whether `target.wasm32-unknown-unknown.rustflags` passed through Cargo
/// `--config` will take effect (Cargo ignores config rustflags while
/// `CARGO_ENCODED_RUSTFLAGS` or `RUSTFLAGS` is set unless the env var itself
/// includes `leptoskit_static_tailwind`).
fn rustflags_reach_cargo(variable: &dyn Fn(&str) -> Option<OsString>) -> bool {
	for name in ["CARGO_ENCODED_RUSTFLAGS", "RUSTFLAGS"] {
		if let Some(flags) = variable(name) {
			return flags.to_string_lossy().contains(CFG_NAME);
		}
	}

	true
}

/// Writes `pkg/leptoskit-tailwind.css` into `out_dir` and links it from
/// `index.html`, or removes any stale stylesheet when static Tailwind is off.
pub fn write_web(plan: &StaticTailwindPlan, out_dir: &Path) -> Result<()> {
	let pkg_dir = out_dir.join("pkg");
	let path = pkg_dir.join(STYLESHEET);

	if !plan.enabled || plan.css.is_empty() {
		if path.is_file() {
			std::fs::remove_file(&path).with_context(|| format!("remove {}", path.display()))?;
		}

		return Ok(());
	}

	std::fs::create_dir_all(&pkg_dir).with_context(|| format!("create {}", pkg_dir.display()))?;
	std::fs::write(&path, &plan.css).with_context(|| format!("write {}", path.display()))?;

	let index = out_dir.join("index.html");

	if index.is_file() {
		let html =
			std::fs::read_to_string(&index).with_context(|| format!("read {}", index.display()))?;
		let linked = link_stylesheet(&html);

		if linked != html {
			std::fs::write(&index, linked).with_context(|| format!("write {}", index.display()))?;
		}
	}

	Ok(())
}

/// `html` with `pkg/leptoskit-tailwind.css` linked before `</head>`. Idempotent.
#[must_use]
pub fn link_stylesheet(html: &str) -> String {
	let lower = html.to_ascii_lowercase();
	let Some(head_end) = lower.find("</head>") else {
		return html.to_owned();
	};

	let prefix = if lower.contains("<base ") {
		""
	} else if html.contains("./pkg/") {
		"./"
	} else {
		"/"
	};

	let href = format!("{prefix}pkg/{STYLESHEET}");
	let link = format!("<link rel=\"stylesheet\" href=\"{href}\" />");

	if html.contains(&href) {
		return html.to_owned();
	}

	format!("{}{link}{}", &html[..head_end], &html[head_end..])
}

/// Extracts and compiles all valid Tailwind utility classes from `roots`.
///
/// Returns `Ok(None)` if any workspace root contains a dynamic-class bailout.
pub fn extract_stylesheet_from_roots(
	roots: &[SourceRoot],
	theme: Option<&ThemeConfig>,
) -> Result<Option<String>> {
	let mut candidates = HashSet::new();

	for root in roots {
		if !root.path.is_dir() {
			continue;
		}

		for entry in walkdir::WalkDir::new(&root.path) {
			let entry = entry?;
			let path = entry.path();

			if let Some(skip) = &root.skip_subdir
				&& path.starts_with(skip)
			{
				continue;
			}

			if !entry.file_type().is_file()
				|| path.extension().and_then(|ext| ext.to_str()) != Some("rs")
			{
				continue;
			}
			let source = std::fs::read_to_string(path)
				.with_context(|| format!("read {}", path.display()))?;
			let scan = scan_rust_source(&source, root.check_bailouts);

			if scan.bailed_out {
				return Ok(None);
			}

			candidates.extend(scan.candidates);
		}
	}

	let css = compile_candidates(&candidates, theme)?;
	Ok(Some(css))
}

/// Validates `candidates` with `Tailwind::parse` under `theme`'s tokens and
/// compiles one precedence-ordered stylesheet.
fn compile_candidates(candidates: &HashSet<String>, theme: Option<&ThemeConfig>) -> Result<String> {
	let overrides = theme.map(theme_overrides).unwrap_or_default();

	Theme::with_scope(overrides, || {
		let mut valid = BTreeSet::new();
		for token in candidates {
			if Tailwind::parse(token).is_ok() {
				valid.insert(token.as_str());
			}
		}

		if valid.is_empty() {
			return Ok(String::new());
		}

		let joined = valid.into_iter().collect::<Vec<_>>().join(" ");
		let parsed = Tailwind::parse(&joined)
			.map_err(|err| anyhow::anyhow!("static tailwind compilation failed: {err}"))?;
		Ok(parsed.css())
	})
}

fn theme_overrides(theme: &ThemeConfig) -> ThemeOverrides {
	let mut vars = BTreeMap::new();

	for (key, value) in &theme.colors {
		vars.insert(
			format!("--{}", ThemeConfig::property_name(key)),
			value.trim().to_owned(),
		);
	}

	for (key, value) in &theme.lengths {
		vars.insert(
			format!("--{}", ThemeConfig::property_name(key)),
			value.trim().to_owned(),
		);
	}

	ThemeOverrides::from_css_vars(&vars)
}

#[derive(Deserialize)]
struct FullMetadata {
	packages: Vec<FullPackage>,
	workspace_members: Vec<String>,
}

#[derive(Deserialize)]
struct FullPackage {
	id: String,
	name: String,
	version: String,
	manifest_path: PathBuf,
	dependencies: Vec<FullDep>,
}

#[derive(Deserialize)]
struct FullDep {
	name: String,
}

fn resolve_ui_source_roots(
	client_manifest: &Path,
	client_package: &str,
	no_default_features: bool,
	features: &[String],
) -> Result<Option<Vec<SourceRoot>>> {
	if !client_manifest.is_file() {
		return Ok(None);
	}

	let Some(active_packages) = active_wasm_packages(
		client_manifest,
		client_package,
		no_default_features,
		features,
	)?
	else {
		return Ok(None);
	};

	if active_packages
		.iter()
		.any(|(name, _)| DYNAMIC_TAILWIND_CRATES.contains(&name.as_str()))
	{
		return Ok(None);
	}

	let mut meta_cmd = Command::new("cargo");
	meta_cmd
		.args([
			"metadata",
			"--format-version",
			"1",
			"--filter-platform",
			"wasm32-unknown-unknown",
			"--manifest-path",
		])
		.arg(client_manifest);

	if let Some(dir) = client_manifest.parent() {
		meta_cmd.current_dir(dir);
	}

	let output = meta_cmd
		.output()
		.context("could not run cargo metadata for static tailwind")?;

	if !output.status.success() {
		return Ok(None);
	}

	let metadata: FullMetadata = serde_json::from_slice(&output.stdout)
		.context("could not parse cargo metadata for static tailwind")?;
	let workspace_ids: HashSet<&str> = metadata
		.workspace_members
		.iter()
		.map(String::as_str)
		.collect();

	let mut seen_paths = HashSet::new();
	let mut roots = Vec::new();

	for pkg in &metadata.packages {
		if !active_packages.contains(&(pkg.name.clone(), pkg.version.clone())) {
			continue;
		}

		let is_workspace = workspace_ids.contains(pkg.id.as_str());
		let is_ui_dep = pkg.name == "leptoskit_native"
			|| pkg
				.dependencies
				.iter()
				.any(|dep| dep.name == "leptoskit" || dep.name == "leptoskit_native");

		if (is_workspace || is_ui_dep)
			&& let Some(dir) = pkg.manifest_path.parent()
		{
			let src = dir.join("src");

			if src.is_dir() && seen_paths.insert(src.clone()) {
				let skip_subdir = (pkg.name == "leptoskit_native").then(|| src.join("tailwind"));
				roots.push(SourceRoot {
					path: src,
					check_bailouts: checks_bailouts(&pkg.name, client_package, is_workspace),
					skip_subdir,
				});
			}
		}
	}

	Ok(Some(roots))
}

/// Whether a dynamic class in `package` keeps runtime Tailwind in the build.
///
/// The framework's own crates parse classes as part of their job, so a
/// `leptoskit_*` dependency doesn't count. The client itself always does: an app
/// can carry that prefix too, as `leptoskit_devtools_ui` does, and its dynamic
/// classes would otherwise vanish from release builds.
fn checks_bailouts(package: &str, client_package: &str, is_workspace: bool) -> bool {
	let is_sdk_crate = package == "leptoskit" || package.starts_with("leptoskit_");
	package == client_package || (is_workspace && !is_sdk_crate)
}

/// Returns the exact `(name, version)` pairs compiled into `client_package` on
/// `wasm32-unknown-unknown` with `features`, without unifying unrelated
/// workspace members or pulling in `dev`/`build` dependencies.
fn active_wasm_packages(
	client_manifest: &Path,
	client_package: &str,
	no_default_features: bool,
	features: &[String],
) -> Result<Option<HashSet<(String, String)>>> {
	let mut command = Command::new("cargo");
	command
		.args(["tree", "--manifest-path"])
		.arg(client_manifest)
		.args([
			"-p",
			client_package,
			"--target",
			"wasm32-unknown-unknown",
			"--edges",
			"normal",
			"--prefix",
			"none",
			"--format",
			"{p}",
		]);

	if no_default_features {
		command.arg("--no-default-features");
	}

	if !features.is_empty() {
		command.arg("--features").arg(features.join(","));
	}

	if let Some(dir) = client_manifest.parent() {
		command.current_dir(dir);
	}

	let output = command
		.output()
		.context("could not run cargo tree for static tailwind")?;

	if !output.status.success() {
		return Ok(None);
	}

	let stdout = String::from_utf8_lossy(&output.stdout);
	let mut packages = HashSet::new();

	for line in stdout.lines() {
		let mut parts = line.split_ascii_whitespace();

		if let (Some(name), Some(version)) = (parts.next(), parts.next())
			&& let Some(version) = version.strip_prefix('v')
		{
			packages.insert((name.to_owned(), version.to_owned()));
		}
	}

	if packages.is_empty() {
		return Ok(None);
	}

	Ok(Some(packages))
}

struct ScanResult {
	candidates: Vec<String>,
	bailed_out: bool,
}

/// Lexes a Rust source file to collect candidate utility tokens from string
/// literals while skipping comments, character literals, and `#[cfg(test)]`
/// modules/functions.
fn scan_rust_source(source: &str, check_bailouts: bool) -> ScanResult {
	let bytes = source.as_bytes();
	let len = bytes.len();
	let mut i = 0;
	let mut candidates = Vec::new();
	let mut code_buf = if check_bailouts {
		String::with_capacity(source.len() / 2)
	} else {
		String::new()
	};

	while i < len {
		// Line comment `//...`
		if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'/') {
			i += 2;

			while i < len && bytes[i] != b'\n' {
				i += 1;
			}

			continue;
		}

		// Nested block comment `/* ... */`
		if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
			i = skip_block_comment(bytes, i + 2);
			continue;
		}

		// Skip `#[cfg(test)]` or `#[cfg(all(test, ...))]` annotated items.
		if bytes[i] == b'#'
			&& bytes.get(i + 1) == Some(&b'[')
			&& let Some(after) = skip_cfg_test_item(source, i)
		{
			i = after;
			continue;
		}

		// Raw byte string `br"..."` / `br#"..."#` (skip without extracting).
		if bytes[i] == b'b'
			&& bytes.get(i + 1) == Some(&b'r')
			&& let Some((_, next)) = parse_raw_string(source, i + 1)
		{
			i = next;
			continue;
		}

		// Byte string `b"..."` (skip without extracting).
		if bytes[i] == b'b'
			&& bytes.get(i + 1) == Some(&b'"')
			&& let Some((_, next)) = parse_normal_string(source, i + 1)
		{
			i = next;
			continue;
		}

		// Raw string `r"..."` / `r#"..."#` (only when `r` is not part of an identifier).
		if bytes[i] == b'r'
			&& (i == 0 || !is_ident_continue(bytes[i - 1]))
			&& let Some((lit, next)) = parse_raw_string(source, i)
		{
			collect_tokens(&lit, &mut candidates);
			i = next;
			continue;
		}

		// Normal string `"..."`
		if bytes[i] == b'"'
			&& let Some((lit, next)) = parse_normal_string(source, i)
		{
			collect_tokens(&lit, &mut candidates);
			i = next;
			continue;
		}

		// Char literal `'x'` / `'\''` (distinct from lifetime `'a`)
		if bytes[i] == b'\''
			&& let Some(next) = skip_char_literal(bytes, i)
		{
			i = next;
			continue;
		}

		if check_bailouts {
			let ch = source[i..].chars().next().unwrap_or(' ');

			if !ch.is_ascii_whitespace() {
				code_buf.push(ch);
			}

			i += ch.len_utf8();
		} else {
			i += 1;
		}
	}

	let bailed_out = check_bailouts && BAILOUT_PATTERNS.iter().any(|pat| code_buf.contains(pat));
	ScanResult {
		candidates,
		bailed_out,
	}
}

fn is_ident_continue(b: u8) -> bool {
	b.is_ascii_alphanumeric() || b == b'_'
}

fn skip_block_comment(bytes: &[u8], mut i: usize) -> usize {
	let mut depth = 1_usize;

	while i < bytes.len() && depth > 0 {
		if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
			depth += 1;
			i += 2;
		} else if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
			depth -= 1;
			i += 2;
		} else {
			i += 1;
		}
	}

	i
}

fn skip_char_literal(bytes: &[u8], start: usize) -> Option<usize> {
	let next = *bytes.get(start + 1)?;

	if next == b'\\' {
		let mut i = start + 3;

		while i < bytes.len() && i <= start + 12 {
			if bytes[i] == b'\'' {
				return Some(i + 1);
			}

			if bytes[i] == b'\n' {
				return None;
			}

			i += 1;
		}

		None
	} else {
		// Single UTF-8 char followed by `'`.
		let mut i = start + 1;

		while i < bytes.len() && i <= start + 5 {
			if bytes[i] == b'\'' {
				return Some(i + 1);
			}

			if bytes[i] == b'\n' {
				return None;
			}

			i += 1;
		}

		None
	}
}

fn parse_raw_string(source: &str, r_pos: usize) -> Option<(String, usize)> {
	let bytes = source.as_bytes();
	let mut i = r_pos + 1;
	let mut hashes = 0_usize;

	while bytes.get(i) == Some(&b'#') {
		hashes += 1;
		i += 1;
	}

	if bytes.get(i) != Some(&b'"') {
		return None;
	}

	let content_start = i + 1;
	i = content_start;

	while i < bytes.len() {
		if bytes[i] == b'"' {
			let mut matched = 0;

			while matched < hashes && bytes.get(i + 1 + matched) == Some(&b'#') {
				matched += 1;
			}

			if matched == hashes {
				return Some((source[content_start..i].to_owned(), i + 1 + hashes));
			}
		}

		i += 1;
	}

	None
}

fn parse_normal_string(source: &str, quote_pos: usize) -> Option<(String, usize)> {
	let bytes = source.as_bytes();
	let mut i = quote_pos + 1;
	let mut out = String::new();
	let mut chunk = i;

	while i < bytes.len() {
		match bytes[i] {
			b'"' => {
				out.push_str(&source[chunk..i]);
				return Some((out, i + 1));
			}
			b'\\' => {
				out.push_str(&source[chunk..i]);
				i += 1;
				if i >= bytes.len() {
					return None;
				}
				match bytes[i] {
					b'n' => {
						out.push('\n');
						i += 1;
					}
					b'r' => {
						out.push('\r');
						i += 1;
					}
					b't' => {
						out.push('\t');
						i += 1;
					}
					b'\\' => {
						out.push('\\');
						i += 1;
					}
					b'"' => {
						out.push('"');
						i += 1;
					}
					b'\'' => {
						out.push('\'');
						i += 1;
					}
					b'0' => {
						out.push('\0');
						i += 1;
					}
					b'\n' | b'\r' => {
						while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\r' | b'\n') {
							i += 1;
						}
					}
					_ => {
						i += 1;
					}
				}

				chunk = i;
			}
			_ => i += 1,
		}
	}

	None
}

/// If `hash_pos` begins a `#[cfg(test)]` or `#[cfg(all(test, ...))]` attribute
/// on a braced item (`mod`, `fn`, etc.) or external module declaration (`mod tests;`),
/// returns the index immediately after that item.
fn skip_cfg_test_item(source: &str, hash_pos: usize) -> Option<usize> {
	let bytes = source.as_bytes();
	let mut i = hash_pos + 2;
	let mut bracket_depth = 1_usize;
	let attr_start = i;

	while i < bytes.len() && bracket_depth > 0 {
		match bytes[i] {
			b'[' => bracket_depth += 1,
			b']' => bracket_depth -= 1,
			_ => {}
		}

		i += 1;
	}

	if bracket_depth != 0 {
		return None;
	}

	let attr: String = source[attr_start..i - 1]
		.chars()
		.filter(|ch| !ch.is_ascii_whitespace())
		.collect();
	let is_cfg_test = attr == "cfg(test)"
		|| attr.starts_with("cfg(all(test,")
		|| attr.contains(",test)")
		|| attr.contains(",test,");

	if !is_cfg_test {
		return None;
	}

	// Skip whitespace, comments, and stacked attributes before the item's `{` or `;`.
	while i < bytes.len() {
		if bytes[i].is_ascii_whitespace() {
			i += 1;
		} else if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'/') {
			i += 2;

			while i < bytes.len() && bytes[i] != b'\n' {
				i += 1;
			}
		} else if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
			i = skip_block_comment(bytes, i + 2);
		} else if bytes[i] == b'#' && bytes.get(i + 1) == Some(&b'[') {
			i += 2;
			let mut depth = 1_usize;

			while i < bytes.len() && depth > 0 {
				match bytes[i] {
					b'[' => depth += 1,
					b']' => depth -= 1,
					_ => {}
				}

				i += 1;
			}
		} else if bytes[i] == b';' {
			return Some(i + 1);
		} else if bytes[i] == b'{' {
			return Some(skip_braced_block(source, i));
		} else {
			i += 1;
		}
	}

	None
}

fn skip_braced_block(source: &str, open_brace: usize) -> usize {
	let bytes = source.as_bytes();
	let mut i = open_brace + 1;
	let mut depth = 1_usize;

	while i < bytes.len() && depth > 0 {
		if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'/') {
			i += 2;

			while i < bytes.len() && bytes[i] != b'\n' {
				i += 1;
			}

			continue;
		}

		if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
			i = skip_block_comment(bytes, i + 2);
			continue;
		}

		if bytes[i] == b'"'
			&& let Some((_, next)) = parse_normal_string(source, i)
		{
			i = next;
			continue;
		}

		if bytes[i] == b'r'
			&& (i == 0 || !is_ident_continue(bytes[i - 1]))
			&& let Some((_, next)) = parse_raw_string(source, i)
		{
			i = next;
			continue;
		}

		if bytes[i] == b'\''
			&& let Some(next) = skip_char_literal(bytes, i)
		{
			i = next;
			continue;
		}

		match bytes[i] {
			b'{' => depth += 1,
			b'}' => depth -= 1,
			_ => {}
		}

		i += 1;
	}

	i
}

fn collect_tokens(literal: &str, out: &mut Vec<String>) {
	for token in literal.split_ascii_whitespace() {
		if is_plausible_tailwind_token(token) {
			out.push(token.to_owned());
		}
	}
}

fn is_plausible_tailwind_token(token: &str) -> bool {
	if token.is_empty() || token.len() > 80 {
		return false;
	}

	let first = token.as_bytes()[0];

	if !(first.is_ascii_lowercase() || first == b'-' || first == b'!' || first == b'[') {
		return false;
	}

	token.bytes().all(|b| {
		b.is_ascii_alphanumeric()
			|| matches!(
				b,
				b'-' | b'_'
					| b':' | b'/' | b'['
					| b']' | b'(' | b')'
					| b'#' | b'%' | b'.'
					| b',' | b'!' | b'+'
			)
	})
}

#[cfg(test)]
mod tests {
	use std::collections::BTreeMap;
	use std::collections::HashSet;
	use std::ffi::OsString;

	use leptoskit_config::ThemeConfig;

	use super::*;

	#[test]
	fn scans_literals_skips_comments_chars_and_cfg_test() {
		let source = r##"
			// hover:bg-pink-500 .try_class("ignored")
			/* nested /* bg-amber-300 */ .class(format!("ignored")) */
			const CARD: &str = "p-4 px-2 bg-[#123456] dark:text-white \
				md:flex-row";
			const RAW: &str = r#"hover:bg-slate-100 !items-center"#;
			const QUOTE: char = '"';
			#[cfg(test)]
			mod tests {
				fn helper() {
					let _ = "bg-fuchsia-900";
					let _ = el.try_class("dynamic");
				}
			}
		"##;

		let scan = scan_rust_source(source, true);
		assert!(!scan.bailed_out);
		let set: HashSet<String> = scan.candidates.into_iter().collect();
		assert!(set.contains("p-4"));
		assert!(set.contains("px-2"));
		assert!(set.contains("bg-[#123456]"));
		assert!(set.contains("dark:text-white"));
		assert!(set.contains("md:flex-row"));

		assert!(set.contains("hover:bg-slate-100"));
		assert!(set.contains("!items-center"));
		assert!(!set.contains("hover:bg-pink-500"));
		assert!(!set.contains("bg-amber-300"));
		assert!(!set.contains("bg-fuchsia-900"));
	}

	#[test]
	fn detects_dynamic_class_bailouts_in_workspace_code() {
		for sample in [
			r"fn a(e: Element, s: &str) { e.try_class(s); }",
			r"fn b(s: &str) { let _ = Tailwind::parse(s); }",
			r#"fn c(e: Element, n: usize) { e.class(format!("gap-{n}")); }"#,
			r#"fn d(e: Element, n: usize) { e.class(&format!("p-{n}")); }"#,
		] {
			let scan = scan_rust_source(sample, true);
			assert!(scan.bailed_out, "expected bailout for `{sample}`");
			let dep_scan = scan_rust_source(sample, false);
			assert!(!dep_scan.bailed_out);
		}
	}

	#[test]
	fn the_client_is_checked_for_dynamic_classes_whatever_its_name() {
		assert!(checks_bailouts("shop_app", "shop_app", true));
		assert!(checks_bailouts("shop_ui", "shop_app", true));
		assert!(checks_bailouts(
			"leptoskit_devtools_ui",
			"leptoskit_devtools_ui",
			true
		));

		assert!(!checks_bailouts("leptoskit_native", "shop_app", true));
		assert!(!checks_bailouts("leptoskit", "leptoskit_devtools_ui", true));
		assert!(!checks_bailouts("some_dependency", "shop_app", false));
	}

	#[test]
	fn compiles_precedence_and_custom_theme_tokens() {
		let candidates: HashSet<String> = [
			"px-2",
			"p-4",
			"bg-brand",
			"p-[var(--gutter)]",
			"not-a-real-tailwind-word",
			"dark:bg-slate-900",
		]
		.into_iter()
		.map(String::from)
		.collect();

		let theme = ThemeConfig {
			colors: BTreeMap::from([(String::from("brand"), String::from("#2563eb"))]),
			lengths: BTreeMap::from([(String::from("gutter"), String::from("12px"))]),
			..ThemeConfig::default()
		};

		let css = compile_candidates(&candidates, Some(&theme)).unwrap();
		let p4 = css.find(".p-4{").expect("p-4 emitted");
		let px2 = css.find(".px-2{").expect("px-2 emitted");
		assert!(p4 < px2, "shorthand p-4 must precede px-2: {css}");
		assert!(css.contains(".bg-brand{"), "{css}");
		assert!(css.contains("padding-top:var(--gutter);"), "{css}");
		assert!(css.contains("prefers-color-scheme:dark"), "{css}");
		assert!(!css.contains("not-a-real-tailwind-word"), "{css}");
	}

	#[test]
	fn rustflags_env_guard_matches_cargo_precedence() {
		assert!(rustflags_reach_cargo(&|_| None));
		assert!(!rustflags_reach_cargo(&|name| {
			(name == "RUSTFLAGS").then(|| OsString::from("-C target-cpu=native"))
		}));
		assert!(rustflags_reach_cargo(&|name| {
			(name == "RUSTFLAGS").then(|| OsString::from("--cfg leptoskit_static_tailwind"))
		}));
	}

	#[test]
	fn link_stylesheet_respects_prefix_and_is_idempotent() {
		let rel = "<html><head><script src=\"./pkg/app.js\"></script></head></html>";
		let linked = link_stylesheet(rel);
		assert!(
			linked.contains(r#"<link rel="stylesheet" href="./pkg/leptoskit-tailwind.css" />"#)
		);
		assert_eq!(link_stylesheet(&linked), linked);

		let abs = "<html><head><script src=\"/pkg/app.js\"></script></head></html>";
		assert!(
			link_stylesheet(abs)
				.contains(r#"<link rel="stylesheet" href="/pkg/leptoskit-tailwind.css" />"#)
		);

		let base = "<html><head><base href=\"/app/\"></head></html>";
		assert!(
			link_stylesheet(base)
				.contains(r#"<link rel="stylesheet" href="pkg/leptoskit-tailwind.css" />"#)
		);
	}
}
