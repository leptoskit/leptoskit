//! Reading a document without rendering it.

use std::collections::BTreeSet;

use markdown::mdast::AttributeContent;
use markdown::mdast::AttributeValue;
use markdown::mdast::Node;

use crate::ActionSpec;
use crate::Diagnostic;
use crate::Inner;
use crate::class;
use crate::expr::Expr;
use crate::expr::FUNCTIONS;
use crate::expr::display;
use crate::parse;
use crate::registry::ActionRefusal;
use crate::registry::Component;
use crate::registry::Content;
use crate::registry::PropKind;
use crate::registry::check_action;
use crate::registry::unknown_action;
use crate::render::Tag;
use crate::render::as_tag;
use crate::render::is_identifier;
use crate::render::literal;
use crate::render::position;
use crate::value::Value;

/// The most problems one inspection lists.
const MAX_DIAGNOSTICS: usize = 100;

/// What a document uses and says, from
/// [`AgentUi::inspect`](crate::AgentUi::inspect).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Inspection {
	/// The components it uses.
	pub components: BTreeSet<String>,
	/// The formula functions it calls.
	pub functions: BTreeSet<String>,
	/// The actions its buttons name.
	pub actions: BTreeSet<String>,
	/// Whether a button's action is a formula, so what it sends is only
	/// known when the user presses it.
	pub computed_actions: bool,
	/// The application's data it reads.
	pub data: BTreeSet<String>,
	/// The input variables it declares.
	pub inputs: BTreeSet<String>,
	/// Everything written in it that a reader could see: its words, the text
	/// in its attributes and formulas, and the names of record fields.
	pub text: Vec<String>,
	/// The addresses of its links, which never open.
	pub links: Vec<String>,
	/// The addresses of its images.
	pub images: Vec<String>,
	/// How many tags, paragraphs, and other blocks it has.
	pub blocks: usize,
	/// What is wrong with it, for its author to fix.
	pub diagnostics: Vec<Diagnostic>,
	/// Whether the end was left out because it does not parse yet.
	pub partial: bool,
}

/// Inspects `source`.
pub(crate) fn document(ui: &Inner, source: &str) -> Inspection {
	let mut reader = Reader {
		ui,
		known: ui.store.data_names().into_iter().collect(),
		declared: BTreeSet::new(),
		locals: Vec::new(),
		depth: 0,
		found: Inspection::default(),
	};

	if source.len() > ui.limits.max_source_bytes {
		reader.note(
			None,
			format!(
				"the document is {} bytes; the limit is {}",
				source.len(),
				ui.limits.max_source_bytes
			),
		);

		return reader.found;
	}

	match parse::parse(source) {
		Ok(parsed) => {
			reader.found.partial = parsed.partial;
			let nodes: &[Node] = parsed.root.children().map_or(&[], Vec::as_slice);
			reader.declare(nodes);

			if reader.declared.len() > ui.limits.max_variables {
				let limit = ui.limits.max_variables;
				reader.note(None, format!("a document is limited to {limit} variables"));
			}

			reader.nodes(nodes);
		}
		Err(diagnostic) => reader.found.diagnostics.push(diagnostic),
	}

	reader.found
}

struct Reader<'a> {
	ui: &'a Inner,
	/// The application's data.
	known: BTreeSet<String>,
	/// Every variable the document declares.
	declared: BTreeSet<String>,
	/// What each enclosing `<Each>` calls its items.
	locals: Vec<String>,
	depth: usize,
	found: Inspection,
}

