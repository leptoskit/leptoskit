//! Defense-in-depth HTML sanitization and plain-text fallback extraction for
//! [`RichText`](crate::components::RichText) elements.
//!
//! On the web, `RichText` renders the sanitized HTML fragment directly inside
//! a container element. On native platforms and terminals that do not render
//! arbitrary HTML, `plain_text_fallback` produces clean readable text with
//! decoded entities and sensible block spacing.

use crate::props::is_safe_href;

/// Elements allowed in sanitized rich-text HTML fragments.
const ALLOWED_TAGS: &[&str] = &[
	"a",
	"abbr",
	"b",
	"blockquote",
	"br",
	"caption",
	"code",
	"dd",
	"del",
	"details",
	"div",
	"dl",
	"dt",
	"em",
	"figcaption",
	"figure",
	"h1",
	"h2",
	"h3",
	"h4",
	"h5",
	"h6",
	"hr",
	"i",
	"img",
	"ins",
	"kbd",
	"li",
	"mark",
	"ol",
	"p",
	"pre",
	"s",
	"samp",
	"small",
	"span",
	"strong",
	"sub",
	"summary",
	"sup",
	"table",
	"tbody",
	"td",
	"tfoot",
	"th",
	"thead",
	"tr",
	"u",
	"ul",
	"var",
];

/// Void HTML elements in the allow-list (never take a closing tag).
const VOID_TAGS: &[&str] = &["br", "hr", "img"];

/// Dangerous container elements whose entire inner content is discarded.
const DROPPED_SUBTREE_TAGS: &[&str] = &[
	"embed", "head", "iframe", "math", "noscript", "object", "script", "style", "svg", "template",
	"title",
];

/// Sanitizes an HTML fragment for safe web rendering inside a `RichText`
/// container.
///
/// Keeps a safe rich-text allow-list of tags and attributes, removes dangerous
/// subtrees (`<script>`, `<style>`, `<iframe>`, `<object>`, `<embed>`, `<svg>`,
/// `<math>`), strips event handlers (`on*`) and inline `style`, validates URL
/// attributes (`href`, `src`) with the same safe-URL policy as
/// [`NativeProps::href`](crate::NativeProps::href), and enforces
/// `rel="noopener noreferrer"` on `target="_blank"` anchors.
#[must_use]
pub fn sanitize_html(raw: &str) -> String {
	let mut out = String::with_capacity(raw.len());
	let bytes = raw.as_bytes();
	let mut pos = 0;
	let mut drop_tag: Option<String> = None;
	let mut drop_depth: usize = 0;

	while pos < bytes.len() {
		let Some(rel_lt) = raw[pos..].find('<') else {
			if drop_tag.is_none() {
				push_escaped_text(&mut out, &raw[pos..]);
			}

			break;
		};
		let lt = pos + rel_lt;

		if lt > pos && drop_tag.is_none() {
			push_escaped_text(&mut out, &raw[pos..lt]);
		}

		// HTML comments `<!-- ... -->` are always dropped.
		if raw[lt..].starts_with("<!--") {
			pos = raw[lt + 4..]
				.find("-->")
				.map_or(bytes.len(), |end| lt + 4 + end + 3);
			continue;
		}

		let Some(gt) = find_tag_end(raw, lt + 1) else {
			if drop_tag.is_none() {
				push_escaped_text(&mut out, &raw[lt..]);
			}

			break;
		};

		let inside = raw[lt + 1..gt].trim();
		pos = gt + 1;

		if inside.is_empty() || inside.starts_with('!') || inside.starts_with('?') {
			continue;
		}

		let closing = inside.starts_with('/');
		let rest = inside.strip_prefix('/').unwrap_or(inside).trim_start();
		let name_end = rest
			.find(|ch: char| ch.is_ascii_whitespace() || ch == '/')
			.unwrap_or(rest.len());
		let tag_name = rest[..name_end].to_ascii_lowercase();

		if tag_name.is_empty() || !tag_name.bytes().all(|b| b.is_ascii_alphanumeric()) {
			continue;
		}

		if let Some(dropping) = &drop_tag {
			if tag_name == *dropping {
				if closing {
					drop_depth = drop_depth.saturating_sub(1);

					if drop_depth == 0 {
						drop_tag = None;
					}
				} else if !inside.ends_with('/') {
					drop_depth += 1;
				}
			}

			continue;
		}

		if DROPPED_SUBTREE_TAGS.contains(&tag_name.as_str()) {
			if !closing && !inside.ends_with('/') {
				drop_tag = Some(tag_name);
				drop_depth = 1;
			}

			continue;
		}

		if !ALLOWED_TAGS.contains(&tag_name.as_str()) {
			continue;
		}

		if closing {
			if !VOID_TAGS.contains(&tag_name.as_str()) {
				out.push_str("</");
				out.push_str(&tag_name);
				out.push('>');
			}

			continue;
		}

		let attr_str = rest[name_end..].trim_end_matches('/').trim();
		write_sanitized_open_tag(&mut out, &tag_name, attr_str);
	}

	out
}

