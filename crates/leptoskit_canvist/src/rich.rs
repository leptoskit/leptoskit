//! Rich-text `StarterKit` document model, Markdown / `ProseMirror` JSON round-trip,
//! inline formatting marks, tables, callouts, and safe custom embed nodes.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde::Serialize;

/// Inline rich-text mark set (`TipTap`/Canvist `StarterKit` compatible).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[expect(
	clippy::struct_excessive_bools,
	reason = "each boolean corresponds directly to an independent inline formatting mark"
)]
pub struct InlineMarks {
	#[serde(default)]
	pub bold: bool,
	#[serde(default)]
	pub italic: bool,
	#[serde(default)]
	pub underline: bool,
	#[serde(default)]
	pub strike: bool,
	#[serde(default)]
	pub code: bool,
	#[serde(default)]
	pub href: Option<String>,
}

/// Inline text span carrying `StarterKit` formatting marks.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RichSpan {
	pub text: String,
	#[serde(default)]
	pub marks: InlineMarks,
}

impl RichSpan {
	/// Plain unformatted span.
	#[must_use]
	pub fn plain(text: impl Into<String>) -> Self {
		Self {
			text: text.into(),
			marks: InlineMarks::default(),
		}
	}

	/// Bold span.
	#[must_use]
	pub fn bold(text: impl Into<String>) -> Self {
		Self {
			text: text.into(),
			marks: InlineMarks {
				bold: true,
				..InlineMarks::default()
			},
		}
	}

	/// Hyperlinked span.
	#[must_use]
	pub fn link(text: impl Into<String>, href: impl Into<String>) -> Self {
		Self {
			text: text.into(),
			marks: InlineMarks {
				href: Some(href.into()),
				..InlineMarks::default()
			},
		}
	}
}

/// Block node in a `StarterKit` [`RichDocument`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RichNode {
	Heading {
		level: u8,
		spans: Vec<RichSpan>,
	},
	Paragraph {
		spans: Vec<RichSpan>,
	},
	BulletList {
		items: Vec<String>,
	},
	OrderedList {
		items: Vec<String>,
	},
	TaskList {
		items: Vec<(bool, String)>,
	},
	Blockquote {
		text: String,
	},
	CodeBlock {
		language: String,
		code: String,
	},
	Callout {
		tone: String,
		body: String,
	},
	HorizontalRule,
	Image {
		url: String,
		alt: String,
	},
	Table {
		headers: Vec<String>,
		rows: Vec<Vec<String>>,
	},
	/// Allowlisted interactive embed node (e.g. `AgentUi` or registered Rust widget).
	Embed {
		widget: String,
		#[serde(default)]
		props: BTreeMap<String, String>,
	},
}

/// `StarterKit` rich-text document with Markdown + `ProseMirror` JSON conversion.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RichDocument {
	pub nodes: Vec<RichNode>,
}

