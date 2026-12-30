//! Sound single-pass ASCII SIMD pre-filter for strict anti-obfuscation and
//! `unsafe` audits.
//!
//! Classifies each Rust source file into [`ScanAction::Skip`],
//! [`ScanAction::CountUnsafeOnly`], or [`ScanAction::FullAst`] with zero false
//! negatives: `build.rs` always takes the full AST path, and string escapes
//! (`\xHH`, `\u{...}`, `\` line continuations) are decoded locally per escaped
//! string literal into a caller-owned reusable buffer rather than copying whole
//! source files.

mod escape;

use std::sync::OnceLock;

use escape::RawLiteral;
use escape::extract_quoted_literal;
use escape::extract_raw_literal;
use escape::find_closing_quote;
use escape::find_opening_quote;
use escape::unescape_ascii_into;
use regex::bytes::Regex;
use regex::bytes::RegexBuilder;
use regex::bytes::RegexSet;
use regex::bytes::RegexSetBuilder;

const PAT_UNSAFE: usize = 0;
const PAT_EVAL: usize = 1;
const PAT_NEW_NO_ARGS: usize = 2;
const PAT_NEW_WITH_ARGS: usize = 3;
const PAT_INLINE_JS: usize = 4;
const PAT_RAW_HTML: usize = 5;
const PAT_ENV: usize = 6;
const PAT_ATTR: usize = 7;

const PAT_SCRIPT: usize = 8;
const PAT_CLOAK_HDR: usize = 9;
const PAT_ESCAPE: usize = 10;

const BIT_SEC_SCRIPT: u8 = 1 << 0;
const BIT_SEC_JS_SCHEME: u8 = 1 << 1;
const BIT_SEC_HTTP: u8 = 1 << 2;
const BIT_SEC_SRC_EQ: u8 = 1 << 3;
const BIT_SEC_EXEC_EXT: u8 = 1 << 4;
const BIT_SEC_CLOAK_HDR: u8 = 1 << 5;
const BIT_SEC_CLOAK_TGT: u8 = 1 << 6;

const UNSAFE_FOLLOW_KEYWORDS: &[&[u8]] = &[
	b"fn", b"extern", b"async", b"const", b"impl", b"trait", b"auto", b"default",
];

/// Minimum analysis work required for one Rust source file under strict audit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScanAction {
	/// Neither anti-obfuscation rules nor `unsafe` constructs can match.
	Skip,
	/// No anti-obfuscation rules can match; only `unsafe` counting is needed.
	CountUnsafeOnly,
	/// Anti-obfuscation rules (or `build.rs`) may match; run full `syn` AST audit.
	FullAst,
}

fn primary_gate_regex() -> &'static Regex {
	static GATE: OnceLock<Regex> = OnceLock::new();
	GATE.get_or_init(|| {
		RegexBuilder::new(
			r"\bunsafe\b|\beval\b|\bnew_no_args\b|\bnew_with_args\b|inline_js|RawHtml|\benv\b|\battr\b|(?i)<script|(?i)user-agent|(?i)x-forwarded-for|(?i)x-real-ip|(?i)cf-connecting-ip|(?i)sec-ch-ua|\\(?:x|u\{|\r|\n)",
		)
		.unicode(false)
		.build()
		.expect("valid static primary gate regex")
	})
}

fn primary_set() -> &'static RegexSet {
	static SET: OnceLock<RegexSet> = OnceLock::new();
	SET.get_or_init(|| {
		RegexSetBuilder::new([
			r"\bunsafe\b",
			r"\beval\b",
			r"\bnew_no_args\b",
			r"\bnew_with_args\b",
			"inline_js",
			"RawHtml",
			r"\benv\b",
			r"\battr\b",
			"(?i)<script",
			"(?i)user-agent|x-forwarded-for|x-real-ip|cf-connecting-ip|sec-ch-ua",
			r"\\(?:x|u\{|\r|\n)",
		])
		.unicode(false)
		.build()
		.expect("valid static primary prefilter regex set")
	})
}

