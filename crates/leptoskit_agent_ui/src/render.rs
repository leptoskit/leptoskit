//! Turning a parsed document into elements.

use std::sync::Arc;
use std::sync::Mutex;
use std::sync::PoisonError;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

use leptoskit_native::Element;
use leptoskit_native::TextSpan;
use leptoskit_native::components::Heading;
use leptoskit_native::components::Image;
use leptoskit_native::components::Text;
use leptoskit_native::components::View;
use leptoskit_native::reactive::For;
use markdown::mdast;
use markdown::mdast::AttributeContent;
use markdown::mdast::AttributeValue;
use markdown::mdast::Node;

use crate::Diagnostic;
use crate::Inner;
use crate::Rendered;
use crate::class;
use crate::expr::Expr;
use crate::expr::Scope;
use crate::expr::display;
use crate::parse;
use crate::registry::Component;
use crate::registry::Content;
use crate::registry::Context;
use crate::registry::PropKind;
use crate::registry::Props;
use crate::state::Declare;
use crate::state::Locals;
use crate::state::Scoped;
use crate::value::Value;

/// The longest text a formula may show, in characters.
const MAX_SHOWN_TEXT: usize = 4096;

/// The most items an `<Each>` shows when it does not say.
const DEFAULT_ITEMS: f64 = 50.0;
/// The most items an `<Each>` can show.
const MAX_ITEMS: f64 = 200.0;

/// Where diagnostics and the element count go while a document renders.
///
/// Parts of a document that follow variables render again later, inside
/// their region. Those renders find the sink closed, so nobody reads their
/// diagnostics, and they keep counting against the same document: a list
/// that grows when the user presses a button cannot grow past it.
struct Sink {
	open: AtomicBool,
	diagnostics: Mutex<Vec<Diagnostic>>,
	/// Elements the document has right now, across every region.
	live: AtomicUsize,
	exhausted: AtomicBool,
}

impl Sink {
	fn new() -> Arc<Self> {
		Arc::new(Self {
			open: AtomicBool::new(true),
			diagnostics: Mutex::new(Vec::new()),
			live: AtomicUsize::new(0),
			exhausted: AtomicBool::new(false),
		})
	}

	fn push(&self, diagnostic: Diagnostic) {
		if self.open.load(Ordering::Relaxed) {
			let mut diagnostics = self
				.diagnostics
				.lock()
				.unwrap_or_else(PoisonError::into_inner);

			if diagnostics.len() < 100 && !diagnostics.contains(&diagnostic) {
				diagnostics.push(diagnostic);
			}
		}
	}
}

/// The elements one region of a document holds. They leave the document's
/// count when the region renders again or goes away.
struct Slot {
	sink: Arc<Sink>,
	used: AtomicUsize,
}

impl Slot {
	fn new(sink: &Arc<Sink>) -> Arc<Self> {
		Arc::new(Self {
			sink: Arc::clone(sink),
			used: AtomicUsize::new(0),
		})
	}

	fn release(&self) {
		let used = self.used.swap(0, Ordering::Relaxed);
		self.sink.live.fetch_sub(used, Ordering::Relaxed);
	}
}

impl Drop for Slot {
	fn drop(&mut self) {
		self.release();
	}
}

/// One render of a document, or of one part of it.
struct Pass {
	ui: Arc<Inner>,
	sink: Arc<Sink>,
	slot: Arc<Slot>,
	depth: usize,
	/// The items this part sits inside.
	locals: Locals,
	/// Which item of each enclosing `<Each>` this part is, so a component's
	/// own variable is not shared between rows.
	path: String,
}

/// What a component holds, ready to render again without the document.
struct Body {
	node: Node,
	component: Component,
	plan: Plan,
	content: Vec<Node>,
	/// The content of each data child, for a component that shows one.
	panes: Vec<Vec<Node>>,
	text: String,
}

/// Renders `source`.
pub(crate) fn document(ui: &Arc<Inner>, source: &str) -> Rendered {
	let sink = Sink::new();
	let mut pass = Pass {
		ui: Arc::clone(ui),
		sink: Arc::clone(&sink),
		slot: Slot::new(&sink),
		depth: 0,
		locals: Locals::default(),
		path: String::new(),
	};

	let (children, partial) = if source.len() > ui.limits.max_source_bytes {
		let message = format!(
			"the document is {} bytes; the limit is {}",
			source.len(),
			ui.limits.max_source_bytes
		);
		(vec![pass.failure(None, message)], false)
	} else {
		match parse::parse(source) {
			Ok(parsed) => {
				let nodes: &[Node] = parsed.root.children().map_or(&[], Vec::as_slice);
				pass.declare(nodes);
				(pass.blocks(nodes), parsed.partial)
			}
			Err(diagnostic) => {
				let message = diagnostic.message.clone();
				sink.push(diagnostic);
				let shown = pass.error_element(&message);
				(vec![shown], false)
			}
		}
	};

	sink.open.store(false, Ordering::Relaxed);
	let diagnostics = std::mem::take(
		&mut *sink
			.diagnostics
			.lock()
			.unwrap_or_else(PoisonError::into_inner),
	);

	Rendered {
		element: View()
			.class("flex-col gap-3 min-w-0 overflow-hidden")
			.children(children),
		diagnostics,
		partial,
	}
}

/// The classes that say how much room an item takes among the items beside it.
/// They have to be on the item itself, also where that is the region around a
/// component that follows a variable.
fn room_classes(classes: &str) -> String {
	let mut room = String::new();

	for class in classes.split_whitespace() {
		let utility = class.rsplit(':').next().unwrap_or(class);
		let takes_room = matches!(utility, "grow" | "shrink" | "w-full")
			|| ["flex-1", "grow-", "shrink-", "basis-", "self-"]
				.iter()
				.any(|prefix| utility.starts_with(prefix));
		if takes_room {
			room.push_str(class);
			room.push(' ');
		}
	}

	room
}

fn is_blank(node: &Node) -> bool {
	matches!(node, Node::Text(text) if text.value.trim().is_empty())
}

