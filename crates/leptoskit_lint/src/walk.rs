//! Linting files and directories: finding the Rust sources, the
//! `leptoskit.toml` that configures each one, and checking them in parallel.

use std::collections::HashMap;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;

use globset::Glob;
use globset::GlobSet;
use globset::GlobSetBuilder;
use leptoskit_config::LintConfig;
use leptoskit_config::LintLevel;
use rayon::prelude::*;

use crate::Diagnostic;
use crate::LintError;
use crate::check::ComponentNames;

/// What a run over a set of paths found.
#[derive(Debug, Default)]
pub struct Report {
	/// Every finding, ordered by file and position.
	pub diagnostics: Vec<Diagnostic>,
	/// Files that do not parse as Rust. The compiler reports why; the rules
	/// skip them.
	pub unparsed: Vec<PathBuf>,
	/// How many files were checked.
	pub files: usize,
}

impl Report {
	/// How many findings are warnings.
	#[must_use]
	pub fn warnings(&self) -> usize {
		self.count(LintLevel::Warn)
	}

	/// How many findings are errors.
	#[must_use]
	pub fn errors(&self) -> usize {
		self.count(LintLevel::Deny)
	}

	/// Whether the run fails: any error, or any warning when warnings are
	/// denied.
	#[must_use]
	pub fn failed(&self, deny_warnings: bool) -> bool {
		self.errors() > 0 || (deny_warnings && self.warnings() > 0)
	}

	fn count(&self, level: LintLevel) -> usize {
		self.diagnostics
			.iter()
			.filter(|diagnostic| diagnostic.level == level)
			.count()
	}
}

/// The `[lint]` configuration that applies to one directory, and the globs
/// it excludes.
#[derive(Debug)]
struct Scope {
	config: LintConfig,
	/// The directory holding the `leptoskit.toml`, which `exclude` globs are
	/// relative to; `None` when no file configures the directory.
	root: Option<PathBuf>,
	exclude: GlobSet,
}

impl Scope {
	fn excludes(&self, path: &Path) -> bool {
		self.root
			.as_deref()
			.and_then(|root| path.strip_prefix(root).ok())
			.is_some_and(|relative| self.exclude.is_match(relative))
	}
}

/// Finds and caches the scope of each directory.
#[derive(Default)]
struct Scopes {
	by_config: Mutex<HashMap<Option<PathBuf>, Arc<Scope>>>,
}

impl Scopes {
	fn for_file(&self, path: &Path) -> Result<Arc<Scope>, LintError> {
		let config_path = path
			.parent()
			.into_iter()
			.flat_map(Path::ancestors)
			.map(|dir| dir.join(leptoskit_config::CONFIG_FILE))
			.find(|candidate| candidate.is_file());
		let mut scopes = self
			.by_config
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner);

		if let Some(scope) = scopes.get(&config_path) {
			return Ok(Arc::clone(scope));
		}

		let scope = Arc::new(load_scope(config_path.as_deref())?);
		scopes.insert(config_path, Arc::clone(&scope));
		Ok(scope)
	}
}

fn load_scope(config_path: Option<&Path>) -> Result<Scope, LintError> {
	let Some(config_path) = config_path else {
		return Ok(Scope {
			config: LintConfig::default(),
			root: None,
			exclude: GlobSet::empty(),
		});
	};
	let config = LintConfig::load_from_file(config_path)?;
	let mut exclude = GlobSetBuilder::new();

	for pattern in &config.exclude {
		let glob = Glob::new(pattern).map_err(|source| LintError::Exclude {
			config: config_path.to_owned(),
			pattern: pattern.clone(),
			source,
		})?;
		exclude.add(glob);
	}

	let exclude = exclude.build().map_err(|source| LintError::Exclude {
		config: config_path.to_owned(),
		pattern: config.exclude.join(", "),
		source,
	})?;

	Ok(Scope {
		config,
		root: config_path.parent().map(Path::to_owned),
		exclude,
	})
}