/// Extracts clean, readable plain text from an HTML fragment for platforms
/// without an HTML renderer (desktop/mobile text labels and terminals).
#[must_use]
pub fn plain_text_fallback(html: &str) -> String {
	let sanitized = sanitize_html(html);
	let mut out = String::with_capacity(sanitized.len());
	let mut pos = 0;

	while pos < sanitized.len() {
		let Some(rel_lt) = sanitized[pos..].find('<') else {
			push_decoded_entities(&mut out, &sanitized[pos..]);
			break;
		};
		let lt = pos + rel_lt;

		if lt > pos {
			push_decoded_entities(&mut out, &sanitized[pos..lt]);
		}

		let Some(gt) = find_tag_end(&sanitized, lt + 1) else {
			break;
		};
		let inside = sanitized[lt + 1..gt].trim();
		pos = gt + 1;

		let closing = inside.starts_with('/');
		let rest = inside.strip_prefix('/').unwrap_or(inside).trim_start();
		let name_end = rest
			.find(|ch: char| ch.is_ascii_whitespace() || ch == '/')
			.unwrap_or(rest.len());
		let tag = rest[..name_end].to_ascii_lowercase();

		let is_break = matches!(tag.as_str(), "br" | "hr")
			|| (closing
				&& matches!(
					tag.as_str(),
					"p" | "div"
						| "li" | "blockquote"
						| "pre" | "tr" | "h1"
						| "h2" | "h3" | "h4"
						| "h5" | "h6" | "dt"
						| "dd" | "figcaption"
				));
		let is_cell_sep = closing && matches!(tag.as_str(), "td" | "th");

		if is_break && !out.is_empty() && !out.ends_with('\n') {
			out.push('\n');
		} else if is_cell_sep && !out.is_empty() && !out.ends_with([' ', '\n']) {
			out.push(' ');
		}
	}

	normalize_plain_text(&out)
}

fn find_tag_end(s: &str, mut index: usize) -> Option<usize> {
	let bytes = s.as_bytes();
	let mut quote: Option<u8> = None;

	while index < bytes.len() {
		let b = bytes[index];

		match quote {
			Some(q) if b == q => quote = None,

			None if b == b'"' || b == b'\'' => quote = Some(b),

			None if b == b'>' => return Some(index),
			_ => {}
		}

		index += 1;
	}

	None
}

