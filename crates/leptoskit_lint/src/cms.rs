//! CMS content-safety lint rules:
//! - `cms_no_raw_key`: forbids magic-string keys in CMS slot/image/region/zone calls.
//! - `cms_unused_slot`: flags `#[derive(cms::Slots)]` variants never referenced in source.
//! - `cms_deprecated_slot`: flags references to deprecated `#[derive(cms::Slots)]` variants.
//! - `cms_missing_fallback`: requires `.fallback(...)`, `.empty_if_unpublished()`, or a
//!   variant-level `#[cms(fallback = "...")]` on CMS slot/region/document components.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::path::PathBuf;

use leptoskit_config::LintLevel;
use leptoskit_config::LintRules;
use proc_macro2::Span;
use syn::Attribute;
use syn::Expr;
use syn::ExprCall;
use syn::ExprLit;
use syn::ExprMethodCall;
use syn::ExprPath;
use syn::ItemEnum;
use syn::Lit;
use syn::Meta;
use syn::Path;
use syn::UseTree;
use syn::spanned::Spanned as _;
use syn::visit::Visit;

use crate::Finding;
use crate::Location;
use crate::Rule;

/// Metadata extracted for one variant of a `#[derive(cms::Slots)]` enum.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SlotVariantDecl {
	pub enum_name: String,
	pub variant_name: String,
	pub key: Option<String>,
	pub has_fallback: bool,
	pub is_live_only: bool,
	pub deprecated: Option<String>,
	pub path: PathBuf,
	pub start: Location,
	pub end: Location,
	pub source_line: String,
	pub allowed_unused: bool,
}

/// Facts gathered from one parsed Rust file for cross-file CMS slot checks.
#[derive(Debug, Clone, Default)]
pub(crate) struct CmsFileFacts {
	pub declarations: Vec<SlotVariantDecl>,
	/// Qualified `(EnumName, VariantName)` references observed in expressions
	/// or patterns.
	pub qualified_refs: BTreeSet<(String, String)>,
	/// Unqualified `Ident` references imported from a known enum (`use E::*` or
	/// `use E::Variant`).
	pub imported_refs: BTreeSet<(String, String)>,
}

/// Project-scoped catalog of declared CMS slot enums and all observed usages.
#[derive(Debug, Clone, Default)]
pub(crate) struct CmsSlotCatalog {
	/// `(EnumName, VariantName)` -> declaration metadata.
	pub variants: BTreeMap<(String, String), SlotVariantDecl>,
	/// `(EnumName, VariantName)` pairs referenced at least once anywhere in the
	/// project scope.
	pub referenced: BTreeSet<(String, String)>,
}

impl CmsSlotCatalog {
	pub(crate) fn extend(&mut self, facts: &CmsFileFacts) {
		for decl in &facts.declarations {
			self.variants.insert(
				(decl.enum_name.clone(), decl.variant_name.clone()),
				decl.clone(),
			);
		}
		self.referenced.extend(facts.qualified_refs.iter().cloned());
		self.referenced.extend(facts.imported_refs.iter().cloned());
	}

	pub(crate) fn variant(&self, enum_name: &str, variant_name: &str) -> Option<&SlotVariantDecl> {
		self.variants
			.get(&(enum_name.to_owned(), variant_name.to_owned()))
	}

	/// Returns unused-slot findings grouped by declaring file path.
	#[must_use]
	pub(crate) fn unused_findings(&self) -> Vec<(PathBuf, String, Finding)> {
		let mut out = Vec::new();

		for ((enum_name, variant_name), decl) in &self.variants {
			if decl.allowed_unused {
				continue;
			}
			if self
				.referenced
				.contains(&(enum_name.clone(), variant_name.clone()))
			{
				continue;
			}
			let key_note = decl
				.key
				.as_deref()
				.map_or_else(String::new, |key| format!(" (`\"{key}\"`)"));
			out.push((
				decl.path.clone(),
				decl.source_line.clone(),
				Finding {
					rule: Rule::CmsUnusedSlot,
					start: decl.start,
					end: decl.end,
					message: format!(
						"CMS slot `{enum_name}::{variant_name}`{key_note} is declared but never referenced"
					),
					label: "never referenced in this project".to_owned(),
					help: format!(
						"reference `{enum_name}::{variant_name}` in a CMS component, remove the \
						 unused variant and archive its CMS entry, or silence with `// \
						 leptoskit-lint: allow(cms_unused_slot)`"
					),
				},
			));
		}

		out
	}
}