fn secondary_set() -> &'static RegexSet {
	static SET: OnceLock<RegexSet> = OnceLock::new();
	SET.get_or_init(|| {
		RegexSetBuilder::new([
			"(?i)<script",
			"(?i)javascript:",
			"(?i)https?://",
			"(?i)src=",
			r"(?i)\.(?:m?js|wasm)",
			"(?i)user-agent|x-forwarded-for|x-real-ip|cf-connecting-ip|sec-ch-ua",
			"(?i)googlebot|crawler|scanner|verifier|headless|playwright|puppeteer|leptoskit-verify|curl/",
		])
		.unicode(false)
		.build()
		.expect("valid static secondary prefilter regex set")
	})
}

fn escape_regex() -> &'static Regex {
	static REGEX: OnceLock<Regex> = OnceLock::new();
	REGEX.get_or_init(|| {
		RegexBuilder::new(r"\\(?:x|u\{|\r|\n)")
			.unicode(false)
			.build()
			.expect("valid static escape regex")
	})
}

fn secret_env_regex() -> &'static Regex {
	static REGEX: OnceLock<Regex> = OnceLock::new();
	REGEX.get_or_init(|| {
		RegexBuilder::new(
			"(?i)secret|token|password|passwd|private_key|api_key|signing_key|access_key|auth_key|cookie_key|database_url",
		)
		.unicode(false)
		.build()
		.expect("valid static secret env regex")
	})
}

/// Classifies `source` into [`ScanAction::Skip`],
/// [`ScanAction::CountUnsafeOnly`], or [`ScanAction::FullAst`] using an ASCII
/// SIMD fast gate followed by sound syntactic guards and localized escape
/// decoding into `scratch`.
#[must_use]
pub(crate) fn classify_source(
	source: &str,
	is_build_script: bool,
	scratch: &mut String,
) -> ScanAction {
	if is_build_script {
		return ScanAction::FullAst;
	}

	let bytes = source.as_bytes();

	// Fast short-circuiting SIMD gate rejects clean Rust files in one pass
	// before computing the full multi-pattern hit mask.
	if !primary_gate_regex().is_match(bytes) {
		return ScanAction::Skip;
	}

	let hits = primary_set().matches(bytes);

	if has_direct_obfuscation_trigger(source, &hits, scratch)
		|| has_string_obfuscation_trigger(source, &hits, scratch)
	{
		return ScanAction::FullAst;
	}

	if hits.matched(PAT_UNSAFE) && contains_unsafe_item_or_block(source) {
		return ScanAction::CountUnsafeOnly;
	}

	ScanAction::Skip
}

/// Checks identifier-driven anti-obfuscation rules (`eval`, JS `Function`
/// constructors, `#[wasm_bindgen(inline_js = ...)]`, and secret `env::var`).
fn has_direct_obfuscation_trigger(
	source: &str,
	hits: &regex::bytes::SetMatches,
	scratch: &mut String,
) -> bool {
	if has_eval_call_trigger(source, hits) {
		return true;
	}

	if hits.matched(PAT_INLINE_JS) && contains_wasm_bindgen_inline_js(source) {
		return true;
	}

	hits.matched(PAT_ENV) && contains_secret_env_call(source, scratch)
}

fn has_eval_call_trigger(source: &str, hits: &regex::bytes::SetMatches) -> bool {
	(hits.matched(PAT_EVAL) && contains_ident_call(source, "eval"))
		|| (hits.matched(PAT_NEW_NO_ARGS) && contains_ident_call(source, "new_no_args"))
		|| (hits.matched(PAT_NEW_WITH_ARGS) && contains_ident_call(source, "new_with_args"))
}

/// Checks whether `source` contains a `wasm_bindgen(...)` attribute list whose
/// balanced parentheses mention `inline_js`.
fn contains_wasm_bindgen_inline_js(source: &str) -> bool {
	let bytes = source.as_bytes();
	let mut offset = 0;

	while let Some(rel) = source[offset..].find("wasm_bindgen") {
		let start = offset + rel;
		let end = start + "wasm_bindgen".len();

		if is_ident_boundary(bytes, start, end) && wasm_bindgen_args_mention_inline_js(source, end)
		{
			return true;
		}

		offset = end;
	}

	false
}