/// Lints every Rust file under `paths`, which may be files or directories.
///
/// Directories are walked the way git sees them: ignored and hidden files
/// are skipped. Each file follows the `[lint]` table of the nearest
/// `leptoskit.toml` above it, or the defaults without one.
///
/// # Errors
///
/// Returns an error when a path or file cannot be read, or a
/// `leptoskit.toml` has an invalid `[lint]` table.
pub fn lint_paths(paths: &[PathBuf]) -> Result<Report, LintError> {
	let files = rust_files(paths)?;
	let scopes = Scopes::default();
	let sources = files
		.into_par_iter()
		.map(|path| {
			let path = std::path::absolute(&path).unwrap_or(path);
			let scope = scopes.for_file(&path)?;
			if scope.excludes(&path) {
				return Ok(None);
			}

			let source = std::fs::read_to_string(&path).map_err(|source| LintError::Read {
				path: path.clone(),
				source,
			})?;
			if is_generated(&source) {
				return Ok(None);
			}

			// Components and CMS slot enums declared in one file are referenced
			// from others, so every file's declarations and usages are known
			// before any file is checked. syn's trees cannot cross threads, so
			// the check parses again.
			let (components, cms_facts) = match syn::parse_file(&source) {
				Ok(parsed) => {
					let mut components = ComponentNames::default();
					components.collect(&parsed);
					let facts = crate::cms::collect_file_facts(&parsed, &source, path.clone());
					(Some(components), Some(facts))
				}
				Err(_) => (None, None),
			};
			Ok(Some(SourceFile {
				path,
				source,
				components,
				cms_facts,
				scope,
			}))
		})
		.filter_map(Result::transpose)
		.collect::<Result<Vec<_>, LintError>>()?;

	let mut components = ComponentNames::built_in();
	let mut cms_catalogs: HashMap<Option<PathBuf>, (Arc<Scope>, crate::cms::CmsSlotCatalog)> =
		HashMap::new();

	for file in &sources {
		if let Some(declared) = &file.components {
			components.extend(declared);
		}
		if let Some(facts) = &file.cms_facts {
			let entry = cms_catalogs
				.entry(file.scope.root.clone())
				.or_insert_with(|| {
					(
						Arc::clone(&file.scope),
						crate::cms::CmsSlotCatalog::default(),
					)
				});
			entry.1.extend(facts);
		}
	}

	let empty_catalog = crate::cms::CmsSlotCatalog::default();
	let mut report = Report {
		files: sources.len(),
		..Report::default()
	};
	let checked = sources
		.par_iter()
		.map(|file| {
			let parsed = file
				.components
				.as_ref()
				.and_then(|_| syn::parse_file(&file.source).ok());
			let Some(parsed) = parsed else {
				return Err(file.path.clone());
			};
			let rules = file.scope.config.effective_rules();
			let lines: Vec<&str> = file.source.lines().collect();
			let catalog = cms_catalogs
				.get(&file.scope.root)
				.map_or(&empty_catalog, |(_, catalog)| catalog);
			Ok(crate::check::check_file_with_cms(
				&parsed,
				&file.source,
				Some(&file.path),
				&file.scope.config,
				&components,
				catalog,
			)
			.into_iter()
			.map(|finding| Diagnostic {
				level: finding.rule.level(&rules),
				path: file.path.clone(),
				source_line: lines
					.get(finding.start.line.saturating_sub(1))
					.map_or_else(String::new, |&line| line.to_owned()),
				finding,
			})
			.collect::<Vec<_>>())
		})
		.collect::<Vec<_>>();

	for result in checked {
		match result {
			Ok(diagnostics) => report.diagnostics.extend(diagnostics),
			Err(path) => report.unparsed.push(path),
		}
	}

	for (scope, catalog) in cms_catalogs.values() {
		let rules = scope.config.effective_rules();
		if rules.cms_unused_slot == LintLevel::Allow {
			continue;
		}
		for (path, source_line, finding) in catalog.unused_findings() {
			report.diagnostics.push(Diagnostic {
				level: rules.cms_unused_slot,
				path,
				source_line,
				finding,
			});
		}
	}

	report.diagnostics.sort_by(|left, right| {
		(&left.path, left.finding.start).cmp(&(&right.path, right.finding.start))
	});
	report.unparsed.sort();
	Ok(report)
}