/// Whether the components in a paragraph are items of their own rather than
/// parts of one line. A component that lays its children out takes each as an
/// item. Elsewhere one to a line is one below the other, except buttons and
/// badges, which sit side by side.
fn stand_apart(parent: Option<&str>, children: &[Node]) -> bool {
	let mut names = Vec::new();
	let mut own_lines = true;

	for child in children {
		if let Some(tag) = as_tag(child) {
			names.push(tag.name.unwrap_or_default());
		} else if is_blank(child) {
			own_lines &= matches!(child, Node::Text(text) if text.value.contains('\n'));
		} else {
			return false;
		}
	}

	matches!(parent, Some("Row" | "Stack" | "View"))
		|| own_lines && !names.iter().all(|name| matches!(*name, "Button" | "Badge"))
}

/// The text of an attribute written in quotes.
pub(crate) fn literal<'a>(attributes: &'a [AttributeContent], name: &str) -> Option<&'a str> {
	attributes.iter().find_map(|attribute| match attribute {
		AttributeContent::Property(property) if property.name == name => match &property.value {
			Some(AttributeValue::Literal(text)) => Some(text.as_str()),
			_ => None,
		},
		_ => None,
	})
}

/// The children a component looks for its data tags among. Tags written with
/// their content on one line, `<Tab label="A">x</Tab>`, parse as a paragraph
/// of tags, so those count as if each stood on its own.
fn data_level<'a>(children: &'a [Node], component: &Component) -> Vec<&'a Node> {
	if component.data_children.is_empty() {
		return children.iter().collect();
	}

	let mut out = Vec::with_capacity(children.len());

	for child in children {
		match child {
			Node::Paragraph(paragraph)
				if paragraph.children.iter().all(|child| {
					as_tag(child).is_some()
						|| matches!(child, Node::Text(text) if text.value.trim().is_empty())
				}) =>
			{
				out.extend(&paragraph.children);
			}
			_ => out.push(child),
		}
	}

	out
}

/// Whether a component that opens and closes starts open: `open`, or
/// `open={true}`.
fn starts_open(attributes: &[AttributeContent]) -> bool {
	attributes.iter().any(|attribute| {
		let AttributeContent::Property(property) = attribute else {
			return false;
		};
		property.name == "open"
			&& match &property.value {
				None => true,
				Some(AttributeValue::Literal(text)) => text != "false",
				Some(AttributeValue::Expression(expression)) => expression.value.trim() == "true",
			}
	})
}

pub(crate) fn position(node: Option<&Node>) -> (usize, usize) {
	node.and_then(Node::position).map_or((0, 0), |position| {
		(position.start.line, position.start.column)
	})
}

/// A component tag's parts, whichever of flow or text it was written as.
pub(crate) struct Tag<'a> {
	pub(crate) name: Option<&'a str>,
	pub(crate) attributes: &'a [AttributeContent],
	pub(crate) children: &'a [Node],
}

pub(crate) fn as_tag(node: &Node) -> Option<Tag<'_>> {
	match node {
		Node::MdxJsxFlowElement(element) => Some(Tag {
			name: element.name.as_deref(),
			attributes: &element.attributes,
			children: &element.children,
		}),
		Node::MdxJsxTextElement(element) => Some(Tag {
			name: element.name.as_deref(),
			attributes: &element.attributes,
			children: &element.children,
		}),
		_ => None,
	}
}

/// An attribute as written: a fixed value, a formula, or a variable's name.
#[derive(Clone)]
enum Attribute {
	Fixed(Value),
	Formula(Arc<Expr>),
}

impl Attribute {
	fn is_constant(&self, locals: &Locals) -> bool {
		match self {
			Self::Fixed(_) => true,
			Self::Formula(expr) => expr.is_fixed(&|name| locals.contains_key(name)),
		}
	}
}

/// One part of a label: words as written, or a formula.
#[derive(Clone)]
enum Piece {
	Words(String),
	Formula(Arc<Expr>),
}

/// A component's attributes and data children, ready to evaluate whenever
/// the variables they read change.
#[derive(Clone, Default)]
struct Plan {
	attributes: Vec<(String, Attribute)>,
	data: Vec<(String, Vec<(String, Attribute)>)>,
	/// Variable props whose variable's value the component shows, so it
	/// renders again when the variable changes.
	followed: Vec<String>,
	class: Option<String>,
	/// The content of a component that reads it as text.
	label: Option<Vec<Piece>>,
}

impl Plan {
	fn is_constant(&self, locals: &Locals) -> bool {
		self.followed.is_empty()
			&& self
				.attributes
				.iter()
				.chain(self.data.iter().flat_map(|(_, attributes)| attributes))
				.all(|(_, attribute)| attribute.is_constant(locals))
			&& self.label.iter().flatten().all(|piece| match piece {
				Piece::Words(_) => true,
				Piece::Formula(expr) => expr.is_fixed(&|name| locals.contains_key(name)),
			})
	}

	fn evaluate(&self, ui: &Inner, locals: &Locals) -> Result<Props, String> {
		let scope = Scoped {
			store: &ui.store,
			locals,
		};
		let evaluate = |attributes: &[(String, Attribute)]| {
			attributes
				.iter()
				.map(|(name, attribute)| {
					let value = match attribute {
						Attribute::Fixed(value) => value.clone(),
						Attribute::Formula(expr) => expr
							.eval(&scope, &mut ui.budget())
							.map_err(|error| format!("`{name}`: {error}"))?,
					};

					Ok((name.clone(), value))
				})
				.collect::<Result<_, String>>()
		};

		let mut values: std::collections::BTreeMap<String, Value> = evaluate(&self.attributes)?;

		for name in &self.followed {
			let variable = values.get(name).map(display).unwrap_or_default();
			let current = ui
				.store
				.variable(&variable, &mut ui.budget())
				.ok()
				.flatten()
				.unwrap_or_default();
			values.insert(format!("{name}.value"), current);
		}

		let data = self
			.data
			.iter()
			.map(|(tag, attributes)| {
				Ok((
					tag.clone(),
					Props {
						values: evaluate(attributes)?,
						..Props::default()
					},
				))
			})
			.collect::<Result<_, String>>()?;

		let label = self
			.label
			.as_ref()
			.map(|pieces| {
				let mut label = String::new();
				for piece in pieces {
					match piece {
						Piece::Words(words) => label.push_str(words),
						Piece::Formula(expr) => {
							let value = expr
								.eval(&scope, &mut ui.budget())
								.map_err(|error| format!("label: {error}"))?;
							label.push_str(&shorten(display(&value)));
						}
					}
				}

				// One line, however the document was laid out.
				Ok::<_, String>(label.split_whitespace().collect::<Vec<_>>().join(" "))
			})
			.transpose()?;

		Ok(Props {
			values,
			data,
			label,
		})
	}
}

