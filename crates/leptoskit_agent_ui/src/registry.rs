//! Components a document can use, and what they receive when they render.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use leptoskit_native::Element;
use leptoskit_native::reactive::Get;

use crate::Action;
use crate::Currency;
use crate::Inner;
use crate::Theme;
use crate::Widgets;
use crate::expr::Scope;
use crate::state::Declare;
use crate::state::Locals;
use crate::state::Scoped;
use crate::state::Store;
use crate::state::Variable;
use crate::value::Value;

/// Renders a component from its evaluated props and its rendered children.
pub(crate) type Render = dyn Fn(&Props, &mut Context) -> Result<Element, String> + Send + Sync;

/// How the content between a component's tags becomes its children.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Content {
	/// Rendered once.
	Once,
	/// Rendered once for each of its `items`, which the content reads by the
	/// name in `as`.
	Each,
	/// The content of one data child at a time: the one its `bind` variable
	/// counts to.
	Pane,
	/// Rendered only while its `bind` variable is true.
	Open,
	/// Rendered only while its `when` holds, so content can read what the
	/// condition checks for.
	When,
	/// Not rendered: the component reads it as text, its formulas worked
	/// out.
	Label,
}

/// A component a document can use by name, such as `<Envelope>`.
///
/// Its description, props, and example are what
/// [`AgentUi::reference`](crate::AgentUi::reference) teaches the agent, so
/// describe it the way you would to a colleague writing the document.
///
/// ```
/// use leptoskit_agent_ui::Component;
/// use leptoskit_agent_ui::Prop;
/// use leptoskit_native::components::Text;
/// use leptoskit_native::components::View;
///
/// let envelope = Component::new(
/// 	"Envelope",
/// 	"A spending envelope: how much of a category's budget is spent.",
/// 	|props, _cx| {
/// 		let name = props.text("name")?;
/// 		let spent = props.number("spent")?;
/// 		let limit = props.number("limit")?;
/// 		Ok(View().child(Text(format!("{name}: {spent} of {limit}"))))
/// 	},
/// )
/// .prop(Prop::text("name", "The category.").required())
/// .prop(Prop::number("spent", "Spent so far this month.").required())
/// .prop(Prop::number("limit", "The month's budget.").required())
/// .example(r#"<Envelope name="Groceries" spent={412} limit={600} />"#);
/// # let _ = envelope;
/// ```
#[derive(Clone)]
pub struct Component {
	pub(crate) name: String,
	#[cfg(feature = "reference")]
	pub(crate) summary: String,
	pub(crate) props: Vec<Prop>,
	/// What the content between its tags is for, when it takes any.
	#[cfg(feature = "reference")]
	pub(crate) children: Option<String>,
	#[cfg(not(feature = "reference"))]
	accepts_children: bool,
	/// Child tags read as data rather than rendered, such as a chart's
	/// `<Series>`.
	pub(crate) data_children: Vec<String>,
	#[cfg(feature = "reference")]
	pub(crate) example: Option<String>,
	/// Whether it draws no control and takes no input, so it may sit inside
	/// a `<Pressable>`.
	pub(crate) inert: bool,
	/// Whether its content must be inert, as a pressable's must.
	pub(crate) inert_content: bool,
	/// How the content between its tags becomes its children.
	pub(crate) content: Content,
	/// The variable the document need not declare, and its starting value.
	pub(crate) declares: Option<Value>,
	pub(crate) render: Arc<Render>,
}

impl Component {
	/// A component named `name`, which must start with a capital letter.
	///
	/// `render` receives the evaluated props and a [`Context`] holding the
	/// rendered children, and returns the component's element, or a message
	/// the document's author sees in its place.
	#[cfg_attr(not(feature = "reference"), allow(clippy::needless_pass_by_value))]
	pub fn new(
		name: impl Into<String>,
		summary: impl Into<String>,
		render: impl Fn(&Props, &mut Context) -> Result<Element, String> + Send + Sync + 'static,
	) -> Self {
		#[cfg(not(feature = "reference"))]
		let _ = summary;

		Self {
			name: name.into(),
			#[cfg(feature = "reference")]
			summary: summary.into(),
			props: Vec::new(),
			#[cfg(feature = "reference")]
			children: None,
			#[cfg(not(feature = "reference"))]
			accepts_children: false,
			data_children: Vec::new(),
			#[cfg(feature = "reference")]
			example: None,
			inert: false,
			inert_content: false,
			content: Content::Once,
			declares: None,
			render: Arc::new(render),
		}
	}