struct SourceFile {
	path: PathBuf,
	source: String,
	/// The components the file declares; `None` when it does not parse.
	components: Option<ComponentNames>,
	/// CMS slot declarations and references collected from this file.
	cms_facts: Option<crate::cms::CmsFileFacts>,
	scope: Arc<Scope>,
}

/// Every `.rs` file under `paths`, sorted so runs report in the same order.
fn rust_files(paths: &[PathBuf]) -> Result<Vec<PathBuf>, LintError> {
	let mut files = Vec::new();

	for path in paths {
		if path.is_file() {
			files.push(path.clone());
			continue;
		}

		if !path.exists() {
			return Err(LintError::Read {
				path: path.clone(),
				source: std::io::Error::from(std::io::ErrorKind::NotFound),
			});
		}

		// Build output is never source, even outside a git repository whose
		// ignore file would say so.
		let walk = ignore::WalkBuilder::new(path)
			.require_git(false)
			.filter_entry(|entry| entry.file_name() != "target")
			.build();

		for entry in walk {
			let entry = entry.map_err(|source| LintError::Walk {
				path: path.clone(),
				source,
			})?;
			let is_rust = entry.file_type().is_some_and(|kind| kind.is_file())
				&& entry
					.path()
					.extension()
					.is_some_and(|extension| extension == "rs");

			if is_rust {
				files.push(entry.into_path());
			}
		}
	}

	files.sort();
	files.dedup();
	Ok(files)
}

/// A migration suggestion for a `snake_case` view-returning function in a
/// specific source file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComponentSuggestion {
	/// The file containing the function.
	pub path: PathBuf,
	/// Details of the candidate function.
	pub candidate: crate::check::ComponentCandidate,
}

/// One declared `#[derive(cms::Slots)]` enum variant discovered across project
/// sources, together with its freshness, fallback, deprecation, and reference
/// state.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct CmsSlotInventory {
	/// Rust enum name (for example `SiteSlots`).
	pub enum_name: String,
	/// Enum variant name (for example `AboutOfficePhoto`).
	pub variant_name: String,
	/// Explicit `#[cms(key = "...")]` string, if declared.
	pub key: Option<String>,
	/// Whether the variant declares a variant-level `#[cms(fallback = "...")]`.
	pub has_fallback: bool,
	/// Whether the variant requires live-only freshness (`no-stale` / `live-only`).
	pub is_live_only: bool,
	/// Deprecation note when `#[cms(deprecated = "...")]` or `#[deprecated]` is set.
	pub deprecated: Option<String>,
	/// Whether the variant is referenced at least once anywhere in project scope.
	pub referenced: bool,
	/// Source file where the enum variant is declared.
	pub path: PathBuf,
	/// 1-indexed line number of the variant declaration.
	pub line: usize,
}