impl Pass {
	fn note(&self, node: Option<&Node>, message: impl Into<String>) {
		let (line, column) = position(node);
		self.sink.push(Diagnostic {
			line,
			column,
			message: message.into(),
		});
	}

	/// A note, and the element shown in place of what failed.
	fn failure(&self, node: Option<&Node>, message: impl Into<String>) -> Element {
		let message = message.into();
		self.note(node, message.clone());
		self.error_element(&message)
	}

	fn error_element(&self, message: &str) -> Element {
		if self.ui.show_errors {
			View()
				.class("rounded-md px-3 py-2")
				.class(self.ui.theme.class("bg", "surface"))
				.child(
					Text(format!("⚠ {message}"))
						.class("text-xs")
						.class(self.ui.theme.class("text", "negative")),
				)
		} else {
			View().class("hidden")
		}
	}

	/// Claims one node, failing once the document's limit is used up.
	fn claim(&mut self, node: &Node) -> bool {
		self.claim_many(node, 1)
	}

	fn claim_many(&mut self, node: &Node, count: usize) -> bool {
		if self.nodes_left() < count {
			if self.sink.open.load(Ordering::Relaxed)
				&& !self.sink.exhausted.swap(true, Ordering::Relaxed)
			{
				let limit = self.ui.limits.max_nodes;
				self.note(
					Some(node),
					format!("the document is limited to {limit} elements; the rest is left out"),
				);
			}

			return false;
		}

		self.sink.live.fetch_add(count, Ordering::Relaxed);
		self.slot.used.fetch_add(count, Ordering::Relaxed);
		true
	}

	/// How many more elements the document may have. While part of it renders
	/// again, what it replaces is still on screen, so both count, against
	/// twice the limit.
	fn nodes_left(&self) -> usize {
		let limit = self.ui.limits.max_nodes;
		let live = self.sink.live.load(Ordering::Relaxed);

		if !self.sink.open.load(Ordering::Relaxed) {
			(limit * 2).saturating_sub(live)
		} else if self.sink.exhausted.load(Ordering::Relaxed) {
			0
		} else {
			limit.saturating_sub(live)
		}
	}

	// --- Declarations -----------------------------------------------------

	/// Declares every `<Var>` and `<Let>` before anything renders, so content
	/// can show a variable declared further down.
	fn declare(&self, nodes: &[Node]) {
		for node in nodes {
			if let Some(tag) = as_tag(node) {
				match tag.name {
					Some("Var") => self.declare_one(node, &tag, false),
					Some("Let") => self.declare_one(node, &tag, true),
					Some(name) => {
						if let Some(component) = self.ui.components.get(name)
							&& let Some(bind) = literal(tag.attributes, "bind")
						{
							self.declare_own(node, tag.attributes, component, bind);
						}
					}
					None => {}
				}
			}

			if let Some(children) = node.children() {
				self.declare(children);
			}
		}
	}

	/// Declares the variable a component keeps its own state in, such as the
	/// open tab, unless the document declared it.
	fn declare_own(
		&self,
		node: &Node,
		attributes: &[AttributeContent],
		component: &Component,
		name: &str,
	) {
		let Some(initial) = &component.declares else {
			return;
		};
		let initial = if component.content == Content::Open && starts_open(attributes) {
			&Value::Bool(true)
		} else {
			initial
		};

		if !is_identifier(name) {
			return;
		}

		let limit = self.ui.limits.max_variables;

		if let Declare::Refused(message) =
			self.ui.store.declare_missing(name, initial.clone(), limit)
		{
			self.note(Some(node), message);
		}
	}

	fn declare_one(&self, node: &Node, tag: &Tag<'_>, formula: bool) {
		let element = if formula { "Let" } else { "Var" };
		let mut name = None;
		let mut value = None;

		for attribute in tag.attributes {
			let AttributeContent::Property(property) = attribute else {
				self.note(
					Some(node),
					format!("<{element}> does not take `{{…}}` spreads"),
				);
				continue;
			};

			match (property.name.as_str(), &property.value) {
				("name", Some(AttributeValue::Literal(text))) => name = Some(text.clone()),
				("name", _) => {
					self.note(
						Some(node),
						format!("<{element}> needs its name as text: name=\"rent\""),
					);
				}
				("value", Some(AttributeValue::Literal(text))) => {
					value = Some(Expr::Literal(Value::Text(text.clone())));
				}
				("value", Some(AttributeValue::Expression(expression))) => {
					match Expr::parse(&expression.value) {
						Ok(expr) => value = Some(expr),
						Err(error) => {
							self.note(Some(node), format!("<{element}> `value`: {error}"));
						}
					}
				}
				("value", None) => value = Some(Expr::Literal(Value::Bool(true))),
				(other, _) => {
					self.note(
						Some(node),
						format!("<{element}> takes only `name` and `value`, not `{other}`"),
					);
				}
			}
		}

		let Some(name) = name else {
			self.note(Some(node), format!("<{element}> needs a `name`"));

			return;
		};

		if !is_identifier(&name) {
			self.note(
				Some(node),
				format!(
					"`{name}` cannot be a variable name: use letters, digits, and underscores, \
					 starting with a letter"
				),
			);

			return;
		}

		let value = value.unwrap_or(Expr::Literal(Value::Null));
		let limit = self.ui.limits.max_variables;
		let outcome = if formula {
			self.ui.store.declare_formula(&name, value, limit)
		} else {
			match value.eval(&self.ui.store, &mut self.ui.budget()) {
				Ok(initial) if initial.weight() > self.ui.limits.max_value_bytes => {
					Declare::Refused(format!(
						"`{name}` starts too large; a value is limited to {} bytes",
						self.ui.limits.max_value_bytes
					))
				}

				Ok(initial) => self.ui.store.declare_input(&name, initial, limit),
				Err(error) => Declare::Refused(format!("<Var name=\"{name}\"> `value`: {error}")),
			}
		};

		if let Declare::Refused(message) = outcome {
			self.note(Some(node), message);
		}
	}