fn wasm_bindgen_args_mention_inline_js(source: &str, after_ident: usize) -> bool {
	let bytes = source.as_bytes();
	let open = skip_ws_and_comments(bytes, after_ident);

	if bytes.get(open) != Some(&b'(') {
		return false;
	}

	let close = find_balanced_paren_end(bytes, open + 1);

	source[open + 1..close].contains("inline_js")
}

/// Finds the byte index matching the opening `(` just before `start`, skipping
/// quoted string literals so parentheses inside strings do not skew depth.
fn find_balanced_paren_end(bytes: &[u8], start: usize) -> usize {
	let mut pos = start;
	let mut depth = 1usize;

	while pos < bytes.len() && depth > 0 {
		match bytes[pos] {
			b'(' => {
				depth += 1;
				pos += 1;
			}
			b')' => {
				depth -= 1;
				pos += 1;
			}
			b'"' => pos = find_closing_quote(bytes, pos + 1),
			_ => pos += 1,
		}
	}

	pos.min(bytes.len())
}

const FLAG_RAW_HTML_TRUSTED: u8 = 1 << 0;
const FLAG_DOT_ATTR: u8 = 1 << 1;
const FLAG_CHECK_RAW: u8 = 1 << 2;
const FLAG_HAS_ESCAPE: u8 = 1 << 3;
const FLAG_HAS_IF: u8 = 1 << 4;

#[derive(Clone, Copy)]
struct StringRuleFlags(u8);

impl StringRuleFlags {
	fn from_hits(source: &str, hits: &regex::bytes::SetMatches) -> Self {
		let raw_html_trusted = hits.matched(PAT_RAW_HTML) && source.contains("trusted");
		let dot_attr = hits.matched(PAT_ATTR) && contains_dot_attr(source);
		let has_escape = hits.matched(PAT_ESCAPE);
		let check_raw =
			raw_html_trusted || dot_attr || hits.matched(PAT_SCRIPT) || hits.matched(PAT_CLOAK_HDR);
		let has_if =
			(hits.matched(PAT_CLOAK_HDR) || has_escape) && contains_whole_ident(source, "if");

		let mut bits = 0u8;

		if raw_html_trusted {
			bits |= FLAG_RAW_HTML_TRUSTED;
		}

		if dot_attr {
			bits |= FLAG_DOT_ATTR;
		}

		if check_raw {
			bits |= FLAG_CHECK_RAW;
		}

		if has_escape {
			bits |= FLAG_HAS_ESCAPE;
		}

		if has_if {
			bits |= FLAG_HAS_IF;
		}

		Self(bits)
	}

	const fn has(self, bit: u8) -> bool {
		(self.0 & bit) != 0
	}
}

/// Checks string-literal anti-obfuscation rules (remote `<script>`, `RawHtml`,
/// `.attr` executable URLs, and response cloaking) across both raw source and
/// localized decoded escape windows.
fn has_string_obfuscation_trigger(
	source: &str,
	hits: &regex::bytes::SetMatches,
	scratch: &mut String,
) -> bool {
	let flags = StringRuleFlags::from_hits(source, hits);

	if !flags.has(FLAG_CHECK_RAW) && !flags.has(FLAG_HAS_ESCAPE) {
		return false;
	}

	let mut mask = if flags.has(FLAG_CHECK_RAW) {
		secondary_mask(source.as_bytes())
	} else {
		0
	};

	if non_cloaking_triggers_match(mask, flags) {
		return true;
	}

	if flags.has(FLAG_HAS_ESCAPE) && merge_escaped_literal_bits(source, &mut mask, flags, scratch) {
		return true;
	}

	let both_cloak = BIT_SEC_CLOAK_HDR | BIT_SEC_CLOAK_TGT;

	flags.has(FLAG_HAS_IF)
		&& (mask & both_cloak == both_cloak)
		&& has_cloaking_if_condition(source, scratch)
}