	/// Adds a prop.
	#[must_use]
	pub fn prop(mut self, prop: Prop) -> Self {
		self.props.push(prop);
		self
	}

	/// Accepts content between the opening and closing tags; `summary` says
	/// what it is for.
	#[must_use]
	#[cfg_attr(not(feature = "reference"), allow(clippy::needless_pass_by_value))]
	pub fn children(mut self, summary: impl Into<String>) -> Self {
		#[cfg(feature = "reference")]
		{
			self.children = Some(summary.into());
		}
		#[cfg(not(feature = "reference"))]
		{
			let _ = summary;
			self.accepts_children = true;
		}
		self
	}

	/// Accepts words between the tags, which the component reads with
	/// [`Context::text`], such as a button's label. Formulas in them are
	/// worked out, and the component renders again when one changes.
	/// `summary` says what the words are for.
	#[must_use]
	pub fn label(self, summary: impl Into<String>) -> Self {
		self.children(summary).content(Content::Label)
	}

	/// Reads child tags named `name` as data, available through
	/// [`Props::data`], instead of rendering them.
	#[must_use]
	pub fn data_child(mut self, name: impl Into<String>) -> Self {
		self.data_children.push(name.into());
		self
	}

	/// An example of the component in use, for the language reference.
	#[must_use]
	#[cfg_attr(
		not(feature = "reference"),
		allow(unused_mut, clippy::needless_pass_by_value)
	)]
	pub fn example(mut self, example: impl Into<String>) -> Self {
		#[cfg(feature = "reference")]
		{
			self.example = Some(example.into());
		}
		#[cfg(not(feature = "reference"))]
		let _ = example;
		self
	}

	/// Marks the component as drawing no control and taking no input: no
	/// buttons, fields, or scrolling. Only inert components may sit inside a
	/// `<Pressable>`, because the native host rejects a control inside
	/// another.
	#[must_use]
	pub fn inert(mut self) -> Self {
		self.inert = true;
		self
	}

	/// Requires the content between the tags to be inert, as a pressable's
	/// must be.
	#[must_use]
	pub(crate) fn inert_content(mut self) -> Self {
		self.inert_content = true;
		self
	}

	/// Renders the content between the tags some other way than once.
	#[must_use]
	pub(crate) const fn content(mut self, content: Content) -> Self {
		self.content = content;
		self
	}

	/// Declares its own `bind` variable, starting at `value`, when the
	/// document does not.
	#[must_use]
	pub(crate) fn declares(mut self, value: impl Into<Value>) -> Self {
		self.declares = Some(value.into());
		self
	}

	/// The component's tag name.
	pub fn name(&self) -> &str {
		&self.name
	}

	pub(crate) const fn accepts_children(&self) -> bool {
		#[cfg(feature = "reference")]
		{
			self.children.is_some()
		}
		#[cfg(not(feature = "reference"))]
		{
			self.accepts_children
		}
	}

	pub(crate) fn prop_spec(&self, name: &str) -> Option<&Prop> {
		self.props.iter().find(|prop| prop.name == name)
	}
}

impl fmt::Debug for Component {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter
			.debug_struct("Component")
			.field("name", &self.name)
			.field("props", &self.props)
			.finish_non_exhaustive()
	}
}

/// What kind of value a prop takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PropKind {
	/// A number, written `{1800}` or `"1800"`.
	Number,
	/// Text, written `"Groceries"`.
	Text,
	/// `true` or `false`; the bare attribute name means `true`.
	Bool,
	/// A list, written `{[1, 2, 3]}`.
	List,
	/// Any value.
	Any,
	/// The name of an input variable the component reads and writes, written
	/// `"rent"`.
	Variable,
}

#[cfg(feature = "reference")]
impl PropKind {
	pub(crate) const fn label(self) -> &'static str {
		match self {
			Self::Number => "number",
			Self::Text => "text",
			Self::Bool => "boolean",
			Self::List => "list",
			Self::Any => "any",
			Self::Variable => "variable name",
		}
	}
}

/// One prop of a [`Component`].
#[derive(Debug, Clone)]
pub struct Prop {
	pub(crate) name: String,
	pub(crate) kind: PropKind,
	#[cfg(feature = "reference")]
	pub(crate) summary: String,
	pub(crate) required: bool,

