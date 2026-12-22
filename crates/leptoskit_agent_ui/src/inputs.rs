//! Components that take input or show one part of their content at a time.

use std::collections::BTreeMap;

use leptoskit_native::Element;
use leptoskit_native::Keyboard;
use leptoskit_native::SelectOption;
use leptoskit_native::components::Button;
use leptoskit_native::components::Checkbox;
use leptoskit_native::components::Select;
use leptoskit_native::components::Text;
use leptoskit_native::components::TextInput;
use leptoskit_native::components::View;
use leptoskit_native::reactive::For;

use crate::Theme;
use crate::builtins::binds;
use crate::builtins::label;
use crate::builtins::labelled;
use crate::builtins::loud;
use crate::builtins::optional_number;
use crate::builtins::quiet;
use crate::builtins::sets;
use crate::builtins::typed;
use crate::dates;
use crate::expr::display;
use crate::format::Format;
use crate::format::symbol_prop;
use crate::registry::Component;
use crate::registry::Content;
use crate::registry::Context;
use crate::registry::Input;
use crate::registry::Prop;
use crate::registry::Props;
use crate::value::Value;
use crate::value::parse_number;

/// The most options a `<Select>` or `<Checklist>` lists.
const MAX_OPTIONS: usize = 200;
/// The most rows an `<EditList>` edits.
const MAX_EDIT_ROWS: usize = 100;

// --- One part at a time -------------------------------------------------------

pub(crate) fn tabs() -> Component {
	Component::new(
		"Tabs",
		doc_str!(
			"Shows one of several views of the same thing, with a button for each. Put a `<Tab>` \
			 inside it for every view."
		),
		|props, cx| {
			let input = cx.input(props, "bind")?;
			let titles = props
				.data("Tab")
				.map(|tab| tab.text("label"))
				.collect::<Result<Vec<_>, _>>()?;

			if titles.is_empty() {
				return Err("needs a <Tab label=\"…\"> for each view".to_owned());
			}

			cx.reserve(titles.len() + 2)?;
			let theme = cx.theme().clone();
			let open = props.get("bind.value").as_number().unwrap_or(0.0).max(0.0) as usize;
			let open = open.min(titles.len() - 1);
			let buttons = titles.into_iter().enumerate().map(|(index, title)| {
				let to = Value::Number(index as f64);
				let button = sets(
					Button(title).class("rounded-lg px-3 py-1.5 text-sm font-medium"),
					&input,
					&to,
				)
				.aria_pressed(index == open);
				let input = input.clone();
				let button = button.on_press(move || input.set(to.clone()));

				if index == open {
					loud(&theme, button)
				} else {
					quiet(&theme, button)
				}
			});

			Ok(View()
				.class("flex-col gap-3 min-w-0")
				.child(
					View()
						.class("flex-row flex-wrap gap-2 min-w-0")
						.children(buttons),
				)
				.child(
					View()
						.class("flex-col gap-3 min-w-0")
						.children(cx.take_children()),
				))
		},
	)
	.prop(Prop::variable(
		"bind",
		doc_str!(
			"A number variable that holds the open tab, counted from 0, when something else reads \
			 or sets it. It keeps its own otherwise."
		),
	))
	.data_child("Tab")
	.children(doc_str!("A `<Tab>` for each view."))
	.example(doc_str!(
		"<Tabs>\n<Tab label=\"This month\">\n\nYou have spent {money(spent)}.\n\n</Tab>\n<Tab \
		 label=\"This year\">\n\nYou have spent {money(year)}.\n\n</Tab>\n</Tabs>"
	))
	.content(Content::Pane)
	.declares(0.0)
}

pub(crate) fn tab() -> Component {
	Component::new(
		"Tab",
		doc_str!("One view inside `<Tabs>`."),
		|_props, _cx| Err("belongs inside <Tabs>".to_owned()),
	)
	.prop(Prop::text("label", doc_str!("What its button says.")).required())
	.children(doc_str!("What the view shows."))
}

