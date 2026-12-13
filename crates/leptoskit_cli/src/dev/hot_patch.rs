//! Subsecond `.class("...")` literal hot-patching for `leptoskit dev`.
//!
//! When a developer edits only string literals inside `.class("...")` calls in
//! Rust UI sources, we verify structurally with `syn` that nothing outside
//! those literals changed, compile the updated Tailwind classes with
//! `leptoskit_native::Tailwind::parse`, and immediately write
//! `<out_dir>/_leptoskit/hot-patch.css` and `hot-patch.json` in a few
//! milliseconds while the incremental Cargo rebuild syncs the compiled binary.

use std::collections::BTreeMap;
use std::path::Path;
use std::path::PathBuf;

use anyhow::Context;
use anyhow::Result;
use leptoskit_native::Tailwind;
use serde::Serialize;
use syn::Expr;
use syn::ExprLit;
use syn::ExprMethodCall;
use syn::Lit;
use syn::visit::Visit;

/// Subdirectory under `<out_dir>` where hot-patch artifacts are written.
pub const HOT_PATCH_DIR: &str = "_leptoskit";
/// Generated Tailwind override stylesheet written during a `.class(...)` edit.
pub const HOT_PATCH_CSS: &str = "hot-patch.css";
/// Machine-readable class replacement manifest beside [`HOT_PATCH_CSS`].
pub const HOT_PATCH_MANIFEST: &str = "hot-patch.json";

/// One replaced `.class("...")` literal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ClassReplacement {
	/// Previous class string literal.
	pub from: String,
	/// Updated class string literal.
	pub to: String,
}

/// Output of a successful literal-only hot patch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotPatch {
	/// Monotonic patch version written to the manifest.
	pub version: u64,
	/// Every changed `.class("...")` literal pair.
	pub replacements: Vec<ClassReplacement>,
	/// Compiled Tailwind CSS rules for all updated class strings.
	pub css: String,
}

/// Result of inspecting a set of edited files for literal-only style patching.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HotPatchOutcome {
	/// Only `.class("...")` string literals changed; CSS + manifest were written.
	Patched(HotPatch),
	/// Edited `.rs` files were identical to their previous snapshots.
	Unchanged,
	/// Structural Rust changes (or non-`.rs` / unparseable edits) require a full compile.
	NeedsFullRebuild,
}

#[derive(Debug, Serialize)]
struct PatchManifest<'a> {
	version: u64,
	patches: &'a [ClassReplacement],
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ClassLiteral {
	start: usize,
	end: usize,
	value: String,
}

struct ClassVisitor<'a> {
	source: &'a str,
	line_starts: Vec<usize>,
	literals: Vec<ClassLiteral>,
	unsupported: bool,
}

impl<'a> ClassVisitor<'a> {
	fn new(source: &'a str) -> Self {
		let mut line_starts = vec![0];

		for (index, byte) in source.bytes().enumerate() {
			if byte == b'\n' {
				line_starts.push(index + 1);
			}
		}

		Self {
			source,
			line_starts,
			literals: Vec::new(),
			unsupported: false,
		}
	}

	fn byte_offset(&self, loc: proc_macro2::LineColumn) -> Option<usize> {
		let line_index = loc.line.checked_sub(1)?;
		let line_start = *self.line_starts.get(line_index)?;
		let line_slice = &self.source[line_start..];
		let mut offset = line_start;

		for (col, ch) in line_slice.chars().enumerate() {
			if col == loc.column {
				return Some(offset);
			}

			offset += ch.len_utf8();
		}

		if line_slice.chars().count() == loc.column {
			Some(offset)
		} else {
			None
		}
	}
}

impl<'ast> Visit<'ast> for ClassVisitor<'_> {
	fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
		if call.method == "class"
			&& call.args.len() == 1
			&& let Some(Expr::Lit(ExprLit {
				lit: Lit::Str(lit), ..
			})) = call.args.first()
		{
			let span = lit.span();

			if let (Some(start), Some(end)) =
				(self.byte_offset(span.start()), self.byte_offset(span.end()))
				&& start < end
				&& end <= self.source.len()
			{
				self.literals.push(ClassLiteral {
					start,
					end,
					value: lit.value(),
				});
			} else {
				self.unsupported = true;
			}
		}

		syn::visit::visit_expr_method_call(self, call);
	}
}

/// Extracts all `.class("...")` literal replacements if and only if `old_source`
/// and `new_source` are structurally identical outside those string literals.
#[must_use]
pub fn diff_class_literals(old_source: &str, new_source: &str) -> Option<Vec<ClassReplacement>> {
	let old_file = syn::parse_file(old_source).ok()?;
	let new_file = syn::parse_file(new_source).ok()?;

	let mut old_visitor = ClassVisitor::new(old_source);
	old_visitor.visit_file(&old_file);
	let mut new_visitor = ClassVisitor::new(new_source);
	new_visitor.visit_file(&new_file);

	if old_visitor.unsupported
		|| new_visitor.unsupported
		|| old_visitor.literals.len() != new_visitor.literals.len()
	{
		return None;
	}

	old_visitor.literals.sort_by_key(|lit| lit.start);
	new_visitor.literals.sort_by_key(|lit| lit.start);

	let old_skeleton = strip_literals(old_source, &old_visitor.literals)?;
	let new_skeleton = strip_literals(new_source, &new_visitor.literals)?;

	if old_skeleton != new_skeleton {
		return None;
	}

	let replacements = old_visitor
		.literals
		.into_iter()
		.zip(new_visitor.literals)
		.filter(|(old_lit, new_lit)| old_lit.value != new_lit.value)
		.map(|(old_lit, new_lit)| ClassReplacement {
			from: old_lit.value,
			to: new_lit.value,
		})
		.collect();

	Some(replacements)
}