/// Collects CMS slot enum declarations and variant usages from one file.
#[must_use]
pub(crate) fn collect_file_facts(file: &syn::File, source: &str, path: PathBuf) -> CmsFileFacts {
	let lines: Vec<&str> = source.lines().collect();
	let allowed = crate::check::allow_comments_map(source);
	let mut collector = FactsCollector {
		path,
		lines: &lines,
		allowed: &allowed,
		facts: CmsFileFacts::default(),
		glob_imported_enums: Vec::new(),
		named_imported_variants: BTreeMap::new(),
		bare_idents: BTreeSet::new(),
	};
	collector.visit_file(file);

	for ident in &collector.bare_idents {
		if let Some(enum_name) = collector.named_imported_variants.get(ident) {
			collector
				.facts
				.imported_refs
				.insert((enum_name.clone(), ident.clone()));
		}
		for enum_name in &collector.glob_imported_enums {
			collector
				.facts
				.imported_refs
				.insert((enum_name.clone(), ident.clone()));
		}
	}

	collector.facts
}

struct FactsCollector<'a> {
	path: PathBuf,
	lines: &'a [&'a str],
	allowed: &'a std::collections::HashMap<usize, BTreeSet<&'a str>>,
	facts: CmsFileFacts,
	glob_imported_enums: Vec<String>,
	named_imported_variants: BTreeMap<String, String>,
	bare_idents: BTreeSet<String>,
}

impl<'ast> Visit<'ast> for FactsCollector<'_> {
	fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
		collect_use_imports(
			&item.tree,
			None,
			&mut self.glob_imported_enums,
			&mut self.named_imported_variants,
		);
		syn::visit::visit_item_use(self, item);
	}

	fn visit_item_enum(&mut self, item: &'ast ItemEnum) {
		if is_cms_slots_enum(item) {
			let enum_name = item.ident.to_string();
			let enum_first_line = item
				.attrs
				.first()
				.map_or(item.ident.span().start().line, |attr| {
					attr.span().start().line
				});
			let enum_ident_line = item.ident.span().start().line;
			let enum_allowed = (enum_first_line..=enum_ident_line).any(|line| {
				self.allowed
					.get(&line)
					.is_some_and(|rules| rules.contains(Rule::CmsUnusedSlot.name()))
			});

			for variant in &item.variants {
				let meta = parse_variant_meta(&variant.attrs);
				let start: Location = variant.ident.span().start().into();
				let end: Location = variant.ident.span().end().into();
				let variant_first_line = variant
					.attrs
					.first()
					.map_or(start.line, |attr| attr.span().start().line);
				let variant_allowed = enum_allowed
					|| (variant_first_line..=start.line).any(|line| {
						self.allowed
							.get(&line)
							.is_some_and(|rules| rules.contains(Rule::CmsUnusedSlot.name()))
					});
				let source_line = self
					.lines
					.get(start.line.saturating_sub(1))
					.map_or_else(String::new, |&line| line.to_owned());
				self.facts.declarations.push(SlotVariantDecl {
					enum_name: enum_name.clone(),
					variant_name: variant.ident.to_string(),
					key: meta.key,
					has_fallback: meta.has_fallback,
					is_live_only: meta.is_live_only,
					deprecated: meta.deprecated,
					path: self.path.clone(),
					start,
					end,
					source_line,
					allowed_unused: variant_allowed,
				});
			}
		}

		syn::visit::visit_item_enum(self, item);
	}

	fn visit_expr_path(&mut self, expr: &'ast ExprPath) {
		record_path_ref(
			&expr.path,
			&mut self.facts.qualified_refs,
			&mut self.bare_idents,
		);
		syn::visit::visit_expr_path(self, expr);
	}

	fn visit_pat_ident(&mut self, pat: &'ast syn::PatIdent) {
		let name = pat.ident.to_string();
		if name.chars().next().is_some_and(char::is_uppercase) {
			self.bare_idents.insert(name);
		}
		syn::visit::visit_pat_ident(self, pat);
	}
}

