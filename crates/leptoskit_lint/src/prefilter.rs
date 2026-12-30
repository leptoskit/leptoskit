//! Sound single-pass ASCII Teddy SIMD pre-filter for strict anti-obfuscation
//! and `unsafe` audits.
//!
//! Classifies each Rust source file into [`ScanAction::Skip`],
//! [`ScanAction::CountUnsafeOnly`], or [`ScanAction::FullAst`] with zero false
//! negatives. Uses pure literal alternations (`Regex::find_at`, never
//! `RegexSet` or `\b` assertions) so `regex` compiles directly to AVX2/SSSE3
//! Teddy SIMD and inspects each candidate occurrence in place without rescanning
//! the file.

mod calls;
mod escape;

use std::sync::OnceLock;

use calls::contains_wasm_bindgen_inline_js;
use calls::dot_attr_exec_url_at;
use calls::env_call_at;
use calls::has_opaque_build_script_trigger;
use calls::ident_call_at;
use calls::is_comment_line_before;
use calls::raw_html_trusted_at;
use escape::find_closing_quote;
use escape::find_opening_quote;
use escape::unescape_ascii_into;
use regex::bytes::Regex;
use regex::bytes::RegexBuilder;

use crate::auditability::contains_ascii_icase;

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
	/// Anti-obfuscation rules may match; run full `syn` AST audit.
	FullAst,
}

/// Pure literal alternation compiled to Teddy SIMD without `\b` assertions so
/// clean files are rejected in one streaming pass at memory-bandwidth speed.
fn primary_scanner() -> &'static Regex {
	static REGEX: OnceLock<Regex> = OnceLock::new();
	REGEX.get_or_init(|| {
		RegexBuilder::new(
			r"unsafe|eval|new_no_args|new_with_args|inline_js|RawHtml|env|attr|<script|user-agent|x-forwarded-for|x-real-ip|cf-connecting-ip|sec-ch-ua|\\x|\\u\{|\\\n|\\\r",
		)
		.unicode(false)
		.case_insensitive(true)
		.build()
		.expect("valid static primary Teddy scanner")
	})
}

fn remote_script_src_regex() -> &'static Regex {
	static REGEX: OnceLock<Regex> = OnceLock::new();
	REGEX.get_or_init(|| {
		RegexBuilder::new(r#"src=\\?["']https?://"#)
			.unicode(false)
			.case_insensitive(true)
			.build()
			.expect("valid static remote script src regex")
	})
}

fn cloaking_header_regex() -> &'static Regex {
	static REGEX: OnceLock<Regex> = OnceLock::new();
	REGEX.get_or_init(|| {
		RegexBuilder::new("user-agent|x-forwarded-for|x-real-ip|cf-connecting-ip|sec-ch-ua")
			.unicode(false)
			.case_insensitive(true)
			.build()
			.expect("valid static cloaking header regex")
	})
}