impl Reader<'_> {
	fn note(&mut self, node: Option<&Node>, message: impl Into<String>) {
		let (line, column) = position(node);
		let diagnostic = Diagnostic {
			line,
			column,
			message: message.into(),
		};

		if self.found.diagnostics.len() < MAX_DIAGNOSTICS
			&& !self.found.diagnostics.contains(&diagnostic)
		{
			self.found.diagnostics.push(diagnostic);
		}
	}

	fn says(&mut self, text: &str) {
		if !text.trim().is_empty() {
			self.found.text.push(text.to_owned());
		}
	}

	/// Finds every declared variable first, as a render does, because a
	/// document can show one before the line that declares it.
	fn declare(&mut self, nodes: &[Node]) {
		for node in nodes {
			if let Some(tag) = as_tag(node) {
				match tag.name {
					Some(element @ ("Var" | "Let")) => self.declare_one(node, &tag, element),
					Some(name) => {
						if self
							.ui
							.components
							.get(name)
							.is_some_and(|component| component.declares.is_some())
							&& let Some(bind) = literal(tag.attributes, "bind")
							&& self.declared.insert(bind.to_owned())
						{
							self.found.inputs.insert(bind.to_owned());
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

	fn declare_one(&mut self, node: &Node, tag: &Tag<'_>, element: &str) {
		let Some(name) = literal(tag.attributes, "name") else {
			self.note(Some(node), format!("<{element}> needs a `name`"));

			return;
		};

		if !is_identifier(name) {
			self.note(
				Some(node),
				format!(
					"`{name}` cannot be a variable name: use letters, digits, and underscores, \
					 starting with a letter"
				),
			);

			return;
		}

		if self.known.contains(name) {
			self.note(
				Some(node),
				format!("`{name}` is the application's data and cannot be redeclared"),
			);

			return;
		}

		self.declared.insert(name.to_owned());

		if element == "Var" {
			self.found.inputs.insert(name.to_owned());
		}
	}

	fn nodes(&mut self, nodes: &[Node]) {
		for node in nodes {
			self.node(node);
		}
	}

	fn node(&mut self, node: &Node) {
		if let Some(tag) = as_tag(node) {
			self.found.blocks += 1;
			self.tag(node, &tag);

			return;
		}

		match node {
			Node::Text(text) => self.says(&text.value),
			Node::InlineCode(code) => self.says(&code.value),
			Node::Code(code) => {
				self.found.blocks += 1;
				self.says(&code.value);
			}
			Node::Link(link) => self.found.links.push(link.url.clone()),
			Node::Image(image) => {
				self.says(&image.alt);
				self.found.images.push(image.url.clone());

				if !self
					.ui
					.images
					.as_ref()
					.is_some_and(|allow| allow(&image.url))
				{
					self.note(
						Some(node),
						format!(
							"the image {:?} is not shown: this application does not allow images \
							 from that address",
							image.url
						),
					);
				}
			}
			Node::Html(_) => self.note(Some(node), "HTML is not supported; use components"),
			Node::MdxTextExpression(expression) => self.formula(node, None, &expression.value),
			Node::MdxFlowExpression(expression) => {
				self.found.blocks += 1;
				self.formula(node, None, &expression.value);
			}
			Node::Paragraph(_)
			| Node::Heading(_)
			| Node::ListItem(_)
			| Node::Blockquote(_)
			| Node::TableCell(_)
			| Node::ThematicBreak(_) => self.found.blocks += 1,
			_ => {}
		}

		if let Some(children) = node.children() {
			self.nodes(children);
		}
	}

	/// Reads a formula and what it calls and reads. `place` names the
	/// attribute it is in.
	fn formula(&mut self, node: &Node, place: Option<&str>, source: &str) {
		match Expr::parse(source) {
			Ok(expr) => self.expression(node, place, &expr),
			Err(error) => {
				let place = place.map_or_else(|| format!("`{{{source}}}`"), str::to_owned);
				self.note(Some(node), format!("{place}: {error}"));
			}
		}
	}

	fn expression(&mut self, node: &Node, place: Option<&str>, expr: &Expr) {
		let mut problems = Vec::new();
		let place = place.map(|place| format!("{place}: ")).unwrap_or_default();
		expr.visit(&mut |expr| match expr {
			Expr::Literal(value) => collect_text(value, &mut self.found.text),
			Expr::Variable(name) => {
				if self.locals.contains(name) || self.declared.contains(name) {
					return;
				}

				if self.known.contains(name) {
					self.found.data.insert(name.clone());
				} else {
					problems.push(format!("{place}there is no variable `{name}`"));
				}
			}
			Expr::Record(fields) => {
				self.found
					.text
					.extend(fields.iter().map(|(name, _)| name.clone()));
			}
			Expr::Call(name, _) => {
				let known = FUNCTIONS.iter().any(|function| function.name == name)
					&& self
						.ui
						.functions
						.as_ref()
						.is_none_or(|functions| functions.contains(name));

				if known {
					self.found.functions.insert(name.clone());
				} else {
					problems.push(format!("{place}there is no function `{name}`"));
				}
			}
			_ => {}
		});

		for problem in problems {
			self.note(Some(node), problem);
		}
	}

	fn tag(&mut self, node: &Node, tag: &Tag<'_>) {
		let Some(name) = tag.name else {
			self.nodes(tag.children);

			return;
		};

		let Some(component) = self.ui.components.get(name).cloned() else {
			self.note(Some(node), format!("there is no component <{name}>"));
			self.attributes(node, tag, None);
			self.nodes(tag.children);

			return;
		};

		self.found.components.insert(name.to_owned());
		self.attributes(node, tag, Some(&component));

		if self.depth >= self.ui.limits.max_depth {
			let limit = self.ui.limits.max_depth;
			self.note(
				Some(node),
				format!("components nest more than {limit} deep"),
			);

			return;
		}

		let locals = self.locals.len();

		if component.content == Content::Each {
			let named = |name| literal(tag.attributes, name).map(str::to_owned);
			self.locals
				.push(named("as").unwrap_or_else(|| "item".to_owned()));
			self.locals.extend(named("index"));
		}

		self.depth += 1;
		self.nodes(tag.children);
		self.depth -= 1;
		self.locals.truncate(locals);
	}

	fn attributes(&mut self, node: &Node, tag: &Tag<'_>, component: Option<&Component>) {
		let name = tag.name.unwrap_or_default();
		let mut given = BTreeSet::new();
		let mut action = None;
		let mut value = None;

		for attribute in tag.attributes {
			let AttributeContent::Property(property) = attribute else {
				self.note(
					Some(node),
					format!("<{name}> does not take `{{…}}` spreads"),
				);
				continue;
			};
			let prop = property.name.as_str();
			let place = format!("<{name}> `{prop}`");
			let spec = component.and_then(|component| component.prop_spec(prop));
			given.insert(prop.to_owned());

			if prop == "class" {
				match &property.value {
					Some(AttributeValue::Literal(classes)) => {
						if let Err(error) = class::check(classes) {
							self.note(Some(node), error);
						}
					}
					Some(AttributeValue::Expression(expression)) => {
						self.formula(node, Some(&place), &expression.value);
					}
					None => {}
				}

				continue;
			}

			if let Some(component) = component
				&& spec.is_none()
			{
				let props: Vec<String> = component
					.props
					.iter()
					.map(|prop| format!("`{}`", prop.name))
					.collect();
				self.note(
					Some(node),
					format!(
						"<{name}> has no prop `{prop}`; its props are {}",
						props.join(", ")
					),
				);
				continue;
			}

			let expr = match &property.value {
				None => Expr::Literal(Value::Bool(true)),
				Some(AttributeValue::Literal(text)) => {
					if spec.is_none_or(|spec| spec.kind != PropKind::Variable) {
						self.says(text);
					}

					Expr::Literal(Value::Text(text.clone()))
				}
				Some(AttributeValue::Expression(expression)) => {
					match Expr::parse(&expression.value) {
						Ok(expr) => {
							self.expression(node, Some(&place), &expr);
							expr
						}
						Err(error) => {
							self.note(Some(node), format!("{place}: {error}"));
							continue;
						}
					}
				}
			};

			if let Some(spec) = spec {
				if spec.kind == PropKind::Variable {
					self.bound(node, &place, &expr);
				} else if let Some(value) = expr.as_literal()
					&& *value != Value::Null
					&& let Err(error) = spec.check(value)
				{
					self.note(Some(node), format!("<{name}> {error}"));
				}
			}

			match prop {
				"action" => action = Some(expr),
				"value" => value = Some(expr),
				_ => {}
			}
		}

		let Some(component) = component else {
			return;
		};

		if let Some(missing) = component
			.props
			.iter()
			.find(|spec| spec.required && !given.contains(&spec.name))
		{
			self.note(Some(node), format!("<{name}> needs `{}`", missing.name));
		}

		if component.prop_spec("action").is_some()
			&& let Some(action) = action
		{
			self.sends(node, name, &action, value.as_ref());
		}
	}

	/// A prop that names a variable to change: one the document declared.
	fn bound(&mut self, node: &Node, place: &str, expr: &Expr) {
		let (Expr::Literal(Value::Text(named)) | Expr::Variable(named)) = expr else {
			self.note(Some(node), format!("{place} names a variable"));

			return;
		};

		if self.found.inputs.contains(named) {
			return;
		}

		let message = if self.declared.contains(named) || self.known.contains(named) {
			format!(
				"{place}: `{named}` cannot be changed; declare an input with <Var \
				 name=\"{named}\" value={{…}} />"
			)
		} else {
			format!(
				"{place}: there is no variable `{named}`; declare it with <Var name=\"{named}\" \
				 value={{…}} />"
			)
		};

		self.note(Some(node), message);
	}

	/// What a control's `action` sends.
	fn sends(&mut self, node: &Node, tag: &str, action: &Expr, value: Option<&Expr>) {
		let Some(name) = action.as_literal().map(display) else {
			self.found.computed_actions = true;

			if !self.ui.actions.is_empty() {
				self.note(
					Some(node),
					format!("<{tag}> `action` must be written out, not computed"),
				);
			}

			return;
		};
		self.found.actions.insert(name.clone());

		if self.ui.actions.is_empty() {
			return;
		}

		let Some(spec) = self.ui.actions.get(&name).cloned() else {
			let message = unknown_action(self.ui, &name);
			self.note(Some(node), format!("<{tag}> {message}"));

			return;
		};

		for problem in self.value_problems(&spec, value) {
			self.note(Some(node), format!("<{tag}> {problem}"));
		}
	}

	/// What is already wrong with an action's value before it has one: a
	/// field it does not take, one it leaves out, or a fixed value outside
	/// what the field allows.
	fn value_problems(&self, spec: &ActionSpec, value: Option<&Expr>) -> Vec<String> {
		let null = Expr::Literal(Value::Null);
		let value = value.unwrap_or(&null);
		let mut problems = Vec::new();

		match value {
			Expr::Literal(value) => {
				if let Err(ActionRefusal::Value(message) | ActionRefusal::Unknown(message)) =
					check_action(self.ui, spec.name(), value)
				{
					problems.push(message);
				}
			}

			Expr::Record(fields) if spec.single().is_none() => {
				for (name, _) in fields {
					if !spec.fields().iter().any(|field| field.name() == name) {
						problems.push(spec.unknown_field(name));
					}
				}

				for field in spec.fields() {
					let given = fields.iter().find(|(name, _)| name == field.name());

					let checked = match given {
						Some((_, expr)) => expr.as_literal().map(|value| field.check(value)),
						None => Some(field.check(&Value::Null)),
					};

					if let Some(Err(error)) = checked {
						problems.push(format!("the action `{}`: {error}", spec.name()));
					}
				}
			}

			_ => {}
		}

		problems
	}
}

/// Every text inside `value`.
fn collect_text(value: &Value, out: &mut Vec<String>) {
	match value {
		Value::Text(text) if !text.trim().is_empty() => out.push(text.clone()),
		Value::List(items) => items.iter().for_each(|item| collect_text(item, out)),
		Value::Record(fields) => {
			for (name, value) in fields {
				out.push(name.clone());
				collect_text(value, out);
			}
		}
		_ => {}
	}
}