fn merge_escaped_literal_bits(
	source: &str,
	mask: &mut u8,
	flags: StringRuleFlags,
	scratch: &mut String,
) -> bool {
	if scan_escaped_literals_mask(source, mask, flags, scratch) {
		return true;
	}

	// If an escaped literal introduced a trigger bit while raw `source` was
	// skipped, merge raw bits so mixed escaped+raw pairs (for example
	// `"user\x2dagent"` paired with unescaped `"googlebot"`) still match.
	if !flags.has(FLAG_CHECK_RAW) && *mask != 0 {
		*mask |= secondary_mask(source.as_bytes());

		return non_cloaking_triggers_match(*mask, flags);
	}

	false
}

fn secondary_mask(bytes: &[u8]) -> u8 {
	let matches = secondary_set().matches(bytes);
	let mut mask = 0u8;

	for idx in matches {
		mask |= 1u8 << idx;
	}

	mask
}

const fn non_cloaking_triggers_match(mask: u8, flags: StringRuleFlags) -> bool {
	let remote_script = (mask & (BIT_SEC_SCRIPT | BIT_SEC_SRC_EQ | BIT_SEC_HTTP))
		== (BIT_SEC_SCRIPT | BIT_SEC_SRC_EQ | BIT_SEC_HTTP);
	let raw_html_js =
		flags.has(FLAG_RAW_HTML_TRUSTED) && (mask & (BIT_SEC_SCRIPT | BIT_SEC_JS_SCHEME)) != 0;
	let dot_attr_exec = flags.has(FLAG_DOT_ATTR)
		&& (mask & (BIT_SEC_HTTP | BIT_SEC_EXEC_EXT)) == (BIT_SEC_HTTP | BIT_SEC_EXEC_EXT);

	remote_script || raw_html_js || dot_attr_exec
}

fn scan_escaped_literals_mask(
	source: &str,
	mask: &mut u8,
	flags: StringRuleFlags,
	scratch: &mut String,
) -> bool {
	let bytes = source.as_bytes();
	let escape_pat = escape_regex();
	let mut cursor = 0usize;

	while let Some(found) = escape_pat.find_at(bytes, cursor) {
		let esc_pos = found.start();
		let lit_start = find_opening_quote(bytes, esc_pos);
		let lit_end = find_closing_quote(bytes, esc_pos);
		unescape_ascii_into(&source[lit_start..lit_end], scratch);
		*mask |= secondary_mask(scratch.as_bytes());

		if non_cloaking_triggers_match(*mask, flags) {
			return true;
		}

		cursor = lit_end.max(found.end());
	}

	false
}

/// Checks whether any `if <cond> {` condition slice in `source` contains both
/// a cloaking request-header marker and a bot/verifier target marker (including
/// after decoding escapes inside the condition). Falls back conservatively to
/// `true` if a condition contains a nested `{` block expression.
fn has_cloaking_if_condition(source: &str, scratch: &mut String) -> bool {
	let bytes = source.as_bytes();
	let mut offset = 0usize;

	while let Some(rel) = source[offset..].find("if") {
		let start = offset + rel;
		let end = start + "if".len();

		if is_ident_boundary(bytes, start, end) && check_single_if_condition(source, end, scratch) {
			return true;
		}

		offset = end;
	}

	false
}

fn check_single_if_condition(source: &str, after_if: usize, scratch: &mut String) -> bool {
	let Some(cond_end) = find_if_condition_end(source.as_bytes(), after_if) else {
		return true;
	};
	let cond = &source[after_if..cond_end];

	condition_has_both_cloaking_markers(cond, scratch)
}

fn condition_has_both_cloaking_markers(cond: &str, scratch: &mut String) -> bool {
	let both = BIT_SEC_CLOAK_HDR | BIT_SEC_CLOAK_TGT;
	let mut mask = secondary_mask(cond.as_bytes());

	if mask & both == both {
		return true;
	}

	if escape_regex().is_match(cond.as_bytes()) {
		unescape_ascii_into(cond, scratch);
		mask |= secondary_mask(scratch.as_bytes());
	}

	mask & both == both
}