	#[cfg(feature = "reference")]
	pub(crate) default: Option<String>,
	/// The values it takes, when it takes only some.
	pub(crate) choices: Vec<String>,
	/// The lowest and highest number it takes.
	pub(crate) range: Option<(f64, f64)>,
	/// Whether it takes only whole numbers.
	pub(crate) whole: bool,
	/// The longest text it takes, in characters.
	pub(crate) max_chars: Option<usize>,
	/// For a variable prop: whether the component renders again when the
	/// variable changes.
	pub(crate) follows: bool,
}

impl Prop {
	/// A prop of `kind`.
	#[cfg_attr(not(feature = "reference"), allow(clippy::needless_pass_by_value))]
	pub fn new(name: impl Into<String>, kind: PropKind, summary: impl Into<String>) -> Self {
		#[cfg(not(feature = "reference"))]
		let _ = summary;

		Self {
			name: name.into(),
			kind,
			#[cfg(feature = "reference")]
			summary: summary.into(),
			required: false,
			#[cfg(feature = "reference")]
			default: None,
			choices: Vec::new(),
			range: None,
			whole: false,
			max_chars: None,
			follows: true,
		}
	}

	/// A number prop.
	pub fn number(name: impl Into<String>, summary: impl Into<String>) -> Self {
		Self::new(name, PropKind::Number, summary)
	}

	/// A text prop.
	pub fn text(name: impl Into<String>, summary: impl Into<String>) -> Self {
		Self::new(name, PropKind::Text, summary)
	}

	/// A boolean prop.
	pub fn bool(name: impl Into<String>, summary: impl Into<String>) -> Self {
		Self::new(name, PropKind::Bool, summary)
	}

	/// A list prop.
	pub fn list(name: impl Into<String>, summary: impl Into<String>) -> Self {
		Self::new(name, PropKind::List, summary)
	}

	/// A prop of any value.
	pub fn any(name: impl Into<String>, summary: impl Into<String>) -> Self {
		Self::new(name, PropKind::Any, summary)
	}

	/// A prop naming an input variable to read and write.
	pub fn variable(name: impl Into<String>, summary: impl Into<String>) -> Self {
		Self::new(name, PropKind::Variable, summary)
	}

	/// Marks the prop as required.
	#[must_use]
	pub const fn required(mut self) -> Self {
		self.required = true;
		self
	}

	/// Takes only these values, which the reference and
	/// [`AgentUi::grammar`](crate::AgentUi::grammar) list.
	/// [`AgentUi::inspect`](crate::AgentUi::inspect) reports any other value a
	/// document writes, and an action refuses it.
	#[must_use]
	pub fn one_of<T: Into<String>>(mut self, choices: impl IntoIterator<Item = T>) -> Self {
		self.choices = choices.into_iter().map(Into::into).collect();
		self
	}

	/// Takes only numbers from `min` to `max`.
	#[must_use]
	pub const fn range(mut self, min: f64, max: f64) -> Self {
		self.range = Some((min, max));
		self
	}

	/// Takes only whole numbers.
	#[must_use]
	pub const fn whole(mut self) -> Self {
		self.whole = true;
		self
	}

	/// Takes text of at most `count` characters.
	#[must_use]
	pub const fn max_chars(mut self, count: usize) -> Self {
		self.max_chars = Some(count);
		self
	}

	/// The prop's name.
	pub fn name(&self) -> &str {
		&self.name
	}

	/// Why `value` is not one this prop takes, or `Ok`.
	///
	/// `null` counts as left out, which only a required prop refuses.
	///
	/// # Errors
	///
	/// A message that names the prop and what it takes.
	pub fn check(&self, value: &Value) -> Result<(), String> {
		let name = &self.name;

		if matches!(value, Value::Null) {
			return if self.required {
				Err(format!("`{name}` is required"))
			} else {
				Ok(())
			};
		}

		let expected = match self.kind {
			PropKind::Any => None,
			PropKind::Number => value.as_number().is_none().then_some("a number"),
			PropKind::Text | PropKind::Variable => {
				matches!(value, Value::List(_) | Value::Record(_)).then_some("text")
			}
			PropKind::Bool => (!matches!(value, Value::Bool(_))
				&& !matches!(value, Value::Text(text) if text == "true" || text == "false"))
			.then_some("true or false"),
			PropKind::List => (!matches!(value, Value::List(_))).then_some("a list"),
		};

		if let Some(expected) = expected {
			return Err(format!("`{name}` must be {expected}, not {}", value.kind()));
		}

		if self.kind == PropKind::Number
			&& let Some(number) = value.as_number()
		{
			if !number.is_finite() {
				return Err(format!("`{name}` must be a finite number"));
			}

			if self.whole && number.fract() != 0.0 {
				return Err(format!("`{name}` must be a whole number, not {number}"));
			}

			if let Some((min, max)) = self.range
				&& !(min..=max).contains(&number)
			{
				return Err(format!(
					"`{name}` must be from {min} to {max}, not {number}"
				));
			}
		}

		let text = crate::expr::display(value);

		if !self.choices.is_empty() && !self.choices.contains(&text) {
			return Err(format!(
				"`{name}` is {}, not {text:?}",
				one_of(&self.choices)
			));
		}

		if let Some(limit) = self.max_chars
			&& text.chars().count() > limit
		{
			return Err(format!("`{name}` is limited to {limit} characters"));
		}

		Ok(())
	}