	// --- Blocks -----------------------------------------------------------

	/// Renders block content. Inline content among it, as inside a component
	/// written on one line, becomes a paragraph.
	fn blocks(&mut self, nodes: &[Node]) -> Vec<Element> {
		self.blocks_in(None, nodes)
	}

	/// Renders the block content of the component `parent`.
	fn blocks_in(&mut self, parent: Option<&str>, nodes: &[Node]) -> Vec<Element> {
		let mut elements = Vec::new();
		let mut run: Vec<Node> = Vec::new();

		for node in nodes {
			// Components with only words in them, one to a line, parse as one
			// paragraph.
			if let Node::Paragraph(paragraph) = node
				&& stand_apart(parent, &paragraph.children)
			{
				self.flush(&mut run, &mut elements);
				for child in &paragraph.children {
					if let Some(tag) = as_tag(child)
						&& let Some(element) = self.component(child, &tag)
					{
						elements.push(element);
					}
				}
				continue;
			}

			if is_inline(node) {
				run.push(node.clone());
				continue;
			}

			self.flush(&mut run, &mut elements);
			elements.extend(self.block(node));
		}

		self.flush(&mut run, &mut elements);
		elements
	}

	fn flush(&mut self, run: &mut Vec<Node>, elements: &mut Vec<Element>) {
		let blank = run
			.iter()
			.all(|node| matches!(node, Node::Text(text) if text.value.trim().is_empty()));
		let inline = std::mem::take(run);

		// Components written on one line, `<Row><Button/><Button/></Row>`, are
		// children of their own rather than words of a paragraph.
		if inline.iter().all(|node| {
			as_tag(node).is_some()
				|| matches!(node, Node::Text(text) if text.value.trim().is_empty())
		}) {
			elements.extend(
				inline
					.iter()
					.filter_map(|node| as_tag(node).and_then(|tag| self.component(node, &tag))),
			);
			return;
		}

		if !blank
			&& let Some(first) = inline.first()
			&& self.claim(first)
		{
			elements.push(self.paragraph(&inline));
		}
	}

	fn block(&mut self, node: &Node) -> Option<Element> {
		if let Some(tag) = as_tag(node) {
			return self.component(node, &tag);
		}

		if !self.claim(node) {
			return None;
		}

		match node {
			Node::Paragraph(paragraph) => Some(self.paragraph(&paragraph.children)),
			Node::Heading(heading) => Some(self.heading(heading)),
			Node::List(list) => Some(self.list(list)),
			Node::Blockquote(quote) => Some(self.quote(&quote.children)),
			Node::Code(code) => Some(
				View()
					.class("rounded-md px-3 py-2 min-w-0")
					.class(self.ui.theme.class("bg", "surface"))
					.child(Text(code.value.clone()).class("text-sm")),
			),
			Node::ThematicBreak(_) => Some(
				View()
					.class("h-px w-full")
					.class(self.ui.theme.class("bg", "line")),
			),
			Node::Table(table) => Some(self.table(table)),
			Node::MdxFlowExpression(expression) => {
				let expression = Node::MdxTextExpression(mdast::MdxTextExpression {
					value: expression.value.clone(),
					position: expression.position.clone(),
					stops: Vec::new(),
				});
				Some(self.paragraph(&[expression]))
			}
			Node::Html(_) => {
				self.note(Some(node), "HTML is not supported; use components");
				None
			}
			_ => None,
		}
	}

	fn heading(&mut self, heading: &mdast::Heading) -> Element {
		let class = match heading.depth {
			1 => "text-2xl font-bold",
			2 => "text-xl font-semibold",
			3 => "text-lg font-semibold",
			_ => "text-base font-semibold",
		};

		let depth = heading.depth;
		self.text(&heading.children, move |spans| {
			Heading(depth, String::new()).spans(spans).class(class)
		})
	}

	fn list(&mut self, list: &mdast::List) -> Element {
		let mut number = list.start.unwrap_or(1);
		let items = list
			.children
			.iter()
			.filter_map(|item| {
				let Node::ListItem(item) = item else {
					return None;
				};
				let marker = match (item.checked, list.ordered) {
					(Some(true), _) => "☑".to_owned(),
					(Some(false), _) => "☐".to_owned(),
					(None, true) => {
						number += 1;
						format!("{}.", number - 1)
					}
					(None, false) => "•".to_owned(),
				};

				let content = self.blocks(&item.children);
				Some(
					View()
						.class("flex-row gap-2 items-start min-w-0")
						.child(Text(marker).class("min-w-4"))
						.child(
							View()
								.class("flex-col gap-1 flex-1 min-w-0")
								.children(content),
						),
				)
			})
			.collect::<Vec<_>>();

		View().class("flex-col gap-1 min-w-0").children(items)
	}

	fn quote(&mut self, children: &[Node]) -> Element {
		let content = self.blocks(children);
		View()
			.class("flex-row gap-3 min-w-0")
			.child(
				View()
					.class("w-[3px] rounded-full")
					.class(self.ui.theme.class("bg", "line")),
			)
			.child(
				View()
					.class("flex-col gap-2 flex-1 min-w-0")
					.children(content),
			)
	}

	fn table(&mut self, table: &mdast::Table) -> Element {
		let mut rows = Vec::new();

		for (index, row) in table.children.iter().enumerate() {
			let Node::TableRow(row) = row else {
				continue;
			};

			if index > 0 {
				rows.push(
					View()
						.class("h-px w-full")
						.class(self.ui.theme.class("bg", "line")),
				);
			}

			let header = index == 0;
			let cells = row
				.children
				.iter()
				.enumerate()
				.filter_map(|(column, cell)| {
					let Node::TableCell(cell) = cell else {
						return None;
					};
					let end = matches!(table.align.get(column), Some(mdast::AlignKind::Right));
					let class = match (header, end) {
						(true, true) => "text-sm font-semibold text-end",
						(true, false) => "text-sm font-semibold",
						(false, true) => "text-sm text-end",
						(false, false) => "text-sm",
					};

					let content = self.text(&cell.children, move |spans| {
						Text(String::new()).spans(spans).class(class)
					});
					Some(View().class("flex-1 min-w-0 px-2 py-1.5").child(content))
				})
				.collect::<Vec<_>>();
			rows.push(View().class("flex-row min-w-0").children(cells));
		}

		View().class("flex-col min-w-0").children(rows)
	}