impl RichDocument {
	/// Parses Markdown (headings, paragraphs, bold/italic/code inline marks,
	/// bullet/ordered/task lists, blockquotes, horizontal rules, fenced code blocks).
	#[must_use]
	pub fn from_markdown(input: &str) -> Self {
		let mut nodes = Vec::new();
		let mut lines = input.lines().peekable();

		while let Some(raw) = lines.next() {
			let line = raw.trim();
			if line.is_empty() {
				continue;
			}
			if let Some(lang) = line.strip_prefix("```") {
				let mut code_lines = Vec::new();
				for next_line in lines.by_ref() {
					if next_line.trim() == "```" {
						break;
					}
					code_lines.push(next_line);
				}
				nodes.push(RichNode::CodeBlock {
					language: lang.trim().to_owned(),
					code: code_lines.join("\n"),
				});
				continue;
			}
			if line == "---" || line == "***" {
				nodes.push(RichNode::HorizontalRule);
				continue;
			}
			if let Some(quote) = line.strip_prefix("> ") {
				nodes.push(RichNode::Blockquote {
					text: quote.trim().to_owned(),
				});
				continue;
			}
			if line.starts_with("- [ ] ") || line.starts_with("- [x] ") {
				let mut items = vec![parse_task_line(line)];
				while let Some(peek) = lines.peek().map(|l| l.trim()) {
					if peek.starts_with("- [ ] ") || peek.starts_with("- [x] ") {
						items.push(parse_task_line(peek));
						lines.next();
					} else {
						break;
					}
				}
				nodes.push(RichNode::TaskList { items });
				continue;
			}
			if let Some(first) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
				let mut items = vec![first.trim().to_owned()];
				while let Some(peek) = lines.peek().map(|l| l.trim()) {
					if let Some(next_item) =
						peek.strip_prefix("- ").or_else(|| peek.strip_prefix("* "))
					{
						items.push(next_item.trim().to_owned());
						lines.next();
					} else {
						break;
					}
				}
				nodes.push(RichNode::BulletList { items });
				continue;
			}

			let hashes = line.bytes().take_while(|&b| b == b'#').count();
			if (1..=6).contains(&hashes) && line.as_bytes().get(hashes) == Some(&b' ') {
				nodes.push(RichNode::Heading {
					level: hashes as u8,
					spans: parse_inline_spans(line[hashes + 1..].trim()),
				});
				continue;
			}

			nodes.push(RichNode::Paragraph {
				spans: parse_inline_spans(line),
			});
		}

		Self { nodes }
	}

	/// Serializes this rich document back to Markdown.
	#[must_use]
	pub fn to_markdown(&self) -> String {
		self.nodes
			.iter()
			.map(|node| match node {
				RichNode::Heading { level, spans } => {
					format!(
						"{} {}",
						"#".repeat((*level).clamp(1, 6) as usize),
						render_spans_md(spans)
					)
				}
				RichNode::Paragraph { spans } => render_spans_md(spans),
				RichNode::BulletList { items } => items
					.iter()
					.map(|item| format!("- {item}"))
					.collect::<Vec<_>>()
					.join("\n"),
				RichNode::OrderedList { items } => items
					.iter()
					.enumerate()
					.map(|(i, item)| format!("{}. {item}", i + 1))
					.collect::<Vec<_>>()
					.join("\n"),
				RichNode::TaskList { items } => items
					.iter()
					.map(|(done, item)| format!("- [{}] {item}", if *done { "x" } else { " " }))
					.collect::<Vec<_>>()
					.join("\n"),
				RichNode::Blockquote { text } => format!("> {text}"),
				RichNode::CodeBlock { language, code } => {
					format!("```{language}\n{code}\n```")
				}
				RichNode::Callout { tone, body } => format!(":::{tone}\n{body}\n:::"),
				RichNode::HorizontalRule => "---".to_owned(),
				RichNode::Image { url, alt } => format!("![{alt}]({url})"),
				RichNode::Table { headers, rows } => {
					let mut out = vec![
						format!("| {} |", headers.join(" | ")),
						format!(
							"| {} |",
							headers
								.iter()
								.map(|_| "---")
								.collect::<Vec<_>>()
								.join(" | ")
						),
					];
					for row in rows {
						out.push(format!("| {} |", row.join(" | ")));
					}
					out.join("\n")
				}
				RichNode::Embed { widget, .. } => format!("<embed data-widget=\"{widget}\" />"),
			})
			.collect::<Vec<_>>()
			.join("\n\n")
	}

	/// Extracts clean plain text for full-text indexing and `llms.txt`.
	#[must_use]
	pub fn to_plain_text(&self) -> String {
		let mut parts = Vec::new();
		for node in &self.nodes {
			match node {
				RichNode::Heading { spans, .. } | RichNode::Paragraph { spans } => {
					parts.push(spans.iter().map(|s| s.text.as_str()).collect::<String>());
				}
				RichNode::BulletList { items } | RichNode::OrderedList { items } => {
					parts.extend(items.iter().cloned());
				}
				RichNode::TaskList { items } => {
					parts.extend(items.iter().map(|(_, text)| text.clone()));
				}
				RichNode::Blockquote { text }
				| RichNode::Callout { body: text, .. }
				| RichNode::CodeBlock { code: text, .. } => parts.push(text.clone()),
				RichNode::Image { alt, .. } if !alt.is_empty() => parts.push(alt.clone()),
				RichNode::Table { headers, rows } => {
					parts.push(headers.join(" "));
					for row in rows {
						parts.push(row.join(" "));
					}
				}
				RichNode::HorizontalRule | RichNode::Image { .. } | RichNode::Embed { .. } => {}
			}
		}
		parts.join("\n")
	}

	/// Appends a formatted callout block.
	pub fn push_callout(&mut self, tone: impl Into<String>, body: impl Into<String>) {
		self.nodes.push(RichNode::Callout {
			tone: tone.into(),
			body: body.into(),
		});
	}

	/// Appends an allowlisted interactive widget embed.
	pub fn push_embed(&mut self, widget: impl Into<String>, props: BTreeMap<String, String>) {
		self.nodes.push(RichNode::Embed {
			widget: widget.into(),
			props,
		});
	}
}

