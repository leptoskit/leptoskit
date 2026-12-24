use std::cell::RefCell;
use std::collections::HashMap;

use leptoskit_web::HtmlElement;
use leptoskit_web::HtmlNode;
use leptoskit_web::RawHtml;
use leptoskit_web::html;
use markdown::mdast;
use markdown::mdast::AlignKind;
use markdown::mdast::AttributeContent;
use markdown::mdast::AttributeValue;
use markdown::mdast::Node;

use crate::Components;
use crate::Diagnostic;
use crate::Document;
use crate::Props;
use crate::components::CalloutKind;
use crate::components::callout;
use crate::highlight;

/// A rendered document: the view, and what a site needs to know about it.
pub struct Rendered {
	/// The document as an HTML node tree.
	pub view: HtmlNode,
	/// The text of the first `#` heading, the page's title.
	pub title: Option<String>,
	/// The text of the first paragraph, a summary for search engines and
	/// link previews.
	pub summary: Option<String>,
	/// Every heading, in order, with the `id` its element carries.
	pub headings: Vec<Heading>,
	/// The document's text split at its headings, for a search index.
	pub sections: Vec<Section>,
	/// Every link and image target, as written in the source.
	pub links: Vec<Link>,
	footnotes: Vec<String>,
}

impl Rendered {
	/// Every `id` a link can point at with `#`: headings and footnotes.
	pub fn anchors(&self) -> impl Iterator<Item = &str> {
		self.headings
			.iter()
			.map(|heading| heading.id.as_str())
			.chain(self.footnotes.iter().map(String::as_str))
	}
}

/// A heading in a [`Rendered`] document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heading {
	/// 1 for `#`, up to 6 for `######`.
	pub depth: u8,
	/// The element's `id`, unique in the document.
	pub id: String,
	/// The heading as plain text.
	pub text: String,
}

/// The text under one heading, or before the first heading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
	/// The heading's `id`, or `None` for text before the first heading.
	pub id: Option<String>,
	/// The heading as plain text.
	pub heading: Option<String>,
	/// The section's prose, with code blocks left out and whitespace
	/// collapsed.
	pub text: String,
	/// Names a table in the section lists in its first column, such as
	/// `Button` for a row that starts with `` `Button(label)` ``, so a search
	/// for a component finds the row that describes it.
	pub terms: Vec<String>,
}

/// A link or image target in a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
	/// The target as written, before any rewriting.
	pub url: String,
	/// The 1-indexed line of the link.
	pub line: usize,
	/// The 1-indexed column of the link.
	pub column: usize,
}

/// Renders documents with a set of components.
///
/// ```
/// use leptoskit_docs::Components;
/// use leptoskit_docs::Document;
/// use leptoskit_docs::Renderer;
///
/// let components = Components::new();
/// let document = Document::parse("Read [the guide](guide.md#setup).").unwrap();
/// let rendered = Renderer::new(&components)
/// 	.rewrite_urls(|url| url.replace(".md", ".html"))
/// 	.render(&document)
/// 	.unwrap();
///
/// assert_eq!(rendered.links[0].url, "guide.md#setup");
/// ```
pub struct Renderer<'a> {
	components: &'a Components,
	rewrite_url: Box<dyn Fn(&str) -> String + 'a>,
}

impl<'a> Renderer<'a> {
	/// A renderer that leaves URLs as they are written.
	pub fn new(components: &'a Components) -> Self {
		Self {
			components,
			rewrite_url: Box::new(str::to_owned),
		}
	}

	/// Passes every link and image target through `rewrite` before it is
	/// rendered, such as to point links at `.md` files to built pages.
	#[must_use]
	pub fn rewrite_urls(mut self, rewrite: impl Fn(&str) -> String + 'a) -> Self {
		self.rewrite_url = Box::new(rewrite);
		self
	}

	/// Renders `document`, or lists everything wrong with it: unknown
	/// components, invalid or unknown props, and footnotes without a
	/// definition.
	pub fn render(&self, document: &Document) -> Result<Rendered, Vec<Diagnostic>> {
		let mut walker = Walker {
			components: self.components,
			links: LinkLog {
				rewrite: &*self.rewrite_url,
				links: RefCell::new(Vec::new()),
			},
			definitions: HashMap::new(),
			footnote_definitions: HashMap::new(),
			footnotes: Vec::new(),
			slugs: HashMap::new(),
			title: None,
			summary: None,
			headings: Vec::new(),
			sections: Vec::new(),
			quiet: 0,
			in_table: 0,
			diagnostics: Vec::new(),
		};
		walker.collect_definitions(&document.root);

		let body = walker.children(&document.root, false);

		let view = match walker.footnotes_section() {
			Some(footnotes) => HtmlNode::fragment([body, footnotes]),
			None => body,
		};

		if !walker.diagnostics.is_empty() {
			return Err(walker.diagnostics);
		}

		for section in &mut walker.sections {
			section.text = searchable(&section.text);
		}

		Ok(Rendered {
			view,
			title: walker.title,
			summary: walker.summary,
			headings: walker.headings,
			sections: walker.sections,
			links: walker.links.links.into_inner(),
			footnotes: walker
				.footnotes
				.into_iter()
				.map(|id| footnote_id(&id))
				.collect(),
		})
	}
}

/// Renders `document` with `components`, leaving URLs as written.
pub fn render(document: &Document, components: &Components) -> Result<Rendered, Vec<Diagnostic>> {
	Renderer::new(components).render(document)
}

/// Parses and renders `source` straight to an HTML string.
pub fn render_to_html(source: &str, components: &Components) -> Result<String, Vec<Diagnostic>> {
	let document = Document::parse(source).map_err(|diagnostic| vec![diagnostic])?;
	Ok(render(&document, components)?.view.to_html_string())
}

/// Rewrites and records link targets, shared with the [`Props`] of every
/// component so links in props are checked like links in prose.
pub(crate) struct LinkLog<'a> {
	rewrite: &'a dyn Fn(&str) -> String,
	links: RefCell<Vec<Link>>,
}

impl LinkLog<'_> {
	pub(crate) fn record(&self, url: &str, line: usize, column: usize) -> String {
		self.links.borrow_mut().push(Link {
			url: url.to_owned(),
			line,
			column,
		});
		(self.rewrite)(url)
	}
}

struct Walker<'d, 'r> {
	components: &'r Components,
	links: LinkLog<'r>,
	definitions: HashMap<&'d str, &'d mdast::Definition>,
	footnote_definitions: HashMap<&'d str, &'d mdast::FootnoteDefinition>,
	/// Footnote identifiers in the order they are first referenced.
	footnotes: Vec<String>,
	slugs: HashMap<String, usize>,
	title: Option<String>,
	summary: Option<String>,
	headings: Vec<Heading>,
	sections: Vec<Section>,
	/// Above zero while rendering text that is not section prose, such as a
	/// heading's own text.
	quiet: usize,
	/// Above zero while rendering a table's cells.
	in_table: usize,
	diagnostics: Vec<Diagnostic>,
}