fn collect_use_imports(
	tree: &UseTree,
	prev_segment: Option<&str>,
	glob_enums: &mut Vec<String>,
	named_variants: &mut BTreeMap<String, String>,
) {
	match tree {
		UseTree::Path(path) => {
			let seg = path.ident.to_string();
			collect_use_imports(&path.tree, Some(&seg), glob_enums, named_variants);
		}
		UseTree::Glob(_) => {
			if let Some(prev) = prev_segment
				&& prev.chars().next().is_some_and(char::is_uppercase)
			{
				glob_enums.push(prev.to_owned());
			}
		}
		UseTree::Name(name) => {
			let ident = name.ident.to_string();
			if let Some(prev) = prev_segment
				&& prev.chars().next().is_some_and(char::is_uppercase)
				&& ident.chars().next().is_some_and(char::is_uppercase)
			{
				named_variants.insert(ident, prev.to_owned());
			}
		}
		UseTree::Rename(rename) => {
			let alias = rename.rename.to_string();
			let orig = rename.ident.to_string();
			if let Some(prev) = prev_segment
				&& prev.chars().next().is_some_and(char::is_uppercase)
				&& orig.chars().next().is_some_and(char::is_uppercase)
			{
				named_variants.insert(alias, prev.to_owned());
			}
		}
		UseTree::Group(group) => {
			for item in &group.items {
				collect_use_imports(item, prev_segment, glob_enums, named_variants);
			}
		}
	}
}

fn record_path_ref(
	path: &Path,
	qualified_refs: &mut BTreeSet<(String, String)>,
	bare_idents: &mut BTreeSet<String>,
) {
	let len = path.segments.len();
	if len >= 2 {
		let enum_seg = path.segments[len - 2].ident.to_string();
		let var_seg = path.segments[len - 1].ident.to_string();
		if enum_seg.chars().next().is_some_and(char::is_uppercase)
			&& var_seg.chars().next().is_some_and(char::is_uppercase)
		{
			qualified_refs.insert((enum_seg, var_seg));
		}
	} else if len == 1 {
		let ident = path.segments[0].ident.to_string();
		if ident.chars().next().is_some_and(char::is_uppercase) {
			bare_idents.insert(ident);
		}
	}
}

/// Checks one file for `cms_no_raw_key`, `cms_deprecated_slot`, and
/// `cms_missing_fallback`.
#[must_use]
pub(crate) fn check_cms_file(
	file: &syn::File,
	rules: &LintRules,
	catalog: &CmsSlotCatalog,
) -> Vec<Finding> {
	let any_enabled = rules.cms_no_raw_key != LintLevel::Allow
		|| rules.cms_deprecated_slot != LintLevel::Allow
		|| rules.cms_missing_fallback != LintLevel::Allow;
	if !any_enabled {
		return Vec::new();
	}

	let mut glob_enums = Vec::new();
	let mut named_variants = BTreeMap::new();
	for item in &file.items {
		if let syn::Item::Use(item_use) = item {
			collect_use_imports(&item_use.tree, None, &mut glob_enums, &mut named_variants);
		}
	}

	let mut checker = CmsFileChecker {
		rules,
		catalog,
		glob_enums,
		named_variants,
		checked_chain_roots: BTreeSet::new(),
		findings: Vec::new(),
	};
	checker.visit_file(file);
	checker.findings
}

struct CmsFileChecker<'a> {
	rules: &'a LintRules,
	catalog: &'a CmsSlotCatalog,
	glob_enums: Vec<String>,
	named_variants: BTreeMap<String, String>,
	/// Start locations of CMS constructor calls already checked as part of an
	/// enclosing method-call chain, so inner nodes aren't checked twice.
	checked_chain_roots: BTreeSet<Location>,
	findings: Vec<Finding>,
}

