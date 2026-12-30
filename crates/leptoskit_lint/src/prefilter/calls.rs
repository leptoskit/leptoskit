//! Call-site syntactic guards for the single-pass auditability pre-filter.
//!
//! Each guard inspects only the local tokens around a Teddy SIMD match site
//! (never rescanning the whole file) and falls back conservatively to `true`
//! whenever attributes, turbofish syntax, or malformed literals could hide a
//! real `syn` AST finding.

use std::path::Path;
use std::sync::OnceLock;

use regex::bytes::Regex;
use regex::bytes::RegexBuilder;

use super::escape::RawLiteral;
use super::escape::extract_quoted_literal;
use super::escape::extract_raw_literal;
use super::escape::find_closing_quote;
use super::escape::unescape_ascii_into;
use super::is_ascii_ident_byte;
use super::is_ident_boundary;
use super::skip_ws_and_comments;
use super::starts_with_keyword;
use crate::auditability::contains_ascii_icase;

const BUILD_SCRIPT_OPAQUE_BINARIES: &[&str] = &[
	"sh",
	"bash",
	"zsh",
	"cmd",
	"powershell",
	"pwsh",
	"curl",
	"wget",
	"python",
	"python3",
	"node",
];

fn secret_env_regex() -> &'static Regex {
	static REGEX: OnceLock<Regex> = OnceLock::new();
	REGEX.get_or_init(|| {
		RegexBuilder::new(
			"secret|token|password|passwd|private_key|api_key|signing_key|access_key|auth_key|cookie_key|database_url",
		)
		.unicode(false)
		.case_insensitive(true)
		.build()
		.expect("valid static secret env regex")
	})
}

fn build_script_scanner() -> &'static Regex {
	static REGEX: OnceLock<Regex> = OnceLock::new();
	REGEX.get_or_init(|| {
		RegexBuilder::new(r"Command|reqwest|ureq|TcpStream|curl|wget")
			.unicode(false)
			.build()
			.expect("valid static build script prefilter regex")
	})
}

/// Extracted string literal argument from a call site.
enum StrArg<'a> {
	/// Definitely not a string literal expression (e.g. a variable or number).
	NotLiteral,
	/// Ambiguous syntax (`#[attr]`, unclosed quote, non-ASCII escape): fall back.
	Fallback,
	/// Parsed literal body, whether escapes may exist, and offset after closing delimiter.
	Literal {
		body: &'a str,
		may_escape: bool,
		end: usize,
	},
}

/// Returns `true` when `pos` sits on a line whose first non-whitespace tokens
/// start with `//` and neither `"` nor `*/` intervenes before `pos`, proving
/// `pos` cannot be an active Rust code token (outside comments and strings).
pub(super) fn is_comment_line_before(bytes: &[u8], pos: usize) -> bool {
	let mut line_start = pos;

	while line_start > 0 && bytes[line_start - 1] != b'\n' {
		line_start -= 1;
	}

	let mut first = line_start;

	while first < pos && bytes[first].is_ascii_whitespace() {
		first += 1;
	}

	if bytes.get(first..first + 2) != Some(b"//") {
		return false;
	}

	let between = &bytes[first + 2..pos];

	!between.contains(&b'"') && !between.windows(2).any(|pair| pair == b"*/")
}

/// Checks whether a `build.rs` file can possibly trigger `no_opaque_build_script`.
pub(super) fn has_opaque_build_script_trigger(source: &str, scratch: &mut String) -> bool {
	let bytes = source.as_bytes();

	for matched in build_script_scanner().find_iter(bytes) {
		let start = matched.start();
		let end = matched.end();

		if is_comment_line_before(bytes, start) {
			continue;
		}

		if matched.as_bytes() != b"Command" {
			return true;
		}

		if is_ident_boundary(bytes, start, end) && command_new_is_opaque(source, end, scratch) {
			return true;
		}
	}

	false
}