impl<'d> Walker<'d, '_> {
	fn collect_definitions(&mut self, node: &'d Node) {
		match node {
			Node::Definition(definition) => {
				self.definitions.insert(&definition.identifier, definition);
			}
			Node::FootnoteDefinition(definition) => {
				self.footnote_definitions
					.insert(&definition.identifier, definition);
			}
			_ => {}
		}

		for child in node.children().into_iter().flatten() {
			self.collect_definitions(child);
		}
	}

	fn children(&mut self, node: &'d Node, tight: bool) -> HtmlNode {
		self.nodes(node.children().map_or(&[][..], Vec::as_slice), tight)
	}

	fn nodes(&mut self, nodes: &'d [Node], tight: bool) -> HtmlNode {
		HtmlNode::fragment(
			nodes
				.iter()
				// Definitions render where they are used, not where they are written.
				.filter(|node| !matches!(node, Node::Definition(_) | Node::FootnoteDefinition(_)))
				.map(|node| self.node(node, tight)),
		)
	}

	/// Renders one node. `tight` is set for the children of a list item in a
	/// tight list, whose paragraphs render without `<p>`.
	#[allow(clippy::too_many_lines)]
	fn node(&mut self, node: &'d Node, tight: bool) -> HtmlNode {
		let at = position(node);

		match node {
			Node::Root(_) => self.children(node, false),
			Node::Paragraph(_) => {
				if self.summary.is_none() && self.quiet == 0 {
					self.summary = Some(node.to_string());
				}

				let children = self.children(node, false);
				self.prose(" ");
				if tight || only_elements(node) {
					children
				} else {
					html::p().child(children).into()
				}
			}
			Node::Heading(heading) => self.heading(heading),
			Node::Blockquote(quote) => self.blockquote(quote),
			Node::List(list) => {
				let tight = !list.spread
					&& list
						.children
						.iter()
						.all(|item| !matches!(item, Node::ListItem(item) if item.spread));
				let items = list
					.children
					.iter()
					.map(|item| self.node(item, tight))
					.collect::<Vec<_>>();

				match (list.ordered, list.start) {
					(true, Some(start)) if start != 1 => html::ol()
						.attr("start", start.to_string())
						.children(items)
						.into(),

					(true, _) => html::ol().children(items).into(),
					(false, _) => html::ul().children(items).into(),
				}
			}
			Node::ListItem(item) => {
				let children = self.children(node, tight);
				self.prose(BOUNDARY);
				match item.checked {
					Some(checked) => html::li()
						.class("lk-task")
						.child(
							html::input()
								.attr("type", "checkbox")
								.bool_attr("disabled", true)
								.bool_attr("checked", checked),
						)
						.child(children)
						.into(),
					None => html::li().child(children).into(),
				}
			}
			Node::Code(code) => self.code(code, at),
			Node::Table(table) => self.table(table),
			Node::ThematicBreak(_) => html::hr().into(),
			Node::Text(text) => {
				// Search reads the text as typed; the page shows curly quotes.
				self.prose(&text.value);
				HtmlNode::text(smart_quotes(&text.value))
			}
			Node::InlineCode(code) => {
				self.prose(&code.value);
				// A short token (a flag, a type, a file name, `lk run`) never
				// breaks in the middle. Longer code with spaces may wrap at
				// them, like words. Long code, and any code in a table, may
				// also break at its seams (`leptoskit_` / `platform`), so it
				// never pushes a column wider than a phone.
				let length = code.value.chars().count();
				let long = length > 28;
				// In a table any code with spaces wraps at them, so a narrow
				// column never cuts a short command mid-word.
				let words = (length > 20 || self.in_table > 0) && code.value.contains(' ');
				let breaks = long || self.in_table > 0;
				// A flag or name of 16 characters or fewer fits any column,
				// so a narrow screen never splits it (`--` / `cloud`).
				let short = length <= SHORT_CODE && !code.value.contains(' ');
				// A long name that a wide prose column still holds on a line
				// keeps whole there; only a phone breaks it at its seams.
				let fits =
					long && self.in_table == 0 && length <= WIDE_CODE && !code.value.contains(' ');
				let element = html::code()
					.bool_attr("data-long", long)
					.bool_attr("data-words", words)
					.bool_attr("data-short", short)
					.bool_attr("data-fits", fits);
				if words {
					element.children(words_of(&code.value, breaks)).into()
				} else if breaks {
					element.children(breakable(&code.value)).into()
				} else {
					element.text(&code.value).into()
				}
			}
			Node::Emphasis(_) => html::em().child(self.children(node, false)).into(),
			Node::Strong(_) => html::strong().child(self.children(node, false)).into(),
			Node::Delete(_) => html::del().child(self.children(node, false)).into(),
			Node::Break(_) => html::br().into(),
			Node::Link(link) => self.link(&link.url, link.title.as_deref(), node, at),
			Node::LinkReference(reference) => {
				match self.definitions.get(reference.identifier.as_str()) {
					Some(definition) => {
						self.link(&definition.url, definition.title.as_deref(), node, at)
					}
					None => self.children(node, false),
				}
			}
			Node::Image(image) => self.image(&image.url, &image.alt, image.title.as_deref(), at),
			Node::ImageReference(reference) => {
				match self.definitions.get(reference.identifier.as_str()) {
					Some(definition) => self.image(
						&definition.url,
						&reference.alt,
						definition.title.as_deref(),
						at,
					),
					None => HtmlNode::text(&reference.alt),
				}
			}
			Node::FootnoteReference(reference) => self.footnote_reference(&reference.identifier),
			Node::MdxJsxFlowElement(element) => self.element(
				element.name.as_deref(),
				&element.attributes,
				&element.children,
				at,
			),
			Node::MdxJsxTextElement(element) => self.element(
				element.name.as_deref(),
				&element.attributes,
				&element.children,
				at,
			),
			// The parse options turn every other construct off.
			_ => {
				self.diagnostics
					.push(Diagnostic::new(at.0, at.1, "unsupported Markdown"));
				HtmlNode::Fragment(Vec::new())
			}
		}
	}

	fn prose(&mut self, text: &str) {
		if self.quiet > 0 {
			return;
		}

		if self.sections.is_empty() {
			self.sections.push(Section {
				id: None,
				heading: None,
				text: String::new(),
				terms: Vec::new(),
			});
		}

		let section = self.sections.last_mut().expect("a section was just pushed");
		section.text.push_str(text);
	}

	fn heading(&mut self, heading: &'d mdast::Heading) -> HtmlNode {
		let text = Node::Heading(heading.clone()).to_string();
		let id = self.slug(&text);

		if heading.depth == 1 && self.title.is_none() {
			self.title = Some(text.clone());
		}

		self.headings.push(Heading {
			depth: heading.depth,
			id: id.clone(),
			text: text.clone(),
		});
		self.sections.push(Section {
			id: Some(id.clone()),
			heading: Some(text),
			text: String::new(),
			terms: Vec::new(),
		});

		self.quiet += 1;
		let children = self.nodes(&heading.children, false);
		self.quiet -= 1;

		// The `#` is a pointer affordance for copying a section's address. It
		// sits inside the heading, so it is hidden from assistive technology
		// and the tab order: a named link there would be read as part of
		// every heading's name, and "On this page" already links every
		// section for keyboards and screen readers.
		let anchor = html::a()
			.attr("href", format!("#{id}"))
			.attr("aria-hidden", "true")
			.attr("tabindex", "-1")
			.class("lk-anchor")
			.text("#");

		let element = match heading.depth {
			1 => html::h1(),
			2 => html::h2(),
			3 => html::h3(),
			4 => html::h4(),
			5 => html::h5(),
			_ => html::h6(),
		};

		element.id(id).child(children).child(anchor).into()
	}

	/// A GitHub-style slug, made unique in the document with a numbered
	/// suffix.
	fn slug(&mut self, text: &str) -> String {
		let mut slug: String = text
			.trim()
			.chars()
			.flat_map(char::to_lowercase)
			.filter_map(|character| {
				if character.is_alphanumeric() || matches!(character, '-' | '_') {
					Some(character)
				} else if character.is_whitespace() {
					Some('-')
				} else {
					None
				}
			})
			.collect();

		if slug.is_empty() {
			slug.push_str("section");
		}

		let seen = self.slugs.entry(slug.clone()).or_insert(0);
		*seen += 1;

		if *seen > 1 {
			slug = format!("{slug}-{}", *seen - 1);
		}

		slug
	}

	/// A blockquote, or a callout when it opens with a GitHub alert marker
	/// such as `[!TIP]`.
	fn blockquote(&mut self, quote: &'d mdast::Blockquote) -> HtmlNode {
		let alert = match quote.children.first() {
			Some(Node::Paragraph(paragraph)) => match paragraph.children.first() {
				Some(Node::Text(text)) => alert(&text.value),
				_ => None,
			},

			_ => None,
		};

		let Some((kind, rest)) = alert else {
			return html::blockquote()
				.child(self.nodes(&quote.children, false))
				.into();
		};

		let Some(Node::Paragraph(first)) = quote.children.first() else {
			unreachable!("an alert starts with a paragraph");
		};
		let rest = rest.trim_start().to_owned();
		self.prose(&rest);
		let mut lead = Vec::new();

		if !rest.is_empty() {
			lead.push(HtmlNode::text(smart_quotes(&rest)));
		}

		lead.extend(
			first.children[1..]
				.iter()
				.map(|child| self.node(child, false)),
		);

		self.prose(" ");

		let mut body = Vec::new();

		if !lead.is_empty() {
			body.push(html::p().children(lead).into());
		}

		body.push(self.nodes(&quote.children[1..], false));
		callout(kind, None, HtmlNode::Fragment(body))
	}

	fn code(&mut self, code: &mdast::Code, at: (usize, usize)) -> HtmlNode {
		let language = code.lang.as_deref().and_then(highlight::language);
		let title = code.meta.as_deref().and_then(code_title);
		let lang = language.unwrap_or("text");
		// A file tree drawn with box rules reaches a screen reader as a
		// nested list instead: the drawing, read out, is a run of "├──".
		let files = language.is_none().then(|| file_tree(&code.value)).flatten();
		let drawn = |c: char| ('\u{2500}'..='\u{257f}').contains(&c);
		// So does any other drawing with box rules (boxes and arrows): its
		// words, as a list of steps in reading order.
		let steps = (files.is_none() && language.is_none() && code.value.contains(drawn))
			.then(|| diagram_steps(&code.value));
		let body = if files.is_some() {
			html::code()
				.attr("aria-hidden", "true")
				.children(tree_lines(&code.value))
				.into()
		} else if steps.is_some() {
			html::code()
				.attr("aria-hidden", "true")
				.text(code.value.as_str())
				.into()
		} else {
			self.highlighted(&code.value, language, at)
		};

		// The head is part of the page, not added by the script, so the block
		// keeps its height as the page loads. Its copy button stays hidden
		// until the script finds a clipboard to write to.
		let copy = html::button()
			.attr("type", "button")
			.class("lk-copy")
			.attr("aria-label", "Copy code")
			.bool_attr("hidden", true)
			.text("Copy");
		let head =
			match title {
				Some(title) => html::figcaption()
					.class("lk-code-head")
					.child(html::span().class("lk-code-title").text(title)),
				None => html::div().class("lk-code-head").child(
					html::span().class("lk-code-lang").text(if files.is_some() {
						"file tree".to_owned()
					} else if language.is_none() && code.value.contains(drawn) {
						// Boxes and arrows drawn with rules: a picture, not code
						// to copy into a file.
						"diagram".to_owned()
					} else {
						code_label(lang)
					}),
				),
			};

		// Plain output (an error message, a log line) wraps on a narrow
		// screen like prose rather than scrolling a long line out of sight.
		// A block that draws with its columns (a tree, a table) keeps its
		// shape.
		let wraps = language.is_none()
			&& !code
				.value
				.lines()
				.any(|line| line.contains(|c: char| drawn(c) || c == '|'));
		// A tree drawn with box rules sets its lines close, so the vertical
		// rules (taller than the mono's own glyphs) join from line to line.
		let tree = code.value.contains(drawn);
		// Any other block offers to wrap its long lines instead of scrolling
		// them (one switch for every block on the site, remembered). Like
		// Copy, it holds its place unseen until the script finds that the
		// block has a line too long for it.
		let wrap = (!wraps && !tree).then(|| {
			html::button()
				.attr("type", "button")
				.class("lk-wrap")
				.attr("aria-pressed", "false")
				.bool_attr("hidden", true)
				.text("Wrap")
		});

		html::figure()
			.attr("data-lang", lang)
			.bool_attr("data-wrap", wraps)
			.bool_attr("data-tree", tree)
			.class("lk-code")
			.child(head.child_opt(wrap).child(copy))
			.child(html::pre().child(body))
			.child(files.map_or(HtmlNode::Fragment(Vec::new()), |files| {
				html::ul()
					.class("lk-visually-hidden")
					.attr("aria-label", "File tree")
					.children(files)
					.into()
			}))
			.child(steps.map_or(HtmlNode::Fragment(Vec::new()), |steps| {
				html::ol()
					.class("lk-visually-hidden")
					.attr("aria-label", "Diagram")
					.children(nested_items(&steps))
					.into()
			}))
			.into()
	}

	/// `source` as highlighted `<code>`, or as plain text when no grammar
	/// knows `language`.
	fn highlighted(
		&mut self,
		source: &str,
		language: Option<&str>,
		at: (usize, usize),
	) -> HtmlNode {
		let highlighted = match language.map(|language| highlight::highlight(source, language)) {
			Some(Ok(html)) => html,
			Some(Err(message)) => {
				self.diagnostics.push(Diagnostic::new(at.0, at.1, message));
				None
			}
			None => None,
		};

		// Each source line is a span of its own, so Wrap can hang a wrapped
		// line under the line it continues (skribble.css).
		let html = match highlighted {
			Some(html) => html,
			None => escape_text(source),
		};

		html::code()
			.raw_html(RawHtml::trusted(code_lines(&html, source)))
			.into()
	}

	fn table(&mut self, table: &'d mdast::Table) -> HtmlNode {
		let mut rows = table.children.iter();
		// Each body cell carries its column's heading, so a narrow screen can
		// stack a row into a card of labelled values.
		let labels = rows
			.clone()
			.next()
			.and_then(Node::children)
			.map(|cells| {
				cells
					.iter()
					.map(|cell| cell.to_string().trim().to_owned())
					.collect::<Vec<_>>()
			})
			.unwrap_or_default();
		let terms = rows
			.clone()
			.skip(1)
			.filter_map(|row| row.children()?.first()?.children()?.first())
			.filter_map(|first| match first {
				Node::InlineCode(code) => table_term(&code.value),
				_ => None,
			})
			.collect::<Vec<_>>();

		if !terms.is_empty() && self.quiet == 0 {
			self.prose("");
			let section = self.sections.last_mut().expect("prose opens a section");

			for term in terms {
				if !section.terms.contains(&term) {
					section.terms.push(term);
				}
			}
		}

		// A table of three or more columns whose values are all short (figures,
		// yes or no, a version) stacks on a phone into cards whose values sit
		// two to a line, rather than one under the other.
		let compact = labels.len() >= 3
			&& rows.clone().skip(1).all(|row| {
				row.children()
					.into_iter()
					.flatten()
					.skip(1)
					.all(|cell| cell.to_string().trim().chars().count() <= COMPACT_VALUE)
			});
		// A column of single short words (a maturity, yes or no, a version)
		// takes only the width they need, leaving the rest to the columns of
		// prose beside it.
		let fit = (0..labels.len())
			.map(|column| {
				let short = |text: &str| {
					let text = text.trim();
					text.chars().count() <= FIT_VALUE && !text.contains(char::is_whitespace)
				};
				short(&labels[column])
					&& rows.clone().skip(1).all(|row| {
						row.children()
							.and_then(|cells| cells.get(column))
							.is_none_or(|cell| short(&cell.to_string()))
					})
			})
			.collect::<Vec<_>>();
		// A column holding sentences: in a wide table it keeps room for a few
		// words a line, and the table scrolls, rather than every column
		// starving it down to a word.
		let prose = (0..labels.len())
			.map(|column| {
				rows.clone().skip(1).any(|row| {
					row.children()
						.and_then(|cells| cells.get(column))
						.is_some_and(|cell| cell.to_string().trim().chars().count() > PROSE_VALUE)
				})
			})
			.collect::<Vec<_>>();
		// A two-column table that names things in code and says what each
		// one is reads as a list on a phone: the name on a line of its own,
		// and what it is under it at the column's full width, rather than in
		// what the names leave of a narrow row.
		let glossary = labels.len() == 2
			&& rows.clone().nth(1).is_some()
			&& rows.clone().skip(1).all(|row| {
				matches!(
					row.children()
						.and_then(|cells| cells.first())
						.and_then(Node::children)
						.and_then(|children| children.first()),
					Some(Node::InlineCode(_))
				)
			});
		// A table of three or more columns stacks into cards on a phone, and
		// a glossary (or a two-column table too wide for the phone) into a
		// list, and a browser that drops a table's semantics with its display
		// (WebKit has) would read them as loose text: explicit roles keep the
		// rows, cells and headings a screen reader announces.
		let roles = labels.len() >= 2 || glossary;
		self.in_table += 1;
		// Column headings stay out of the search text: a result's snippet
		// shows what a row says, not "Name · Type · Notes" ahead of it.
		self.quiet += 1;
		let head = rows
			.next()
			.map(|row| self.row(row, &table.align, None, (&fit, &prose), roles));

		self.quiet -= 1;
		let body = rows
			.map(|row| self.row(row, &table.align, Some(&labels), (&fit, &prose), roles))
			.collect::<Vec<_>>();
		self.in_table -= 1;
		let role = |name: &'static str| roles.then_some(name);
		// A dense table (five columns with sentences in one, or four with
		// sentences in two) reads better as cards before the column gets as
		// narrow as a tablet's: on a laptop its columns of sentences would
		// hold a word or two a line. Its wrapper (`lk-table-dense`) is the
		// container the card rules ask, at four fifths of the column, so they
		// apply below about 52rem rather than 42rem.
		let sentences = prose.iter().filter(|column| **column).count();
		let dense = !compact
			&& ((labels.len() >= 5 && sentences >= 1) || (labels.len() >= 4 && sentences >= 2));

		// The outer box holds the frame still while the inner one scrolls a
		// table wider than the column.
		let table = html::div()
			.class("lk-table")
			.bool_attr("data-compact", compact)
			.bool_attr("data-terms", glossary)
			.child(
				html::div().class("lk-table-scroll").child(
					html::table()
						.attr_opt("role", role("table"))
						.child(
							html::thead()
								.attr_opt("role", role("rowgroup"))
								.child_opt(head),
						)
						.child(
							html::tbody()
								.attr_opt("role", role("rowgroup"))
								.children(body),
						),
				),
			);

		if dense {
			html::div().class("lk-table-dense").child(table).into()
		} else {
			table.into()
		}
	}

	/// Renders a table row: header cells when `labels` is `None`, otherwise
	/// body cells labelled with their column headings.
	fn row(
		&mut self,
		row: &'d Node,
		align: &[AlignKind],
		labels: Option<&[String]>,
		(fit, prose): (&[bool], &[bool]),
		roles: bool,
	) -> HtmlNode {
		let cells = row
			.children()
			.into_iter()
			.flatten()
			.enumerate()
			.map(|(column, cell)| {
				let style = match align.get(column) {
					Some(AlignKind::Left) => Some("text-align: left;"),
					Some(AlignKind::Right) => Some("text-align: right;"),
					Some(AlignKind::Center) => Some("text-align: center;"),
					Some(AlignKind::None) | None => None,
				};

				// A figure and its unit ("24.4 ms") stay on one line.
				let figure = labels.is_some() && {
					let text = cell.to_string();
					let text = text.trim();
					text.starts_with(|c: char| c.is_ascii_digit())
						&& text.chars().count() <= FIGURE_VALUE
				};
				let children = self.children(cell, false);
				self.prose(BOUNDARY);

				let element = match labels {
					None => html::th().attr_opt("role", roles.then_some("columnheader")),
					Some(labels) => html::td()
						.attr_opt("role", roles.then_some("cell"))
						.attr_opt(
							"data-label",
							labels.get(column).filter(|label| !label.is_empty()),
						),
				};

				element
					.attr_opt("style", style)
					.bool_attr("data-fit", fit.get(column).copied().unwrap_or(false))
					.bool_attr("data-prose", prose.get(column).copied().unwrap_or(false))
					.bool_attr("data-figure", figure)
					.child(children)
			})
			.collect::<Vec<_>>();

		html::tr()
			.attr_opt("role", roles.then_some("row"))
			.children(cells)
			.into()
	}

	fn link(
		&mut self,
		url: &str,
		title: Option<&str>,
		node: &'d Node,
		at: (usize, usize),
	) -> HtmlNode {
		let href = self.links.record(url, at.0, at.1);
		let children = self.children(node, false);
		html::a()
			.attr("href", href)
			.attr_opt("title", title)
			.child(children)
			.into()
	}

	fn image(&mut self, url: &str, alt: &str, title: Option<&str>, at: (usize, usize)) -> HtmlNode {
		let src = self.links.record(url, at.0, at.1);
		html::img()
			.attr("src", src)
			.attr("alt", alt)
			.attr_opt("title", title)
			.attr("loading", "lazy")
			.into()
	}

	/// GFM only parses a reference to a footnote that is defined, so every
	/// reference has a definition.
	fn footnote_reference(&mut self, identifier: &str) -> HtmlNode {
		// Only the first reference carries the id the footnote links back to.
		let (number, back) =
			if let Some(index) = self.footnotes.iter().position(|seen| seen == identifier) {
				(index + 1, None)
			} else {
				self.footnotes.push(identifier.to_owned());
				(
					self.footnotes.len(),
					Some(format!("{}-ref", footnote_id(identifier))),
				)
			};

		html::sup()
			.class("lk-footnote-ref")
			.child(
				html::a()
					.attr("href", format!("#{}", footnote_id(identifier)))
					.attr_opt("id", back)
					.text(number.to_string()),
			)
			.into()
	}

	/// The footnotes, in the order they were first referenced.
	fn footnotes_section(&mut self) -> Option<HtmlNode> {
		if self.footnotes.is_empty() {
			return None;
		}

		let mut items = Vec::new();
		let mut index = 0;
		// Definitions can reference further footnotes, which extends the list.
		while let Some(identifier) = self.footnotes.get(index).cloned() {
			let definition = self.footnote_definitions[identifier.as_str()];
			let id = footnote_id(&identifier);
			let content = self.nodes(&definition.children, false);
			items.push(
				html::li().id(id.clone()).child(content).child(
					html::a()
						.attr("href", format!("#{id}-ref"))
						.attr("aria-label", "Back to the text")
						.class("lk-footnote-back")
						.text("↩"),
				),
			);
			index += 1;
		}

		Some(
			html::section()
				.class("lk-footnotes")
				.child(html::ol().children(items))
				.into(),
		)
	}

	fn element(
		&mut self,
		name: Option<&str>,
		attributes: &[AttributeContent],
		children: &'d [Node],
		at: (usize, usize),
	) -> HtmlNode {
		match name {
			None => self.nodes(children, false),

			Some(name) if name.starts_with(|first: char| first.is_ascii_uppercase()) => {
				self.component(name, attributes, children, at)
			}

			Some(name) => self.html_element(name, attributes, children, at),
		}
	}

	fn component(
		&mut self,
		name: &str,
		attributes: &[AttributeContent],
		children: &'d [Node],
		at: (usize, usize),
	) -> HtmlNode {
		let Some(component) = self.components.get(name) else {
			let known = self.components.names().collect::<Vec<_>>().join(", ");
			self.diagnostics.push(Diagnostic::new(
				at.0,
				at.1,
				format!("unknown component <{name}>; the known components are {known}"),
			));

			return HtmlNode::Fragment(Vec::new());
		};

		let body = self.nodes(children, false);

		let props = match Props::new(name, attributes, &self.links, at) {
			Ok(props) => props,
			Err(error) => {
				self.diagnostics
					.push(Diagnostic::new(at.0, at.1, error.to_string()));
				return HtmlNode::Fragment(Vec::new());
			}
		};

		let view = component(&props, Box::new(move || body));

		for unread in props.unread() {
			self.diagnostics.push(Diagnostic::new(
				at.0,
				at.1,
				format!("<{name}> has no `{unread}` attribute"),
			));
		}

		view.unwrap_or_else(|error| {
			self.diagnostics
				.push(Diagnostic::new(at.0, at.1, error.to_string()));
			HtmlNode::Fragment(Vec::new())
		})
	}

	fn html_element(
		&mut self,
		name: &str,
		attributes: &[AttributeContent],
		children: &'d [Node],
		at: (usize, usize),
	) -> HtmlNode {
		let mut element = HtmlElement::new(name);

		for attribute in attributes {
			let AttributeContent::Property(property) = attribute else {
				self.diagnostics.push(Diagnostic::new(
					at.0,
					at.1,
					format!("<{name}> cannot take spread attributes"),
				));
				continue;
			};

			let value = match &property.value {
				None => String::new(),
				Some(AttributeValue::Literal(value)) => value.clone(),
				Some(AttributeValue::Expression(_)) => {
					self.diagnostics.push(Diagnostic::new(
						at.0,
						at.1,
						format!(
							"HTML attributes take text: write `{}=\"…\"` on <{name}> instead of \
							 braces",
							property.name
						),
					));
					continue;
				}
			};
			let value = if matches!(property.name.as_str(), "href" | "src") {
				self.links.record(&value, at.0, at.1)
			} else {
				value
			};

			element = element.attr(property.name.clone(), value);
		}

		if html::is_void_element(name) {
			if !children.is_empty() {
				self.diagnostics.push(Diagnostic::new(
					at.0,
					at.1,
					format!("<{name}> cannot have children; close it with `<{name} />`"),
				));
			}

			return element.into();
		}

		let children = self.nodes(children, false);
		element.child(children).into()
	}
}