enum IfScanStep {
	Advance(usize),
	End(usize),
	AmbiguousBlock,
}

/// Finds the `{` opening the body of an `if` expression starting at `pos`.
/// Returns `None` conservatively if a nested block expression appears inside
/// the condition so cloaking inside block expressions can never be missed.
fn find_if_condition_end(bytes: &[u8], mut pos: usize) -> Option<usize> {
	let mut depth = 0usize;

	while pos < bytes.len() {
		match step_if_condition(bytes, pos, &mut depth) {
			IfScanStep::Advance(next) => pos = next,
			IfScanStep::End(end) => return Some(end),
			IfScanStep::AmbiguousBlock => return None,
		}
	}

	Some(bytes.len())
}

fn step_if_condition(bytes: &[u8], pos: usize, depth: &mut usize) -> IfScanStep {
	match bytes[pos] {
		b'(' | b'[' => {
			*depth += 1;
			IfScanStep::Advance(pos + 1)
		}
		b')' | b']' => {
			*depth = depth.saturating_sub(1);
			IfScanStep::Advance(pos + 1)
		}
		b'{' => step_if_open_brace(bytes, pos, depth),
		b'}' | b';' if *depth == 0 => IfScanStep::End(pos),
		b'}' => {
			*depth -= 1;
			IfScanStep::Advance(pos + 1)
		}
		b'/' => step_if_slash(bytes, pos),
		b'"' => IfScanStep::Advance(find_closing_quote(bytes, pos + 1)),
		_ => IfScanStep::Advance(pos + 1),
	}
}

fn step_if_open_brace(bytes: &[u8], pos: usize, depth: &mut usize) -> IfScanStep {
	if *depth > 0 {
		*depth += 1;

		return IfScanStep::Advance(pos + 1);
	}

	if prev_token_starts_expr_block(bytes, pos) {
		IfScanStep::AmbiguousBlock
	} else {
		IfScanStep::End(pos)
	}
}

fn step_if_slash(bytes: &[u8], pos: usize) -> IfScanStep {
	match bytes.get(pos + 1) {
		Some(b'/') => IfScanStep::Advance(skip_line_comment(bytes, pos + 2)),
		Some(b'*') => IfScanStep::Advance(skip_block_comment(bytes, pos + 2)),
		_ => IfScanStep::Advance(pos + 1),
	}
}

fn prev_token_starts_expr_block(bytes: &[u8], brace_pos: usize) -> bool {
	let mut end = brace_pos;

	while end > 0 && bytes[end - 1].is_ascii_whitespace() {
		end -= 1;
	}

	if end == 0 {
		return false;
	}

	if matches!(bytes[end - 1], b'=' | b'&' | b'|' | b'!' | b'(' | b',') {
		return true;
	}

	let mut start = end;

	while start > 0 && is_ascii_ident_byte(bytes[start - 1]) {
		start -= 1;
	}

	matches!(
		&bytes[start..end],
		b"if" | b"unsafe" | b"async" | b"const" | b"match" | b"else" | b"loop"
	)
}

/// Checks whether any `env::var(...)` or `env::var_os(...)` call has a string
/// literal first argument containing a secret marker (or an attribute/turbofish
/// form that requires full AST verification).
fn contains_secret_env_call(source: &str, scratch: &mut String) -> bool {
	let bytes = source.as_bytes();
	let mut offset = 0;

	while let Some(rel) = source[offset..].find("env") {
		let start = offset + rel;
		let end = start + "env".len();

		if is_ident_boundary(bytes, start, end)
			&& let Some(after_var) = env_var_end(bytes, end)
			&& env_call_may_read_secret(source, after_var, scratch)
		{
			return true;
		}

		offset = end;
	}

	false
}