pub(crate) fn details() -> Component {
	Component::new(
		"Details",
		doc_str!(
			"Content the user opens when they want it, such as how a figure was worked out, so the \
			 answer stays short."
		),
		|props, cx| {
			let input = cx.input(props, "bind")?;
			let title = props.text("title")?;
			let open = props.get("bind.value").truthy();
			let theme = cx.theme().clone();
			let to = Value::Bool(!open);
			let mark = if open { "▾" } else { "▸" };
			let header = sets(
				Button(format!("{mark} {title}"))
					.class("self-start rounded-lg px-3 py-1.5 text-sm font-medium"),
				&input,
				&to,
			)
			.aria_label(title)
			.aria_expanded(open)
			.on_press(move || input.set(to.clone()));

			Ok(View()
				.class("flex-col gap-2 min-w-0")
				.child(quiet(&theme, header))
				.children(open.then(|| {
					View()
						.class("flex-col gap-3 min-w-0")
						.children(cx.take_children())
				})))
		},
	)
	.prop(Prop::text("title", doc_str!("What opening it shows.")).required())
	.prop(
		Prop::bool(
			"open",
			doc_str!("Whether it starts open: write `open` alone."),
		)
		.default(doc_str!("false")),
	)
	.prop(Prop::variable(
		"bind",
		doc_str!(
			"A true-or-false variable that holds whether it is open, when something else reads or \
			 sets it. It keeps its own otherwise."
		),
	))
	.children(doc_str!("What it shows when open."))
	.example(doc_str!(
		"<Details title=\"How this is worked out\">\n\nIncome less bills, divided by the days \
		 left.\n\n</Details>"
	))
	.content(Content::Open)
	.declares(false)
}

// --- Inputs -------------------------------------------------------------------

pub(crate) fn date_field() -> Component {
	Component::new(
		"DateField",
		doc_str!(
			"Picks a day into a variable, as text such as `2027-03-09`. It writes only days the \
			 calendar has."
		),
		|props, cx| {
			let input = cx.input(props, "bind")?;
			let bounds = ["min", "max"].map(|name| props.text_or(name, ""));

			for (name, bound) in ["min", "max"].iter().zip(&bounds) {
				if !bound.is_empty() && !dates::is_day(bound) {
					return Err(format!("`{name}` must be a day, such as 2027-03-09"));
				}
			}

			let [min, max] = bounds.clone();
			let theme = cx.theme().clone();
			let mut field = binds(
				quiet(
					&theme,
					TextInput()
						.keyboard(Keyboard::Date)
						.class("rounded-lg px-3 py-2 min-w-0"),
				),
				&input,
				"date",
			);

			for (name, bound) in ["agent-min", "agent-max"].into_iter().zip(bounds) {
				if !bound.is_empty() {
					field = field.data(name, bound);
				}
			}

			let field = field
				.value(display(&input.current()))
				.on_change(move |text| {
					let text = text.trim();
					// Days written this way sort as text.
					let fits = (min.is_empty() || text >= min.as_str())
						&& (max.is_empty() || text <= max.as_str());

					if text.is_empty() {
						input.set(Value::Null);
					} else if dates::is_day(text) && fits {
						input.set(Value::Text(text.to_owned()));
					}
				});
			labelled(&theme, props, field, None)
		},
	)
	.prop(
		Prop::variable("bind", doc_str!("The variable it writes."))
			.required()
			.unfollowed(),
	)
	.prop(Prop::text("label", doc_str!("What to pick.")))
	.prop(Prop::text(
		"min",
		doc_str!("The earliest day, such as `2027-01-01`."),
	))
	.prop(Prop::text("max", doc_str!("The latest day.")))
	.example(doc_str!(
		"<DateField bind=\"payday\" label=\"Next payday\" min={today} />"
	))
}

/// The options a component offers: each value, and what it says.
fn options(props: &Props) -> Result<Vec<(Value, String)>, String> {
	let options = props.list("options")?;
	let labels = props.texts("labels")?;

	if options.len() > MAX_OPTIONS {
		return Err(format!("lists at most {MAX_OPTIONS} options"));
	}

	let mut out: Vec<(Value, String)> = Vec::with_capacity(options.len());

	for (index, option) in options.iter().enumerate() {
		if out.iter().any(|(value, _)| value == option) {
			return Err(format!("lists {} twice", display(option)));
		}

		let text = labels
			.get(index)
			.cloned()
			.unwrap_or_else(|| display(option));
		out.push((option.clone(), text));
	}

	Ok(out)
}