/// The longest value, in characters, that lets a table's phone cards set
/// their values two to a line.
const COMPACT_VALUE: usize = 24;

/// The longest single word that lets a table column shrink to fit it.
const FIT_VALUE: usize = 14;

/// The length, in characters, past which a table cell holds a sentence.
const PROSE_VALUE: usize = 60;

/// The longest figure with its unit ("24.4 ms", "1.2 MB/s") kept on a line.
const FIGURE_VALUE: usize = 16;

/// The longest inline code, without spaces, that never breaks: it fits the
/// narrowest phone's column even under a reader's wider letter spacing.
const SHORT_CODE: usize = 16;

/// The longest inline code, without spaces, that a wide screen's prose
/// column holds whole, with room to spare on its line.
const WIDE_CODE: usize = 44;

/// Where a list item or a table cell ends in a section's search text, so a
/// result's snippet doesn't run two cells or two items into one sentence.
const BOUNDARY: &str = " · ";

/// A section's search text on one line: runs of whitespace become one
/// space, and boundaries never stand twice in a row or at either end.
fn searchable(text: &str) -> String {
	let mut words: Vec<&str> = Vec::new();

	for word in text.split_whitespace() {
		if word == "·" && words.last().is_none_or(|last| *last == "·") {
			continue;
		}

		words.push(word);
	}

	if words.last() == Some(&"·") {
		words.pop();
	}

	words.join(" ")
}