	// --- Inline content -----------------------------------------------------

	/// A paragraph: one text, unless components sit inside it, which makes it
	/// a wrapping row of text and components.
	fn paragraph(&mut self, children: &[Node]) -> Element {
		if let [Node::Image(image)] = children {
			return self.image(image);
		}

		if !children.iter().any(|child| as_tag(child).is_some()) {
			return self.text(children, |spans| Text(String::new()).spans(spans));
		}

		let mut parts = Vec::new();
		let mut run: Vec<Node> = Vec::new();
		// The gap stands for a space between two components. A text of its own
		// for it would push the next line of them in.
		let words = children
			.iter()
			.any(|child| as_tag(child).is_none() && !is_blank(child));

		for child in children {
			if as_tag(child).is_some() {
				if run.iter().all(is_blank) {
					run.clear();
				} else {
					let text = std::mem::take(&mut run);
					parts.push(self.text(&text, |spans| Text(String::new()).spans(spans)));
				}

				if let Some(element) = self.block(child) {
					parts.push(element);
				}
			} else {
				run.push(child.clone());
			}
		}

		if !run.iter().all(is_blank) {
			parts.push(self.text(&run, |spans| Text(String::new()).spans(spans)));
		}

		// A part longer than the line takes a line of its own and wraps in it,
		// as `<Text>` with a sentence on one line does.
		View()
			.class("flex-row flex-wrap items-center min-w-0 max-w-full")
			.class(if words { "gap-1" } else { "gap-2" })
			.children(
				parts
					.into_iter()
					.map(|part| part.class("shrink min-w-0 max-w-full")),
			)
	}

	fn image(&mut self, image: &mdast::Image) -> Element {
		let allowed = self
			.ui
			.images
			.as_ref()
			.is_some_and(|allow| allow(&image.url));

		if allowed {
			return Image(image.url.clone())
				.aria_label(image.alt.clone())
				.class("w-full rounded-lg");
		}

		self.note(
			None,
			format!(
				"the image {:?} is not shown: this application does not allow images from that \
				 address",
				image.url
			),
		);
		Text(if image.alt.is_empty() {
			"[image]".to_owned()
		} else {
			format!("[{}]", image.alt)
		})
		.class("text-sm")
		.class(self.ui.theme.class("text", "muted"))
	}

	/// Text with its formulas evaluated. When a formula reads variables, the
	/// text sits in a region that rebuilds it when they change.
	fn text(
		&mut self,
		children: &[Node],
		build: impl Fn(Vec<TextSpan>) -> Element + Send + Sync + 'static,
	) -> Element {
		let mut sources = Vec::new();
		collect_expressions(children, &mut sources);

		let formulas: Vec<Result<Arc<Expr>, String>> = sources
			.iter()
			.map(|(source, node)| {
				Expr::parse(source).map(Arc::new).map_err(|error| {
					self.note(Some(node), format!("`{{{source}}}`: {error}"));
					error.to_string()
				})
			})
			.collect();

		let first = evaluate_all(&self.ui, &self.locals, &formulas);

		for (result, (source, node)) in first.iter().zip(&sources) {
			if let Err(error) = result {
				self.note(Some(node), format!("`{{{source}}}`: {error}"));
			}
		}

		let locals = Arc::clone(&self.locals);
		let constant = formulas.iter().all(|formula| {
			formula.as_ref().map_or(true, |expr| {
				expr.is_fixed(&|name| locals.contains_key(name))
			})
		});
		let ui = Arc::clone(&self.ui);
		let nodes: Arc<[Node]> = children.into();

		if constant {
			return build(spans(&ui, &nodes, first));
		}

		let key_ui = Arc::clone(&ui);
		For(
			move || vec![evaluate_all(&key_ui, &locals, &formulas)],
			// One key for every value, so the rebuild updates the text widget
			// in place rather than replacing it.
			|_| (),
			move |values| build(spans(&ui, &nodes, values)),
		)
		.class("min-w-0")
	}

	// --- Components ---------------------------------------------------------

	fn component(&mut self, node: &Node, tag: &Tag<'_>) -> Option<Element> {
		let Some(name) = tag.name else {
			// A fragment, `<>…</>`, is just its children.
			let children = self.blocks(tag.children);

			return Some(View().class("flex-col gap-3 min-w-0").children(children));
		};

		if matches!(name, "Var" | "Let") {
			return None;
		}

		if !self.claim(node) {
			return None;
		}

		if self.depth >= self.ui.limits.max_depth {
			return Some(self.failure(
				Some(node),
				format!(
					"components nest more than {} deep",
					self.ui.limits.max_depth
				),
			));
		}

		let Some(component) = self.ui.components.get(name).cloned() else {
			let known = self
				.ui
				.components
				.keys()
				.map(String::as_str)
				.collect::<Vec<_>>()
				.join(", ");
			self.note(
				Some(node),
				format!("there is no component <{name}>; the components are {known}"),
			);
			let children = self.blocks(tag.children);

			return Some(View().class("flex-col gap-3 min-w-0").children(children));
		};

		let plan = match self.plan(node, tag, &component) {
			Ok(plan) => plan,
			Err(error) => return Some(self.failure(Some(node), error)),
		};

		let children = data_level(tag.children, &component);
		let is_data = |child: &Tag<'_>| {
			child
				.name
				.is_some_and(|name| component.data_children.iter().any(|data| data == name))
		};
		let content: Vec<Node> = children
			.iter()
			.filter(|child| !as_tag(child).is_some_and(|child| is_data(&child)))
			.map(|child| (*child).clone())
			.collect();

		if component.inert_content
			&& let Some(live) = self.first_live(&content)
		{
			return Some(self.failure(
				Some(node),
				format!(
					"<{name}> cannot hold <{live}>: its content is pressed as one, so it holds \
					 only text, figures, and layout"
				),
			));
		}