pub(crate) fn select() -> Component {
	Component::new(
		"Select",
		doc_str!(
			"Picks one of many options into a variable, such as an account or a category; use \
			 `<Choice>` when there are four or fewer."
		),
		|props, cx| {
			let input = cx.input(props, "bind")?;
			let options = options(props)?;
			let current = props.get("bind.value").clone();
			let theme = cx.theme().clone();
			let placeholder = props.text_or("placeholder", "Choose…");
			cx.reserve(options.len() + 4)?;

			let control = if cx.ui.pickers {
				picker(&theme, input, options, &current, &placeholder)
			} else {
				let open = cx.hidden(&format!("{}.open", input.name()))?;
				dropdown(&theme, (input, open), options, &current, &placeholder)
			};
			let control = if props.has("label") {
				control.aria_label(props.text("label")?)
			} else {
				control
			};

			if !props.has("label") {
				return Ok(control);
			}

			Ok(View()
				.class("flex-col gap-1 min-w-0")
				.child(label(&theme, props.text("label")?))
				.child(control))
		},
	)
	.prop(Prop::variable("bind", doc_str!("The variable it sets.")).required())
	.prop(Prop::list("options", doc_str!("The values to choose between.")).required())
	.prop(Prop::list(
		"labels",
		doc_str!("What each option says, in the same order; the values when left out."),
	))
	.prop(Prop::text("label", doc_str!("What is being chosen.")))
	.prop(
		Prop::text("placeholder", doc_str!("Shown before anything is chosen."))
			.default(doc_str!("Choose…")),
	)
	.example(doc_str!(
		"<Select bind=\"from\" options={pluck(accounts, \"id\")} labels={pluck(accounts, \
		 \"name\")} label=\"From\" />"
	))
}

/// The platform's own picker. Options travel as JSON, so a number stays a
/// number.
fn picker(
	theme: &Theme,
	input: Input,
	options: Vec<(Value, String)>,
	current: &Value,
	placeholder: &str,
) -> Element {
	let chosen = options.iter().any(|(value, _)| value == current);
	let mut items = Vec::with_capacity(options.len() + 1);

	if !chosen {
		items.push(SelectOption::new("", placeholder).disabled(true));
	}

	items.extend(
		options
			.iter()
			.map(|(value, text)| SelectOption::new(value.to_json(), text)),
	);
	binds(
		quiet(
			theme,
			Select().class("w-full h-10 rounded-lg px-3 py-2.5 min-w-0"),
		),
		&input,
		"json",
	)
	.options(items)
	.value(if chosen {
		current.to_json()
	} else {
		String::new()
	})
	.on_change(move |picked| {
		if let Some((value, _)) = options.iter().find(|(value, _)| value.to_json() == picked) {
			input.set(value.clone());
		}
	})
}

/// A list that opens under a button, from the widgets every host draws, and
/// closes when the user picks. `open` holds whether it is open.
fn dropdown(
	theme: &Theme,
	(input, open): (Input, Input),
	options: Vec<(Value, String)>,
	current: &Value,
	placeholder: &str,
) -> Element {
	let shown = options
		.iter()
		.find(|(value, _)| value == current)
		.map_or_else(|| placeholder.to_owned(), |(_, text)| text.clone());
	let follow = open.clone();
	let theme = theme.clone();
	let current = current.clone();

	For(
		move || vec![follow.get().truthy()],
		|_| (),
		move |opened| {
			let toggle = open.clone();
			let mark = if opened { "▴" } else { "▾" };
			let header = quiet(
				&theme,
				Button(format!("{shown}  {mark}")).class("rounded-lg px-3 py-2 min-w-0"),
			)
			.aria_label(shown.clone())
			.aria_expanded(opened)
			.on_press(move || toggle.set(Value::Bool(!opened)));
			let list = opened.then(|| {
				View()
					.class("flex-col gap-1 min-w-0")
					.children(options.iter().map(|(value, text)| {
						let selected = *value == current;
						let button = sets(
							Button(text.clone()).class("rounded-lg px-3 py-2 min-w-0"),
							&input,
							value,
						)
						.aria_pressed(selected);
						let input = input.clone();
						let value = value.clone();
						let close = open.clone();
						let button = button.on_press(move || {
							close.set(Value::Bool(false));
							input.set(value.clone());
						});

						if selected {
							loud(&theme, button)
						} else {
							quiet(&theme, button)
						}
					}))
			});
			View()
				.class("flex-col gap-1 min-w-0")
				.child(header)
				.children(list)
		},
	)
	.class("min-w-0")
}