fn cloaking_target_regex() -> &'static Regex {
	static REGEX: OnceLock<Regex> = OnceLock::new();
	REGEX.get_or_init(|| {
		RegexBuilder::new(
			"googlebot|crawler|scanner|verifier|headless|playwright|puppeteer|leptoskit-verify|curl/",
		)
		.unicode(false)
		.case_insensitive(true)
		.build()
		.expect("valid static cloaking target regex")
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

const FLAG_HAS_UNSAFE: u8 = 1 << 0;
const FLAG_HAS_CLOAK_HEADER: u8 = 1 << 1;
const FLAG_CHECKED_RAW_SCRIPT: u8 = 1 << 2;
const FLAG_CHECKED_INLINE_JS: u8 = 1 << 3;

#[derive(Default)]
struct ScanState {
	flags: u8,
	last_unescaped_end: usize,
}

impl ScanState {
	const fn has(&self, bit: u8) -> bool {
		(self.flags & bit) != 0
	}

	const fn set(&mut self, bit: u8) {
		self.flags |= bit;
	}
}

/// Classifies `source` into [`ScanAction::Skip`],
/// [`ScanAction::CountUnsafeOnly`], or [`ScanAction::FullAst`] in one Teddy
/// SIMD scan with local syntactic call-site verification and localized escape
/// decoding into `scratch`.
#[must_use]
pub(crate) fn classify_source(
	source: &str,
	is_build_script: bool,
	scratch: &mut String,
) -> ScanAction {
	if is_build_script && has_opaque_build_script_trigger(source, scratch) {
		return ScanAction::FullAst;
	}

	let bytes = source.as_bytes();
	let mut state = ScanState::default();

	for matched in primary_scanner().find_iter(bytes) {
		if handle_primary_match(
			source,
			bytes,
			matched.start(),
			matched.end(),
			&mut state,
			scratch,
		) {
			return ScanAction::FullAst;
		}
	}

	if state.has(FLAG_HAS_CLOAK_HEADER)
		&& contains_whole_ident(source, "if")
		&& has_cloaking_if_condition(source, scratch)
	{
		return ScanAction::FullAst;
	}

	if state.has(FLAG_HAS_UNSAFE) {
		ScanAction::CountUnsafeOnly
	} else {
		ScanAction::Skip
	}
}

#[derive(Clone, Copy)]
enum PrimaryHit {
	Unsafe,
	Env,
	Attr,
	Escape,
	RawScript,
	EvalCall,
	InlineJs,
	RawHtml,
	CloakHeader,
	Other,
}

fn classify_primary_hit(slice: &[u8]) -> PrimaryHit {
	match slice {
		b"unsafe" => PrimaryHit::Unsafe,
		b"env" => PrimaryHit::Env,
		b"attr" => PrimaryHit::Attr,
		b"eval" | b"new_no_args" | b"new_with_args" => PrimaryHit::EvalCall,
		b"inline_js" => PrimaryHit::InlineJs,
		b"RawHtml" => PrimaryHit::RawHtml,
		_ => classify_special_primary_hit(slice),
	}
}

fn classify_special_primary_hit(slice: &[u8]) -> PrimaryHit {
	match slice[0] {
		b'\\' => PrimaryHit::Escape,
		b'<' => PrimaryHit::RawScript,
		_ if is_cloaking_header_match(slice) => PrimaryHit::CloakHeader,
		_ => PrimaryHit::Other,
	}
}

/// Evaluates one Teddy match at `start..end` in place, returning `true` to
/// short-circuit immediately into [`ScanAction::FullAst`].
fn handle_primary_match(
	source: &str,
	bytes: &[u8],
	start: usize,
	end: usize,
	state: &mut ScanState,
	scratch: &mut String,
) -> bool {
	match classify_primary_hit(&bytes[start..end]) {
		PrimaryHit::Unsafe => {
			record_unsafe_if_present(bytes, start, end, state);
			false
		}
		PrimaryHit::Env => is_active_ident(bytes, start, end) && env_call_at(source, end, scratch),
		PrimaryHit::Attr => {
			is_active_ident(bytes, start, end) && dot_attr_exec_url_at(source, start, end, scratch)
		}
		PrimaryHit::Escape => handle_escape_match(source, bytes, start, state, scratch),
		PrimaryHit::RawScript => handle_raw_script_match(source, bytes, start, state),
		PrimaryHit::EvalCall => {
			is_active_ident(bytes, start, end) && ident_call_at(bytes, start, end)
		}
		PrimaryHit::InlineJs => check_inline_js_once(source, bytes, start, state),
		PrimaryHit::RawHtml => {
			!is_comment_line_before(bytes, start) && raw_html_trusted_at(source, end, scratch)
		}
		PrimaryHit::CloakHeader => {
			state.set(FLAG_HAS_CLOAK_HEADER);
			false
		}
		PrimaryHit::Other => false,
	}
}

fn is_active_ident(bytes: &[u8], start: usize, end: usize) -> bool {
	is_ident_boundary(bytes, start, end) && !is_comment_line_before(bytes, start)
}

fn record_unsafe_if_present(bytes: &[u8], start: usize, end: usize, state: &mut ScanState) {
	if !state.has(FLAG_HAS_UNSAFE)
		&& is_ident_boundary(bytes, start, end)
		&& unsafe_followed_by_item(bytes, end)
	{
		state.set(FLAG_HAS_UNSAFE);
	}
}

fn check_inline_js_once(source: &str, bytes: &[u8], start: usize, state: &mut ScanState) -> bool {
	if state.has(FLAG_CHECKED_INLINE_JS) || is_comment_line_before(bytes, start) {
		return false;
	}

	state.set(FLAG_CHECKED_INLINE_JS);

	contains_wasm_bindgen_inline_js(source)
}

fn is_cloaking_header_match(slice: &[u8]) -> bool {
	slice.eq_ignore_ascii_case(b"user-agent")
		|| slice.eq_ignore_ascii_case(b"x-forwarded-for")
		|| slice.eq_ignore_ascii_case(b"x-real-ip")
		|| slice.eq_ignore_ascii_case(b"cf-connecting-ip")
		|| slice.eq_ignore_ascii_case(b"sec-ch-ua")
}

fn handle_raw_script_match(
	source: &str,
	bytes: &[u8],
	start: usize,
	state: &mut ScanState,
) -> bool {
	if state.has(FLAG_CHECKED_RAW_SCRIPT) {
		return false;
	}

	if !remote_script_src_regex().is_match(&bytes[start..]) {
		state.set(FLAG_CHECKED_RAW_SCRIPT);

		return false;
	}

	// If `integrity=` does not appear anywhere after `<script`, any remote
	// `src="http..."` is definitely unpinned. If `integrity=` appears, check
	// only the enclosing normal literal when unambiguous, else fall back.
	if !contains_ascii_icase(&source[start..], b"integrity=") {
		return true;
	}

	let lit_start = find_opening_quote(bytes, start);
	let lit_end = find_closing_quote(bytes, start);

	if lit_start > 0 && bytes[lit_start] == b'"' && lit_end <= bytes.len() && lit_start < start {
		let lit = &source[lit_start..lit_end];

		return remote_script_src_regex().is_match(lit.as_bytes())
			&& !contains_ascii_icase(lit, b"integrity=");
	}

	true
}

fn handle_escape_match(
	source: &str,
	bytes: &[u8],
	esc_pos: usize,
	state: &mut ScanState,
	scratch: &mut String,
) -> bool {
	if esc_pos < state.last_unescaped_end {
		return false;
	}

	let lit_start = find_opening_quote(bytes, esc_pos);
	let lit_end = find_closing_quote(bytes, esc_pos);
	state.last_unescaped_end = lit_end;
	unescape_ascii_into(&source[lit_start..lit_end], scratch);

	if contains_ascii_icase(scratch, b"<script")
		&& remote_script_src_regex().is_match(scratch.as_bytes())
		&& !contains_ascii_icase(scratch, b"integrity=")
	{
		return true;
	}

	if !state.has(FLAG_HAS_CLOAK_HEADER) && cloaking_header_regex().is_match(scratch.as_bytes()) {
		state.set(FLAG_HAS_CLOAK_HEADER);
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

		if is_ident_boundary(bytes, start, end)
			&& !is_comment_line_before(bytes, start)
			&& check_single_if_condition(source, end, scratch)
		{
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
	let mut has_hdr = cloaking_header_regex().is_match(cond.as_bytes());
	let mut has_tgt = cloaking_target_regex().is_match(cond.as_bytes());

	if has_hdr && has_tgt {
		return true;
	}

	if escape_regex().is_match(cond.as_bytes()) {
		unescape_ascii_into(cond, scratch);
		has_hdr |= cloaking_header_regex().is_match(scratch.as_bytes());
		has_tgt |= cloaking_target_regex().is_match(scratch.as_bytes());
	}

	has_hdr && has_tgt
}

enum IfScanStep {
	Advance(usize),
	End(usize),
	AmbiguousBlock,
}

fn find_if_condition_end(bytes: &[u8], start: usize) -> Option<usize> {
	let mut pos = start;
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

pub(super) const fn is_ascii_ident_byte(byte: u8) -> bool {
	byte.is_ascii_alphanumeric() || byte == b'_'
}

pub(super) fn is_ident_boundary(bytes: &[u8], start: usize, end: usize) -> bool {
	let before_ok = start == 0 || !is_ascii_ident_byte(bytes[start - 1]);
	let after_ok = end >= bytes.len() || !is_ascii_ident_byte(bytes[end]);

	before_ok && after_ok
}

pub(super) fn starts_with_keyword(bytes: &[u8], index: usize, keyword: &[u8]) -> bool {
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

fn unsafe_followed_by_item(bytes: &[u8], after_unsafe: usize) -> bool {
	let pos = skip_ws_and_comments(bytes, after_unsafe);

	bytes.get(pos) == Some(&b'{')
		|| UNSAFE_FOLLOW_KEYWORDS
			.iter()
			.any(|keyword| starts_with_keyword(bytes, pos, keyword))
}

/// Advances `pos` past ASCII whitespace, `//` line comments, and nested
/// `/* ... */` block comments.
pub(super) fn skip_ws_and_comments(bytes: &[u8], mut pos: usize) -> usize {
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