		if !component.accepts_children()
			&& content
				.iter()
				.any(|child| !matches!(child, Node::Text(text) if text.value.trim().is_empty()))
		{
			self.note(
				Some(node),
				format!("<{name}> takes no content between its tags"),
			);
		}

		let panes = if component.content == Content::Pane {
			children
				.iter()
				.filter_map(|child| as_tag(child))
				.filter(is_data)
				.map(|child| child.children.to_vec())
				.collect()
		} else {
			Vec::new()
		};

		let mut plan = plan;
		let text = if component.content == Content::Label {
			let mut pieces = Vec::new();
			if let Err((node, error)) = label_pieces(&content, &mut pieces) {
				return Some(self.failure(Some(node), format!("<{name}> label: {error}")));
			}
			plan.label = Some(pieces);
			String::new()
		} else {
			content
				.iter()
				.map(ToString::to_string)
				.collect::<Vec<_>>()
				.join(" ")
				.trim()
				.to_owned()
		};

		let body = Body {
			node: node.clone(),
			component,
			plan,
			content,
			panes,
			text,
		};

		if body.plan.is_constant(&self.locals) {
			return Some(match body.plan.evaluate(&self.ui, &self.locals) {
				Ok(props) => self.invoke(&body, &props),
				Err(error) => self.failure(Some(node), format!("<{name}> {error}")),
			});
		}

		// The props read variables: render in a region keyed by their values,
		// so the component renders again when, and only when, they change.
		if let Err(error) = body.plan.evaluate(&self.ui, &self.locals) {
			self.note(Some(node), format!("<{name}> {error}"));
		}