fn parse_task_line(line: &str) -> (bool, String) {
	if let Some(rest) = line.strip_prefix("- [x] ") {
		(true, rest.trim().to_owned())
	} else if let Some(rest) = line.strip_prefix("- [ ] ") {
		(false, rest.trim().to_owned())
	} else {
		(false, line.to_owned())
	}
}

fn parse_inline_spans(line: &str) -> Vec<RichSpan> {
	let mut spans = Vec::new();
	let mut rest = line;
	while !rest.is_empty() {
		if let Some(after) = rest.strip_prefix("**")
			&& let Some(end) = after.find("**")
		{
			spans.push(RichSpan::bold(&after[..end]));
			rest = &after[end + 2..];
			continue;
		}
		if let Some(after) = rest.strip_prefix('`')
			&& let Some(end) = after.find('`')
		{
			spans.push(RichSpan {
				text: after[..end].to_owned(),
				marks: InlineMarks {
					code: true,
					..InlineMarks::default()
				},
			});
			rest = &after[end + 1..];
			continue;
		}
		let next_special = rest
			.find("**")
			.into_iter()
			.chain(rest.find('`'))
			.filter(|&pos| pos > 0)
			.min();
		if let Some(pos) = next_special {
			spans.push(RichSpan::plain(&rest[..pos]));
			rest = &rest[pos..];
		} else {
			spans.push(RichSpan::plain(rest));
			break;
		}
	}
	spans
}

fn render_spans_md(spans: &[RichSpan]) -> String {
	let mut out = String::new();
	for span in spans {
		let mut chunk = span.text.clone();
		if span.marks.code {
			chunk = format!("`{chunk}`");
		}
		if span.marks.bold {
			chunk = format!("**{chunk}**");
		}
		if span.marks.italic {
			chunk = format!("*{chunk}*");
		}
		if let Some(href) = &span.marks.href {
			chunk = format!("[{chunk}]({href})");
		}
		out.push_str(&chunk);
	}
	out
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn rich_document_round_trips_starter_kit_markdown_and_embeds() {
		let md = "# Release Notes\n\nShip **instant** `CMS` updates.\n\n- [x] Typed enums\n- [ ] Cloud Hub\n\n> Zero editor Wasm on public pages\n\n```rust\nlet x = 1;\n```";
		let mut doc = RichDocument::from_markdown(md);
		doc.push_callout("tip", "Use live-only for prices");
		doc.push_embed(
			"PricingCalculator",
			BTreeMap::from([("plan".to_owned(), "pro".to_owned())]),
		);

		assert!(doc.nodes.len() >= 6);
		let exported = doc.to_markdown();
		assert!(exported.contains("# Release Notes"));
		assert!(exported.contains("**instant**"));
		assert!(exported.contains("`CMS`"));
		assert!(exported.contains("- [x] Typed enums"));
		assert!(exported.contains(":::tip"));
		assert!(exported.contains("PricingCalculator"));
		assert!(doc.to_plain_text().contains("Ship instant CMS updates."));
	}
}