fn write_sanitized_open_tag(out: &mut String, tag: &str, attr_str: &str) {
	out.push('<');
	out.push_str(tag);

	let attrs = parse_attrs(attr_str);
	let mut is_blank_target = false;
	let mut rel_value: Option<String> = None;

	for (name, value) in attrs {
		if name.starts_with("on") || name == "style" {
			continue;
		}

		match (tag, name.as_str()) {
			("a", "href") => {
				let decoded = decode_entities(&value);
				if is_safe_href(&decoded) {
					write_attr(out, "href", &decoded);
				}
			}
			("img", "src") => {
				let decoded = decode_entities(&value);
				if is_safe_href(&decoded) {
					write_attr(out, "src", &decoded);
				}
			}
			("a", "target") => {
				let target = value.trim();
				if matches!(target, "_blank" | "_self" | "_parent" | "_top") {
					if target == "_blank" {
						is_blank_target = true;
					}

					write_attr(out, "target", target);
				}
			}
			("a", "rel") => {
				let tokens: Vec<&str> = value
					.split_whitespace()
					.filter(|t| {
						!t.is_empty() && t.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
					})
					.collect();
				if !tokens.is_empty() {
					rel_value = Some(tokens.join(" "));
				}
			}
			("img", "alt")
			| (_, "title" | "id" | "class" | "lang" | "dir")
			| ("th" | "td", "colspan" | "rowspan" | "scope")
			| ("ol", "start") => {
				let decoded = decode_entities(&value);
				write_attr(out, &name, &decoded);
			}
			("details", "open") => {
				out.push_str(" open");
			}
			_ => {}
		}
	}

	if tag == "a" {
		if is_blank_target {
			let merged = merge_blank_rel(rel_value.as_deref());
			write_attr(out, "rel", &merged);
		} else if let Some(rel) = rel_value {
			write_attr(out, "rel", &rel);
		}
	}

	out.push('>');
}

/// Ensures `noopener` and `noreferrer` are present on a `target="_blank"` link
/// while preserving any caller-supplied relation tokens.
#[must_use]
pub fn merge_blank_rel(existing: Option<&str>) -> String {
	let mut tokens: Vec<&str> = existing
		.unwrap_or_default()
		.split_whitespace()
		.filter(|t| !t.is_empty())
		.collect();

	if !tokens.iter().any(|t| t.eq_ignore_ascii_case("noopener")) {
		tokens.push("noopener");
	}

	if !tokens.iter().any(|t| t.eq_ignore_ascii_case("noreferrer")) {
		tokens.push("noreferrer");
	}

	tokens.join(" ")
}

fn parse_attrs(input: &str) -> Vec<(String, String)> {
	let mut attrs = Vec::new();
	let bytes = input.as_bytes();
	let mut i = 0;

	while i < bytes.len() {
		while i < bytes.len() && bytes[i].is_ascii_whitespace() {
			i += 1;
		}

		if i >= bytes.len() {
			break;
		}

		let name_start = i;

		while i < bytes.len()
			&& !bytes[i].is_ascii_whitespace()
			&& bytes[i] != b'='
			&& bytes[i] != b'/'
		{
			i += 1;
		}
		let name = input[name_start..i].to_ascii_lowercase();

		if name.is_empty() {
			i += 1;
			continue;
		}

		while i < bytes.len() && bytes[i].is_ascii_whitespace() {
			i += 1;
		}

		let value = if i < bytes.len() && bytes[i] == b'=' {
			i += 1;

			while i < bytes.len() && bytes[i].is_ascii_whitespace() {
				i += 1;
			}

			if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
				let quote = bytes[i];
				i += 1;
				let val_start = i;

				while i < bytes.len() && bytes[i] != quote {
					i += 1;
				}

				let val = input[val_start..i].to_owned();

				if i < bytes.len() {
					i += 1;
				}

				val
			} else {
				let val_start = i;

				while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
					i += 1;
				}

				input[val_start..i].to_owned()
			}
		} else {
			String::new()
		};

		attrs.push((name, value));
	}

	attrs
}

fn write_attr(out: &mut String, name: &str, value: &str) {
	out.push(' ');
	out.push_str(name);
	out.push_str("=\"");

	for ch in value.chars() {
		match ch {
			'&' => out.push_str("&amp;"),
			'"' => out.push_str("&quot;"),
			'<' => out.push_str("&lt;"),
			'>' => out.push_str("&gt;"),
			_ => out.push(ch),
		}
	}

	out.push('"');
}