/// Discovers every `#[derive(cms::Slots)]` enum variant under `paths` and
/// whether it is referenced in source, ordered deterministically by file, line,
/// enum, and variant.
///
/// # Errors
///
/// Returns an error when a path cannot be read or walked, or a `leptoskit.toml`
/// has an invalid `[lint]` table.
pub fn discover_cms_slots(paths: &[PathBuf]) -> Result<Vec<CmsSlotInventory>, LintError> {
	let files = rust_files(paths)?;
	let scopes = Scopes::default();
	let facts_by_file = files
		.into_par_iter()
		.map(|path| {
			let path = std::path::absolute(&path).unwrap_or(path);
			let scope = scopes.for_file(&path)?;
			if scope.excludes(&path) {
				return Ok(None);
			}

			let source = std::fs::read_to_string(&path).map_err(|source| LintError::Read {
				path: path.clone(),
				source,
			})?;
			if is_generated(&source) {
				return Ok(None);
			}

			let Ok(parsed) = syn::parse_file(&source) else {
				return Ok(None);
			};
			let facts = crate::cms::collect_file_facts(&parsed, &source, path);
			Ok(Some((scope.root.clone(), facts)))
		})
		.filter_map(Result::transpose)
		.collect::<Result<Vec<_>, LintError>>()?;

	let mut catalogs: HashMap<Option<PathBuf>, crate::cms::CmsSlotCatalog> = HashMap::new();
	for (root, facts) in &facts_by_file {
		catalogs.entry(root.clone()).or_default().extend(facts);
	}

	let mut inventory = Vec::new();
	for catalog in catalogs.values() {
		for ((enum_name, variant_name), decl) in &catalog.variants {
			let referenced = catalog
				.referenced
				.contains(&(enum_name.clone(), variant_name.clone()));
			inventory.push(CmsSlotInventory {
				enum_name: decl.enum_name.clone(),
				variant_name: decl.variant_name.clone(),
				key: decl.key.clone(),
				has_fallback: decl.has_fallback,
				is_live_only: decl.is_live_only,
				deprecated: decl.deprecated.clone(),
				referenced,
				path: decl.path.clone(),
				line: decl.start.line,
			});
		}
	}

	inventory.sort_by(|left, right| {
		(&left.path, left.line, &left.enum_name, &left.variant_name).cmp(&(
			&right.path,
			right.line,
			&right.enum_name,
			&right.variant_name,
		))
	});
	Ok(inventory)
}

/// Discovers every directory under `paths` containing a `leptoskit.toml`,
/// skipping build artifacts (`target`, `.leptoskit`, `dist`, `node_modules`)
/// and `.git`, returned in deterministic sorted order.
///
/// # Errors
///
/// Returns an error when a path cannot be read or walked.
pub fn discover_projects(paths: &[PathBuf]) -> Result<Vec<PathBuf>, LintError> {
	let mut roots = Vec::new();

	for path in paths {
		if path.is_file() {
			if path
				.file_name()
				.is_some_and(|name| name == leptoskit_config::CONFIG_FILE)
				&& let Some(parent) = path.parent()
			{
				roots.push(std::path::absolute(parent).unwrap_or_else(|_| parent.to_owned()));
			}
			continue;
		}

		if !path.exists() {
			return Err(LintError::Read {
				path: path.clone(),
				source: std::io::Error::from(std::io::ErrorKind::NotFound),
			});
		}

		let walk = ignore::WalkBuilder::new(path)
			.require_git(false)
			.filter_entry(|entry| {
				!matches!(
					entry.file_name().to_str(),
					Some("target" | ".git" | "node_modules" | ".leptoskit" | "dist")
				)
			})
			.build();

		for entry in walk {
			let entry = entry.map_err(|source| LintError::Walk {
				path: path.clone(),
				source,
			})?;

			if entry.file_type().is_some_and(|kind| kind.is_file())
				&& entry.file_name() == leptoskit_config::CONFIG_FILE
				&& let Some(parent) = entry.path().parent()
			{
				roots.push(std::path::absolute(parent).unwrap_or_else(|_| parent.to_owned()));
			}
		}
	}

	roots.sort();
	roots.dedup();
	Ok(roots)
}