/// Whether a paragraph holds nothing but tags, such as a component written
/// on the same line as its text, or `<figcaption>` inside `<figure>`. MDX
/// would wrap those in `<p>`, which is invalid around block elements, so they
/// render bare.
fn only_elements(paragraph: &Node) -> bool {
	let children = paragraph.children().map_or(&[][..], Vec::as_slice);
	children
		.iter()
		.any(|child| matches!(child, Node::MdxJsxTextElement(element) if element.name.is_some()))
		&& children.iter().all(|child| match child {
			Node::MdxJsxTextElement(element) => element.name.is_some(),
			Node::Text(text) => text.value.trim().is_empty(),
			_ => false,
		})
}

/// The kind and the rest of the text when `text` opens with a GitHub alert
/// marker such as `[!NOTE]`.
fn alert(text: &str) -> Option<(CalloutKind, &str)> {
	let marker = text.strip_prefix("[!")?;
	let (kind, rest) = marker.split_once(']')?;
	let kind = kind.parse().ok()?;
	(rest.is_empty() || rest.starts_with(char::is_whitespace)).then_some((kind, rest))
}

/// Prose with typographer's quotes: `'` and `"` become curly by the
/// characters beside them. A quote after a letter, a digit or closing
/// punctuation closes (or is an apostrophe); one after a space, a dash or an
/// opening bracket opens. At the start of a text node (after inline code or a
/// link) an elided ending such as `'s` closes. Code never comes through here.
pub fn smart_quotes(text: &str) -> String {
	if !text.contains(['\'', '"']) {
		return text.to_owned();
	}

	let characters: Vec<char> = text.chars().collect();
	let mut out = String::with_capacity(text.len() + 8);

	for (index, &character) in characters.iter().enumerate() {
		if character != '\'' && character != '"' {
			out.push(character);
			continue;
		}

		let after = characters.get(index + 1).copied();
		let opening = if let Some(before) = index.checked_sub(1).map(|at| characters[at]) {
			(before.is_whitespace() || "([{\u{2014}\u{2013}-/".contains(before))
				&& after.is_some_and(|next| !next.is_whitespace())
		} else {
			let ending: String = characters[index + 1..]
				.iter()
				.take_while(|next| next.is_alphabetic())
				.collect();
			let elided = character == '\''
				&& matches!(ending.as_str(), "s" | "t" | "re" | "ll" | "d" | "ve" | "m");
			!elided && after.is_some_and(|next| !next.is_whitespace() && !",.;:!?)".contains(next))
		};
		out.push(match (character, opening) {
			('\'', true) => '\u{2018}',
			('\'', false) => '\u{2019}',
			(_, true) => '\u{201c}',
			(_, false) => '\u{201d}',
		});
	}

	out
}