impl CmsFileChecker<'_> {
	fn enabled(&self, rule: Rule) -> bool {
		rule.level(self.rules) != LintLevel::Allow
	}

	fn resolve_variant(&self, expr: &Expr) -> Option<&SlotVariantDecl> {
		let Expr::Path(expr_path) = expr else {
			return None;
		};
		self.resolve_path_variant(&expr_path.path)
	}

	fn resolve_path_variant(&self, path: &Path) -> Option<&SlotVariantDecl> {
		let len = path.segments.len();
		if len >= 2 {
			let enum_name = path.segments[len - 2].ident.to_string();
			let variant_name = path.segments[len - 1].ident.to_string();
			return self.catalog.variant(&enum_name, &variant_name);
		}
		if len == 1 {
			let ident = path.segments[0].ident.to_string();
			if let Some(enum_name) = self.named_variants.get(&ident)
				&& let Some(decl) = self.catalog.variant(enum_name, &ident)
			{
				return Some(decl);
			}
			for enum_name in &self.glob_enums {
				if let Some(decl) = self.catalog.variant(enum_name, &ident) {
					return Some(decl);
				}
			}
		}
		None
	}

	fn check_chain(&mut self, expr: &Expr) {
		let mut methods: Vec<String> = Vec::new();
		let mut cursor = expr;
		while let Expr::MethodCall(call) = cursor {
			methods.push(call.method.to_string());
			cursor = &call.receiver;
		}
		let Expr::Call(root_call) = cursor else {
			return;
		};
		let Some(kind) = classify_cms_call(root_call) else {
			return;
		};
		let root_loc: Location = root_call.span().start().into();
		if !self.checked_chain_roots.insert(root_loc) {
			return;
		}

		// 1. Check `cms_no_raw_key` on key-taking CMS constructors.
		if kind.takes_key()
			&& self.enabled(Rule::CmsNoRawKey)
			&& let Some(first_arg) = root_call.args.first()
			&& let Some((raw_key, span)) = string_literal_arg(first_arg)
		{
			let variant_hint = suggest_variant_name(&raw_key);
			self.findings.push(Finding {
				rule: Rule::CmsNoRawKey,
				start: span.start().into(),
				end: span.end().into(),
				message: format!(
					"raw string key `\"{raw_key}\"` passed to `{}`; use a typed \
					 `#[derive(cms::Slots)]` enum variant instead",
					kind.display_name()
				),
				label: "raw CMS slot key".to_owned(),
				help: format!(
					"declare `#[cms(key = \"{raw_key}\")] {variant_hint}` on a \
					 `#[derive(cms::Slots)]` enum so typos, unused keys, and deprecations are \
					 caught before deployment"
				),
			});
		}

		// 2. Check `cms_missing_fallback` on content-rendering CMS constructors.
		if kind.requires_fallback() && self.enabled(Rule::CmsMissingFallback) {
			let resolved = root_call
				.args
				.first()
				.and_then(|arg| self.resolve_variant(arg));
			let is_live_only = resolved.is_some_and(|decl| decl.is_live_only);
			let has_method_fallback = methods.iter().any(|method| {
				matches!(
					method.as_str(),
					"fallback"
						| "fallback_view" | "or_default"
						| "empty_if_unpublished"
						| "unavailable" | "pending"
						| "pending_after_ms"
				)
			});
			let has_enum_fallback = resolved.is_some_and(|decl| decl.has_fallback);

			if !has_method_fallback && !has_enum_fallback {
				let span = root_call.func.span();
				let (message, label, help) = if is_live_only {
					(
						format!(
							"`{}` reads a `live-only` CMS slot with no `.unavailable(...)` or \
							 `.pending(...)` handler",
							kind.display_name()
						),
						"missing live-only unavailable/pending handler".to_owned(),
						"add `.unavailable(...)` (and optional `.pending(...)`) so the UI never \
						 shows stale data or breaks if a live read fails"
							.to_owned(),
					)
				} else {
					(
						format!(
							"`{}` has no `.fallback(...)` or `.empty_if_unpublished()` handler",
							kind.display_name()
						),
						"missing unpublished fallback".to_owned(),
						"add `.fallback(...)`, `.empty_if_unpublished()`, or `#[cms(fallback = \
						 \"...\")]` on the slot enum variant so SSR renders safely before \
						 content is published"
							.to_owned(),
					)
				};
				self.findings.push(Finding {
					rule: Rule::CmsMissingFallback,
					start: span.start().into(),
					end: span.end().into(),
					message,
					label,
					help,
				});
			}
		}
	}
}

