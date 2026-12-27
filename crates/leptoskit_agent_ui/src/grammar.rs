//! What a renderer can show, in forms a machine reads: a short text a device
//! sends its server, and the whole grammar as data.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::fmt;
use std::str::FromStr;

use crate::Inner;
use crate::expr::FUNCTIONS;
#[cfg(feature = "reference")]
use crate::registry::Prop;
#[cfg(feature = "reference")]
use crate::value::Value;

/// The version of the document syntax itself, which goes up when documents
/// can say something an older renderer cannot parse. 2 added records in
/// formulas, `{from: account}`.
const SYNTAX: u32 = 2;

/// The longest text [`Capabilities`] reads, in bytes.
const MAX_ENCODED: usize = 32 * 1024;

/// A prop's name and the values it takes, when it takes only some.
type PropChoices = BTreeMap<String, BTreeSet<String>>;

/// What a renderer can show, so the server that writes for it uses nothing
/// else.
///
/// An installed app keeps the components it was built with while the server
/// moves on. Send this text with the user's question, and compose with a
/// renderer [`narrowed`](crate::AgentUi::narrowed) to it: the reference
/// teaches the agent only what that device draws, and
/// [`inspect`](crate::AgentUi::inspect) catches the rest.
///
/// ```
/// use leptoskit_agent_ui::AgentUi;
/// use leptoskit_agent_ui::Capabilities;
///
/// // On the device, an older app without heatmaps:
/// let sent = AgentUi::new()
/// 	.without("Heatmap")
/// 	.capabilities()
/// 	.to_string();
///
/// // On the server:
/// let client: Capabilities = sent.parse()?;
/// let ui = AgentUi::new().narrowed(&client);
/// assert_eq!(ui.check("<Heatmap values={[1]} />").len(), 1);
/// # Ok::<(), String>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capabilities {
	syntax: u32,
	components: BTreeMap<String, PropChoices>,
	functions: BTreeSet<String>,
	actions: BTreeSet<String>,
}

impl Capabilities {
	pub(crate) fn of(ui: &Inner) -> Self {
		let components = ui
			.components
			.iter()
			.map(|(name, component)| {
				let props = component
					.props
					.iter()
					.map(|prop| (prop.name.clone(), prop.choices.iter().cloned().collect()))
					.collect();
				(name.clone(), props)
			})
			.collect();
		let functions = FUNCTIONS
			.iter()
			.map(|function| function.name.to_owned())
			.filter(|name| {
				ui.functions
					.as_ref()
					.is_none_or(|functions| functions.contains(name))
			})
			.collect();

		Self {
			syntax: SYNTAX,
			components,
			functions,
			actions: ui.actions.keys().cloned().collect(),
		}
	}

	/// Whether the renderer has the component `name`.
	pub fn component(&self, name: &str) -> bool {
		self.components.contains_key(name)
	}

	/// Whether the renderer takes the action `name`. One that declares no
	/// actions takes any.
	pub fn action(&self, name: &str) -> bool {
		self.actions.is_empty() || self.actions.contains(name)
	}

	/// Removes from `ui` whatever this renderer does not have.
	pub(crate) fn narrow(&self, ui: &mut Inner) {
		ui.components.retain(|name, component| {
			let Some(known) = self.components.get(name) else {
				return false;
			};
			component
				.props
				.retain(|prop| known.contains_key(&prop.name));

			for prop in &mut component.props {
				let choices = &known[&prop.name];

				if !choices.is_empty() {
					prop.choices.retain(|choice| choices.contains(choice));
				}
			}

			true
		});
		let kept = ui.functions.take();
		ui.functions = Some(
			self.functions
				.iter()
				.filter(|name| kept.as_ref().is_none_or(|kept| kept.contains(*name)))
				.cloned()
				.collect(),
		);

		if !self.actions.is_empty() {
			ui.actions.retain(|name, _| self.actions.contains(name));
		}
	}
}

/// Whether `name` can travel in the encoded text.
fn plain(name: &str) -> bool {
	!name.is_empty()
		&& name.len() <= 64
		&& name
			.chars()
			.all(|character| character.is_ascii_alphanumeric() || "_-".contains(character))
}

impl fmt::Display for Capabilities {
	/// `2;Badge(text,tone:accent|muted),Card(title);avg,sum;move_money`
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(formatter, "{};", self.syntax)?;
		let names = |names: &BTreeSet<String>, separator: &str| {
			names
				.iter()
				.filter(|name| plain(name))
				.cloned()
				.collect::<Vec<_>>()
				.join(separator)
		};
		let components: Vec<String> = self
			.components
			.iter()
			.filter(|(name, _)| plain(name))
			.map(|(name, props)| {
				let props: Vec<String> = props
					.iter()
					.filter(|(name, _)| plain(name))
					.map(|(name, choices)| {
						let choices = names(choices, "|");

						if choices.is_empty() {
							name.clone()
						} else {
							format!("{name}:{choices}")
						}
					})
					.collect();
				format!("{name}({})", props.join(","))
			})
			.collect();
		write!(
			formatter,
			"{};{};{}",
			components.join(","),
			names(&self.functions, ","),
			names(&self.actions, ",")
		)
	}
}