fn command_new_is_opaque(source: &str, after_command: usize, scratch: &mut String) -> bool {
	let bytes = source.as_bytes();
	let sep = skip_ws_and_comments(bytes, after_command);

	if bytes.get(sep..sep + 2) != Some(b"::") {
		return false;
	}

	let name = skip_ws_and_comments(bytes, sep + 2);

	if !starts_with_keyword(bytes, name, b"new") {
		return false;
	}

	let open = skip_ws_and_comments(bytes, name + "new".len());

	match bytes.get(open) {
		Some(b':') => return true,
		Some(b'(') => {}
		_ => return false,
	}

	let arg_start = skip_ws_and_comments(bytes, open + 1);

	match extract_str_arg(source, arg_start) {
		StrArg::NotLiteral => false,
		StrArg::Fallback => true,
		StrArg::Literal {
			body, may_escape, ..
		} => literal_matches_pred(body, may_escape, scratch, is_opaque_build_binary_str),
	}
}

fn is_opaque_build_binary_str(binary: &str) -> bool {
	let name = Path::new(binary)
		.file_name()
		.and_then(|s| s.to_str())
		.unwrap_or(binary);

	BUILD_SCRIPT_OPAQUE_BINARIES
		.iter()
		.any(|blocked| name.eq_ignore_ascii_case(blocked))
}