impl<'ast> Visit<'ast> for CmsFileChecker<'_> {
	fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
		self.check_chain(&Expr::MethodCall(call.clone()));
		syn::visit::visit_expr_method_call(self, call);
	}

	fn visit_expr_call(&mut self, call: &'ast ExprCall) {
		self.check_chain(&Expr::Call(call.clone()));
		syn::visit::visit_expr_call(self, call);
	}

	fn visit_expr_path(&mut self, expr: &'ast ExprPath) {
		if self.enabled(Rule::CmsDeprecatedSlot)
			&& let Some(decl) = self.resolve_path_variant(&expr.path)
			&& let Some(reason) = &decl.deprecated
		{
			let span = expr.path.span();
			let detail = if reason.is_empty() {
				String::new()
			} else {
				format!(": {reason}")
			};
			self.findings.push(Finding {
				rule: Rule::CmsDeprecatedSlot,
				start: span.start().into(),
				end: span.end().into(),
				message: format!(
					"CMS slot `{}::{}` is deprecated{detail}",
					decl.enum_name, decl.variant_name
				),
				label: "deprecated CMS slot".to_owned(),
				help: "migrate this reference to the replacement slot variant before deploying"
					.to_owned(),
			});
		}

		syn::visit::visit_expr_path(self, expr);
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CmsCallKind {
	Slot,
	ImageSlot,
	Region,
	Zone,
	DocumentView,
}

impl CmsCallKind {
	const fn takes_key(self) -> bool {
		matches!(
			self,
			Self::Slot | Self::ImageSlot | Self::Region | Self::Zone
		)
	}

	const fn requires_fallback(self) -> bool {
		matches!(
			self,
			Self::Slot | Self::ImageSlot | Self::Region | Self::Zone | Self::DocumentView
		)
	}

	const fn display_name(self) -> &'static str {
		match self {
			Self::Slot => "cms::Slot",
			Self::ImageSlot => "cms::ImageSlot",
			Self::Region => "cms::Region",
			Self::Zone => "cms::Zone",
			Self::DocumentView => "cms::DocumentView",
		}
	}
}

/// Identifies a CMS constructor call such as:
/// - `cms::Slot(key)`, `cms::Slot::<T>(key)`, `cms::Slot::<T>::new(key)`
/// - `leptoskit_cms::ImageSlot(key)`, `CmsImageSlot(key)`
/// - `cms::Region(key)`, `CmsRegion(key)`
/// - `cms::Zone(key)`, `CmsZone(key)`
/// - `cms::DocumentView::<T>::new()`, `CmsDocumentView::<T>::new()`
fn classify_cms_call(call: &ExprCall) -> Option<CmsCallKind> {
	let Expr::Path(expr_path) = call.func.as_ref() else {
		return None;
	};
	let segments: Vec<String> = expr_path
		.path
		.segments
		.iter()
		.map(|seg| seg.ident.to_string())
		.collect();
	if segments.is_empty() {
		return None;
	}

	// Strip trailing `::new` constructor segment if present.
	let core = if segments.last().is_some_and(|s| s == "new") && segments.len() >= 2 {
		&segments[..segments.len() - 1]
	} else {
		&segments[..]
	};
	let last = core.last()?.as_str();
	let prev = if core.len() >= 2 {
		Some(core[core.len() - 2].as_str())
	} else {
		None
	};

	let cms_namespace = matches!(prev, Some("cms" | "leptoskit_cms"));

	match last {
		"CmsSlot" => Some(CmsCallKind::Slot),
		"CmsImageSlot" => Some(CmsCallKind::ImageSlot),
		"CmsRegion" => Some(CmsCallKind::Region),
		"CmsZone" => Some(CmsCallKind::Zone),
		"CmsDocumentView" => Some(CmsCallKind::DocumentView),
		"Slot" if cms_namespace => Some(CmsCallKind::Slot),
		"ImageSlot" if cms_namespace => Some(CmsCallKind::ImageSlot),
		"Region" if cms_namespace => Some(CmsCallKind::Region),
		"Zone" if cms_namespace => Some(CmsCallKind::Zone),
		"DocumentView" if cms_namespace => Some(CmsCallKind::DocumentView),
		_ => None,
	}
}

fn string_literal_arg(expr: &Expr) -> Option<(String, Span)> {
	match expr {
		Expr::Lit(ExprLit {
			lit: Lit::Str(lit), ..
		}) => Some((lit.value(), lit.span())),
		Expr::Group(group) => string_literal_arg(&group.expr),
		Expr::Paren(paren) => string_literal_arg(&paren.expr),
		_ => None,
	}
}

fn suggest_variant_name(key: &str) -> String {
	let mut out = String::new();
	for part in key.split(|ch: char| !ch.is_ascii_alphanumeric()) {
		if part.is_empty() {
			continue;
		}
		let mut chars = part.chars();
		if let Some(first) = chars.next() {
			out.push(first.to_ascii_uppercase());
			out.push_str(chars.as_str());
		}
	}
	if out.is_empty() {
		"ContentSlot".to_owned()
	} else {
		out
	}
}