		let ui = Arc::clone(&self.ui);
		let sink = Arc::clone(&self.sink);
		let slot = Slot::new(&self.sink);
		let depth = self.depth;
		let locals = Arc::clone(&self.locals);
		let path = self.path.clone();
		let body = Arc::new(body);
		let key_ui = Arc::clone(&ui);
		let key_body = Arc::clone(&body);
		let key_locals = Arc::clone(&locals);
		let room = room_classes(body.plan.class.as_deref().unwrap_or_default());
		Some(
			For(
				move || vec![key_body.plan.evaluate(&key_ui, &key_locals)],
				// The rebuild reuses the widgets in place, so a native slider
				// keeps its drag while its value follows the variable.
				|_| (),
				move |props| {
					slot.release();
					let mut pass = Pass {
						ui: Arc::clone(&ui),
						sink: Arc::clone(&sink),
						slot: Arc::clone(&slot),
						depth,
						locals: Arc::clone(&locals),
						path: path.clone(),
					};
					match props {
						Ok(props) => pass.invoke(&body, &props),
						Err(error) => pass.failure(
							Some(&body.node),
							format!("<{}> {error}", body.component.name),
						),
					}
				},
			)
			// Among items side by side it is never wider than all of them, so
			// what it holds can wrap.
			.class("min-w-0 max-w-full")
			.class(room),
		)
	}

	/// Gives a component that keeps its own state the variable it keeps it
	/// in: the one `bind` names, or one of its own.
	fn own_variable(
		&self,
		node: &Node,
		tag: &Tag<'_>,
		component: &Component,
		plan: &mut Plan,
	) -> Result<(), String> {
		let name = &component.name;
		let bind = match plan.attributes.iter().find(|(name, _)| name == "bind") {
			Some((_, Attribute::Fixed(name))) => display(name),
			Some(_) => return Err(format!("<{name}> `bind` names a variable: bind=\"open\"")),
			None => {
				let (line, column) = position(Some(node));
				let own = format!("{}_{line}_{column}{}", name.to_lowercase(), self.path);
				plan.attributes.push((
					"bind".to_owned(),
					Attribute::Fixed(Value::Text(own.clone())),
				));
				plan.followed.push("bind".to_owned());
				own
			}
		};
		self.declare_own(node, tag.attributes, component, &bind);
		Ok(())
	}

	/// Reads a component's attributes against its props.
	fn plan(&self, node: &Node, tag: &Tag<'_>, component: &Component) -> Result<Plan, String> {
		let name = &component.name;
		let mut plan = Plan::default();

		for attribute in tag.attributes {
			let AttributeContent::Property(property) = attribute else {
				self.note(
					Some(node),
					format!("<{name}> does not take `{{…}}` spreads"),
				);
				continue;
			};
			let prop = property.name.as_str();

			if prop == "class" {
				match &property.value {
					Some(AttributeValue::Literal(classes)) => match class::check(classes) {
						Ok(()) => plan.class = Some(self.ui.theme.expand(classes)),
						Err(error) => self.note(Some(node), error),
					},
					// Classes that follow variables, such as
					// `{left < 0 ? "text-negative" : "text-positive"}`.
					Some(AttributeValue::Expression(expression)) => {
						match Expr::parse(&expression.value) {
							Ok(expr) => {
								plan.attributes
									.push(("class".to_owned(), Attribute::Formula(Arc::new(expr))));
							}
							Err(error) => {
								self.note(Some(node), format!("<{name}> `class`: {error}"));
							}
						}
					}
					None => {
						self.note(
							Some(node),
							format!("<{name}> `class` needs classes, such as class=\"p-4\""),
						);
					}
				}

				continue;
			}

			let Some(spec) = component.prop_spec(prop) else {
				let props = component
					.props
					.iter()
					.map(|prop| format!("`{}`", prop.name))
					.collect::<Vec<_>>()
					.join(", ");
				self.note(
					Some(node),
					format!("<{name}> has no prop `{prop}`; its props are {props}"),
				);
				continue;
			};

			let value = match (&property.value, spec.kind) {
				(None, _) => Attribute::Fixed(Value::Bool(true)),
				(Some(AttributeValue::Literal(text)), _) => {
					Attribute::Fixed(Value::Text(text.clone()))
				}
				(Some(AttributeValue::Expression(expression)), kind) => {
					match Expr::parse(&expression.value) {
						Ok(expr) if kind == PropKind::Variable => {
							if let Some(variable) = expr.as_variable() {
								Attribute::Fixed(Value::Text(variable.to_owned()))
							} else {
								self.note(
									Some(node),
									format!("<{name}> `{prop}` names a variable: {prop}=\"rent\""),
								);
								continue;
							}
						}

						Ok(expr) => Attribute::Formula(Arc::new(expr)),
						Err(error) => {
							self.note(Some(node), format!("<{name}> `{prop}`: {error}"));
							continue;
						}
					}
				}
			};

			if spec.kind == PropKind::Variable && spec.follows {
				plan.followed.push(prop.to_owned());
			}

			plan.attributes.push((prop.to_owned(), value));
		}

		if component.declares.is_some() {
			self.own_variable(node, tag, component, &mut plan)?;
		}

		if let Some(missing) = component.props.iter().find(|spec| {
			spec.required && !plan.attributes.iter().any(|(name, _)| *name == spec.name)
		}) {
			return Err(format!("<{name}> needs `{}`", missing.name));
		}

		for child in data_level(tag.children, component) {
			let Some(child_tag) = as_tag(child) else {
				continue;
			};
			let Some(child_name) = child_tag.name else {
				continue;
			};

			if !component
				.data_children
				.iter()
				.any(|data| data == child_name)
			{
				continue;
			}

			let spec = self.ui.components.get(child_name);
			let mut attributes = Vec::new();

			for attribute in child_tag.attributes {
				let AttributeContent::Property(property) = attribute else {
					continue;
				};

				if spec.is_some_and(|spec| spec.prop_spec(&property.name).is_none()) {
					self.note(
						Some(child),
						format!("<{child_name}> has no prop `{}`", property.name),
					);
					continue;
				}

				let value = match &property.value {
					None => Attribute::Fixed(Value::Bool(true)),
					Some(AttributeValue::Literal(text)) => {
						Attribute::Fixed(Value::Text(text.clone()))
					}
					Some(AttributeValue::Expression(expression)) => {
						match Expr::parse(&expression.value) {
							Ok(expr) => Attribute::Formula(Arc::new(expr)),
							Err(error) => {
								self.note(
									Some(child),
									format!("<{child_name}> `{}`: {error}", property.name),
								);
								continue;
							}
						}
					}
				};

				attributes.push((property.name.clone(), value));
			}

			plan.data.push((child_name.to_owned(), attributes));
		}

		Ok(plan)
	}

	/// The first component in `nodes`, at any depth, that is not inert.
	fn first_live(&self, nodes: &[Node]) -> Option<String> {
		for node in nodes {
			if let Some(tag) = as_tag(node) {
				if let Some(name) = tag.name
					&& !self
						.ui
						.components
						.get(name)
						.is_some_and(|component| component.inert)
				{
					return Some(name.to_owned());
				}

				if let Some(live) = self.first_live(tag.children) {
					return Some(live);
				}
			} else if let Some(children) = node.children()
				&& let Some(live) = self.first_live(children)
			{
				return Some(live);
			}
		}

		None
	}

	/// The content of `<Each>`: once for every item, reading it by the name in
	/// `as`.
	fn repeat(&mut self, body: &Body, props: &Props) -> Result<Vec<Element>, String> {
		let items = props.list("items")?;
		let name = props.text_or("as", "item");
		let index = props.text_or("index", "");

		for name in [Some(&name), (!index.is_empty()).then_some(&index)]
			.into_iter()
			.flatten()
		{
			if !is_identifier(name) {
				return Err(format!(
					"`{name}` cannot name an item: use letters, digits, and underscores"
				));
			}
		}

		let limit = props
			.number_or("limit", DEFAULT_ITEMS)?
			.clamp(0.0, MAX_ITEMS) as usize;
		let outer = Arc::clone(&self.locals);
		let path = self.path.clone();
		let mut rows = Vec::new();

		for (position, item) in items.iter().take(limit).enumerate() {
			if self.nodes_left() == 0 {
				break;
			}

			let mut locals = (*outer).clone();
			locals.insert(name.clone(), item.clone());
			if !index.is_empty() {
				locals.insert(index.clone(), Value::Number(position as f64));
			}

			self.locals = Arc::new(locals);
			self.path = format!("{path}_{position}");
			let mut row = self.blocks(&body.content);
			rows.push(if row.len() == 1 {
				row.remove(0)
			} else {
				View().class("flex-col gap-2 min-w-0").children(row)
			});
		}

		self.locals = outer;
		self.path = path;
		Ok(rows)
	}

	fn invoke(&mut self, body: &Body, props: &Props) -> Element {
		let Body {
			node, component, ..
		} = body;
		self.depth += 1;
		let children = match component.content {
			Content::Each => self.repeat(body, props),
			Content::Pane => {
				let open = props.get("bind.value").as_number().unwrap_or(0.0).max(0.0) as usize;
				let last = body.panes.len().saturating_sub(1);
				Ok(body
					.panes
					.get(open.min(last))
					.map(|pane| self.blocks(pane))
					.unwrap_or_default())
			}
			Content::Open if !props.get("bind.value").truthy() => Ok(Vec::new()),
			Content::When if !props.get("when").truthy() => Ok(Vec::new()),
			Content::Label => Ok(Vec::new()),
			_ if component.accepts_children() => {
				Ok(self.blocks_in(Some(&component.name), &body.content))
			}
			_ => Ok(Vec::new()),
		};
		self.depth -= 1;

		let children = match children {
			Ok(children) => children,
			Err(error) => return self.failure(Some(node), format!("<{}> {error}", component.name)),
		};

		let before = self.nodes_left();
		let mut cx = Context {
			ui: Arc::clone(&self.ui),
			children,
			text: props.label.clone().unwrap_or_else(|| body.text.clone()),
			nodes_left: before,
			locals: Arc::clone(&self.locals),
		};

		let element = match (component.render)(props, &mut cx) {
			Ok(element) => element,
			Err(error) => return self.failure(Some(node), format!("<{}> {error}", component.name)),
		};

		let element = match self.ui.finishes.get(&component.name) {
			Some(finish) => finish(element, props),
			None => element,
		};

		let used = before.saturating_sub(cx.nodes_left);

		if used > 0 && !self.claim_many(node, used) {
			return View().class("hidden");
		}

		// A class formula, checked once it has a value.
		let dynamic;

		let class = match (body.plan.class.as_deref(), props.values.get("class")) {
			(Some(classes), _) => Some(classes),
			(None, Some(value)) => {
				let classes = display(value);
				if let Err(error) = class::check(&classes) {
					return self.failure(Some(node), format!("<{}> {error}", component.name));
				}

				dynamic = self.ui.theme.expand(&classes);
				Some(dynamic.as_str())
			}
			(None, None) => None,
		};

		match class {
			Some(classes) => match element.try_class(classes) {
				Ok(element) => element,
				Err(error) => {
					self.failure(Some(node), format!("<{}> `class`: {error}", component.name))
				}
			},
			None => element,
		}
	}
}