fn push_escaped_text(out: &mut String, text: &str) {
	let decoded = decode_entities(text);

	for ch in decoded.chars() {
		match ch {
			'&' => out.push_str("&amp;"),
			'<' => out.push_str("&lt;"),
			'>' => out.push_str("&gt;"),
			_ => out.push(ch),
		}
	}
}

fn decode_entities(input: &str) -> String {
	let mut out = String::with_capacity(input.len());
	push_decoded_entities(&mut out, input);
	out
}

fn push_decoded_entities(out: &mut String, input: &str) {
	let mut rest = input;

	while let Some(amp) = rest.find('&') {
		out.push_str(&rest[..amp]);
		let after_amp = &rest[amp + 1..];
		let Some(semi) = after_amp.find(';').filter(|&idx| idx > 0 && idx <= 12) else {
			out.push('&');
			rest = after_amp;
			continue;
		};

		let entity = &after_amp[..semi];

		let decoded = match entity {
			"amp" => Some('&'),
			"lt" => Some('<'),
			"gt" => Some('>'),
			"quot" => Some('"'),
			"apos" => Some('\''),
			"nbsp" => Some(' '),

			_ if entity.starts_with("#x") || entity.starts_with("#X") => {
				u32::from_str_radix(&entity[2..], 16)
					.ok()
					.and_then(char::from_u32)
			}

			_ if entity.starts_with('#') => {
				entity[1..].parse::<u32>().ok().and_then(char::from_u32)
			}

			_ => None,
		};

		if let Some(ch) = decoded {
			out.push(ch);
			rest = &after_amp[semi + 1..];
		} else {
			out.push('&');
			rest = after_amp;
		}
	}

	out.push_str(rest);
}

fn normalize_plain_text(input: &str) -> String {
	let mut lines = Vec::new();

	for raw_line in input.lines() {
		let collapsed: Vec<&str> = raw_line.split_whitespace().collect();

		if !collapsed.is_empty() {
			lines.push(collapsed.join(" "));
		}
	}

	lines.join("\n")
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn keeps_safe_rich_text_and_strips_xss() {
		let dirty = r#"<h2>Release Notes</h2><p>Read <a href="https://leptoskit.dev" target="_blank" onclick="alert(1)">the docs</a> and <a href="javascript:alert(1)">bad</a>.</p><script>evil()</script><img src="https://example.com/a.png" alt="ok" onerror="pwn()"><iframe src="https://evil.test">nope</iframe>"#;
		let clean = sanitize_html(dirty);
		assert!(clean.contains("<h2>Release Notes</h2>"), "{clean}");
		assert!(
			clean.contains(
				r#"<a href="https://leptoskit.dev" target="_blank" rel="noopener noreferrer">the docs</a>"#
			),
			"{clean}"
		);
		assert!(clean.contains("<a>bad</a>"), "{clean}");
		assert!(
			clean.contains(r#"<img src="https://example.com/a.png" alt="ok">"#),
			"{clean}"
		);
		assert!(!clean.contains("script"), "{clean}");
		assert!(!clean.contains("evil()"), "{clean}");

		assert!(!clean.contains("onclick"), "{clean}");
		assert!(!clean.contains("onerror"), "{clean}");
		assert!(!clean.contains("iframe"), "{clean}");
		assert!(!clean.contains("javascript:"), "{clean}");
	}

	#[test]
	fn extracts_clean_plain_text_fallback() {
		let html = "<h1>Title</h1><p>First &amp; <strong>bold</strong>.</p><p>Second line<br>after break.</p>";
		assert_eq!(
			plain_text_fallback(html),
			"Title\nFirst & bold.\nSecond line\nafter break."
		);
	}
}