/// Returns true if `item` is annotated with `#[derive(cms::Slots)]`,
/// `#[derive(leptoskit_cms::Slots)]`, `#[cms::slots]`, or `#[derive(Slots)]`
/// alongside `#[cms(...)]` attributes.
fn is_cms_slots_enum(item: &ItemEnum) -> bool {
	let mut has_qualified_slots_derive = false;
	let mut has_bare_slots_derive = false;
	let mut has_cms_attr = item
		.variants
		.iter()
		.any(|v| v.attrs.iter().any(is_cms_attr));

	for attr in &item.attrs {
		if is_cms_attr(attr) {
			has_cms_attr = true;
		}
		let segments: Vec<String> = attr
			.path()
			.segments
			.iter()
			.map(|s| s.ident.to_string())
			.collect();
		if segments.len() >= 2
			&& matches!(
				segments[segments.len() - 2].as_str(),
				"cms" | "leptoskit_cms"
			) && segments.last().is_some_and(|s| s == "slots")
		{
			return true;
		}
		if attr.path().is_ident("derive") {
			let _ = attr.parse_nested_meta(|meta| {
				let segs: Vec<String> = meta
					.path
					.segments
					.iter()
					.map(|s| s.ident.to_string())
					.collect();
				if segs.last().is_some_and(|s| s == "Slots") {
					if segs.len() >= 2
						&& matches!(segs[segs.len() - 2].as_str(), "cms" | "leptoskit_cms")
					{
						has_qualified_slots_derive = true;
					} else if segs.len() == 1 {
						has_bare_slots_derive = true;
					}
				}
				Ok(())
			});
		}
	}

	has_qualified_slots_derive || (has_bare_slots_derive && has_cms_attr)
}

fn is_cms_attr(attr: &Attribute) -> bool {
	attr.path()
		.segments
		.last()
		.is_some_and(|seg| seg.ident == "cms")
}

#[derive(Default)]
struct VariantMeta {
	key: Option<String>,
	has_fallback: bool,
	is_live_only: bool,
	deprecated: Option<String>,
}

fn parse_variant_meta(attrs: &[Attribute]) -> VariantMeta {
	let mut meta = VariantMeta::default();

	for attr in attrs {
		if is_cms_attr(attr) {
			let _ = attr.parse_nested_meta(|nested| {
				if nested.path.is_ident("key") {
					if let Ok(value) = nested.value()
						&& let Ok(lit) = value.parse::<syn::LitStr>()
					{
						meta.key = Some(lit.value());
					}
				} else if nested.path.is_ident("fallback") {
					meta.has_fallback = true;
					if let Ok(value) = nested.value() {
						let _ = value.parse::<Expr>();
					}
				} else if nested.path.is_ident("freshness") {
					if let Ok(value) = nested.value()
						&& let Ok(lit) = value.parse::<syn::LitStr>()
						&& matches!(
							lit.value().as_str(),
							"live-only" | "live_only" | "no-stale" | "no_stale"
						) {
						meta.is_live_only = true;
					}
				} else if nested.path.is_ident("live_only") {
					meta.is_live_only = true;
				} else if nested.path.is_ident("deprecated") {
					let note = nested
						.value()
						.ok()
						.and_then(|v| v.parse::<syn::LitStr>().ok())
						.map(|lit| lit.value())
						.unwrap_or_default();
					meta.deprecated = Some(note);
				} else if let Ok(value) = nested.value() {
					let _ = value.parse::<Expr>();
				}
				Ok(())
			});
		} else if attr.path().is_ident("deprecated") {
			match &attr.meta {
				Meta::Path(_) => {
					meta.deprecated.get_or_insert_with(String::new);
				}
				Meta::NameValue(nv) => {
					let note = match &nv.value {
						Expr::Lit(ExprLit {
							lit: Lit::Str(lit), ..
						}) => lit.value(),
						_ => String::new(),
					};
					meta.deprecated = Some(note);
				}
				Meta::List(_) => {
					let mut note = String::new();
					let _ = attr.parse_nested_meta(|nested| {
						if nested.path.is_ident("note")
							&& let Ok(value) = nested.value()
							&& let Ok(lit) = value.parse::<syn::LitStr>()
						{
							note = lit.value();
						} else if let Ok(value) = nested.value() {
							let _ = value.parse::<Expr>();
						}
						Ok(())
					});
					meta.deprecated = Some(note);
				}
			}
		}
	}

	meta
}
