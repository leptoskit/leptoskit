//! Plain-text email fallback renderer.
//!
//! Walks an email [`Node`] tree directly to produce clean, readable plain text
//! for email clients that cannot or choose not to display HTML.

use crate::node::Element;
use crate::node::ElementKind;
use crate::node::Node;
use crate::node::PlainTextMode;

const DIVIDER: &str = "----------------------------------------";

/// Renders `root` into a clean plain-text email fallback.
///
/// Automatically omits `<head>`, `<style>`, and `<Preview>` nodes, preserves
/// links and button destinations as `Label (https://...)`, separates blocks
/// with blank lines, and collapses excess whitespace.
#[must_use]
pub fn render_text(root: &Node) -> String {
	let mut buf = String::new();
	write_node(root, &mut buf);
	normalize_whitespace(&buf)
}

fn write_node(node: &Node, out: &mut String) {
	match node {
		Node::Text(text) => out.push_str(text),
		Node::RawHtml(_) => {}
		Node::Fragment(children) => {
			for child in children {
				write_node(child, out);
			}
		}
		Node::Element(el) => write_element(el, out),
	}
}

fn write_element(el: &Element, out: &mut String) {
	if matches!(
		el.kind,
		ElementKind::Head | ElementKind::Preview | ElementKind::Style
	) || el.get_attr("data-skip-in-text").is_some()
	{
		return;
	}

	if let Some(mode) = &el.plain_text {
		match mode {
			PlainTextMode::Skip => return,
			PlainTextMode::Replace(text) => {
				out.push_str(text);
				return;
			}
		}
	}

	match el.tag.as_str() {
		"hr" => {
			ensure_blank_line(out);
			out.push_str(DIVIDER);
			out.push_str("\n\n");
		}
		"br" => out.push('\n'),
		"img" => {
			if let Some(alt) = el.get_attr("alt") {
				let trimmed = alt.trim();

				if !trimmed.is_empty() {
					out.push_str(trimmed);
				}
			}
		}
		"a" => write_anchor(el, out),
		"li" => {
			let mut item = String::new();
			write_children(&el.children, &mut item);
			let cleaned = normalize_whitespace(&item);
			if !cleaned.is_empty() {
				ensure_newline(out);

				for (index, line) in cleaned.lines().enumerate() {
					if index == 0 {
						out.push_str("- ");
					} else {
						out.push_str("\n  ");
					}

					out.push_str(line);
				}

				out.push('\n');
			}
		}
		"pre" | "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "blockquote" | "ul" | "ol" => {
			ensure_blank_line(out);
			write_children(&el.children, out);
			ensure_blank_line(out);
		}
		"table" => {
			let is_row = el.get_attr("data-lk-row").is_some();
			if is_row {
				ensure_newline(out);
				write_row_cells(&el.children, out);
				ensure_newline(out);
			} else {
				write_children(&el.children, out);
			}
		}
		"tr" => {
			ensure_newline(out);
			write_row_cells(&el.children, out);
			ensure_newline(out);
		}
		_ => write_children(&el.children, out),
	}
}

fn write_anchor(el: &Element, out: &mut String) {
	let mut label = String::new();
	write_children(&el.children, &mut label);
	let label = label.trim();
	let href = el.get_attr("href").unwrap_or("").trim();

	let is_button = el.kind == ElementKind::Button;

	if is_button {
		ensure_blank_line(out);
	}

	if label.is_empty() {
		if !href.is_empty() && href != "#" {
			out.push_str(href);
		}
	} else if href.is_empty() || href == "#" || label == href {
		out.push_str(label);
	} else if is_button {
		out.push_str(label);
		out.push_str(": ");

		out.push_str(href);
	} else {
		out.push_str(label);
		out.push_str(" (");
		out.push_str(href);
		out.push(')');
	}

	if is_button {
		ensure_blank_line(out);
	}
}

fn write_row_cells(children: &[Node], out: &mut String) {
	let mut cell_texts = Vec::new();

	for child in children {
		let mut cell = String::new();
		write_node(child, &mut cell);
		let cleaned = normalize_whitespace(&cell);

		if !cleaned.is_empty() {
			cell_texts.push(cleaned);
		}
	}

	if cell_texts.len() == 1 {
		out.push_str(&cell_texts[0]);
	} else if cell_texts.iter().all(|c| !c.contains('\n')) {
		out.push_str(&cell_texts.join("  |  "));
	} else {
		out.push_str(&cell_texts.join("\n"));
	}
}

fn write_children(children: &[Node], out: &mut String) {
	for child in children {
		write_node(child, out);
	}
}

fn ensure_newline(out: &mut String) {
	if !out.is_empty() && !out.ends_with('\n') {
		out.push('\n');
	}
}

fn ensure_blank_line(out: &mut String) {
	if out.is_empty() {
		return;
	}

	if !out.ends_with('\n') {
		out.push_str("\n\n");
	} else if !out.ends_with("\n\n") {
		out.push('\n');
	}
}

fn normalize_whitespace(input: &str) -> String {
	let mut out = String::with_capacity(input.len());
	let mut blank_run = 0usize;

	for raw_line in input.replace('\u{00A0}', " ").lines() {
		let line = raw_line.trim();

		if line.is_empty() {
			if !out.is_empty() && blank_run == 0 {
				out.push('\n');
				blank_run = 1;
			}
		} else {
			if !out.is_empty() {
				out.push('\n');
			}

			out.push_str(line);
			blank_run = 0;
		}
	}

	while out.ends_with('\n') {
		out.pop();
	}

	out
}