fn is_inline(node: &Node) -> bool {
	matches!(
		node,
		Node::Text(_)
			| Node::Strong(_)
			| Node::Emphasis(_)
			| Node::Delete(_)
			| Node::InlineCode(_)
			| Node::Link(_)
			| Node::Break(_)
			| Node::Image(_)
			| Node::MdxTextExpression(_)
			| Node::MdxJsxTextElement(_)
	)
}

pub(crate) fn is_identifier(name: &str) -> bool {
	let mut characters = name.chars();
	characters
		.next()
		.is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
		&& characters.all(|character| character.is_ascii_alphanumeric() || character == '_')
		&& !matches!(name, "true" | "false" | "null")
}

fn collect_expressions(nodes: &[Node], out: &mut Vec<(String, Node)>) {
	for node in nodes {
		match node {
			Node::MdxTextExpression(expression) => {
				out.push((expression.value.clone(), node.clone()));
			}
			other => {
				if as_tag(other).is_none()
					&& let Some(children) = other.children()
				{
					collect_expressions(children, out);
				}
			}
		}
	}
}

/// The words and formulas of a label, in order. Markup around words is left
/// out, as a label is one plain line.
fn label_pieces<'a>(nodes: &'a [Node], out: &mut Vec<Piece>) -> Result<(), (&'a Node, String)> {
	for node in nodes {
		match node {
			Node::Text(text) => out.push(Piece::Words(text.value.clone())),
			Node::InlineCode(code) => out.push(Piece::Words(code.value.clone())),
			Node::MdxTextExpression(mdast::MdxTextExpression { value, .. })
			| Node::MdxFlowExpression(mdast::MdxFlowExpression { value, .. }) => match Expr::parse(value) {
				Ok(expr) => out.push(Piece::Formula(Arc::new(expr))),
				Err(error) => return Err((node, format!("`{{{value}}}`: {error}"))),
			},
			other => {
				if let Some(children) = other.children() {
					label_pieces(children, out)?;
				}
				// Blocks and line breaks stand apart from what follows.
				if !is_inline(other) || matches!(other, Node::Break(_)) {
					out.push(Piece::Words(" ".to_owned()));
				}
			}
		}
	}
	Ok(())
}

/// `text`, cut to what a formula may show.
fn shorten(text: String) -> String {
	if text.chars().count() > MAX_SHOWN_TEXT {
		return text.chars().take(MAX_SHOWN_TEXT).collect::<String>() + "…";
	}
	text
}

fn evaluate_all(
	ui: &Inner,
	locals: &Locals,
	formulas: &[Result<Arc<Expr>, String>],
) -> Vec<Result<Value, String>> {
	let scope = Scoped {
		store: &ui.store,
		locals,
	};
	formulas
		.iter()
		.map(|formula| match formula {
			Ok(expr) => expr
				.eval(&scope, &mut ui.budget())
				.map_err(|error| error.to_string()),
			Err(error) => Err(error.clone()),
		})
		.collect()
}

/// How a run of inline text is styled, from the Markdown around it.
#[derive(Clone, Copy, Default)]
#[allow(
	clippy::struct_excessive_bools,
	reason = "each flag is one independent Markdown emphasis"
)]
struct Style {
	bold: bool,
	italic: bool,
	code: bool,
	link: bool,
}

/// The styled runs of `nodes`, with each formula replaced by its value, in
/// order.
fn spans(ui: &Inner, nodes: &[Node], values: Vec<Result<Value, String>>) -> Vec<TextSpan> {
	let mut out = Vec::new();
	let mut values = values.into_iter();
	push_spans(ui, nodes, Style::default(), &mut values, &mut out);
	out
}

fn push_spans(
	ui: &Inner,
	nodes: &[Node],
	style: Style,
	values: &mut impl Iterator<Item = Result<Value, String>>,
	out: &mut Vec<TextSpan>,
) {
	for node in nodes {
		match node {
			Node::Text(text) => out.push(styled(ui, &text.value, style)),
			Node::InlineCode(code) => {
				out.push(styled(
					ui,
					&code.value,
					Style {
						code: true,
						..style
					},
				));
			}
			Node::Break(_) => out.push(styled(ui, "\n", style)),
			Node::Strong(strong) => {
				push_spans(
					ui,
					&strong.children,
					Style {
						bold: true,
						..style
					},
					values,
					out,
				);
			}
			Node::Emphasis(emphasis) => {
				push_spans(
					ui,
					&emphasis.children,
					Style {
						italic: true,
						..style
					},
					values,
					out,
				);
			}
			Node::Link(link) => {
				push_spans(
					ui,
					&link.children,
					Style {
						link: true,
						..style
					},
					values,
					out,
				);
			}
			Node::Image(image) => out.push(styled(ui, &format!("[{}]", image.alt), style)),
			Node::MdxTextExpression(_) => {
				let shown = match values.next() {
					Some(Ok(value)) => styled(ui, &shorten(display(&value)), style),

					Some(Err(_)) | None if ui.show_errors => {
						TextSpan::new("⚠").color(ui.theme.resolve("negative"))
					}

					Some(Err(_)) | None => styled(ui, "—", style),
				};

				out.push(shown);
			}
			other => {
				if let Some(children) = other.children() {
					push_spans(ui, children, style, values, out);
				}
			}
		}
	}
}

fn styled(ui: &Inner, text: &str, style: Style) -> TextSpan {
	let mut span = TextSpan::new(text);

	if style.bold {
		span = span.bold();
	}

	if style.italic {
		span = span.italic();
	}

	if style.code {
		span = span.background(ui.theme.resolve("surface"));
	}

	if style.link {
		span = span.color(ui.theme.resolve("accent"));
	}

	span
}