/// Code that wraps like a sentence, at its spaces only: each word is kept
/// whole in an `lk-tok` span, so a browser never splits `--platform` after
/// its dashes. A word too long for a phone's column (a path, a long crate
/// name) may still break at its seams when `breaks` is set.
fn words_of(code: &str, breaks: bool) -> Vec<HtmlNode> {
	let mut nodes = Vec::new();

	for (index, word) in code.split(' ').enumerate() {
		if index > 0 {
			nodes.push(HtmlNode::text(" "));
		}

		if word.is_empty() {
			continue;
		}

		if breaks && word.chars().count() > 20 {
			nodes.extend(breakable(word));
		} else {
			nodes.push(html::span().class("lk-tok").text(word).into());
		}
	}

	nodes
}

/// A drawn file tree's lines as the page shows them, each note (`app name,
/// platforms`) in a span of its own after the gap that sets it in its
/// column. A narrow column hides the gap and shows the break before it
/// instead, so the note sits on a line of its own under its name rather
/// than past the edge; `data-column` is the name's column, which the note
/// keeps. A note's next lines go in the same span, at their place on a wide
/// screen and run on after it in a narrow column, so it wraps once there.
fn tree_lines(source: &str) -> Vec<HtmlNode> {
	let rule = |c: char| matches!(c, '├' | '└' | '│' | '─');
	// The rules carried down to a line under a name: a branch that has more
	// below keeps its line, the last one ends. A note keeps its own copy in
	// `data-prefix`, so the lines it wraps onto in a narrow column draw the
	// rules beside them too.
	let carry = |characters: &[char]| {
		characters
			.iter()
			.map(|c| {
				if matches!(c, '├' | '│') {
					'│'
				} else {
					' '
				}
			})
			.collect::<String>()
	};
	let mut nodes = Vec::new();
	let mut name_column = 0;
	let mut note: Option<HtmlElement> = None;
	// The last name stood alone on its line, so an indented line under it is
	// its note (`.github/workflows/release.yml`, then its note below).
	let mut bare = false;

	for (index, line) in source.lines().enumerate() {
		let characters = line.chars().collect::<Vec<_>>();
		let text = |range: std::ops::Range<usize>| characters[range].iter().collect::<String>();

		let prefix = characters
			.iter()
			.take_while(|c| rule(**c) || **c == ' ')
			.count();
		let branch = characters[..prefix].iter().any(|c| matches!(c, '├' | '└'));

		if !branch && name_column > 0 && prefix > name_column && prefix < characters.len() {
			if let Some(open) = note.take() {
				note = Some(
					open.child(
						html::span()
							.class("lk-tree-cont")
							.text(format!("\n{}", text(0..prefix))),
					)
					.child(html::span().class("lk-tree-space").text(" "))
					.text(text(prefix..characters.len())),
				);
				continue;
			}

			if bare {
				bare = false;
				nodes.push(HtmlNode::text("\n"));
				nodes.push(HtmlNode::text(text(0..name_column)));
				nodes.push(
					html::span()
						.class("lk-tree-gap")
						.text(text(name_column..prefix))
						.into(),
				);
				note = Some(
					html::span()
						.class("lk-tree-note")
						.attr("data-column", name_column.to_string())
						.attr("data-prefix", carry(&characters[..name_column]))
						.text(text(prefix..characters.len())),
				);
				continue;
			}
		}

		bare = false;

		if let Some(open) = note.take() {
			nodes.push(open.into());
		}

		if index > 0 {
			nodes.push(HtmlNode::text("\n"));
		}

		if !branch || prefix == characters.len() {
			nodes.push(HtmlNode::text(line));
			continue;
		}

		name_column = prefix;
		// The names come first, two spaces apart (`web/  assets/`), then the
		// note: the first part after them that isn't a single path.
		let (mut at, mut first, mut start) = (prefix, true, None);

		while at < characters.len() {
			let end = (at..characters.len())
				.find(|&i| characters[i] == ' ' && characters.get(i + 1) == Some(&' '))
				.unwrap_or(characters.len());
			let part = text(at..end);
			// A route (`/notes/:note`) is the note beside a file, not a path.
			let path = !part.contains(' ')
				&& !part.starts_with('/')
				&& (part.contains('/') || part.contains('.'));

			if !first && !path {
				start = Some(at);
				break;
			}

			first = false;
			at = (end..characters.len())
				.find(|&i| characters[i] != ' ')
				.unwrap_or(characters.len());
		}

		let Some(start) = start else {
			nodes.push(HtmlNode::text(line));
			bare = true;
			continue;
		};
		let gap = (prefix..start)
			.rev()
			.find(|&i| characters[i] != ' ')
			.map_or(prefix, |i| i + 1);
		let carried = carry(&characters[..prefix]);
		nodes.push(HtmlNode::text(text(0..gap)));
		nodes.push(
			html::span()
				.class("lk-tree-gap")
				.text(text(gap..start))
				.into(),
		);

		nodes.push(
			html::span()
				.class("lk-tree-break")
				.text(format!("\n{carried}"))
				.into(),
		);
		note = Some(
			html::span()
				.class("lk-tree-note")
				.attr("data-column", name_column.to_string())
				.attr("data-prefix", carried)
				.text(text(start..characters.len())),
		);
	}

	if let Some(open) = note {
		nodes.push(open.into());
	}

	nodes
}