	/// For a variable prop: keeps the component from rendering again when
	/// the variable changes, for one that changes it itself as the user
	/// types, such as a text field that would lose focus.
	#[must_use]
	pub const fn unfollowed(mut self) -> Self {
		self.follows = false;
		self
	}

	/// Documents the value used when the prop is left out.
	#[must_use]
	#[cfg_attr(
		not(feature = "reference"),
		allow(unused_mut, clippy::needless_pass_by_value)
	)]
	pub fn default(mut self, default: impl Into<String>) -> Self {
		#[cfg(feature = "reference")]
		{
			self.default = Some(default.into());
		}
		#[cfg(not(feature = "reference"))]
		let _ = default;
		self
	}

	#[cfg(feature = "reference")]
	pub(crate) fn describe(&self) -> String {
		use std::fmt::Write as _;

		let mut line = format!("`{}` ({})", self.name, self.kind.label());

		if self.required {
			line.push_str(", required");
		}

		if let Some(default) = &self.default {
			line.push_str(", default `");
			line.push_str(default);
			line.push('`');
		}

		if let Some((min, max)) = self.range {
			let _ = write!(line, ", from {min} to {max}");
		}

		if self.whole {
			line.push_str(", whole");
		}

		if let Some(limit) = self.max_chars {
			let _ = write!(line, ", at most {limit} characters");
		}

		line.push_str(": ");
		line.push_str(&self.summary);

		// Most summaries say the choices in a sentence of their own.
		if self
			.choices
			.iter()
			.any(|choice| !self.summary.contains(choice.as_str()))
		{
			let _ = write!(line, " It is {}.", one_of(&self.choices));
		}

		line
	}
}

/// `choices` as prose: `` `bar`, `line`, or `pie` ``.
pub(crate) fn one_of(choices: &[String]) -> String {
	let quoted: Vec<String> = choices.iter().map(|choice| format!("`{choice}`")).collect();

	match quoted.as_slice() {
		[] => String::new(),
		[only] => only.clone(),
		[first, second] => format!("{first} or {second}"),
		[rest @ .., last] => format!("{}, or {last}", rest.join(", ")),
	}
}

/// A component's props, evaluated.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Props {
	pub(crate) values: BTreeMap<String, Value>,
	/// Child tags read as data, in order.
	pub(crate) data: Vec<(String, Self)>,
	/// The words between the tags of a component that takes a label.
	pub(crate) label: Option<String>,
}

impl Props {
	/// The prop's value, or [`Value::Null`] when it was left out.
	pub fn get(&self, name: &str) -> &Value {
		static NULL: Value = Value::Null;
		self.values.get(name).unwrap_or(&NULL)
	}

	/// Whether the prop was given.
	pub fn has(&self, name: &str) -> bool {
		self.values.contains_key(name)
	}

	/// A required number.
	pub fn number(&self, name: &str) -> Result<f64, String> {
		match self.get(name) {
			Value::Null => Err(format!("`{name}` is required")),
			value => value
				.as_number()
				.ok_or_else(|| format!("`{name}` must be a number, not {}", value.kind())),
		}
	}

	/// A number, or `default` when it was left out.
	pub fn number_or(&self, name: &str, default: f64) -> Result<f64, String> {
		if self.get(name) == &Value::Null {
			Ok(default)
		} else {
			self.number(name)
		}
	}

	/// Required text; numbers and booleans are written out.
	pub fn text(&self, name: &str) -> Result<String, String> {
		match self.get(name) {
			Value::Null => Err(format!("`{name}` is required")),
			value => Ok(crate::expr::display(value)),
		}
	}

