//! Anti-obfuscation and verification-auditability lint rules.
//!
//! These six rules detect patterns that hide behavior from static source
//! inspection, break reproducible builds, load mutable remote code, or cloak
//! responses differently for verification agents vs real users:
//! - `no_dynamic_eval`
//! - `no_opaque_inline_js`
//! - `no_unpinned_external_assets`
//! - `no_raw_env_secret`
//! - `no_response_cloaking`
//! - `no_opaque_build_script`

use std::path::Path;

use leptoskit_config::LintLevel;
use leptoskit_config::LintRules;
use proc_macro2::Span;
use syn::Attribute;
use syn::Expr;
use syn::ExprCall;
use syn::ExprIf;
use syn::ExprLit;
use syn::ExprMethodCall;
use syn::Lit;
use syn::spanned::Spanned as _;
use syn::visit::Visit;

use crate::Finding;
use crate::Rule;

pub(crate) const SECRET_ENV_MARKERS: &[&str] = &[
	"SECRET",
	"TOKEN",
	"PASSWORD",
	"PASSWD",
	"PRIVATE_KEY",
	"API_KEY",
	"SIGNING_KEY",
	"ACCESS_KEY",
	"AUTH_KEY",
	"COOKIE_KEY",
	"DATABASE_URL",
];

pub(crate) const CLOAKING_HEADER_MARKERS: &[&str] = &[
	"user-agent",
	"x-forwarded-for",
	"x-real-ip",
	"cf-connecting-ip",
	"sec-ch-ua",
];

const CLOAKING_TARGET_MARKERS: &[&str] = &[
	"googlebot",
	"crawler",
	"scanner",
	"verifier",
	"headless",
	"playwright",
	"puppeteer",
	"leptoskit-verify",
	"curl/",
];

const BUILD_SCRIPT_NETWORK_MARKERS: &[&str] = &[
	"reqwest",
	"ureq",
	"TcpStream",
	"curl",
	"wget",
	"http://",
	"https://",
];

const BUILD_SCRIPT_SHELL_BINARIES: &[&str] = &["sh", "bash", "zsh", "cmd", "powershell", "pwsh"];

/// Checks `file` against any enabled anti-obfuscation rules in `rules`.
#[must_use]
pub(crate) fn check_auditability(
	file: &syn::File,
	file_path: Option<&Path>,
	rules: &LintRules,
) -> Vec<Finding> {
	check_auditability_and_unsafe(file, file_path, rules, false).0
}

/// Checks `file` against enabled anti-obfuscation rules and optionally counts
/// `unsafe` blocks, functions, traits, and impls in the same AST traversal.
#[must_use]
pub(crate) fn check_auditability_and_unsafe(
	file: &syn::File,
	file_path: Option<&Path>,
	rules: &LintRules,
	count_unsafe: bool,
) -> (Vec<Finding>, usize) {
	let is_build_script = file_path
		.and_then(Path::file_name)
		.is_some_and(|name| name == "build.rs");

	let mut visitor = AuditabilityVisitor {
		rules,
		is_build_script,
		count_unsafe,
		unsafe_occurrences: 0,
		findings: Vec::new(),
	};
	visitor.visit_file(file);
	(visitor.findings, visitor.unsafe_occurrences)
}

struct AuditabilityVisitor<'a> {
	rules: &'a LintRules,
	is_build_script: bool,
	count_unsafe: bool,
	unsafe_occurrences: usize,
	findings: Vec<Finding>,
}