/// Checks whether a matched identifier at `start..end` (`eval`, `new_no_args`,
/// `new_with_args`) is a call expression rather than an `fn` definition.
pub(super) fn ident_call_at(bytes: &[u8], start: usize, end: usize) -> bool {
	!preceded_by_fn_keyword(bytes, start) && is_followed_by_call_syntax(bytes, end)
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

/// Checks whether `source` contains a `wasm_bindgen(...)` attribute list whose
/// balanced parentheses mention `inline_js`.
pub(super) fn contains_wasm_bindgen_inline_js(source: &str) -> bool {
	let bytes = source.as_bytes();
	let mut offset = 0;

	while let Some(rel) = source[offset..].find("wasm_bindgen") {
		let start = offset + rel;
		let end = start + "wasm_bindgen".len();

		if is_ident_boundary(bytes, start, end)
			&& !is_comment_line_before(bytes, start)
			&& wasm_bindgen_args_mention_inline_js(source, end)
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

/// Checks whether a `...RawHtml` token ending at `after_raw_html` is followed
/// by `::trusted(<literal>)` containing `<script` or `javascript:`.
pub(super) fn raw_html_trusted_at(
	source: &str,
	after_raw_html: usize,
	scratch: &mut String,
) -> bool {
	let bytes = source.as_bytes();

	if after_raw_html < bytes.len() && is_ascii_ident_byte(bytes[after_raw_html]) {
		return false;
	}

	let sep = skip_ws_and_comments(bytes, after_raw_html);

	if bytes.get(sep..sep + 2) != Some(b"::") {
		return false;
	}

	let trusted = skip_ws_and_comments(bytes, sep + 2);

	if !starts_with_keyword(bytes, trusted, b"trusted") {
		return false;
	}

	let open = skip_ws_and_comments(bytes, trusted + "trusted".len());

	match bytes.get(open) {
		Some(b':') => return true,
		Some(b'(') => {}
		_ => return false,
	}

	let arg_start = skip_ws_and_comments(bytes, open + 1);

	match extract_str_arg(source, arg_start) {
		StrArg::NotLiteral => false,
		StrArg::Fallback => true,
		StrArg::Literal {
			body, may_escape, ..
		} => literal_matches_pred(body, may_escape, scratch, contains_inline_js_marker),
	}
}

fn contains_inline_js_marker(text: &str) -> bool {
	contains_ascii_icase(text, b"<script") || contains_ascii_icase(text, b"javascript:")
}

/// Checks whether an `env` token ending at `after_env` is an `env::var(...)`
/// or `env::var_os(...)` call reading a secret-like environment variable.
pub(super) fn env_call_at(source: &str, after_env: usize, scratch: &mut String) -> bool {
	let bytes = source.as_bytes();
	let Some(after_var) = env_var_end(bytes, after_env) else {
		return false;
	};
	let open = skip_ws_and_comments(bytes, after_var);

	match bytes.get(open) {
		Some(b':') => return true,
		Some(b'(') => {}
		_ => return false,
	}

	let arg_start = skip_ws_and_comments(bytes, open + 1);

	match extract_str_arg(source, arg_start) {
		StrArg::NotLiteral => false,
		StrArg::Fallback => true,
		StrArg::Literal {
			body, may_escape, ..
		} => literal_matches_pred(body, may_escape, scratch, |lit| {
			secret_env_regex().is_match(lit.as_bytes())
		}),
	}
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

/// Checks whether an `attr` token at `start..end` is a `.attr("src"|"href",
/// "http(s)://...(.js|.mjs|.wasm)")` method call.
pub(super) fn dot_attr_exec_url_at(
	source: &str,
	start: usize,
	end: usize,
	scratch: &mut String,
) -> bool {
	let bytes = source.as_bytes();

	if !preceded_by_dot_or_comment(bytes, start) {
		return false;
	}

	let open = skip_ws_and_comments(bytes, end);

	match bytes.get(open) {
		Some(b':') => true,
		Some(b'(') => dot_attr_args_match(source, open + 1, scratch),
		_ => false,
	}
}

fn dot_attr_args_match(source: &str, after_open: usize, scratch: &mut String) -> bool {
	let bytes = source.as_bytes();
	let arg1_start = skip_ws_and_comments(bytes, after_open);

	let arg1_end = match extract_str_arg(source, arg1_start) {
		StrArg::NotLiteral => return false,
		StrArg::Fallback => return true,
		StrArg::Literal {
			body,
			may_escape,
			end,
		} => {
			if !literal_matches_pred(body, may_escape, scratch, |name| {
				matches!(name, "src" | "href")
			}) {
				return false;
			}

			end
		}
	};

	let comma = skip_ws_and_comments(bytes, arg1_end);

	if bytes.get(comma) != Some(&b',') {
		return false;
	}

	let arg2_start = skip_ws_and_comments(bytes, comma + 1);

	match extract_str_arg(source, arg2_start) {
		StrArg::NotLiteral => false,
		StrArg::Fallback => true,
		StrArg::Literal {
			body, may_escape, ..
		} => literal_matches_pred(body, may_escape, scratch, is_remote_exec_url_str),
	}
}

const HTTP_SCHEME: &[u8] = b"http://";
const HTTPS_SCHEME: &[u8] = b"https://";

fn is_remote_exec_url_str(url: &str) -> bool {
	let bytes = url.as_bytes();
	let is_remote = bytes
		.get(..HTTP_SCHEME.len())
		.is_some_and(|head| head.eq_ignore_ascii_case(HTTP_SCHEME))
		|| bytes
			.get(..HTTPS_SCHEME.len())
			.is_some_and(|head| head.eq_ignore_ascii_case(HTTPS_SCHEME));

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

	bytes[pos - 1] == b'.'
		|| (pos >= 2 && bytes[pos - 2] == b'*' && bytes[pos - 1] == b'/')
		|| (crossed_newline && line_has_comment(bytes, pos))
}

fn line_has_comment(bytes: &[u8], line_end: usize) -> bool {
	let mut start = line_end;

	while start > 0 && bytes[start - 1] != b'\n' {
		start -= 1;
	}

	bytes[start..line_end].windows(2).any(|pair| pair == b"//")
}

fn extract_str_arg(source: &str, arg_start: usize) -> StrArg<'_> {
	match source.as_bytes().get(arg_start) {
		Some(b'#') => StrArg::Fallback,

		Some(b'"') => match extract_quoted_literal(source, arg_start) {
			Some((body, end)) => StrArg::Literal {
				body,
				may_escape: true,
				end,
			},
			None => StrArg::Fallback,
		},

		Some(b'r') => match extract_raw_literal(source, arg_start) {
			RawLiteral::Body(body, end) => StrArg::Literal {
				body,
				may_escape: false,
				end,
			},
			RawLiteral::Unclosed => StrArg::Fallback,
			RawLiteral::NotRaw => StrArg::NotLiteral,
		},

		_ => StrArg::NotLiteral,
	}
}

fn literal_matches_pred(
	body: &str,
	may_escape: bool,
	scratch: &mut String,
	pred: impl Fn(&str) -> bool,
) -> bool {
	if may_escape && body.contains('\\') {
		unescape_ascii_into(body, scratch);

		return pred(scratch);
	}

	pred(body)
}