	/// Text, or `default` when it was left out.
	pub fn text_or(&self, name: &str, default: &str) -> String {
		match self.get(name) {
			Value::Null => default.to_owned(),
			value => crate::expr::display(value),
		}
	}

	/// A boolean, or `default` when it was left out.
	pub fn bool_or(&self, name: &str, default: bool) -> bool {
		match self.get(name) {
			Value::Null => default,
			Value::Text(text) => text != "false",
			value => value.truthy(),
		}
	}

	/// A required list.
	pub fn list(&self, name: &str) -> Result<&[Value], String> {
		match self.get(name) {
			Value::List(items) => Ok(items),
			Value::Null => Err(format!("`{name}` is required")),
			value => Err(format!("`{name}` must be a list, not {}", value.kind())),
		}
	}

	/// A required list of numbers.
	pub fn numbers(&self, name: &str) -> Result<Vec<f64>, String> {
		self.list(name)?
			.iter()
			.map(|item| {
				item.as_number()
					.ok_or_else(|| format!("`{name}` must hold numbers, not {}", item.kind()))
			})
			.collect()
	}

	/// A list written out as text, or nothing when it was left out.
	pub fn texts(&self, name: &str) -> Result<Vec<String>, String> {
		match self.get(name) {
			Value::Null => Ok(Vec::new()),
			_ => Ok(self.list(name)?.iter().map(crate::expr::display).collect()),
		}
	}

	/// The child tags named `name` that the component reads as data, such as
	/// a chart's `<Series>`.
	pub fn data<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Self> + 'a {
		self.data
			.iter()
			.filter(move |(tag, _)| tag == name)
			.map(|(_, props)| props)
	}
}

/// What a component can reach while it renders: its children, the theme,
/// input variables, and actions.
pub struct Context {
	pub(crate) ui: Arc<Inner>,
	pub(crate) children: Vec<Element>,
	/// The content between the tags as plain text, such as a button's label.
	pub(crate) text: String,
	/// Elements the component may still create, to keep the document within
	/// its node limit.
	pub(crate) nodes_left: usize,
	/// The items the component sits inside, such as an `<Each>`'s row.
	pub(crate) locals: Locals,
}

impl Context {
	/// The rendered content between the component's tags.
	pub fn take_children(&mut self) -> Vec<Element> {
		std::mem::take(&mut self.children)
	}

	/// The content between the component's tags as plain text, without
	/// markup, such as a button's label. Formulas in it are worked out for a
	/// component that takes its content with [`Component::label`], and are
	/// left as they are written for any other.
	pub fn text(&self) -> &str {
		&self.text
	}

	/// The colour roles documents draw with.
	pub fn theme(&self) -> &Theme {
		&self.ui.theme
	}

	/// `classes` with colour roles such as `bg-surface` or `text-muted`
	/// replaced by classes that follow the application's theme and dark
	/// appearance, for a component's own styling.
	pub fn style(&self, classes: &str) -> String {
		self.ui.theme.expand(classes)
	}

	/// The currency the application shows amounts in, when it set one.
	pub fn currency(&self) -> Option<&Currency> {
		self.ui.currency.as_ref()
	}

	/// Which widgets the host draws, for a component that has a fallback.
	pub fn widgets(&self) -> Widgets {
		self.ui.widgets
	}

	/// Claims `count` more elements of the document's node limit, failing
	/// when the document has used them up.
	pub fn reserve(&mut self, count: usize) -> Result<(), String> {
		match self.nodes_left.checked_sub(count) {
			Some(left) => {
				self.nodes_left = left;
				Ok(())
			}
			None => Err(format!(
				"the document is limited to {} elements",
				self.ui.limits.max_nodes
			)),
		}
	}

	/// The input variable a [`PropKind::Variable`] prop names, to read and
	/// write.
	pub fn input(&self, props: &Props, prop: &str) -> Result<Input, String> {
		let name = props.text(prop)?;

		match self.ui.store.get(&name) {
			Some(Variable::Input { .. }) => Ok(Input {
				name,
				store: self.ui.store.clone(),
				max_bytes: self.ui.limits.max_value_bytes,
			}),
			Some(_) => Err(format!(
				"`{name}` cannot be changed; declare an input with <Var name=\"{name}\" \
					 value={{…}} />"
			)),
			None => Err(format!(
				"there is no variable `{name}`; declare it with <Var name=\"{name}\" \
					 value={{…}} />"
			)),
		}
	}