impl AuditabilityVisitor<'_> {
	fn enabled(&self, rule: Rule) -> bool {
		rule.level(self.rules) != LintLevel::Allow
	}

	fn push(&mut self, rule: Rule, span: Span, message: String, label: &str, help: String) {
		self.findings.push(Finding {
			rule,
			start: span.start().into(),
			end: span.end().into(),
			message,
			label: label.to_owned(),
			help,
		});
	}

	fn check_eval_call(&mut self, call: &ExprCall, path: &syn::Path) {
		if !self.enabled(Rule::NoDynamicEval) {
			return;
		}

		if let Some(matched) = match_dynamic_eval_path(path) {
			self.push(
				Rule::NoDynamicEval,
				call.span(),
				format!("dynamic JavaScript execution via `{matched}` defeats static verification"),
				"dynamic code execution",
				"replace dynamic eval with typed Rust / WebAssembly logic compiled into the \
				 verified bundle"
					.to_owned(),
			);
		}
	}

	fn check_inline_js_call(&mut self, call: &ExprCall, path: &syn::Path) {
		if !self.enabled(Rule::NoOpaqueInlineJs) || !path_ends_with_raw_html_trusted(path) {
			return;
		}

		let Some(first) = call.args.first() else {
			return;
		};

		if let Some(literal) = string_literal(first)
			&& (contains_ascii_icase(&literal, b"<script")
				|| contains_ascii_icase(&literal, b"javascript:"))
		{
			self.push(
				Rule::NoOpaqueInlineJs,
				call.span(),
				"`RawHtml::trusted` embeds executable JavaScript outside the verified bundle"
					.to_owned(),
				"opaque inline JavaScript",
				"move interactive behavior into compiled Rust components or a static asset \
				 covered by Subresource Integrity"
					.to_owned(),
			);
		}
	}

	fn check_raw_env_secret(&mut self, call: &ExprCall, path: &syn::Path) {
		if !self.enabled(Rule::NoRawEnvSecret) || !is_raw_env_var_path(path) {
			return;
		}

		let Some(var_name) = call.args.first().and_then(string_literal) else {
			return;
		};

		if looks_like_secret_env(&var_name) {
			self.push(
				Rule::NoRawEnvSecret,
				call.span(),
				format!(
					"direct `env::var({var_name:?})` reads a secret outside declared capability loading"
				),
				"undeclared raw secret env read",
				format!(
					"declare `{var_name}` under `[verify.capabilities.secrets]` in `leptoskit.toml` \
					 and load it through a single audited secret loader or `monosecret`"
				),
			);
		}
	}

	fn check_unpinned_external_lit(&mut self, literal: &ExprLit) {
		if !self.enabled(Rule::NoUnpinnedExternalAssets) {
			return;
		}

		let Lit::Str(value) = &literal.lit else {
			return;
		};
		let text = value.value();

		if contains_unpinned_remote_script(&text) {
			self.push(
				Rule::NoUnpinnedExternalAssets,
				literal.span(),
				"external script or stylesheet URL loaded without Subresource Integrity (`integrity=`)"
					.to_owned(),
				"unpinned remote executable asset",
				"bundle the asset locally or pin an immutable `integrity=\"sha384-...\"` digest \
				 and declare the origin in `[verify.capabilities].egress`"
					.to_owned(),
			);
		}
	}

	fn check_unpinned_attr_call(&mut self, call: &ExprMethodCall) {
		if !self.enabled(Rule::NoUnpinnedExternalAssets) || call.method != "attr" {
			return;
		}

		let mut args = call.args.iter();
		let Some(attr_name) = args.next().and_then(string_literal) else {
			return;
		};

		if !matches!(attr_name.as_str(), "src" | "href") {
			return;
		}

		let Some(attr_val) = args.next().and_then(string_literal) else {
			return;
		};

		if is_remote_executable_url(&attr_val) {
			self.push(
				Rule::NoUnpinnedExternalAssets,
				call.span(),
				format!(
					"external `{attr_name}` URL `{attr_val}` loads remote code outside the asset manifest"
				),
				"unpinned external asset URL",
				"self-host the script/stylesheet inside the verified asset tree or pin it with \
				 `ShellOptions::asset_integrity`"
					.to_owned(),
			);
		}
	}

	fn check_build_script_call(&mut self, call: &ExprCall, path: &syn::Path) {
		if !self.is_build_script || !self.enabled(Rule::NoOpaqueBuildScript) {
			return;
		}

		let path_str = format_path(path);

		if path_str.ends_with("Command::new")
			&& let Some(binary) = call.args.first().and_then(string_literal)
			&& is_opaque_build_binary(&binary)
		{
			self.push(
				Rule::NoOpaqueBuildScript,
				call.span(),
				format!(
					"`build.rs` spawns `{binary}`, which can fetch network inputs or obscure code generation"
				),
				"opaque build script command",
				"keep `build.rs` deterministic and offline; commit generated inputs or use pure \
				 Rust codegen"
					.to_owned(),
			);

			return;
		}

		if BUILD_SCRIPT_NETWORK_MARKERS
			.iter()
			.any(|marker| path_str.contains(marker))
		{
			self.push(
				Rule::NoOpaqueBuildScript,
				call.span(),
				format!(
					"`build.rs` references network API `{path_str}`, breaking hermetic reproducible builds"
				),
				"network access in build script",
				"remove network calls from `build.rs` so offline reproducible builds succeed"
					.to_owned(),
			);
		}
	}

	fn check_cloaking_branch(&mut self, branch: &ExprIf) {
		if !self.enabled(Rule::NoResponseCloaking) {
			return;
		}

		if expr_has_cloaking_markers(&branch.cond) {
			self.push(
				Rule::NoResponseCloaking,
				branch.if_token.span,
				"conditional branch inspects request identity headers to alter behavior for bots or verifiers"
					.to_owned(),
				"potential response cloaking",
				"serve identical application code and verification artifacts regardless of \
				 `User-Agent`, IP address, or client hints"
					.to_owned(),
			);
		}
	}
}