/// `list` with `value` in it, or out of it when it was there.
fn toggled(list: &Value, value: &Value) -> Value {
	let mut items = match list {
		Value::List(items) => items.clone(),
		_ => Vec::new(),
	};

	match items.iter().position(|item| item == value) {
		Some(index) => {
			items.remove(index);
		}
		None => items.push(value.clone()),
	}

	Value::List(items)
}

pub(crate) fn checklist() -> Component {
	Component::new(
		"Checklist",
		doc_str!(
			"Picks any number of options into a list variable, such as which categories to \
			 include. Start the variable at `{[]}`, or at the options that start ticked."
		),
		|props, cx| {
			let input = cx.input(props, "bind")?;
			let options = options(props)?;
			let current = props.get("bind.value").clone();
			let theme = cx.theme().clone();
			let controls = cx.widgets().controls();
			cx.reserve(options.len() * 3 + 2)?;
			let mut list = View().class("flex-col gap-1 min-w-0");

			if props.has("label") {
				list = list.child(label(&theme, props.text("label")?));
			}

			Ok(list.children(options.into_iter().map(|(value, text)| {
				let on = matches!(&current, Value::List(items) if items.contains(&value));
				let to = toggled(&current, &value);
				let input = input.clone();

				if !controls {
					let mark = if on { "☑" } else { "☐" };
					return quiet(
						&theme,
						sets(Button(format!("{mark} {text}")), &input, &to)
							.class("rounded-lg px-3 py-2"),
					)
					.on_press(move || input.set(toggled(&input.get(), &value)));
				}

				View()
					.class("flex-row gap-3 items-center min-h-8 min-w-0")
					.child(
						sets(Checkbox(on), &input, &to)
							.aria_label(text.clone())
							.on_toggle(move |_| input.set(toggled(&input.get(), &value))),
					)
					.child(Text(text).class("flex-1 min-w-0").aria_hidden(true))
			})))
		},
	)
	.prop(Prop::variable("bind", doc_str!("The list variable it changes.")).required())
	.prop(Prop::list("options", doc_str!("The values to choose between.")).required())
	.prop(Prop::list(
		"labels",
		doc_str!("What each option says, in the same order; the values when left out."),
	))
	.prop(Prop::text("label", doc_str!("What is being chosen.")))
	.example(doc_str!(
		"<Checklist bind=\"included\" options={[\"rent\", \"food\", \"travel\"]} labels={[\"Rent\", \
		 \"Food\", \"Travel\"]} label=\"Include\" />"
	))
}

/// One row an `<EditList>` edits.
struct EditRow {
	key: String,
	title: String,
	caption: Option<String>,
	/// The number the row starts with, before the user changes it.
	starts: f64,
}

fn edit_rows(props: &Props) -> Result<Vec<EditRow>, String> {
	let items = props.list("items")?;
	let key = props.text_or("key", "id");
	let title = props.text_or("title", "name");
	let value = props.text("value")?;
	let caption = props.text_or("caption", "");

	if items.len() > MAX_EDIT_ROWS {
		return Err(format!("edits at most {MAX_EDIT_ROWS} rows"));
	}

	let mut rows: Vec<EditRow> = Vec::with_capacity(items.len());

	for item in items {
		let Value::Record(fields) = item else {
			return Err("`items` must hold records".to_owned());
		};
		let text = |name: &str| fields.get(name).map(display).unwrap_or_default();
		let row = EditRow {
			key: text(&key),
			title: text(&title),
			caption: (!caption.is_empty()).then(|| text(&caption)),
			starts: fields.get(&value).and_then(Value::as_number).unwrap_or(0.0),
		};

		if row.key.is_empty() {
			return Err(format!("every item needs a `{key}`"));
		}

		if rows.iter().any(|other| other.key == row.key) {
			return Err(format!("two items share the `{key}` {:?}", row.key));
		}

		rows.push(row);
	}

	Ok(rows)
}

/// `edits` with `key` set to `value`, or without it when that is what the row
/// started with.
fn edited(edits: &Value, key: &str, value: f64, starts: f64) -> Value {
	let mut fields = match edits {
		Value::Record(fields) => fields.clone(),
		_ => BTreeMap::new(),
	};

	if (value - starts).abs() < 1e-9 {
		fields.remove(key);
	} else {
		fields.insert(key.to_owned(), Value::Number(value));
	}

	Value::Record(fields)
}

