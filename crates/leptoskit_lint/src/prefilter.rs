//! Sound byte-level pre-filter for strict anti-obfuscation and `unsafe` audits.
//!
//! Skips full `syn::parse_file` AST parsing on Rust files that cannot possibly
//! trigger any anti-obfuscation rule or `unsafe` count while preserving zero
//! false negatives (always parsing `build.rs` and unescaping `\x`, `\u{}`, and
//! `\` line continuations before checking string-literal markers).

use crate::auditability::CLOAKING_HEADER_MARKERS;
use crate::auditability::SECRET_ENV_MARKERS;
use crate::auditability::contains_ascii_icase;

const MAX_UNICODE_HEX_DIGITS: u32 = 6;
const ASCII_MAX: u32 = 0x7f;

/// Sound byte-level pre-filter deciding whether `source` could possibly trigger
/// any anti-obfuscation finding or `unsafe` occurrence under strict audit rules.
///
/// Always returns `true` for `build.rs` files. For files containing Rust string
/// escapes (`\x`, `\u{`, or `\` line continuations), unescapes ASCII sequences
/// and re-checks all string-literal triggers so obfuscated literals can never
/// bypass full AST analysis.
#[must_use]
pub(crate) fn needs_ast_scan(source: &str, is_build_script: bool) -> bool {
	if is_build_script {
		return true;
	}

	if contains_unsafe_item_or_block(source)
		|| contains_whole_ident(source, "eval")
		|| source.contains("new_no_args")
		|| source.contains("new_with_args")
		|| source.contains("inline_js")
		|| source.contains("RawHtml")
	{
		return true;
	}

	let has_env_var = contains_env_var_tokens(source);
	let has_dot_attr = contains_dot_attr(source);

	if string_triggers_match(source, has_env_var, has_dot_attr) {
		return true;
	}

	if !has_string_escape_or_continuation(source) {
		return false;
	}

	let unescaped = unescape_ascii_for_prefilter(source);
	string_triggers_match(&unescaped, has_env_var, has_dot_attr)
}

fn string_triggers_match(text: &str, has_env_var: bool, has_dot_attr: bool) -> bool {
	if contains_ascii_icase(text, b"<script") {
		return true;
	}

	if has_env_var
		&& SECRET_ENV_MARKERS
			.iter()
			.any(|marker| contains_ascii_icase(text, marker.as_bytes()))
	{
		return true;
	}

	if has_dot_attr
		&& (contains_ascii_icase(text, b"http://") || contains_ascii_icase(text, b"https://"))
	{
		return true;
	}

	CLOAKING_HEADER_MARKERS
		.iter()
		.any(|marker| contains_ascii_icase(text, marker.as_bytes()))
}

fn has_string_escape_or_continuation(source: &str) -> bool {
	source.contains("\\x")
		|| source.contains("\\u{")
		|| source.contains("\\\n")
		|| source.contains("\\\r")
}

/// Decodes Rust string line continuations (`\` + newline + indentation),
/// `\xHH`, and `\u{...}` ASCII escapes into a scratch string so obfuscated
/// string literals still trigger [`string_triggers_match`].
fn unescape_ascii_for_prefilter(source: &str) -> String {
	let bytes = source.as_bytes();
	let mut out = String::with_capacity(bytes.len());
	let mut pos = 0;

	while pos < bytes.len() {
		if bytes[pos] == b'\\' && pos + 1 < bytes.len() {
			pos = decode_escape_step(bytes, pos, &mut out);
			continue;
		}

		if bytes[pos].is_ascii() {
			out.push(bytes[pos] as char);
		}

		pos += 1;
	}

	out
}