impl<'ast> Visit<'ast> for AuditabilityVisitor<'_> {
	fn visit_expr_unsafe(&mut self, node: &'ast syn::ExprUnsafe) {
		if self.count_unsafe {
			self.unsafe_occurrences += 1;
		}

		syn::visit::visit_expr_unsafe(self, node);
	}

	fn visit_item_fn(&mut self, node: &'ast syn::ItemFn) {
		if self.count_unsafe && matches!(node.sig.safety, syn::Safety::Unsafe(_)) {
			self.unsafe_occurrences += 1;
		}

		syn::visit::visit_item_fn(self, node);
	}

	fn visit_item_impl(&mut self, node: &'ast syn::ItemImpl) {
		if self.count_unsafe && node.unsafety.is_some() {
			self.unsafe_occurrences += 1;
		}

		syn::visit::visit_item_impl(self, node);
	}

	fn visit_item_trait(&mut self, node: &'ast syn::ItemTrait) {
		if self.count_unsafe && node.unsafety.is_some() {
			self.unsafe_occurrences += 1;
		}

		syn::visit::visit_item_trait(self, node);
	}

	fn visit_attribute(&mut self, attr: &'ast Attribute) {
		if self.enabled(Rule::NoOpaqueInlineJs)
			&& attr
				.path()
				.segments
				.last()
				.is_some_and(|seg| seg.ident == "wasm_bindgen")
			&& let syn::Meta::List(list) = &attr.meta
			&& list.tokens.to_string().contains("inline_js")
		{
			self.push(
				Rule::NoOpaqueInlineJs,
				attr.span(),
				"`#[wasm_bindgen(inline_js = ...)]` hides raw JavaScript inside Rust attributes"
					.to_owned(),
				"opaque inline JavaScript attribute",
				"use typed `web_sys` bindings or an audited static JS module covered by SRI"
					.to_owned(),
			);
		}

		syn::visit::visit_attribute(self, attr);
	}

	fn visit_expr_call(&mut self, call: &'ast ExprCall) {
		if let Expr::Path(expr_path) = call.func.as_ref() {
			let path = &expr_path.path;
			self.check_eval_call(call, path);
			self.check_inline_js_call(call, path);
			self.check_raw_env_secret(call, path);
			self.check_build_script_call(call, path);
		}

		syn::visit::visit_expr_call(self, call);
	}

	fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
		if self.enabled(Rule::NoDynamicEval) && call.method == "eval" {
			self.push(
				Rule::NoDynamicEval,
				call.span(),
				"method call `.eval(...)` executes dynamic code at runtime".to_owned(),
				"dynamic eval call",
				"remove dynamic `.eval(...)` and express behavior in compiled Rust".to_owned(),
			);
		}

		self.check_unpinned_attr_call(call);
		syn::visit::visit_expr_method_call(self, call);
	}

	fn visit_expr_lit(&mut self, literal: &'ast ExprLit) {
		self.check_unpinned_external_lit(literal);
		syn::visit::visit_expr_lit(self, literal);
	}

	fn visit_expr_if(&mut self, branch: &'ast ExprIf) {
		self.check_cloaking_branch(branch);
		syn::visit::visit_expr_if(self, branch);
	}
}

