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

const SECRET_ENV_MARKERS: &[&str] = &[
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

const CLOAKING_HEADER_MARKERS: &[&str] = &[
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
	let is_build_script = file_path
		.and_then(Path::file_name)
		.is_some_and(|name| name == "build.rs");

	let mut visitor = AuditabilityVisitor {
		rules,
		is_build_script,
		findings: Vec::new(),
	};
	visitor.visit_file(file);
	visitor.findings
}

struct AuditabilityVisitor<'a> {
	rules: &'a LintRules,
	is_build_script: bool,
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

	fn check_eval_call(&mut self, call: &ExprCall) {
		if !self.enabled(Rule::NoDynamicEval) {
			return;
		}

		let path = call_path_string(&call.func);

		if is_dynamic_eval_path(&path) {
			self.push(
				Rule::NoDynamicEval,
				call.span(),
				format!("dynamic JavaScript execution via `{path}` defeats static verification"),
				"dynamic code execution",
				"replace dynamic eval with typed Rust / WebAssembly logic compiled into the \
				 verified bundle"
					.to_owned(),
			);
		}
	}

	fn check_inline_js_call(&mut self, call: &ExprCall) {
		if !self.enabled(Rule::NoOpaqueInlineJs) {
			return;
		}

		let path = call_path_string(&call.func);

		if !path.ends_with("RawHtml::trusted") {
			return;
		}

		let Some(first) = call.args.first() else {
			return;
		};

		if let Some(literal) = string_literal(first) {
			let lower = literal.to_ascii_lowercase();

			if lower.contains("<script") || lower.contains("javascript:") {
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
	}

	fn check_raw_env_secret(&mut self, call: &ExprCall) {
		if !self.enabled(Rule::NoRawEnvSecret) {
			return;
		}

		let path = call_path_string(&call.func);

		if !matches!(
			path.as_str(),
			"std::env::var" | "env::var" | "std::env::var_os" | "env::var_os"
		) {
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
		let lower = text.to_ascii_lowercase();

		if contains_unpinned_remote_script(&lower) {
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
		let Some(attr_val) = args.next().and_then(string_literal) else {
			return;
		};

		if matches!(attr_name.as_str(), "src" | "href") && is_remote_executable_url(&attr_val) {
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

	fn check_build_script_call(&mut self, call: &ExprCall) {
		if !self.is_build_script || !self.enabled(Rule::NoOpaqueBuildScript) {
			return;
		}

		let path = call_path_string(&call.func);

		if path.ends_with("Command::new")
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
			.any(|marker| path.contains(marker))
		{
			self.push(
				Rule::NoOpaqueBuildScript,
				call.span(),
				format!(
					"`build.rs` references network API `{path}`, breaking hermetic reproducible builds"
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

		let cond_text = collect_expr_text(&branch.cond).to_ascii_lowercase();
		let has_header = CLOAKING_HEADER_MARKERS
			.iter()
			.any(|marker| cond_text.contains(marker));
		let has_target = CLOAKING_TARGET_MARKERS
			.iter()
			.any(|marker| cond_text.contains(marker));

		if has_header && has_target {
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
		self.check_eval_call(call);
		self.check_inline_js_call(call);
		self.check_raw_env_secret(call);
		self.check_build_script_call(call);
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

fn call_path_string(expr: &Expr) -> String {
	let Expr::Path(expr_path) = expr else {
		return String::new();
	};
	expr_path
		.path
		.segments
		.iter()
		.map(|seg| seg.ident.to_string())
		.collect::<Vec<_>>()
		.join("::")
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

fn is_dynamic_eval_path(path: &str) -> bool {
	matches!(
		path,
		"eval"
			| "js_sys::eval"
			| "Function::new_no_args"
			| "Function::new_with_args"
			| "js_sys::Function::new_no_args"
			| "js_sys::Function::new_with_args"
	)
}

fn looks_like_secret_env(name: &str) -> bool {
	let upper = name.to_ascii_uppercase();
	SECRET_ENV_MARKERS
		.iter()
		.any(|marker| upper.contains(marker))
}

fn contains_unpinned_remote_script(lower: &str) -> bool {
	let has_remote_script = lower.contains("<script")
		&& (lower.contains("src=\"http://")
			|| lower.contains("src=\"https://")
			|| lower.contains("src='http://")
			|| lower.contains("src='https://"));
	has_remote_script && !lower.contains("integrity=")
}

fn is_remote_executable_url(url: &str) -> bool {
	let lower = url.to_ascii_lowercase();
	let is_remote = lower.starts_with("http://") || lower.starts_with("https://");
	let path_part = url.split('?').next().unwrap_or(url);
	let is_script_or_wasm = Path::new(path_part).extension().is_some_and(|ext| {
		ext.eq_ignore_ascii_case("js")
			|| ext.eq_ignore_ascii_case("mjs")
			|| ext.eq_ignore_ascii_case("wasm")
	});
	is_remote && is_script_or_wasm
}

fn is_opaque_build_binary(binary: &str) -> bool {
	let name = Path::new(binary)
		.file_name()
		.and_then(|s| s.to_str())
		.unwrap_or(binary)
		.to_ascii_lowercase();
	BUILD_SCRIPT_SHELL_BINARIES.contains(&name.as_str())
		|| matches!(
			name.as_str(),
			"curl" | "wget" | "python" | "python3" | "node"
		)
}

fn collect_expr_text(expr: &Expr) -> String {
	struct TextCollector(String);

	impl<'ast> Visit<'ast> for TextCollector {
		fn visit_lit_str(&mut self, lit: &'ast syn::LitStr) {
			self.0.push(' ');
			self.0.push_str(&lit.value());
		}

		fn visit_ident(&mut self, ident: &'ast proc_macro2::Ident) {
			self.0.push(' ');
			self.0.push_str(&ident.to_string());
		}
	}

	let mut collector = TextCollector(String::new());
	collector.visit_expr(expr);
	collector.0
}