impl FromStr for Capabilities {
	type Err = String;

	fn from_str(text: &str) -> Result<Self, String> {
		if text.len() > MAX_ENCODED {
			return Err("the capabilities are too long".to_owned());
		}

		let mut parts = text.split(';');
		let mut part = || parts.next().ok_or("the capabilities are cut short");
		let syntax = part()?
			.parse()
			.map_err(|_| "the capabilities do not start with a version".to_owned())?;
		let components = part()?;
		let functions = part()?;
		let actions = part()?;
		let name = |text: &str| {
			plain(text)
				.then(|| text.to_owned())
				.ok_or_else(|| format!("{text:?} is not a name"))
		};
		let list = |text: &str, separator: char| {
			text.split(separator)
				.filter(|part| !part.is_empty())
				.map(name)
				.collect::<Result<BTreeSet<_>, _>>()
		};

		let mut known = BTreeMap::new();

		for component in components.split_terminator(')') {
			let (tag, props) = component
				.trim_start_matches(',')
				.split_once('(')
				.ok_or("a component has no props list")?;
			let mut read = PropChoices::new();

			for prop in props.split(',').filter(|prop| !prop.is_empty()) {
				let (prop, choices) = prop.split_once(':').unwrap_or((prop, ""));
				read.insert(name(prop)?, list(choices, '|')?);
			}

			known.insert(name(tag)?, read);
		}

		Ok(Self {
			syntax,
			components: known,
			functions: list(functions, ',')?,
			actions: list(actions, ',')?,
		})
	}
}

#[cfg(feature = "reference")]
fn record<const N: usize>(fields: [(&str, Value); N]) -> Value {
	Value::Record(
		fields
			.into_iter()
			.filter(|(_, value)| *value != Value::Null)
			.map(|(name, value)| (name.to_owned(), value))
			.collect(),
	)
}

#[cfg(feature = "reference")]
fn text(text: &str) -> Value {
	Value::Text(text.to_owned())
}

#[cfg(feature = "reference")]
fn describe_prop(prop: &Prop) -> Value {
	let (min, max) = prop.range.map_or((Value::Null, Value::Null), |(min, max)| {
		(Value::Number(min), Value::Number(max))
	});
	let flag = |on: bool| if on { Value::Bool(true) } else { Value::Null };
	record([
		("name", text(&prop.name)),
		("kind", text(prop.kind.label())),
		("summary", text(&prop.summary)),
		("required", flag(prop.required)),
		("default", prop.default.as_deref().map_or(Value::Null, text)),
		(
			"oneOf",
			if prop.choices.is_empty() {
				Value::Null
			} else {
				Value::List(prop.choices.iter().map(|choice| text(choice)).collect())
			},
		),
		("min", min),
		("max", max),
		("whole", flag(prop.whole)),
		(
			"maxChars",
			prop.max_chars
				.map_or(Value::Null, |count| Value::Number(count as f64)),
		),
	])
}

/// The grammar as data.
#[cfg(feature = "reference")]
pub(crate) fn describe(ui: &Inner) -> Value {
	let props = |props: &[Prop]| Value::List(props.iter().map(describe_prop).collect());
	let components = ui
		.components
		.values()
		.map(|component| {
			record([
				("name", text(&component.name)),
				("summary", text(&component.summary)),
				("props", props(&component.props)),
				(
					"content",
					component.children.as_deref().map_or(Value::Null, text),
				),
				(
					"example",
					component.example.as_deref().map_or(Value::Null, text),
				),
			])
		})
		.collect();
	let functions = FUNCTIONS
		.iter()
		.filter(|function| {
			ui.functions
				.as_ref()
				.is_none_or(|functions| functions.contains(function.name))
		})
		.map(|function| {
			record([
				("name", text(function.name)),
				("signature", text(function.signature)),
				("summary", text(function.summary)),
			])
		})
		.collect();
	let actions = ui
		.actions
		.values()
		.map(|action| {
			record([
				("name", text(action.name())),
				("summary", text(action.summary())),
				("fields", props(action.fields())),
				("value", action.single().map_or(Value::Null, describe_prop)),
			])
		})
		.collect();
	let data = ui.store.data_names();
	let roles = ui.theme.roles().map(|(role, _)| text(role)).collect();
	let limit = |count: usize| Value::Number(count as f64);

	record([
		("syntax", Value::Number(f64::from(SYNTAX))),
		("components", Value::List(components)),
		("functions", Value::List(functions)),
		("actions", Value::List(actions)),
		("data", Value::List(sorted(data))),
		("colours", Value::List(roles)),
		(
			"limits",
			record([
				("bytes", limit(ui.limits.max_source_bytes)),
				("elements", limit(ui.limits.max_nodes)),
				("depth", limit(ui.limits.max_depth)),
				("variables", limit(ui.limits.max_variables)),
				("listItems", limit(ui.limits.max_list)),
				("chartPoints", limit(ui.limits.max_chart_points)),
			]),
		),
	])
}

#[cfg(feature = "reference")]
fn sorted(mut names: Vec<String>) -> Vec<Value> {
	names.sort();
	names.into_iter().map(Value::Text).collect()
}