fn format_path(path: &syn::Path) -> String {
	use std::fmt::Write as _;

	let mut out = String::new();

	for (index, seg) in path.segments.iter().enumerate() {
		if index > 0 {
			out.push_str("::");
		}

		let _ = write!(out, "{}", seg.ident);
	}

	out
}

const DYNAMIC_EVAL_PATHS: &[(&[&str], &str)] = &[
	(&["eval"], "eval"),
	(&["js_sys", "eval"], "js_sys::eval"),
	(&["Function", "new_no_args"], "Function::new_no_args"),
	(&["Function", "new_with_args"], "Function::new_with_args"),
	(
		&["js_sys", "Function", "new_no_args"],
		"js_sys::Function::new_no_args",
	),
	(
		&["js_sys", "Function", "new_with_args"],
		"js_sys::Function::new_with_args",
	),
];

fn path_matches_segments(path: &syn::Path, expected: &[&str]) -> bool {
	path.segments.len() == expected.len()
		&& path
			.segments
			.iter()
			.zip(expected)
			.all(|(seg, name)| seg.ident == *name)
}

fn match_dynamic_eval_path(path: &syn::Path) -> Option<&'static str> {
	DYNAMIC_EVAL_PATHS
		.iter()
		.find(|(expected, _)| path_matches_segments(path, expected))
		.map(|(_, label)| *label)
}

fn path_ends_with_raw_html_trusted(path: &syn::Path) -> bool {
	let len = path.segments.len();

	if len < 2 || path.segments[len - 1].ident != "trusted" {
		return false;
	}

	let prev = &path.segments[len - 2].ident;
	prev == "RawHtml" || prev.to_string().ends_with("RawHtml")
}

fn is_raw_env_var_path(path: &syn::Path) -> bool {
	let segs = &path.segments;

	match segs.len() {
		2 => segs[0].ident == "env" && (segs[1].ident == "var" || segs[1].ident == "var_os"),
		3 => {
			segs[0].ident == "std"
				&& segs[1].ident == "env"
				&& (segs[2].ident == "var" || segs[2].ident == "var_os")
		}
		_ => false,
	}
}

fn string_literal(expr: &Expr) -> Option<String> {
	let Expr::Lit(ExprLit {
		lit: Lit::Str(value),
		..
	}) = expr
	else {
		return None;
	};
	Some(value.value())
}

fn looks_like_secret_env(name: &str) -> bool {
	SECRET_ENV_MARKERS
		.iter()
		.any(|marker| contains_ascii_icase(name, marker.as_bytes()))
}

fn contains_unpinned_remote_script(text: &str) -> bool {
	if !contains_ascii_icase(text, b"<script") {
		return false;
	}

	let has_remote_src = contains_ascii_icase(text, b"src=\"http://")
		|| contains_ascii_icase(text, b"src=\"https://")
		|| contains_ascii_icase(text, b"src='http://")
		|| contains_ascii_icase(text, b"src='https://");
	has_remote_src && !contains_ascii_icase(text, b"integrity=")
}

fn is_remote_executable_url(url: &str) -> bool {
	let is_remote =
		starts_with_ascii_icase(url, b"http://") || starts_with_ascii_icase(url, b"https://");

	if !is_remote {
		return false;
	}

	let path_part = url.split('?').next().unwrap_or(url);
	Path::new(path_part).extension().is_some_and(|ext| {
		ext.eq_ignore_ascii_case("js")
			|| ext.eq_ignore_ascii_case("mjs")
			|| ext.eq_ignore_ascii_case("wasm")
	})
}

