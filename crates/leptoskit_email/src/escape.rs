//! HTML, attribute, CSS, and URL escaping helpers for email rendering.

/// Escapes text for safe inclusion inside an HTML element body.
#[must_use]
pub fn escape_html(input: &str) -> String {
	let mut out = String::with_capacity(input.len());

	for ch in input.chars() {
		match ch {
			'&' => out.push_str("&amp;"),
			'<' => out.push_str("&lt;"),
			'>' => out.push_str("&gt;"),
			_ => out.push(ch),
		}
	}

	out
}

/// Escapes a string for safe inclusion inside a double-quoted HTML attribute.
#[must_use]
pub fn escape_attr(input: &str) -> String {
	let mut out = String::with_capacity(input.len());

	for ch in input.chars() {
		match ch {
			'&' => out.push_str("&amp;"),
			'<' => out.push_str("&lt;"),
			'>' => out.push_str("&gt;"),
			'"' => out.push_str("&quot;"),
			'\'' => out.push_str("&#x27;"),
			_ => out.push(ch),
		}
	}

	out
}

/// Sanitizes an `href` or `src` URL for email clients.
///
/// Allows `https:`, `http:`, `mailto:`, `tel:`, fragment links (`#...`),
/// and relative paths (`/...`). Rejects dangerous schemes such as
/// `javascript:` or `vbscript:` by replacing them with `#`.
#[must_use]
pub fn sanitize_url(url: &str) -> &str {
	let trimmed = url.trim();

	if trimmed.is_empty()
		|| trimmed.starts_with('#')
		|| trimmed.starts_with('/')
		|| starts_with_ignore_ascii_case(trimmed, "https://")
		|| starts_with_ignore_ascii_case(trimmed, "http://")
		|| starts_with_ignore_ascii_case(trimmed, "mailto:")
		|| starts_with_ignore_ascii_case(trimmed, "tel:")
		|| starts_with_ignore_ascii_case(trimmed, "cid:")
	{
		trimmed
	} else {
		"#"
	}
}

/// Sanitizes an image `src` URL. Allows the same schemes as [`sanitize_url`]
/// plus `data:image/png;`, `data:image/jpeg;`, `data:image/gif;`, and
/// `data:image/webp;`.
#[must_use]
pub fn sanitize_img_src(url: &str) -> &str {
	let trimmed = url.trim();

	if starts_with_ignore_ascii_case(trimmed, "data:image/png;")
		|| starts_with_ignore_ascii_case(trimmed, "data:image/jpeg;")
		|| starts_with_ignore_ascii_case(trimmed, "data:image/gif;")
		|| starts_with_ignore_ascii_case(trimmed, "data:image/webp;")
	{
		trimmed
	} else {
		sanitize_url(trimmed)
	}
}

/// Escapes a string so it cannot break out of a `<style>` block or CSS
/// single-quoted string.
#[must_use]
pub fn escape_css_string(input: &str) -> String {
	let mut out = String::with_capacity(input.len());

	for ch in input.chars() {
		match ch {
			'\\' => out.push_str("\\\\"),
			'\'' => out.push_str("\\'"),
			'"' => out.push_str("\\\""),
			'<' => out.push_str("\\3c "),
			'>' => out.push_str("\\3e "),
			'\n' | '\r' => out.push(' '),
			_ => out.push(ch),
		}
	}

	out
}

/// Prevents closing `</style>` injection inside raw `<style>` content.
#[must_use]
pub fn sanitize_style_block(css: &str) -> String {
	// Case-insensitively replace `</style` so embedded CSS can never terminate
	// the tag.
	let lower = css.to_ascii_lowercase();

	if !lower.contains("</style") {
		return css.to_owned();
	}

	let mut out = String::with_capacity(css.len());
	let bytes = css.as_bytes();
	let lower_bytes = lower.as_bytes();
	let mut index = 0;

	while index < bytes.len() {
		if lower_bytes[index..].starts_with(b"</style") {
			out.push_str("<\\/style");
			index += 7;
		} else if let Some(ch) = css[index..].chars().next() {
			out.push(ch);
			index += ch.len_utf8();
		} else {
			break;
		}
	}

	out
}

fn starts_with_ignore_ascii_case(value: &str, prefix: &str) -> bool {
	value
		.get(..prefix.len())
		.is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}