fn strip_literals(source: &str, literals: &[ClassLiteral]) -> Option<String> {
	let mut out = String::with_capacity(source.len());
	let mut cursor = 0;

	for lit in literals {
		if lit.start < cursor || lit.end > source.len() {
			return None;
		}

		out.push_str(&source[cursor..lit.start]);
		out.push_str("\"__LK_CLASS__\"");
		cursor = lit.end;
	}

	out.push_str(&source[cursor..]);
	Some(out)
}

/// Compiles CSS for all replacement `.class("...")` values via
/// [`leptoskit_native::Tailwind::parse`]. Returns `None` if any class token is
/// not valid Tailwind (so the normal compiler/runtime path reports it).
#[must_use]
pub fn compile_patch_css(replacements: &[ClassReplacement]) -> Option<String> {
	let mut css = String::new();

	for replacement in replacements {
		let trimmed = replacement.to.trim();

		if trimmed.is_empty() {
			continue;
		}

		let parsed = Tailwind::parse(trimmed).ok()?;
		let rendered = parsed.css();

		if !rendered.is_empty() {
			if !css.is_empty() {
				css.push('\n');
			}

			css.push_str(&rendered);
		}
	}

	Some(css)
}

/// Captures initial snapshots of `.rs` files under `roots` so the very first
/// `.class("...")` edit can be hot-patched immediately.
pub fn seed_snapshots(roots: &[PathBuf]) -> BTreeMap<PathBuf, String> {
	let mut snapshots = BTreeMap::new();

	for root in roots {
		if !root.is_dir() {
			continue;
		}

		for entry in walkdir::WalkDir::new(root)
			.into_iter()
			.filter_map(Result::ok)
		{
			let path = entry.path();

			if entry.file_type().is_file()
				&& path.extension().and_then(|ext| ext.to_str()) == Some("rs")
				&& let Ok(contents) = std::fs::read_to_string(path)
			{
				let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
				snapshots.insert(canonical, contents);
			}
		}
	}

	snapshots
}

/// Checks whether all edited `paths` are `.rs` files whose only edits are
/// `.class("...")` string literals, updating `snapshots` along the way. When
/// eligible, writes `<out_dir>/_leptoskit/hot-patch.css` and `hot-patch.json`.
///
/// # Errors
///
/// Returns an error if writing the hot-patch files into `out_dir` fails.
pub fn try_patch_files(
	paths: &[PathBuf],
	snapshots: &mut BTreeMap<PathBuf, String>,
	out_dir: &Path,
	version: &mut u64,
) -> Result<HotPatchOutcome> {
	if paths.is_empty()
		|| !paths
			.iter()
			.all(|path| path.extension().and_then(|ext| ext.to_str()) == Some("rs"))
	{
		return Ok(HotPatchOutcome::NeedsFullRebuild);
	}

	let mut unique_paths = Vec::new();

	for path in paths {
		let key = path.canonicalize().unwrap_or_else(|_| path.clone());

		if !unique_paths.contains(&key) {
			unique_paths.push(key);
		}
	}

	let mut all_replacements = Vec::new();
	let mut eligible = true;

	for path in &unique_paths {
		let Ok(new_source) = std::fs::read_to_string(path) else {
			eligible = false;
			continue;
		};
		let previous = snapshots.insert(path.clone(), new_source.clone());

		if !eligible {
			continue;
		}

		let Some(old_source) = previous else {
			eligible = false;

			continue;
		};

		if old_source == new_source {
			continue;
		}

		match diff_class_literals(&old_source, &new_source) {
			Some(replacements) => all_replacements.extend(replacements),
			None => eligible = false,
		}
	}

	if !eligible {
		return Ok(HotPatchOutcome::NeedsFullRebuild);
	}

	if all_replacements.is_empty() {
		return Ok(HotPatchOutcome::Unchanged);
	}

	let Some(css) = compile_patch_css(&all_replacements) else {
		return Ok(HotPatchOutcome::NeedsFullRebuild);
	};

	*version = version.saturating_add(1);
	let patch = HotPatch {
		version: *version,
		replacements: all_replacements,
		css,
	};
	write_patch(out_dir, &patch)?;
	Ok(HotPatchOutcome::Patched(patch))
}