/// `text` with `&`, `<` and `>` escaped, for raw HTML.
fn escape_text(text: &str) -> String {
	text.replace('&', "&amp;")
		.replace('<', "&lt;")
		.replace('>', "&gt;")
}

/// The leading indentation of a code line as the style of its `lk-line`
/// span: `--t` in tab stops and `--s` in columns, the line's wrapped lines
/// hanging one tab stop past its tabs (a tab-indented line), or two columns
/// past its spaces. A line's tabs reach their stops only when the hang is
/// whole tab stops, since stops are measured from the hung edge.
fn line_indent(line: &str) -> Option<String> {
	let tabs = line.chars().take_while(|c| *c == '\t').count();
	let spaces = line[tabs..].chars().take_while(|c| *c == ' ').count();

	match (tabs, spaces) {
		(0, 0) => None,
		(0, spaces) => Some(format!("--s:{}", spaces + 2)),
		(tabs, spaces) => Some(format!("--t:{};--s:{spaces}", tabs + 1)),
	}
}

/// Highlighted code split into a span per source line (`lk-line`, each
/// holding its own newline, so copied text is the source), a token span
/// that runs over a line end closed at it and opened again on the next
/// line. `source` gives each line's indentation.
fn code_lines(html: &str, source: &str) -> String {
	let mut lines = source.split('\n');

	let open_line = |out: &mut String, line: Option<&str>| match line.and_then(line_indent) {
		Some(style) => {
			out.push_str("<span class=\"lk-line\" style=\"");
			out.push_str(&style);
			out.push_str("\">");
		}
		None => out.push_str("<span class=\"lk-line\">"),
	};

	let mut out = String::with_capacity(html.len() + html.len() / 4);
	let mut open: Vec<&str> = Vec::new();
	// A line opens at its first token or character, so a block's last
	// newline leaves no empty line after it.
	let mut pending = true;
	let mut rest = html;

	while let Some(c) = rest.chars().next() {
		if c == '<' {
			let end = rest.find('>').map_or(rest.len(), |at| at + 1);
			let tag = &rest[..end];

			if tag.starts_with("</") {
				open.pop();

				if !pending {
					out.push_str(tag);
				}
			} else {
				if pending {
					open_line(&mut out, lines.next());
					out.push_str(&open.concat());
					pending = false;
				}

				out.push_str(tag);
				open.push(tag);
			}

			rest = &rest[end..];
			continue;
		}

		if pending {
			open_line(&mut out, lines.next());
			out.push_str(&open.concat());
			pending = false;
		}

		out.push(c);

		if c == '\n' {
			out.push_str(&"</span>".repeat(open.len()));
			out.push_str("</span>");
			pending = true;
		}

		rest = &rest[c.len_utf8()..];
	}

	if !pending {
		out.push_str(&"</span>".repeat(open.len()));
		out.push_str("</span>");
	}

	out
}

/// The words of a diagram drawn with box rules and arrows, in reading order,
/// each with its depth: each line without its rules and arrows, split where
/// boxes stand side by side (three spaces or more), so a screen reader hears
/// the steps rather than "box drawings light vertical". A step's label
/// wrapped onto indented lines is one step; a label on an arrow's shaft
/// (`│ a tree of components`) says what passes along it; and a branch
/// (`├─→ OpenAPI`) hangs under the step it leaves, a level deeper for each
/// four columns it is indented.
fn diagram_steps(source: &str) -> Vec<(usize, String)> {
	let mark = |c: char| {
		('\u{2500}'..='\u{257f}').contains(&c)
			|| ('\u{2190}'..='\u{21ff}').contains(&c)
			|| ('\u{25a0}'..='\u{25ff}').contains(&c)
	};
	let words = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
	let mut steps: Vec<(usize, String)> = Vec::new();
	// What the last line with words was, so the next can carry it on.
	#[derive(PartialEq, Clone, Copy)]
	enum Last {
		None,
		Step,
		Shaft,
	}
	let mut last = Last::None;

	for line in source.lines() {
		let characters = line.chars().collect::<Vec<_>>();
		let lead = characters
			.iter()
			.take_while(|c| **c == ' ' || mark(**c))
			.count();
		let rest = characters[lead..].iter().collect::<String>();

		if !rest.chars().any(char::is_alphanumeric) {
			if characters.iter().any(|c| mark(*c)) {
				last = Last::None;
			}

			continue;
		}

		let drawn_lead = characters[..lead].iter().any(|c| mark(*c));
		let branch = characters[..lead]
			.iter()
			.position(|c| matches!(c, '├' | '└'));
		let shaft = !rest.contains(mark)
			&& branch.is_none()
			&& characters[..lead].iter().all(|c| *c == ' ' || *c == '│')
			&& characters[..lead].contains(&'│');

		if let Some(column) = branch.filter(|_| !rest.contains(mark)) {
			steps.push((column / 4 + 1, words(&rest)));
			last = Last::Step;
		} else if shaft {
			let label = words(&rest);

			match (last, steps.last_mut()) {
				(Last::Shaft, Some((_, text))) => {
					text.push(' ');
					text.push_str(&label);
				}
				_ => steps.push((0, format!("Passes on: {label}"))),
			}

			last = Last::Shaft;
		} else if !drawn_lead && lead > 0 && last == Last::Step {
			let (_, text) = steps.last_mut().expect("a step came before");
			let label = words(&rest);
			// A wrapped sentence runs on; a list under a name follows a
			// colon ("the platform backend: AppKit, UIKit, …").
			let open = text.ends_with(',')
				|| text.rsplit(' ').next().is_some_and(|word| {
					matches!(
						word,
						"as" | "of"
							| "to" | "and" | "or" | "the"
							| "a" | "by" | "with" | "in"
							| "on"
					)
				});
			let colon = !open && label.starts_with(char::is_uppercase);

			text.push_str(if colon { ": " } else { " " });
			text.push_str(&label);
		} else {
			let flat = characters
				.iter()
				.map(|c| if mark(*c) { ' ' } else { *c })
				.collect::<String>();
			steps.extend(
				flat.split("   ")
					.map(words)
					.filter(|part| part.chars().any(char::is_alphanumeric))
					.map(|part| (0, part)),
			);
			last = Last::Step;
		}
	}

	steps
}