/// Decodes a single backslash sequence starting at `pos`, returning the next
/// byte offset to inspect.
fn decode_escape_step(bytes: &[u8], pos: usize, out: &mut String) -> usize {
	match bytes[pos + 1] {
		b'\\' => {
			out.push('\\');
			pos + 2
		}
		b'\n' | b'\r' => skip_continuation_ws(bytes, pos + 2),
		b'x' => decode_hex_step(bytes, pos, out),
		b'u' if bytes.get(pos + 2) == Some(&b'{') => decode_unicode_step(bytes, pos, out),
		_ => {
			out.push('\\');
			pos + 1
		}
	}
}

fn skip_continuation_ws(bytes: &[u8], mut pos: usize) -> usize {
	while pos < bytes.len() && matches!(bytes[pos], b' ' | b'\t' | b'\n' | b'\r') {
		pos += 1;
	}

	pos
}

fn decode_hex_step(bytes: &[u8], pos: usize, out: &mut String) -> usize {
	let Some((val, next)) = parse_hex_escape(bytes, pos + 2) else {
		out.push('\\');
		return pos + 1;
	};

	if u32::from(val) <= ASCII_MAX {
		out.push(val as char);
	}

	next
}

fn decode_unicode_step(bytes: &[u8], pos: usize, out: &mut String) -> usize {
	let Some((val, next)) = parse_unicode_escape(bytes, pos + 3) else {
		out.push('\\');
		return pos + 1;
	};

	if val <= ASCII_MAX {
		out.push(val as u8 as char);
	}

	next
}

fn parse_hex_escape(bytes: &[u8], start: usize) -> Option<(u8, usize)> {
	let hi = hex_nibble(*bytes.get(start)?)?;
	let lo = hex_nibble(*bytes.get(start + 1)?)?;
	Some(((hi << 4) | lo, start + 2))
}

fn parse_unicode_escape(bytes: &[u8], mut pos: usize) -> Option<(u32, usize)> {
	let mut val = 0u32;
	let mut digits = 0u32;

	while pos < bytes.len() {
		let byte = bytes[pos];

		if byte == b'}' {
			return (digits > 0).then_some((val, pos + 1));
		}

		if byte == b'_' {
			pos += 1;
			continue;
		}

		let nibble = hex_nibble(byte)?;

		if digits >= MAX_UNICODE_HEX_DIGITS {
			return None;
		}

		val = (val << 4) | u32::from(nibble);
		digits += 1;
		pos += 1;
	}

	None
}

const fn hex_nibble(byte: u8) -> Option<u8> {
	match byte {
		b'0'..=b'9' => Some(byte - b'0'),
		b'a'..=b'f' => Some(byte - b'a' + 10),
		b'A'..=b'F' => Some(byte - b'A' + 10),
		_ => None,
	}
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

const UNSAFE_FOLLOW_KEYWORDS: &[&[u8]] = &[
	b"fn", b"extern", b"async", b"const", b"impl", b"trait", b"auto", b"default",
];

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

fn contains_env_var_tokens(source: &str) -> bool {
	let bytes = source.as_bytes();
	let mut offset = 0;

	while let Some(rel) = source[offset..].find("env") {
		let start = offset + rel;
		let end = start + "env".len();

		if is_ident_boundary(bytes, start, end) && env_followed_by_var(bytes, end) {
			return true;
		}

		offset = end;
	}

	false
}

fn env_followed_by_var(bytes: &[u8], after_env: usize) -> bool {
	let sep = skip_ws_and_comments(bytes, after_env);

	if bytes.get(sep..sep + 2) != Some(b"::") {
		return false;
	}

	let name = skip_ws_and_comments(bytes, sep + 2);
	starts_with_keyword(bytes, name, b"var") || starts_with_keyword(bytes, name, b"var_os")
}

fn contains_dot_attr(source: &str) -> bool {
	let bytes = source.as_bytes();
	let mut offset = 0;

	while let Some(rel) = source[offset..].find('.') {
		let after_dot = offset + rel + 1;
		let pos = skip_ws_and_comments(bytes, after_dot);

		if starts_with_keyword(bytes, pos, b"attr") {
			return true;
		}

		offset = after_dot;
	}

	false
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