fn is_opaque_build_binary(binary: &str) -> bool {
	let name = Path::new(binary)
		.file_name()
		.and_then(|s| s.to_str())
		.unwrap_or(binary);
	BUILD_SCRIPT_SHELL_BINARIES
		.iter()
		.any(|shell| name.eq_ignore_ascii_case(shell))
		|| name.eq_ignore_ascii_case("curl")
		|| name.eq_ignore_ascii_case("wget")
		|| name.eq_ignore_ascii_case("python")
		|| name.eq_ignore_ascii_case("python3")
		|| name.eq_ignore_ascii_case("node")
}

/// Checks whether `expr` contains both a cloaking request-header marker and a
/// cloaking bot/verifier target marker without allocating a concatenated string.
///
/// Because every [`CLOAKING_HEADER_MARKERS`] entry contains `-` (illegal in Rust
/// identifiers), header markers can only appear in string literals. Phase 1
/// scans string literals only, skipping 99%+ of `if` conditions with zero
/// identifier stringification. Phase 2 runs only when a header marker matched
/// but a target marker has not yet been seen in literals.
fn expr_has_cloaking_markers(expr: &Expr) -> bool {
	struct LitScanner {
		has_header: bool,
		has_target: bool,
	}

	impl<'ast> Visit<'ast> for LitScanner {
		fn visit_lit_str(&mut self, lit: &'ast syn::LitStr) {
			if self.has_header && self.has_target {
				return;
			}

			let value = lit.value();

			if !self.has_header
				&& CLOAKING_HEADER_MARKERS
					.iter()
					.any(|marker| contains_ascii_icase(&value, marker.as_bytes()))
			{
				self.has_header = true;
			}

			if !self.has_target
				&& CLOAKING_TARGET_MARKERS
					.iter()
					.any(|marker| contains_ascii_icase(&value, marker.as_bytes()))
			{
				self.has_target = true;
			}
		}
	}

	let mut lit_scanner = LitScanner {
		has_header: false,
		has_target: false,
	};
	lit_scanner.visit_expr(expr);

	if !lit_scanner.has_header {
		return false;
	}

	if lit_scanner.has_target {
		return true;
	}

	struct IdentTargetScanner {
		has_target: bool,
	}

	impl<'ast> Visit<'ast> for IdentTargetScanner {
		fn visit_ident(&mut self, ident: &'ast proc_macro2::Ident) {
			if self.has_target {
				return;
			}

			let text = ident.to_string();

			if CLOAKING_TARGET_MARKERS
				.iter()
				.any(|marker| contains_ascii_icase(&text, marker.as_bytes()))
			{
				self.has_target = true;
			}
		}
	}

	let mut ident_scanner = IdentTargetScanner { has_target: false };
	ident_scanner.visit_expr(expr);
	ident_scanner.has_target
}

#[inline]
fn starts_with_ascii_icase(haystack: &str, prefix: &[u8]) -> bool {
	haystack
		.as_bytes()
		.get(..prefix.len())
		.is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

#[inline]
pub(crate) fn contains_ascii_icase(haystack: &str, needle: &[u8]) -> bool {
	let hay = haystack.as_bytes();
	let needle_len = needle.len();

	if needle_len == 0 {
		return true;
	}

	if hay.len() < needle_len {
		return false;
	}

	let first_lower = needle[0].to_ascii_lowercase();
	let first_upper = first_lower.to_ascii_uppercase();
	let last_start = hay.len() - needle_len;
	let mut pos = 0;

	while pos <= last_start {
		let byte = hay[pos];

		if (byte == first_lower || byte == first_upper)
			&& hay[pos..pos + needle_len].eq_ignore_ascii_case(needle)
		{
			return true;
		}

		pos += 1;
	}

	false
}