/// Items with their depths as nested list items: an item deeper than the
/// one before it opens a list inside it.
fn nested_items(items: &[(usize, String)]) -> Vec<HtmlNode> {
	fn list(items: &[(usize, String)], at: &mut usize, depth: usize) -> Vec<HtmlNode> {
		let mut nodes = Vec::new();

		while let Some((level, text)) = items.get(*at).filter(|(level, _)| *level >= depth) {
			*at += 1;
			let mut item = html::li().text(text);

			if items.get(*at).is_some_and(|(next, _)| next > level) {
				item = item.child(html::ul().children(list(items, at, level + 1)));
			}

			nodes.push(item.into());
		}

		nodes
	}
	list(items, &mut 0, 0)
}

/// A file tree drawn with box rules (`├── src/`, `│   └── lib.rs`) as the
/// items of a nested list, each its name and, after two spaces, its note:
/// `leptoskit.toml: app name, platforms`. A line with a rule but no branch
/// continues the note above it. A drawing with corners or joints is a
/// diagram, not a tree, and gives `None`.
fn file_tree(source: &str) -> Option<Vec<HtmlNode>> {
	let rule = |c: char| matches!(c, '├' | '└' | '│' | '─');
	let drawn = |c: char| ('\u{2500}'..='\u{257f}').contains(&c);

	if source.chars().any(|c| drawn(c) && !rule(c))
		|| !(source.contains("├──") || source.contains("└──"))
	{
		return None;
	}
	let mut items: Vec<(usize, String)> = Vec::new();

	for line in source.lines().filter(|line| !line.trim().is_empty()) {
		let characters = line.chars().collect::<Vec<_>>();

		let prefix = characters
			.iter()
			.take_while(|c| rule(**c) || **c == ' ')
			.count();
		let rest = characters[prefix..]
			.iter()
			.collect::<String>()
			.replace('`', "");
		let rest = rest.trim();

		match characters[..prefix]
			.iter()
			.position(|c| matches!(c, '├' | '└'))
		{
			Some(branch) => {
				// Names come first, two spaces apart (`web/  assets/`), then
				// the note: the first part that isn't a single path.
				let parts = rest
					.split("  ")
					.map(str::trim)
					.filter(|part| !part.is_empty());
				let (mut names, mut note) = (Vec::new(), Vec::new());
				for (index, part) in parts.enumerate() {
					// A route (`/notes/:note`) is the note beside a file, not a path.
					let path = !part.contains(' ')
						&& !part.starts_with('/')
						&& (part.contains('/') || part.contains('.'));

					if note.is_empty() && (index == 0 || path) {
						names.push(part);
					} else {
						note.push(part);
					}
				}

				let (names, note) = (names.join(", "), note.join(" "));
				let text = if note.is_empty() {
					names
				} else {
					format!("{names}: {note}")
				};

				items.push((branch / 4 + 1, text));
			}

			None if prefix > 0 => {
				if let Some((_, text)) = items.last_mut() {
					text.push_str(if text.contains(": ") { " " } else { ": " });
					text.push_str(rest);
				}
			}

			None => items.push((0, rest.to_owned())),
		}
	}

	Some(nested_items(&items))
}

/// `code` as text with `<wbr>` break opportunities where code reads well
/// split: before a `.` that starts a method or a field (never before a short
/// file extension such as `.rs`), after `,`, `/`, `|` and `::`, after a `-`
/// inside a hyphenated word (never in a flag such as `--allow-destructive`),
/// and after a `_` between two
/// long words of a long name (`leptoskit_` / `platform`), or between any two
/// words of a name of 24 characters or more, never at either end. A call's `(` stays with its name; a long argument, or any argument
/// after a long name, may start the next line (`.option_item(` /
/// `SelectOption)`). An attribute selector may too (`input` /
/// `[type="hidden"]`), and a quoted value after its `=`.
fn breakable(code: &str) -> Vec<HtmlNode> {
	let characters = code.chars().collect::<Vec<_>>();
	let word = |character: &char| character.is_alphanumeric();
	// The length of the snake_case name around `at`: a short one such as
	// `option_item` stays whole.
	let identifier = |at: usize| {
		let name = |character: &&char| word(character) || **character == '_';
		characters[..at].iter().rev().take_while(name).count()
			+ characters[at..].iter().take_while(name).count()
	};
	// Whether the word around `at` is a flag (`--allow-destructive`), whose
	// hyphens never break.
	let flag = |at: usize| {
		let start = characters[..at]
			.iter()
			.rposition(|character| character.is_whitespace())
			.map_or(0, |space| space + 1);
		characters[start] == '-'
	};
	// The length of the name a call's `(` at `at` follows: a long one
	// (`ActivityIndicator(` / `running)`, `.indeterminate(` / `bool)`) may
	// leave its argument for the next line, a short one (`.size(12)`) keeps
	// it.
	let call_name = |at: usize| {
		characters[..at]
			.iter()
			.rev()
			.take_while(|c| word(c) || **c == '_')
			.count()
	};
	// The length of the word starting at `at`.
	let word_after_here = |at: usize| characters[at..].iter().take_while(|c| word(c)).count();
	let can_break = |at: usize| {
		let (before, here) = (characters[at - 1], characters[at]);
		let word_after = characters[at + 1..].iter().take_while(|c| word(c)).count();
		let extension = here == '.'
			&& word_after <= 4
			&& characters
				.get(at + 1 + word_after)
				.is_none_or(|after| !word(after) && *after != '(' && *after != '_');
		(here == '.' && !matches!(before, '.' | '/') && !extension)
			|| matches!(before, ',' | '/' | '|')
			|| (before == '('
				&& (word_after_here(at) >= 8
					|| (call_name(at - 1) >= 8 && characters.len() - at >= 5)))
			|| (here == '[' && word(&before) && characters.len() - at >= 8)
			|| (before == '=' && here == '"')
			// `LEPTOSKIT_RPC_TRANSPORT=` / `wire`: a long setting may leave
			// its value for the next line.
			|| (before == '=' && word(&here) && identifier(at - 1) >= 12)
			// A long CamelCase name breaks between its words
			// (`ASWeb` / `Authentication` / `Session`), never inside one, and
			// a short one (`UIKit`, `NSButton`) stays whole.
			|| (before.is_lowercase()
				&& here.is_uppercase()
				&& identifier(at) >= 16
				&& characters[..at].iter().rev().take_while(|c| word(c)).count() >= 4
				&& characters[at + 1..]
					.iter()
					.take_while(|c| c.is_lowercase())
					.count() >= 3)
			|| (before == '-' && at >= 2 && word(&characters[at - 2]) && word(&here) && !flag(at))
			|| (before == ':' && at >= 2 && characters[at - 2] == ':' && here != ':')
			|| (before == '_'
				&& identifier(at) >= 16
				&& characters[at..].iter().take_while(|c| word(c)).count() >= 4
				&& characters[..at - 1]
					.iter()
					.rev()
					.take_while(|c| word(c))
					.count() >= 6)
			// A name of 24 characters or more (an environment variable such as
			// `NOTIFICATIONS_WEB_PUSH_VAPID_PRIVATE_KEY`) may break after any
			// `_` between two words: of short words alone it had no seam, and a
			// phone's card split it inside one (`VAPID_PRIV` / `ATE_KEY`).
			|| (before == '_'
				&& identifier(at) >= 24
				&& word(&here)
				&& at >= 2
				&& word(&characters[at - 2]))
	};

	let mut nodes = Vec::new();
	let mut run = String::new();

	for (at, character) in characters.iter().enumerate() {
		if at > 0 && !run.is_empty() && can_break(at) {
			nodes.push(HtmlNode::text(std::mem::take(&mut run)));
			nodes.push(HtmlElement::new("wbr").into());
		}

		run.push(*character);
	}

	if !run.is_empty() {
		nodes.push(HtmlNode::text(run));
	}

	nodes
}

/// The name a table row's leading code names, when it names a component or
/// type: an identifier starting with a capital, before any `(` or `<`, such
/// as `Button` in `Button(label)`.
fn table_term(code: &str) -> Option<String> {
	let name = code
		.split(['(', '<', ' ', ':'])
		.next()
		.unwrap_or_default()
		.trim();
	(name.starts_with(|first: char| first.is_ascii_uppercase())
		&& name
			.chars()
			.all(|character| character.is_ascii_alphanumeric() || character == '_'))
	.then(|| name.to_owned())
}