	/// A variable a component keeps for itself, such as whether its list is
	/// open. `name` holds a dot, so no document can name it.
	pub(crate) fn hidden(&self, name: &str) -> Result<Input, String> {
		debug_assert!(name.contains('.'), "a document could name {name}");
		let limit = self.ui.limits.max_variables;

		match self
			.ui
			.store
			.declare_missing(name, Value::Bool(false), limit)
		{
			Declare::Ok => Ok(Input {
				name: name.to_owned(),
				store: self.ui.store.clone(),
				max_bytes: self.ui.limits.max_value_bytes,
			}),
			Declare::Refused(message) => Err(message),
		}
	}

	/// A handler that sends `name` and `value` to the application as an
	/// [`Action`], or `None` when the application takes no actions.
	pub fn action(
		&self,
		name: &str,
		value: Value,
		label: &str,
	) -> Option<impl Fn() + Send + Sync + 'static + use<>> {
		let handler = self.ui.on_action.clone()?;
		let ui = Arc::clone(&self.ui);
		let store = self.ui.store.clone();
		let limits = self.ui.limits;
		let name = name.to_owned();
		let label = label.to_owned();

		Some(move || {
			// The declared actions are the only ones a press can send, whatever
			// drew the control.
			if check_action(&ui, &name, &value).is_err() {
				return;
			}

			handler(&Action {
				name: name.clone(),
				label: label.clone(),
				value: value.clone(),
				inputs: store.inputs(),
				state: store.snapshot(
					limits.formula_fuel,
					limits.max_list,
					limits.max_formula_bytes,
				),
			});
		})
	}

	/// Why the application would refuse action `name` with `value` as it
	/// stands, or `Ok`: an action it does not take, or a value outside what
	/// its [`ActionSpec`](crate::ActionSpec) declares.
	///
	/// # Errors
	///
	/// A message for the document's author.
	pub fn check_action(&self, name: &str, value: &Value) -> Result<(), ActionRefusal> {
		check_action(&self.ui, name, value)
	}

	/// Evaluates `name` as a variable, for components that show one.
	pub fn read(&self, name: &str) -> Option<Value> {
		let mut budget = self.ui.budget();
		let scope = Scoped {
			store: &self.ui.store,
			locals: &self.locals,
		};
		scope.variable(name, &mut budget).ok().flatten()
	}
}

/// Why an action a document names cannot be sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionRefusal {
	/// The application declares its actions, and this is not one of them.
	Unknown(String),
	/// The value is not what the action takes, as before the user has picked
	/// something, so the control waits, disabled.
	Value(String),
}

impl fmt::Display for ActionRefusal {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		let (Self::Unknown(message) | Self::Value(message)) = self;
		formatter.write_str(message)
	}
}

pub(crate) fn check_action(ui: &Inner, name: &str, value: &Value) -> Result<(), ActionRefusal> {
	if ui.actions.is_empty() {
		return Ok(());
	}

	let Some(action) = ui.actions.get(name) else {
		return Err(ActionRefusal::Unknown(unknown_action(ui, name)));
	};

	action.check(value).map_err(ActionRefusal::Value)
}

pub(crate) fn unknown_action(ui: &Inner, name: &str) -> String {
	let known: Vec<String> = ui.actions.keys().cloned().collect();
	format!(
		"there is no action `{name}`; this application takes {}",
		one_of(&known)
	)
}

/// An input variable a component reads and writes, such as the one a
/// stepper changes.
#[derive(Clone)]
pub struct Input {
	name: String,
	store: Store,
	max_bytes: usize,
}

impl Input {
	/// The variable's name.
	pub fn name(&self) -> &str {
		&self.name
	}

	/// The current value; reading it inside a binding follows it.
	pub fn get(&self) -> Value {
		match self.store.get(&self.name) {
			Some(Variable::Input { signal, .. }) => signal.get(),
			_ => Value::Null,
		}
	}

	/// The current value, without following it: for a field's starting
	/// text.
	pub fn current(&self) -> Value {
		leptoskit_reactive::untrack(|| self.get())
	}

	/// Writes a new value, which every formula and chart reading the
	/// variable follows.
	pub fn set(&self, value: Value) {
		if value.weight() <= self.max_bytes {
			let _ = self.store.write(&self.name, value);
		}
	}
}
