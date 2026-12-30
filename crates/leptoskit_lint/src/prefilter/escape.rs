//! String-literal extraction and ASCII escape decoding helpers for the
//! auditability pre-filter.

const MAX_UNICODE_HEX_DIGITS: u32 = 6;
const ASCII_MAX: u32 = 0x7f;
const HEX_NIBBLE_SHIFT: u32 = 4;

/// Decodes Rust string line continuations (`\` + newline + indentation),
/// `\xHH`, and `\u{...}` ASCII escapes into `out` using chunked copies between
/// backslashes.
pub(super) fn unescape_ascii_into(source: &str, out: &mut String) {
	out.clear();
	let bytes = source.as_bytes();
	let mut pos = 0;

	while let Some(rel) = source[pos..].find('\\') {
		let slash = pos + rel;
		out.push_str(&source[pos..slash]);

		if slash + 1 >= bytes.len() {
			out.push('\\');

			return;
		}

		pos = decode_escape_step(bytes, slash, out);
	}

	out.push_str(&source[pos..]);
}

/// Walks backward from `esc_pos` to find the nearest unescaped opening quote.
pub(super) fn find_opening_quote(bytes: &[u8], esc_pos: usize) -> usize {
	let mut pos = esc_pos;

	while pos > 0 {
		pos -= 1;

		if bytes[pos] == b'"' && !is_escaped_quote(bytes, pos) {
			return pos;
		}
	}

	0
}

/// Walks forward from `start` to the byte offset immediately after the next
/// unescaped closing quote (or `bytes.len()` if unclosed).
pub(super) fn find_closing_quote(bytes: &[u8], start: usize) -> usize {
	let mut pos = start;

	while pos < bytes.len() {
		if bytes[pos] == b'\\' {
			pos = (pos + 2).min(bytes.len());
			continue;
		}

		let byte = bytes[pos];
		pos += 1;

		if byte == b'"' {
			return pos;
		}
	}

	bytes.len()
}

/// Extracts the inner text and end byte offset (immediately after the closing
/// `"`) of a normal `"..."` Rust string literal starting at `quote_pos`,
/// returning `None` if unclosed or containing a non-ASCII escape.
pub(super) fn extract_quoted_literal(source: &str, quote_pos: usize) -> Option<(&str, usize)> {
	let bytes = source.as_bytes();
	let start = quote_pos + 1;
	let mut pos = start;

	while pos < bytes.len() {
		let byte = bytes[pos];

		if byte == b'\\' {
			pos = step_ascii_escape(bytes, pos)?;
			continue;
		}

		if byte == b'"' {
			return Some((&source[start..pos], pos + 1));
		}

		pos += 1;
	}

	None
}

/// Result of scanning a candidate Rust raw string literal starting at `r`.
pub(super) enum RawLiteral<'a> {
	/// `r` begins a normal identifier, not a raw string literal.
	NotRaw,
	/// A raw string literal started here but had no closing delimiter.
	Unclosed,
	/// The literal body slice inside `r#*"..."#*` and the byte offset after it.
	Body(&'a str, usize),
}

/// Extracts a Rust raw string literal starting at `r_pos`.
pub(super) fn extract_raw_literal(source: &str, r_pos: usize) -> RawLiteral<'_> {
	let bytes = source.as_bytes();
	let mut idx = r_pos + 1;
	let mut hashes = 0usize;

	while idx < bytes.len() && bytes[idx] == b'#' {
		hashes += 1;
		idx += 1;
	}

	if bytes.get(idx) != Some(&b'"') {
		return RawLiteral::NotRaw;
	}

	match find_raw_literal_end(source, bytes, idx + 1, hashes) {
		Some((body, end)) => RawLiteral::Body(body, end),
		None => RawLiteral::Unclosed,
	}
}

fn find_raw_literal_end<'a>(
	source: &'a str,
	bytes: &[u8],
	start: usize,
	hashes: usize,
) -> Option<(&'a str, usize)> {
	let mut pos = start;

	while let Some(rel) = source[pos..].find('"') {
		let quote_pos = pos + rel;
		let after_quote = quote_pos + 1;

		if has_matching_hashes(bytes, after_quote, hashes) {
			return Some((&source[start..quote_pos], after_quote + hashes));
		}

		pos = after_quote;
	}

	None
}

fn has_matching_hashes(bytes: &[u8], start: usize, hashes: usize) -> bool {
	bytes
		.get(start..start + hashes)
		.is_some_and(|slice| slice.iter().all(|&byte| byte == b'#'))
}

fn step_ascii_escape(bytes: &[u8], pos: usize) -> Option<usize> {
	let escaped = *bytes.get(pos + 1)?;

	escaped.is_ascii().then_some(pos + 2)
}

fn is_escaped_quote(bytes: &[u8], quote_pos: usize) -> bool {
	let mut slashes = 0usize;
	let mut pos = quote_pos;

	while pos > 0 && bytes[pos - 1] == b'\\' {
		slashes += 1;
		pos -= 1;
	}

	slashes & 1 == 1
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
	let high_nibble = hex_nibble(*bytes.get(start)?)?;
	let low_nibble = hex_nibble(*bytes.get(start + 1)?)?;

	Some(((high_nibble << HEX_NIBBLE_SHIFT) | low_nibble, start + 2))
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

		val = (val << HEX_NIBBLE_SHIFT) | u32::from(nibble);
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
