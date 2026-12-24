//! Parsing a document, including one an agent is still writing.

use markdown::Constructs;
use markdown::ParseOptions;
use markdown::mdast::Node;
use markdown::message::Place;

use crate::Diagnostic;

/// How many shorter prefixes a streaming document tries before giving up.
const MAX_REPAIRS: usize = 8;

/// A parsed document.
pub(crate) struct Parsed {
	pub(crate) root: Node,
	/// Whether the end of the source was left out because it did not parse
	/// yet, as while an agent is still writing it.
	pub(crate) partial: bool,
}

/// The dialect: GitHub-flavoured Markdown, with components written as tags
/// and formulas written in braces. Raw HTML is not Markdown here: a tag is a
/// component or nothing.
fn options() -> ParseOptions {
	ParseOptions {
		constructs: Constructs {
			code_indented: false,
			html_flow: false,
			html_text: false,
			mdx_jsx_flow: true,
			mdx_jsx_text: true,
			mdx_expression_flow: true,
			mdx_expression_text: true,
			..Constructs::gfm()
		},
		..ParseOptions::gfm()
	}
}

fn diagnostic(message: &markdown::message::Message) -> Diagnostic {
	let (line, column) = match message.place.as_deref() {
		Some(Place::Point(point)) => (point.line, point.column),
		Some(Place::Position(position)) => (position.start.line, position.start.column),
		None => (0, 0),
	};

	Diagnostic {
		line,
		column,
		message: message.reason.clone(),
	}
}

/// Parses `source`. When it does not parse, as while an agent is still
/// streaming it, renders the longest leading run of whole blocks that does,
/// with the tags it left open closed.
pub(crate) fn parse(source: &str) -> Result<Parsed, Diagnostic> {
	let options = options();

	let first_error = match markdown::to_mdast(source, &options) {
		Ok(root) => {
			return Ok(Parsed {
				root,
				partial: false,
			});
		}
		Err(message) => diagnostic(&message),
	};

	let mut end = source.len();

	for _ in 0..MAX_REPAIRS {
		let repaired = close_open_tags(&source[..end]);

		let candidate = match &repaired {
			Some(repaired) => Some(repaired.as_str()),
			// `end` came from a `"\n\n"` boundary in `source`, so `&source[..end + 1]`
			// already carries the trailing newline without allocating.
			None if end < source.len() => Some(&source[..=end]),
			None => None,
		};

		if let Some(candidate) = candidate
			&& let Ok(root) = markdown::to_mdast(candidate, &options)
		{
			return Ok(Parsed {
				root,
				partial: true,
			});
		}

		// Drop the block being written, back to the last blank line.
		let Some(cut) = source[..end].trim_end().rfind("\n\n") else {
			break;
		};
		end = cut;
	}

	Err(first_error)
}

/// `prefix` with a closing tag added for each block-level component it opens
/// and does not close yet, innermost first. Returns `None` when no tags are
/// left open, so callers can reuse `prefix` without allocating.
fn close_open_tags(prefix: &str) -> Option<String> {
	let mut open: Vec<&str> = Vec::new();

	for line in prefix.lines() {
		let line = line.trim();

		if let Some(name) = line.strip_prefix("</") {
			let name = tag_name(name);

			if let Some(position) = open.iter().rposition(|candidate| *candidate == name) {
				open.truncate(position);
			}
		} else if let Some(rest) = line.strip_prefix('<') {
			let name = tag_name(rest);

			let opens_block = !name.is_empty()
				&& line.ends_with('>')
				&& !line.ends_with("/>")
				&& !line_closes_tag(line, name);

			if opens_block {
				open.push(name);
			}
		}
	}

	if open.is_empty() {
		return None;
	}

	// Each closing tag adds `"\n\n</{name}>"` (5 + name.len() bytes) plus the final `'\n'`.
	let extra: usize = open.iter().map(|name| name.len() + 5).sum::<usize>() + 1;
	let mut repaired = String::with_capacity(prefix.len() + extra);
	repaired.push_str(prefix);

	for name in open.iter().rev() {
		repaired.push_str("\n\n</");
		repaired.push_str(name);
		repaired.push('>');
	}

	repaired.push('\n');
	Some(repaired)
}

fn line_closes_tag(line: &str, name: &str) -> bool {
	let mut rest = line;

	while let Some(index) = rest.find("</") {
		let after_open = &rest[index + 2..];

		if let Some(after_name) = after_open.strip_prefix(name)
			&& after_name.starts_with('>')
		{
			return true;
		}
		rest = after_open;
	}

	false
}

fn tag_name(text: &str) -> &str {
	let end = text
		.find(|character: char| {
			!(character.is_alphanumeric() || character == '.' || character == '_')
		})
		.unwrap_or(text.len());
	&text[..end]
}

#[cfg(test)]
mod tests {
	use super::*;

	fn top_level(source: &str) -> (usize, bool) {
		let parsed = parse(source).unwrap();
		(parsed.root.children().map_or(0, Vec::len), parsed.partial)
	}

	#[test]
	fn parses_a_whole_document() {
		assert_eq!(
			top_level("Hello\n\n<Card>\n\nInside\n\n</Card>\n"),
			(2, false)
		);
	}

	#[test]
	fn renders_what_has_streamed_so_far() {
		// An attribute still being written.
		assert_eq!(top_level("Hello\n\nWorld\n\n<Card title=\"x"), (2, true));
		// A formula still being written.
		assert_eq!(top_level("Hello\n\nRent is {rent *"), (1, true));
	}

	#[test]
	fn closes_components_that_are_still_open() {
		let parsed = parse("Intro\n\n<Card title=\"Plan\">\n\nFirst line\n\nSecond li").unwrap();
		assert!(parsed.partial);
		let children = parsed.root.children().unwrap();
		assert_eq!(children.len(), 2);
		let Node::MdxJsxFlowElement(card) = &children[1] else {
			panic!("expected the card");
		};
		assert_eq!(card.name.as_deref(), Some("Card"));
		// The line still being written shows too.
		assert_eq!(card.children.len(), 2);
	}

	#[test]
	fn reports_a_document_that_never_parses() {
		assert!(parse("<Card title=\"x").is_err());
	}

	#[test]
	fn repairs_a_document_with_tags_that_are_already_closed() {
		let parsed = parse("Intro\n\n<Card>\n\nInside\n\n</Card>\n\n<Other title=\"x").unwrap();
		assert!(parsed.partial);
		let children = parsed.root.children().unwrap();
		assert_eq!(children.len(), 2);
		let Node::MdxJsxFlowElement(card) = &children[1] else {
			panic!("expected the card");
		};
		assert_eq!(card.name.as_deref(), Some("Card"));
	}

	#[test]
	fn recognizes_inline_closed_tags_without_allocating() {
		assert!(line_closes_tag("<Card>inline</Card>", "Card"));
		assert!(line_closes_tag("<Card></Inner></Card>", "Card"));
		assert!(!line_closes_tag("<Card></CardExtra>", "Card"));
		assert!(!line_closes_tag("<Card>", "Card"));
		assert!(close_open_tags("<Card>inline</Card>\n\nHello").is_none());
	}
}