fn env_var_end(bytes: &[u8], after_env: usize) -> Option<usize> {
	let sep = skip_ws_and_comments(bytes, after_env);

	if bytes.get(sep..sep + 2) != Some(b"::") {
		return None;
	}

	let name = skip_ws_and_comments(bytes, sep + 2);

	if starts_with_keyword(bytes, name, b"var_os") {
		return Some(name + "var_os".len());
	}

	if starts_with_keyword(bytes, name, b"var") {
		return Some(name + "var".len());
	}

	None
}

fn env_call_may_read_secret(source: &str, after_var: usize, scratch: &mut String) -> bool {
	let bytes = source.as_bytes();
	let open = skip_ws_and_comments(bytes, after_var);

	match bytes.get(open) {
		// Turbofish `env::var::<&str>(...)` falls back conservatively to full AST.
		Some(b':') => return true,
		Some(b'(') => {}
		_ => return false,
	}

	let arg_start = skip_ws_and_comments(bytes, open + 1);

	env_first_arg_may_read_secret(source, arg_start, scratch)
}

fn env_first_arg_may_read_secret(source: &str, arg_start: usize, scratch: &mut String) -> bool {
	match source.as_bytes().get(arg_start) {
		// An attribute on the literal (`env::var(#[allow(...)] "SECRET")`) falls back.
		Some(b'#') => true,

		Some(b'"') => match extract_quoted_literal(source, arg_start) {
			Some(lit) => literal_matches_secret(lit, true, scratch),
			None => true,
		},

		Some(b'r') => match extract_raw_literal(source, arg_start) {
			RawLiteral::Body(lit) => literal_matches_secret(lit, false, scratch),
			RawLiteral::Unclosed => true,
			RawLiteral::NotRaw => false,
		},

		_ => false,
	}
}

fn literal_matches_secret(lit: &str, may_have_escapes: bool, scratch: &mut String) -> bool {
	if secret_env_regex().is_match(lit.as_bytes()) {
		return true;
	}

	if may_have_escapes && lit.contains('\\') {
		unescape_ascii_into(lit, scratch);

		return secret_env_regex().is_match(scratch.as_bytes());
	}

	false
}

const fn is_ascii_ident_byte(byte: u8) -> bool {
	byte.is_ascii_alphanumeric() || byte == b'_'
}

fn is_ident_boundary(bytes: &[u8], start: usize, end: usize) -> bool {
	let before_ok = start == 0 || !is_ascii_ident_byte(bytes[start - 1]);
	let after_ok = end >= bytes.len() || !is_ascii_ident_byte(bytes[end]);

	before_ok && after_ok
}

fn starts_with_keyword(bytes: &[u8], index: usize, keyword: &[u8]) -> bool {
	let end = index + keyword.len();

	bytes.get(index..end) == Some(keyword)
		&& (end >= bytes.len() || !is_ascii_ident_byte(bytes[end]))
}

fn contains_whole_ident(source: &str, ident: &str) -> bool {
	let bytes = source.as_bytes();
	let mut offset = 0;

	while let Some(rel) = source[offset..].find(ident) {
		let start = offset + rel;
		let end = start + ident.len();

		if is_ident_boundary(bytes, start, end) {
			return true;
		}

		offset = end;
	}

	false
}

/// Checks whether `ident` appears as a whole identifier followed (after
/// optional whitespace/comments) by `(` or `::<` and not immediately preceded
/// by `fn`, matching function/method calls while ignoring definitions,
/// comments, variable names, and struct fields.
fn contains_ident_call(source: &str, ident: &str) -> bool {
	let bytes = source.as_bytes();
	let mut offset = 0;

	while let Some(rel) = source[offset..].find(ident) {
		let start = offset + rel;
		let end = start + ident.len();

		if is_ident_boundary(bytes, start, end)
			&& !preceded_by_fn_keyword(bytes, start)
			&& is_followed_by_call_syntax(bytes, end)
		{
			return true;
		}

		offset = end;
	}

	false
}

fn is_followed_by_call_syntax(bytes: &[u8], end: usize) -> bool {
	let next = skip_ws_and_comments(bytes, end);

	bytes.get(next) == Some(&b'(') || bytes.get(next..next + 2) == Some(b"::")
}