fn write_patch(out_dir: &Path, patch: &HotPatch) -> Result<()> {
	let dir = out_dir.join(HOT_PATCH_DIR);
	std::fs::create_dir_all(&dir).with_context(|| format!("could not create {}", dir.display()))?;
	let css_path = dir.join(HOT_PATCH_CSS);
	std::fs::write(&css_path, &patch.css)
		.with_context(|| format!("could not write {}", css_path.display()))?;
	let manifest = PatchManifest {
		version: patch.version,
		patches: &patch.replacements,
	};
	let json = serde_json::to_string_pretty(&manifest)
		.context("could not serialize hot-patch manifest")?;
	let manifest_path = dir.join(HOT_PATCH_MANIFEST);
	std::fs::write(&manifest_path, json)
		.with_context(|| format!("could not write {}", manifest_path.display()))?;

	Ok(())
}

/// Removes stale hot-patch artifacts once a full compiled rebuild catches up.
pub fn clear_patch(out_dir: &Path) {
	let dir = out_dir.join(HOT_PATCH_DIR);
	let _ = std::fs::remove_file(dir.join(HOT_PATCH_CSS));
	let _ = std::fs::remove_file(dir.join(HOT_PATCH_MANIFEST));
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn detects_single_and_multiple_class_literal_edits_with_unicode() {
		let old = r#"
			fn card() {
				// Café — styled card
				let _ = View()
					.class("p-4 bg-white rounded-lg")
					.child(Text("Hello").class("text-sm text-gray-600"));
			}
		"#;
		let new = r#"
			fn card() {
				// Café — styled card
				let _ = View()
					.class("p-6 bg-slate-900 rounded-xl")
					.child(Text("Hello").class("text-base text-white"));
			}
		"#;

		let replacements = diff_class_literals(old, new).expect("literal-only edit");
		assert_eq!(
			replacements,
			vec![
				ClassReplacement {
					from: "p-4 bg-white rounded-lg".to_owned(),
					to: "p-6 bg-slate-900 rounded-xl".to_owned(),
				},
				ClassReplacement {
					from: "text-sm text-gray-600".to_owned(),
					to: "text-base text-white".to_owned(),
				},
			]
		);

		let css = compile_patch_css(&replacements).expect("valid Tailwind CSS");
		assert!(css.contains("padding"), "{css}");
		assert!(css.contains("border-radius"), "{css}");
	}

	#[test]
	fn rejects_structural_text_or_dynamic_edits() {
		let old = r#"
			fn card() {
				let _ = View().class("p-4").child(Text("Hello"));
			}
		"#;
		let changed_text = r#"
			fn card() {
				let _ = View().class("p-6").child(Text("World"));
			}
		"#;
		assert!(diff_class_literals(old, changed_text).is_none());

		let added_child = r#"
			fn card() {
				let _ = View().class("p-6").child(Text("Hello")).child(Text("New"));
			}
		"#;
		assert!(diff_class_literals(old, added_child).is_none());

		let dynamic_class = r#"
			fn card() {
				let _ = View().class(my_classes()).child(Text("Hello"));
			}
		"#;
		assert!(diff_class_literals(old, dynamic_class).is_none());
	}

	#[test]
	fn rejects_invalid_tailwind_classes_and_writes_patch_files_on_valid_edit() {
		let dir = tempfile::tempdir().expect("tempdir");
		let src_dir = dir.path().join("src");
		let out_dir = dir.path().join("dist");
		std::fs::create_dir_all(&src_dir).expect("src dir");
		std::fs::create_dir_all(&out_dir).expect("out dir");

		let file = src_dir.join("app.rs");
		std::fs::write(&file, "fn ui() { let _ = View().class(\"p-2 flex\"); }").expect("write");

		let mut snapshots = seed_snapshots(&[src_dir]);
		let mut version = 0;

		// Valid Tailwind literal edit -> instant patch.
		std::fs::write(
			&file,
			"fn ui() { let _ = View().class(\"p-4 flex gap-2\"); }",
		)
		.expect("update");
		let outcome = try_patch_files(
			std::slice::from_ref(&file),
			&mut snapshots,
			&out_dir,
			&mut version,
		)
		.expect("patch");
		let HotPatchOutcome::Patched(patch) = outcome else {
			panic!("expected Patched, got {outcome:?}");
		};
		assert_eq!(patch.version, 1);
		assert_eq!(patch.replacements.len(), 1);
		assert!(out_dir.join("_leptoskit/hot-patch.css").is_file());
		assert!(out_dir.join("_leptoskit/hot-patch.json").is_file());

		// Invalid Tailwind class falls back cleanly to a full rebuild.
		std::fs::write(
			&file,
			"fn ui() { let _ = View().class(\"not-a-real-tailwind-utility-xyz\"); }",
		)
		.expect("invalid update");
		let fallback = try_patch_files(
			std::slice::from_ref(&file),
			&mut snapshots,
			&out_dir,
			&mut version,
		)
		.expect("fallback");
		assert_eq!(fallback, HotPatchOutcome::NeedsFullRebuild);

		clear_patch(&out_dir);
		assert!(!out_dir.join("_leptoskit/hot-patch.css").exists());
		assert!(!out_dir.join("_leptoskit/hot-patch.json").exists());
	}
}