pub(crate) fn edit_list() -> Component {
	Component::new(
		"EditList",
		doc_str!(
			"A list where the user types a new number beside each name, such as every budget for \
			 the month. The variable in `bind` holds only what they changed, as a record from \
			 each item's `key` to its number; start it at `{{}}` and send it with a `<Button>`."
		),
		render_edit_list,
	)
	.prop(Prop::list("items", doc_str!("A list of records.")).required())
	.prop(
		Prop::variable("bind", doc_str!("The record variable it changes."))
			.required()
			.unfollowed(),
	)
	.prop(Prop::text("value", doc_str!("The field that holds each number.")).required())
	.prop(
		Prop::text("key", doc_str!("The field that identifies each item.")).default(doc_str!("id")),
	)
	.prop(
		Prop::text("title", doc_str!("The field that names each item.")).default(doc_str!("name")),
	)
	.prop(Prop::text(
		"caption",
		doc_str!("A field to show under each name."),
	))
	.prop(Prop::number("min", doc_str!("The lowest number.")))
	.prop(Prop::number("max", doc_str!("The highest number.")))
	.prop(
		Prop::text(
			"format",
			doc_str!("`number`, or `money` to show the currency symbol beside each field."),
		)
		.default(doc_str!("number"))
		.one_of(["number", "money"]),
	)
	.prop(symbol_prop())
	.example(doc_str!(
		"<EditList items={budgets} value=\"planned\" bind=\"changes\" format=\"money\" min={0} />"
	))
}

fn render_edit_list(props: &Props, cx: &mut Context) -> Result<Element, String> {
	let input = cx.input(props, "bind")?;
	let rows = edit_rows(props)?;
	let min = optional_number(props, "min")?;
	let max = optional_number(props, "max")?;
	let theme = cx.theme().clone();
	let symbol = match Format::of(props, cx) {
		Format::Money(currency) => Some(currency.symbol().to_owned()),
		Format::Number | Format::Percent => None,
	};
	cx.reserve(rows.len() * 6)?;
	let edits = input.current();

	let rows = rows.into_iter().map(|row| {
		let EditRow {
			key,
			title,
			caption,
			starts,
		} = row;
		let now = match &edits {
			Value::Record(fields) => fields.get(&key).and_then(Value::as_number),
			_ => None,
		};
		let mut words = View()
			.class("flex-col flex-1 min-w-0")
			.child(Text(title.clone()).class("min-w-0"));

		if let Some(caption) = caption {
			words = words.child(label(&theme, caption));
		}

		let mut field = binds(
			quiet(
				&theme,
				TextInput()
					.keyboard(Keyboard::Decimal)
					.class("w-28 rounded-lg px-3 py-2 text-end"),
			),
			&input,
			"number",
		)
		.data("agent-key", key.clone())
		.data("agent-starts", typed(starts))
		.aria_label(title);

		for (name, bound) in [("agent-min", min), ("agent-max", max)] {
			if let Some(bound) = bound {
				field = field.data(name, typed(bound));
			}
		}

		let input = input.clone();
		let field = field
			.value(typed(now.unwrap_or(starts)))
			.on_change(move |text| {
				let number = if text.trim().is_empty() {
					Some(0.0)
				} else {
					parse_number(text)
				};
				let Some(number) = number else {
					return;
				};
				let number = min.map_or(number, |min| number.max(min));
				let number = max.map_or(number, |max| number.min(max));
				input.set(edited(&input.current(), &key, number, starts));
			});

		View()
			.class("flex-row gap-2 items-center min-w-0")
			.child(words)
			.children(
				symbol
					.as_ref()
					.map(|symbol| label(&theme, symbol.clone()).aria_hidden(true)),
			)
			.child(field)
	});

	Ok(View().class("flex-col gap-2 min-w-0").children(rows))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn ticking_adds_and_unticking_removes() {
		let food = Value::from("food");
		let ticked = toggled(&Value::Null, &food);
		assert_eq!(ticked, Value::List(vec![food.clone()]));
		assert_eq!(toggled(&ticked, &food), Value::List(Vec::new()));
	}

	#[test]
	fn keeps_only_what_changed() {
		let changed = edited(&Value::Null, "rent", 900.0, 800.0);
		assert_eq!(changed.to_json(), r#"{"rent":900}"#);
		assert_eq!(edited(&changed, "rent", 800.0, 800.0).to_json(), "{}");
		assert_eq!(
			edited(&changed, "food", 0.0, 50.0).to_json(),
			r#"{"food":0,"rent":900}"#
		);
	}
}