fn preceded_by_fn_keyword(bytes: &[u8], start: usize) -> bool {
	let mut end = start;

	while end > 0 && bytes[end - 1].is_ascii_whitespace() {
		end -= 1;
	}

	end >= 2 && &bytes[end - 2..end] == b"fn" && (end == 2 || !is_ascii_ident_byte(bytes[end - 3]))
}

/// Checks whether `source` contains an `unsafe` keyword followed (after
/// optional whitespace/comments) by a token that can begin an `unsafe` block,
/// function, impl, or trait.
fn contains_unsafe_item_or_block(source: &str) -> bool {
	let bytes = source.as_bytes();
	let mut offset = 0;

	while let Some(rel) = source[offset..].find("unsafe") {
		let start = offset + rel;
		let end = start + "unsafe".len();

		if is_ident_boundary(bytes, start, end) && unsafe_followed_by_item(bytes, end) {
			return true;
		}

		offset = end;
	}

	false
}

fn unsafe_followed_by_item(bytes: &[u8], after_unsafe: usize) -> bool {
	let pos = skip_ws_and_comments(bytes, after_unsafe);

	bytes.get(pos) == Some(&b'{')
		|| UNSAFE_FOLLOW_KEYWORDS
			.iter()
			.any(|keyword| starts_with_keyword(bytes, pos, keyword))
}

/// Searches for whole-identifier `attr` preceded by `.` (after optional
/// whitespace or comments), avoiding scanning every `.` in the file.
fn contains_dot_attr(source: &str) -> bool {
	let bytes = source.as_bytes();
	let mut offset = 0;

	while let Some(rel) = source[offset..].find("attr") {
		let start = offset + rel;
		let end = start + "attr".len();

		if is_ident_boundary(bytes, start, end) && preceded_by_dot_or_comment(bytes, start) {
			return true;
		}

		offset = end;
	}

	false
}

fn preceded_by_dot_or_comment(bytes: &[u8], start: usize) -> bool {
	let mut pos = start;
	let mut crossed_newline = false;

	while pos > 0 && bytes[pos - 1].is_ascii_whitespace() {
		if bytes[pos - 1] == b'\n' {
			crossed_newline = true;
		}

		pos -= 1;
	}

	if pos == 0 {
		return false;
	}

	// Direct `.attr`, `. /* comment */ attr`, or a line comment between `.` and `attr`.
	bytes[pos - 1] == b'.'
		|| (pos >= 2 && bytes[pos - 2] == b'*' && bytes[pos - 1] == b'/')
		|| (crossed_newline && line_has_comment(bytes, pos))
}

fn line_has_comment(bytes: &[u8], line_end: usize) -> bool {
	let mut start = line_end;

	while start > 0 && bytes[start - 1] != b'\n' {
		start -= 1;
	}

	bytes[start..line_end].windows(2).any(|w| w == b"//")
}

/// Advances `pos` past ASCII whitespace, `//` line comments, and nested
/// `/* ... */` block comments.
fn skip_ws_and_comments(bytes: &[u8], mut pos: usize) -> usize {
	loop {
		while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
			pos += 1;
		}

		if bytes.get(pos..pos + 2) == Some(b"//") {
			pos = skip_line_comment(bytes, pos + 2);
			continue;
		}

		if bytes.get(pos..pos + 2) == Some(b"/*") {
			pos = skip_block_comment(bytes, pos + 2);
			continue;
		}

		return pos;
	}
}

fn skip_line_comment(bytes: &[u8], mut pos: usize) -> usize {
	while pos < bytes.len() && bytes[pos] != b'\n' {
		pos += 1;
	}

	pos
}

fn skip_block_comment(bytes: &[u8], mut pos: usize) -> usize {
	let mut depth = 1usize;

	while pos < bytes.len() && depth > 0 {
		if bytes.get(pos..pos + 2) == Some(b"/*") {
			depth += 1;
			pos += 2;
		} else if bytes.get(pos..pos + 2) == Some(b"*/") {
			depth -= 1;
			pos += 2;
		} else {
			pos += 1;
		}
	}

	pos
}