/// The short name a code block's head shows for its language: the fence's
/// own tag, with a few long names shortened, or "code" for plain text.
fn code_label(language: &str) -> String {
	match language.to_ascii_lowercase().as_str() {
		"text" => "code".to_owned(),
		"shell" => "sh".to_owned(),
		"typescript" => "ts".to_owned(),
		"javascript" => "js".to_owned(),
		"markdown" => "md".to_owned(),
		other => other.to_owned(),
	}
}

/// The `title="…"` of a fence's info string, as in
/// ```` ```toml title="leptoskit.toml" ````.
fn code_title(meta: &str) -> Option<&str> {
	let (_, rest) = meta.split_once("title=\"")?;
	rest.split_once('"').map(|(title, _)| title)
}

fn footnote_id(identifier: &str) -> String {
	let slug: String = identifier
		.chars()
		.map(|character| {
			if character.is_alphanumeric() {
				character.to_ascii_lowercase()
			} else {
				'-'
			}
		})
		.collect();
	format!("footnote-{slug}")
}

fn position(node: &Node) -> (usize, usize) {
	node.position().map_or((0, 0), |position| {
		(position.start.line, position.start.column)
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn curls_quotes_in_prose() {
		assert_eq!(
			smart_quotes("It's \"plain\" text, isn't it?"),
			"It\u{2019}s \u{201c}plain\u{201d} text, isn\u{2019}t it?"
		);
		assert_eq!(smart_quotes("'s own view"), "\u{2019}s own view");
		assert_eq!(
			smart_quotes("\"Add one\" (or 'Save')"),
			"\u{201c}Add one\u{201d} (or \u{2018}Save\u{2019})"
		);
		assert_eq!(smart_quotes("\", then"), "\u{201d}, then");
		assert_eq!(smart_quotes("no quotes"), "no quotes");
	}

	#[test]
	fn reads_a_file_tree_as_a_list() {
		let tree = "water/\n├── leptoskit.toml   app name\n├── web/  assets/   pages\n│   └── \
		            src/\n│                 continued\n└── ios/  android/\n";
		let html = HtmlNode::Fragment(file_tree(tree).unwrap()).to_html_string();
		assert_eq!(
			html,
			"<li>water/<ul><li>leptoskit.toml: app name</li><li>web/, assets/: \
			 pages<ul><li>src/: continued</li></ul></li><li>ios/, android/</li></ul></li>"
		);
		assert!(file_tree("┌──┐\n│ a │\n└──┘").is_none());
		assert!(file_tree("a | b\n").is_none());
	}

	#[test]
	fn sets_each_code_line_in_a_span() {
		let html = "<span class=\"hl-keyword\">fn</span> a() {\n\t<span \
		            class=\"hl-comment\">// one\n\t// two</span>\n  x\n}\n";
		let source = "fn a() {\n\t// one\n\t// two\n  x\n}\n";
		assert_eq!(
			code_lines(html, source),
			"<span class=\"lk-line\"><span class=\"hl-keyword\">fn</span> a() \
			 {\n</span><span class=\"lk-line\" style=\"--t:2;--s:0\">\t<span \
			 class=\"hl-comment\">// one\n</span></span><span class=\"lk-line\" \
			 style=\"--t:2;--s:0\"><span class=\"hl-comment\">\t// \
			 two</span>\n</span><span class=\"lk-line\" style=\"--s:4\">  \
			 x\n</span><span class=\"lk-line\">}\n</span>"
		);
	}

	#[test]
	fn reads_a_diagram_as_steps() {
		let diagram = "┌──────────┐   ┌────────┐\n│  Web app │ → │ Server │\n└──────────┘   \
		               └────────┘\n      ▼\n  one tree";
		assert_eq!(
			diagram_steps(diagram),
			[(0, "Web app"), (0, "Server"), (0, "one tree")]
				.map(|(depth, text)| (depth, text.to_owned()))
		);
	}

	#[test]
	fn reads_a_flow_as_whole_steps_and_branches() {
		let flow = "your app's screens, as\n  WebAssembly, replaced\n        │\n        │ a tree,\n        \
		            │ diffed\n        ↓\nthe backend\n  AppKit, UIKit\n├─→ OpenAPI\n└─→ generate\n    \
		            ├─→ TypeScript (fetch)\n    └─→ Go";
		assert_eq!(
			diagram_steps(flow),
			[
				(0, "your app's screens, as WebAssembly, replaced"),
				(0, "Passes on: a tree, diffed"),
				(0, "the backend: AppKit, UIKit"),
				(1, "OpenAPI"),
				(1, "generate"),
				(2, "TypeScript (fetch)"),
				(2, "Go"),
			]
			.map(|(depth, text)| (depth, text.to_owned()))
		);
	}

	#[test]
	fn sets_a_file_trees_notes_apart() {
		let tree = "water/\n├── leptoskit.toml   app name\n│   └── src/   code\n│              \
		            more\n└── ios/";
		let html = HtmlNode::Fragment(tree_lines(tree)).to_html_string();
		assert_eq!(
			html,
			"water/\n├── leptoskit.toml<span class=\"lk-tree-gap\">   </span><span \
			 class=\"lk-tree-break\">\n│   </span><span class=\"lk-tree-note\" \
			 data-column=\"4\" data-prefix=\"│   \">app name</span>\n│   └── src/<span class=\"lk-tree-gap\">   \
			 </span><span class=\"lk-tree-break\">\n│       </span><span \
			 class=\"lk-tree-note\" data-column=\"8\" data-prefix=\"│       \">code<span class=\"lk-tree-cont\">\n│\u{20}\u{20}\u{20}\u{20}\u{20}\u{20}\
			 \u{20}\u{20}\u{20}\u{20}\u{20}\u{20}\u{20}\u{20}</span><span \
			 class=\"lk-tree-space\"> </span>more</span>\n└── ios/"
		);
	}

	#[test]
	fn takes_a_line_under_a_lone_name_as_its_note() {
		let tree = "├── .github/release.yml\n│        publishes\n│        on a tag\n└── ios/";
		let html = HtmlNode::Fragment(tree_lines(tree)).to_html_string();
		assert_eq!(
			html,
			"├── .github/release.yml\n│   <span class=\"lk-tree-gap\">     </span><span \
			 class=\"lk-tree-note\" data-column=\"4\" data-prefix=\"│   \">publishes<span \
			 class=\"lk-tree-cont\">\n│\u{20}\u{20}\u{20}\u{20}\u{20}\u{20}\u{20}\u{20}</span><span \
			 class=\"lk-tree-space\"> </span>on a tag</span>\n└── ios/"
		);
	}

	#[test]
	fn reads_alert_markers() {
		assert_eq!(alert("[!TIP]"), Some((CalloutKind::Tip, "")));
		assert_eq!(alert("[!note]\nBody"), Some((CalloutKind::Note, "\nBody")));
		assert_eq!(alert("[!NOTE] Body"), Some((CalloutKind::Note, " Body")));
		assert_eq!(alert("[!NOTEWORTHY]"), None);
		assert_eq!(alert("[!NOTE]worthy"), None);
		assert_eq!(alert("[link]"), None);
	}

	#[test]
	fn reads_code_titles() {
		assert_eq!(
			code_title("title=\"leptoskit.toml\""),
			Some("leptoskit.toml")
		);
		assert_eq!(code_title("ignore title=\"a b\" x"), Some("a b"));
		assert_eq!(code_title("title=open"), None);
	}

	#[test]
	fn slugs_like_github() {
		let components = Components::empty();
		let document = Document::parse(
			"# `view!` and `#[component]`\n## Setup\n## Setup\n## Über 2.0!\n## !!!",
		)
		.unwrap();
		let rendered = Renderer::new(&components).render(&document).unwrap();
		let ids: Vec<_> = rendered
			.headings
			.iter()
			.map(|heading| heading.id.as_str())
			.collect();

		assert_eq!(
			ids,
			[
				"view-and-component",
				"setup",
				"setup-1",
				"über-20",
				"section"
			]
		);
	}
}