/// Scans `paths` for `snake_case` functions returning views (`impl IntoView`,
/// `AnyView`, `Element`, `Fragment`) that are candidates to migrate to
/// `PascalCase` `#[component]` functions.
///
/// Honors `[lint] exclude` globs and skips `@generated` files.
///
/// # Errors
///
/// Returns an error when a file cannot be read or a `leptoskit.toml` is
/// invalid.
pub fn suggest_components(paths: &[PathBuf]) -> Result<Vec<ComponentSuggestion>, LintError> {
	let files = rust_files(paths)?;
	let scopes = Scopes::default();
	let mut suggestions = files
		.into_par_iter()
		.map(|path| {
			let path = std::path::absolute(&path).unwrap_or(path);
			let scope = scopes.for_file(&path)?;
			if scope.excludes(&path) {
				return Ok(Vec::new());
			}

			let source = std::fs::read_to_string(&path).map_err(|source| LintError::Read {
				path: path.clone(),
				source,
			})?;
			if is_generated(&source) {
				return Ok(Vec::new());
			}

			let Ok(parsed) = syn::parse_file(&source) else {
				return Ok(Vec::new());
			};
			Ok(crate::check::suggest_file_components(&parsed)
				.into_iter()
				.map(|candidate| ComponentSuggestion {
					path: path.clone(),
					candidate,
				})
				.collect::<Vec<_>>())
		})
		.collect::<Result<Vec<_>, LintError>>()?
		.into_iter()
		.flatten()
		.collect::<Vec<_>>();

	suggestions.sort_by(|left, right| {
		(&left.path, left.candidate.start).cmp(&(&right.path, right.candidate.start))
	});
	Ok(suggestions)
}

/// Whether a file says it is generated, as `@generated` near its top does by
/// convention: its generator decides how it is written.
fn is_generated(source: &str) -> bool {
	source
		.lines()
		.take(5)
		.any(|line| line.trim_start().starts_with("//") && line.contains("@generated"))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn discover_projects_finds_nested_configs_and_skips_target() {
		let dir = tempfile::tempdir().unwrap();
		for rel in [
			"app/leptoskit.toml",
			"app/native/leptoskit.toml",
			"extension/leptoskit.toml",
			"target/fake/leptoskit.toml",
			"node_modules/pkg/leptoskit.toml",
		] {
			let path = dir.path().join(rel);
			std::fs::create_dir_all(path.parent().unwrap()).unwrap();
			std::fs::write(&path, "[app]\nname = \"demo\"\n").unwrap();
		}

		let projects = discover_projects(&[dir.path().to_path_buf()]).unwrap();
		let rels: Vec<String> = projects
			.iter()
			.map(|p| {
				p.strip_prefix(dir.path())
					.unwrap()
					.to_string_lossy()
					.replace('\\', "/")
			})
			.collect();
		assert_eq!(rels, vec!["app", "app/native", "extension"]);
	}

	#[test]
	fn suggest_components_finds_snake_case_view_helpers_and_skips_trait_methods() {
		let dir = tempfile::tempdir().unwrap();
		std::fs::write(
			dir.path().join("leptoskit.toml"),
			"[app]\nname = \"demo\"\n",
		)
		.unwrap();
		let src = dir.path().join("src/lib.rs");
		std::fs::create_dir_all(src.parent().unwrap()).unwrap();
		std::fs::write(
			&src,
			r"
fn book_page_result(title: &str, count: usize) -> impl IntoView {
	let _ = (title, count);
	()
}

fn release_history() -> AnyView {
	todo!()
}

#[component]
fn AlreadyComponent() -> impl IntoView {
	()
}

pub fn page() -> Element {
	todo!()
}

impl LazyRoute for ReportRoute {
	fn view(&self) -> AnyView {
		todo!()
	}
}

#[test]
fn test_helper_view() -> Element {
	todo!()
}
",
		)
		.unwrap();

		let suggestions = suggest_components(&[dir.path().to_path_buf()]).unwrap();
		assert_eq!(suggestions.len(), 2, "{suggestions:?}");
		assert_eq!(suggestions[0].candidate.name, "book_page_result");
		assert_eq!(suggestions[0].candidate.suggested_name, "BookPageResult");
		assert_eq!(suggestions[0].candidate.borrowed_params, vec!["title"]);
		assert_eq!(suggestions[1].candidate.name, "release_history");
		assert_eq!(suggestions[1].candidate.suggested_name, "ReleaseHistory");
		assert!(suggestions[1].candidate.borrowed_params.is_empty());
	}
}
