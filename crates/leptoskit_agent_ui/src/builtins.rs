//! The components every document can use.
//!
//! Colours are theme roles, so every component follows the application's
//! theme and dark appearance. Controls are native where the host draws them
//! ([`Widgets::All`](crate::Widgets::All)) and built from buttons where it
//! does not, so a document never stops a host with an unsupported widget.

use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

use leptoskit_native::Element;
use leptoskit_native::Keyboard;
use leptoskit_native::RadioGroup;
use leptoskit_native::SliderState;
use leptoskit_native::components::ActivityIndicator;
use leptoskit_native::components::Button;
use leptoskit_native::components::Checkbox;
use leptoskit_native::components::Pressable;
use leptoskit_native::components::Radio;
use leptoskit_native::components::Slider;
use leptoskit_native::components::Switch;
use leptoskit_native::components::Text;
use leptoskit_native::components::TextInput;
use leptoskit_native::components::View;
use leptoskit_yoga::Dimension;

use crate::Theme;
use crate::chart;
use crate::dates;
use crate::expr::display;
use crate::figures;
use crate::format::Format;
use crate::format::currency;
use crate::format::format_prop;
use crate::format::symbol_prop;
use crate::inputs;
use crate::registry::ActionRefusal;
use crate::registry::Component;
use crate::registry::Content;
use crate::registry::Context;
use crate::registry::Input;
use crate::registry::Prop;
use crate::registry::Props;
use crate::value::Value;
use crate::value::parse_number;

/// The most rows a `<DataTable>` shows.
const MAX_TABLE_ROWS: usize = 200;
/// The most tap targets on a slider built from buttons.
const MAX_TRACK_STOPS: usize = 11;

pub(crate) fn all() -> Vec<Component> {
	vec![
		view(),
		text(),
		stack(),
		row(),
		card(),
		callout(),
		divider(),
		show(),
		figures::each(),
		inputs::tabs(),
		inputs::tab(),
		inputs::details(),
		var(),
		let_(),
		stat(),
		progress(),
		spinner(),
		figures::badge(),
		figures::item(),
		figures::sparkline(),
		figures::gauge(),
		figures::heatmap(),
		chart::chart().inert(),
		chart::series().inert(),
		data_table(),
		button(),
		pressable(),
		slider(),
		stepper(),
		number_field(),
		text_field(),
		inputs::date_field(),
		choice(),
		inputs::select(),
		inputs::checklist(),
		toggle(),
		inputs::edit_list(),
	]
}

// --- Shared pieces ----------------------------------------------------------

/// The colour role for a tone a document names.
pub(crate) fn tone(tone: &str) -> &'static str {
	match tone {
		"positive" | "tip" => "positive",
		"negative" | "danger" => "negative",
		"warning" => "warning",
		_ => "accent",
	}
}

fn gap(props: &Props, default: f64) -> Result<&'static str, String> {
	Ok(match props.number_or("gap", default)?.round() as i64 {
		i64::MIN..=0 => "gap-0",
		1 => "gap-1",
		2 => "gap-2",
		3 => "gap-3",
		4 => "gap-4",
		5 => "gap-5",
		6 | 7 => "gap-6",
		_ => "gap-8",
	})
}

/// A quiet line of text: a label, caption, or note.
pub(crate) fn label(theme: &Theme, text: String) -> Element {
	Text(text)
		.class("text-sm")
		.class(theme.class("text", "muted"))
}

/// A secondary control's background: steppers, fields, unselected options.
pub(crate) fn quiet(theme: &Theme, element: Element) -> Element {
	element.class(theme.class("bg", "surface"))
}

/// A primary or selected control: accent background, on-accent text.
pub(crate) fn loud(theme: &Theme, element: Element) -> Element {
	element
		.class(theme.class("bg", "accent"))
		.class(theme.class("text", "on-accent"))
}

/// `field` set in from the sides of its box, which is `quiet` and rounded.
///
/// Native hosts draw a text field's words against its own edges, so the space
/// at the sides belongs to the box around the field. `field` keeps the space
/// above and below, which leaves the whole height of the box to tap.
pub(crate) fn boxed_field(theme: &Theme, field: Element) -> Element {
	quiet(theme, View().class("rounded-lg px-3 min-w-0 border"))
		// On a card the box has the colour of what is behind it.
		.class(theme.class("border", "line"))
		.child(field.class("w-full min-w-0 border-0 bg-[#00000000] py-2"))
}

pub(crate) fn round_step(value: f64) -> f64 {
	(value * 1_000_000.0).round() / 1_000_000.0
}

/// A number as a field holds it: exact, without separators.
pub(crate) fn typed(value: f64) -> String {
	round_step(value).to_string()
}

pub(crate) fn optional_number(props: &Props, name: &str) -> Result<Option<f64>, String> {
	if props.has(name) {
		props.number(name).map(Some)
	} else {
		Ok(None)
	}
}

// --- Building blocks --------------------------------------------------------

fn view() -> Component {
	Component::new(
		"View",
		crate::doc_str!(
			"A box for layouts the other components do not cover. Style it with `class`: flex \
			 direction, gaps, padding, sizes, rounded corners, borders, and colour roles. It lays \
			 its content out in a column unless `class` says `flex-row`."
		),
		|_props, cx| Ok(View().class("min-w-0").children(cx.take_children())),
	)
	.children(crate::doc_str!(
		"Anything: text, figures, inputs, and other views."
	))
	.example(crate::doc_str!(
		"<View class=\"flex-row items-center gap-3 rounded-xl p-4 bg-surface\">\n  <Text \
		 class=\"flex-1 font-semibold\">Rent</Text>\n  <Text \
		 class=\"text-muted\">{money(rent)}</Text>\n</View>"
	))
	.inert()
}

fn text() -> Component {
	Component::new(
		"Text",
		crate::doc_str!(
			"Text styled with `class`, such as `text-xs text-muted` or `text-3xl font-bold \
			 text-positive`. Formulas inside it follow their variables."
		),
		|_props, cx| Ok(View().class("min-w-0").children(cx.take_children())),
	)
	.children(crate::doc_str!("The text, with Markdown and `{formulas}`."))
	.example(crate::doc_str!(
		"<Text class=\"text-3xl font-bold\">{money(left)}</Text>"
	))
	.inert()
}

fn stack() -> Component {
	Component::new(
		"Stack",
		crate::doc_str!("Content in a column."),
		|props, cx| {
			Ok(View()
				.class("flex-col min-w-0")
				.class(gap(props, 3.0)?)
				.children(cx.take_children()))
		},
	)
	.prop(
		Prop::number("gap", crate::doc_str!("Space between items, from 0 to 8."))
			.default(crate::doc_str!("3")),
	)
	.children(crate::doc_str!("The items, top to bottom."))
	.inert()
}

fn row() -> Component {
	Component::new(
		"Row",
		crate::doc_str!(
			"Content side by side, wrapping onto more lines on narrow screens. For columns under \
			 headings use `DataTable`."
		),
		|props, cx| {
			let wrap = props.bool_or("wrap", true);
			let equal = props.bool_or("equal", false);
			// Boxes of one width look like one row only at one height.
			let usual = if equal { "stretch" } else { "center" };
			let align = match props.text_or("align", usual).as_str() {
				"start" => "items-start",
				"end" => "items-end",
				"stretch" => "items-stretch",
				_ => "items-center",
			};
			let justify = match props.text_or("justify", "start").as_str() {
				"center" => "justify-center",
				"end" => "justify-end",
				"between" => "justify-between",
				_ => "justify-start",
			};
			let child_class = if wrap {
				"grow shrink basis-40 min-w-0"
			} else {
				"flex-1 min-w-0"
			};

			let children = cx.take_children().into_iter().map(|child| {
				if equal {
					child.class(child_class)
				} else {
					child
				}
			});

			Ok(View()
				.class("flex-row min-w-0")
				.class(if wrap { "flex-wrap" } else { "flex-nowrap" })
				.class(align)
				.class(justify)
				.class(gap(props, 3.0)?)
				.children(children))
		},
	)
	.prop(
		Prop::number("gap", crate::doc_str!("Space between items, from 0 to 8."))
			.default(crate::doc_str!("3")),
	)
	.prop(
		Prop::bool(
			"equal",
			crate::doc_str!("Gives every item the same size, as for a row of stats."),
		)
		.default(crate::doc_str!("false")),
	)
	.prop(
		Prop::bool(
			"wrap",
			crate::doc_str!("Wraps items onto more lines when they do not fit."),
		)
		.default(crate::doc_str!("true")),
	)
	.prop(
		Prop::text(
			"align",
			crate::doc_str!("Cross-axis alignment: `start`, `center`, `end`, or `stretch`."),
		)
		.one_of(["start", "center", "end", "stretch"])
		.default(crate::doc_str!("center")),
	)
	.prop(
		Prop::text(
			"justify",
			crate::doc_str!("Spacing along the row: `start`, `center`, `end`, or `between`."),
		)
		.one_of(["start", "center", "end", "between"])
		.default(crate::doc_str!("start")),
	)
	.children(crate::doc_str!("The items, left to right."))
	.inert()
}

fn card() -> Component {
	Component::new(
		"Card",
		crate::doc_str!("A panel that groups related content."),
		|props, cx| {
			let theme = cx.theme().clone();
			let mut card = View().class("flex-col gap-2 rounded-xl p-4 min-w-0");
			card = quiet(&theme, card);

			if props.has("title") {
				card = card.child(Text(props.text("title")?).class("text-base font-semibold"));
			}
			if props.has("subtitle") {
				card = card.child(label(&theme, props.text("subtitle")?));
			}

			Ok(card.children(cx.take_children()))
		},
	)
	.prop(Prop::text(
		"title",
		crate::doc_str!("A heading for the card."),
	))
	.prop(Prop::text(
		"subtitle",
		crate::doc_str!("A quieter line under the title."),
	))
	.children(crate::doc_str!("The card's content."))
	.example(crate::doc_str!(
		"<Card title=\"This month\">\n\nYou are on track.\n\n</Card>"
	))
	.inert()
}

fn callout() -> Component {
	Component::new(
		"Callout",
		crate::doc_str!("An aside that stands out from the text around it."),
		|props, cx| {
			let kind = props.text_or("kind", "note");
			let title = props.text_or(
				"title",
				match kind.as_str() {
					"tip" => "Tip",
					"warning" => "Warning",
					"danger" => "Important",
					_ => "Note",
				},
			);
			let theme = cx.theme().clone();

			Ok(quiet(
				&theme,
				View().class("flex-row gap-3 rounded-lg p-3 min-w-0"),
			)
			.child(
				View()
					.class("w-[3px] rounded-full")
					.class(theme.class("bg", tone(&kind))),
			)
			.child(
				View()
					.class("flex-col gap-1 flex-1 min-w-0")
					.child(Text(title).class("font-semibold"))
					.children(cx.take_children()),
			))
		},
	)
	.prop(
		Prop::text(
			"kind",
			crate::doc_str!("`note`, `tip`, `warning`, or `danger`."),
		)
		.one_of(["note", "tip", "warning", "danger"])
		.default(crate::doc_str!("note")),
	)
	.prop(Prop::text(
		"title",
		crate::doc_str!("Replaces the title the kind gives it."),
	))
	.children(crate::doc_str!("What the callout says."))
	.inert()
}

fn divider() -> Component {
	Component::new(
		"Divider",
		crate::doc_str!("A horizontal rule between sections."),
		|_props, cx| {
			Ok(View()
				.class("h-px w-full")
				.class(cx.theme().class("bg", "line")))
		},
	)
	.inert()
}

fn show() -> Component {
	Component::new(
		"Show",
		crate::doc_str!(
			"Content shown only while a condition holds; it follows the variables the condition \
			 reads."
		),
		|props, cx| {
			if props.get("when").truthy() {
				Ok(View()
					.class("flex-col gap-3 min-w-0")
					.children(cx.take_children()))
			} else {
				Ok(View().class("hidden"))
			}
		},
	)
	.prop(
		Prop::any(
			"when",
			crate::doc_str!("The condition, such as `{left < 0}`."),
		)
		.required(),
	)
	.children(crate::doc_str!("What to show."))
	.example(crate::doc_str!(
		"<Show when={left < 0}>\n\nYou are over budget.\n\n</Show>"
	))
	.content(Content::When)
	.inert()
}

fn var() -> Component {
	Component::new(
		"Var",
		crate::doc_str!(
			"Declares an input variable the user can change, with its starting value. Inputs and \
			 buttons write it; formulas, text, and charts that read it follow it. It shows nothing."
		),
		|_props, _cx| Ok(View().class("hidden")),
	)
	.prop(
		Prop::text(
			"name",
			crate::doc_str!("The variable's name: letters, digits, and underscores."),
		)
		.required(),
	)
	.prop(Prop::any("value", crate::doc_str!("The starting value.")).required())
	.example(crate::doc_str!("<Var name=\"rent\" value={1800} />"))
	.inert()
}

fn let_() -> Component {
	Component::new(
		"Let",
		crate::doc_str!(
			"Declares a formula variable, recomputed whenever the variables it reads change. It \
			 shows nothing."
		),
		|_props, _cx| Ok(View().class("hidden")),
	)
	.prop(Prop::text("name", crate::doc_str!("The variable's name.")).required())
	.prop(Prop::any("value", crate::doc_str!("The formula.")).required())
	.example(crate::doc_str!("<Let name=\"yearly\" value={rent * 12} />"))
	.inert()
}

// --- Figures ----------------------------------------------------------------

fn stat() -> Component {
	Component::new(
		"Stat",
		crate::doc_str!("A headline number with a label, and optionally its change."),
		|props, cx| {
			let theme = cx.theme().clone();
			let mut tile = quiet(
				&theme,
				View().class("flex-col gap-1 rounded-xl p-4 min-w-0"),
			)
			.child(label(&theme, props.text("label")?))
			.child(
				Text(Format::of(props, cx).value(props.get("value")))
					.class("text-2xl font-semibold"),
			);

			if props.has("delta") {
				let delta = props.get("delta");
				let falling = match delta {
					// Nothing changed is neither good nor bad.
					Value::Number(number) => (*number != 0.0).then_some(*number < 0.0),
					other => {
						let text = display(other);
						let text = text.trim_start();
						if text.starts_with(['-', '−']) {
							Some(true)
						} else if text.starts_with('+') {
							Some(false)
						} else {
							None
						}
					}
				};

				let good_when_rising = props.text_or("good", "up") != "down";
				let mut shown = Format::of(props, cx).value(delta);
				if let (Some(false), Value::Number(_)) = (falling, delta) {
					shown.insert(0, '+');
				}

				let text = match falling {
					Some(true) => Text(format!("▼ {shown}")),
					Some(false) => Text(format!("▲ {shown}")),
					None => Text(shown),
				}
				.class("text-sm");
				let role = match falling {
					Some(falling) if falling == good_when_rising => "negative",
					Some(_) => "positive",
					None => "muted",
				};

				tile = tile.child(text.class(theme.class("text", role)));
			}

			if props.has("trend") {
				let values = props.numbers("trend")?;
				if values.len() > 1 {
					cx.reserve(2)?;
					tile = tile.child(chart::sparkline(cx, &values, "accent", 28.0)?);
				}
			}

			if props.has("caption") {
				tile = tile.child(label(&theme, props.text("caption")?));
			}

			Ok(tile)
		},
	)
	.prop(Prop::text("label", crate::doc_str!("What the number is.")).required())
	.prop(
		Prop::any(
			"value",
			crate::doc_str!("The number, or text such as `{money(left)}`."),
		)
		.required(),
	)
	.prop(format_prop())
	.prop(symbol_prop())
	.prop(Prop::any(
		"delta",
		crate::doc_str!("The change, such as `{-120}` or `\"+4% vs May\"`; it shows an arrow."),
	))
	.prop(
		Prop::text(
			"good",
			crate::doc_str!("Which direction is good news: `up` or `down`."),
		)
		.one_of(["up", "down"])
		.default(crate::doc_str!("up")),
	)
	.prop(Prop::list(
		"trend",
		crate::doc_str!("How it got there: numbers to draw as a small line."),
	))
	.prop(Prop::text(
		"caption",
		crate::doc_str!("A quieter line under the number."),
	))
	.example(crate::doc_str!(
		"<Stat label=\"Left to spend\" value={left} format=\"money\" delta={-120} />"
	))
	.inert()
}

/// `value` out of `max`. As a percentage that is one figure, and a part of a
/// whole of 1 is a percentage already.
pub(crate) fn amount_of(format: &Format, value: f64, max: f64) -> String {
	if matches!(format, Format::Percent) {
		format.shown(value / max)
	} else {
		format!("{} of {}", format.shown(value), format.shown(max))
	}
}

fn progress() -> Component {
	Component::new(
		"Progress",
		crate::doc_str!(
			"A meter: how much of a total is used, such as a category's budget. It turns red past \
			 the total."
		),
		|props, cx| {
			let value = props.number("value")?;
			let max = props.number_or("max", 100.0)?;
			if max <= 0.0 {
				return Err("`max` must be more than 0".to_owned());
			}

			let format = Format::of(props, cx);
			let over = value > max;
			let theme = cx.theme().clone();
			let fill = if over {
				"negative"
			} else {
				tone(&props.text_or("tone", "accent"))
			};

			let fraction = (value / max).clamp(0.0, 1.0) as f32;
			let amount = amount_of(&format, value, max);

			let mut header = View().class("flex-row gap-2 items-center min-w-0");
			if props.has("label") {
				header = header.child(Text(props.text("label")?).class("flex-1 min-w-0 text-sm"));
			}

			header = header.child(
				Text(amount.clone())
					.class("text-sm")
					.class(theme.class("text", if over { "negative" } else { "muted" })),
			);

			Ok(View()
				.class("flex-col gap-1.5 min-w-0")
				.aria_label(format!("{}: {amount}", props.text_or("label", "Progress")))
				.child(header)
				.child(meter(&theme, fraction, fill, "h-2")))
		},
	)
	.prop(Prop::number("value", crate::doc_str!("How much is used.")).required())
	.prop(Prop::number("max", crate::doc_str!("The total.")).default(crate::doc_str!("100")))
	.prop(Prop::text("label", crate::doc_str!("What is measured.")))
	.prop(format_prop())
	.prop(symbol_prop())
	.prop(
		Prop::text(
			"tone",
			crate::doc_str!("The fill: `accent`, `positive`, `warning`, or `negative`."),
		)
		.one_of(["accent", "positive", "warning", "negative"])
		.default(crate::doc_str!("accent")),
	)
	.example(crate::doc_str!(
		"<Progress label=\"Groceries\" value={412} max={600} format=\"money\" />"
	))
	.inert()
}

/// A rounded track filled to `fraction` with `role`.
pub(crate) fn meter(theme: &Theme, fraction: f32, role: &str, height: &str) -> Element {
	View()
		.class("w-full rounded-full overflow-hidden")
		.class(height)
		.class(theme.class("bg", "line"))
		.child(
			View()
				.class("h-full rounded-full")
				.class(theme.class("bg", role))
				.with_style(|style| style.width = Dimension::Percent(fraction.clamp(0.0, 1.0))),
		)
}

fn spinner() -> Component {
	Component::new(
		"Spinner",
		crate::doc_str!(
			"Shows that something is still being worked out, such as while you wait for the \
			 application."
		),
		|props, cx| {
			let text = props.text_or("label", "Loading");
			let theme = cx.theme().clone();
			let row = View().class("flex-row gap-2 items-center min-w-0");
			if cx.widgets().controls() {
				Ok(row
					.child(ActivityIndicator(true).aria_label(text.clone()))
					.child(label(&theme, text).aria_hidden(true)))
			} else {
				Ok(row.child(label(&theme, format!("{text}…"))))
			}
		},
	)
	.prop(
		Prop::text("label", crate::doc_str!("What is happening."))
			.default(crate::doc_str!("Loading")),
	)
	.inert()
}

/// Gives an item `parts` of its row, next to what the others have. A class
/// such as `flex-1` would say one part in a browser, whatever the style says.
pub(crate) fn parts_of_row(item: Element, parts: f32) -> Element {
	item.class("min-w-0").with_style(|style| {
		style.flex_grow = parts;
		style.flex_shrink = 1.0;
		style.flex_basis = Dimension::Percent(0.0);
	})
}

/// How many letters the longest word of a cell has, within what a column can
/// ask for.
fn longest_word(text: &str) -> usize {
	text.split_whitespace()
		.map(|word| word.chars().count())
		.max()
		.unwrap_or_default()
		.clamp(5, 16)
}

fn data_table() -> Component {
	Component::new(
		"DataTable",
		crate::doc_str!(
			"A table of records, such as transactions from the application's data. For a table you \
			 write out yourself, use a Markdown table."
		),
		|props, cx| {
			let rows = props.list("rows")?;
			let columns = match props.texts("columns")? {
				columns if !columns.is_empty() => columns,
				_ => match rows.first() {
					Some(Value::Record(fields)) => fields.keys().cloned().collect(),
					_ => {
						return Err("`columns` is required when `rows` holds no records".to_owned());
					}
				},
			};

			let headers = props.texts("headers")?;
			let money_columns = props.texts("money")?;
			let currency = currency(props, cx);
			let date_columns = props.texts("dates")?;
			let shown_rows = rows.len().min(MAX_TABLE_ROWS);
			cx.reserve((shown_rows + 1) * (columns.len() + 2))?;
			let theme = cx.theme().clone();
			let rule = theme.class("bg", "line");

			let titles: Vec<String> = columns
				.iter()
				.enumerate()
				.map(|(index, column)| headers.get(index).unwrap_or(column).clone())
				.collect();
			// A column is as wide as its longest word asks for, so that a name
			// does not run into the column beside it.
			let mut widths: Vec<usize> = titles.iter().map(|title| longest_word(title)).collect();
			let mut lines = Vec::with_capacity(shown_rows);
			for row in &rows[..shown_rows] {
				let line: Vec<String> = columns
					.iter()
					.map(|column| {
						let value = match row {
							Value::Record(fields) => {
								fields.get(column).cloned().unwrap_or_default()
							}
							_ => Value::Null,
						};
						match &value {
							Value::Number(number) if money_columns.contains(column) => {
								currency.format(*number)
							}
							value if date_columns.contains(column) => {
								dates::format(value, &Value::Null)
									.map_or_else(|_| display(value), |date| display(&date))
							}
							value => display(value),
						}
					})
					.collect();
				for ((width, text), column) in widths.iter_mut().zip(&line).zip(&columns) {
					// Where a date does not fit, its year goes below the day
					// and the month, which stay together.
					let day = text
						.rsplit_once(' ')
						.map_or(0, |(day, _)| day.chars().count());
					let whole = if date_columns.contains(column) {
						day.min(16)
					} else {
						0
					};
					*width = longest_word(text).max(whole).max(*width);
				}
				lines.push(line);
			}

			let cells = |texts: Vec<String>, class: &'static str| {
				let cells = texts.into_iter().enumerate().map(|(index, text)| {
					// Amounts line up on their last digit.
					let end = if money_columns.contains(&columns[index]) {
						"text-end"
					} else {
						""
					};
					parts_of_row(View(), widths[index] as f32)
						.class("px-1 py-1.5 overflow-hidden")
						.child(Text(text).class("text-sm").class(class).class(end))
				});
				View().class("flex-row min-w-0").children(cells)
			};
			let mut table = View()
				.class("flex-col min-w-0")
				.child(cells(titles, "font-semibold"));
			for line in lines {
				table = table
					.child(View().class("h-px w-full").class(&rule))
					.child(cells(line, ""));
			}

			if rows.len() > shown_rows {
				table = table.child(label(
					&theme,
					format!("{} more rows not shown", rows.len() - shown_rows),
				));
			}

			Ok(table)
		},
	)
	.prop(Prop::list("rows", crate::doc_str!("A list of records.")).required())
	.prop(Prop::list(
		"columns",
		crate::doc_str!(
			"The fields to show, in order; every field of the first row when left out."
		),
	))
	.prop(Prop::list(
		"headers",
		crate::doc_str!("Column titles, in the same order; the field names when left out."),
	))
	.prop(Prop::list(
		"money",
		crate::doc_str!("Fields to show as amounts."),
	))
	.prop(Prop::list(
		"dates",
		crate::doc_str!("Fields to show as dates, such as `9 Mar 2027`."),
	))
	.prop(symbol_prop())
	.example(crate::doc_str!(
		"<DataTable rows={transactions} columns={[\"date\", \"payee\", \"amount\"]} \
		 money={[\"amount\"]} />"
	))
	.inert()
}

// --- Actions ----------------------------------------------------------------

/// What pressing does: set a variable (`set` and `to`), send an action
/// (`action` and `value`), or both. `None` when it does neither, so the
/// control shows as disabled.
/// What a press does, written on the element so that a script can drive a
/// document rendered on a server: `data-agent-set` and `data-agent-to` for a
/// variable it sets, `data-agent-action` and `data-agent-value` for an action.
#[derive(Default)]
struct PressHints(Vec<(&'static str, String)>);

impl PressHints {
	fn apply(self, element: Element) -> Element {
		self.0
			.into_iter()
			.fold(element, |element, (name, value)| element.data(name, value))
	}
}

/// Marks a control with the variable it changes and how to read its value
/// (`number`, `text`, or `bool`), for a script that drives a document
/// rendered on a server.
pub(crate) fn binds(element: Element, input: &Input, kind: &str) -> Element {
	element
		.data("agent-bind", input.name())
		.data("agent-kind", kind)
}

/// Marks a button with the value it sets a variable to, for a script that
/// drives a document rendered on a server.
pub(crate) fn sets(element: Element, input: &Input, value: &Value) -> Element {
	element
		.data("agent-set", input.name())
		.data("agent-to", value.to_json())
}

fn press(
	props: &Props,
	cx: &Context,
	label: &str,
) -> Result<(Option<impl Fn() + Send + Sync + 'static>, PressHints), String> {
	let mut hints = PressHints::default();
	let setter = if props.has("set") {
		let input = cx.input(props, "set")?;
		let to = props.get("to").clone();
		hints.0.push(("agent-set", input.name().to_owned()));
		hints.0.push(("agent-to", to.to_json()));
		Some((input, to))
	} else {
		None
	};
	let action = if props.has("action") {
		let name = props.text("action")?;
		let value = props.get("value").clone();
		let handler = match cx.check_action(&name, &value) {
			Ok(()) => cx.action(&name, value.clone(), label),
			// The user has not picked everything yet: the control waits.
			Err(ActionRefusal::Value(_)) => None,
			Err(ActionRefusal::Unknown(message)) => return Err(message),
		};
		if handler.is_some() {
			hints.0.push(("agent-action", name));
			hints.0.push(("agent-value", value.to_json()));
		}
		handler
	} else {
		None
	};

	if setter.is_none() && action.is_none() {
		return Ok((None, hints));
	}

	Ok((
		Some(move || {
			if let Some((input, value)) = &setter {
				input.set(value.clone());
			}
			if let Some(action) = &action {
				action();
			}
		}),
		hints,
	))
}

fn press_props(component: Component) -> Component {
	component
		.prop(Prop::text(
			"action",
			crate::doc_str!("The action to send the application, such as `apply` or `ask`."),
		))
		.prop(Prop::any(
			"value",
			crate::doc_str!("Sent with the action, evaluated when pressed."),
		))
		.prop(
			Prop::variable(
				"set",
				crate::doc_str!("An input variable to set when pressed."),
			)
			.unfollowed(),
		)
		.prop(Prop::any(
			"to",
			crate::doc_str!("The value `set` receives."),
		))
}

fn button() -> Component {
	press_props(
		Component::new(
			"Button",
			crate::doc_str!(
				"A button. It can set a variable (`set` and `to`), send an action to the \
				 application (`action` and `value`), or both. Actions reach the application, \
				 which decides what happens, such as sending you the user's choice."
			),
			|props, cx| {
				let label = match props.text_or("label", "") {
					label if !label.is_empty() => label,
					_ => cx.text().to_owned(),
				};
				if label.is_empty() {
					return Err("needs a label, between its tags or as `label`".to_owned());
				}

				let (pressed, hints) = press(props, cx, &label)?;
				let theme = cx.theme().clone();
				let element = hints.apply(
					Button(label)
						.class("rounded-lg px-4 py-2 font-medium")
						.enabled(pressed.is_some()),
				);
				let element = if props.text_or("variant", "primary") == "secondary" {
					quiet(&theme, element)
				} else {
					loud(&theme, element)
				};

				Ok(element.on_press(move || {
					if let Some(pressed) = &pressed {
						pressed();
					}
				}))
			},
		)
		.prop(Prop::text(
			"label",
			crate::doc_str!("The label, when it is not written between the tags."),
		)),
	)
	.prop(
		Prop::text("variant", crate::doc_str!("`primary` or `secondary`."))
			.one_of(["primary", "secondary"])
			.default(crate::doc_str!("primary")),
	)
	.label(crate::doc_str!(
		"The label. Formulas work: `Move {money(amount)}`."
	))
	.example(crate::doc_str!(
		"<Button action=\"apply\" value={rent}>Use this rent</Button>"
	))
}

fn pressable() -> Component {
	press_props(
		Component::new(
			"Pressable",
			crate::doc_str!(
				"Content the user presses as a whole, such as a card for each option: text, \
				 figures, and layout inside, styled with `class`. It takes the same `action`, \
				 `value`, `set`, and `to` as a `<Button>`. It cannot hold buttons or inputs."
			),
			|props, cx| {
				let label = props.text("label")?;
				if label.trim().is_empty() {
					return Err("needs a `label` that says what pressing it does".to_owned());
				}

				let (pressed, hints) = press(props, cx, &label)?;
				let usable = pressed.is_some();
				let on_press = move || {
					if let Some(pressed) = &pressed {
						pressed();
					}
				};

				if !cx.widgets().vectors() {
					// A host without pressables shows a button that says the
					// same thing.
					return Ok(hints.apply(
						quiet(cx.theme(), Button(label).class("rounded-lg px-4 py-2"))
							.enabled(usable)
							.on_press(on_press),
					));
				}

				let element = hints.apply(
					Pressable(label)
						.class("flex-col min-w-0")
						.children(cx.take_children())
						.enabled(usable)
						.on_press(on_press),
				);
				element
					.validate()
					.map_err(|error| format!("cannot hold its content: {error}"))?;
				Ok(element)
			},
		)
		.prop(
			Prop::text(
				"label",
				crate::doc_str!(
					"What pressing it does, for screen readers and for hosts that show a plain \
					 button instead."
				),
			)
			.required(),
		),
	)
	.children(crate::doc_str!(
		"What it shows: text, figures, and layout, without buttons or inputs."
	))
	.example(crate::doc_str!(
		"<Pressable label=\"Choose the steady plan\" action=\"choose\" value=\"steady\" \
		 class=\"rounded-xl p-4 gap-1 bg-surface\">\n  <Text \
		 class=\"font-semibold\">Steady</Text>\n  <Text class=\"text-sm \
		 text-muted\">{money(saving)} a month</Text>\n</Pressable>"
	))
	.inert_content()
}

// --- Inputs -----------------------------------------------------------------

/// `value` on the slider's grid: within `min` and `max`, and on
/// `min + n * step` when it has a step.
fn snap(value: f64, min: f64, max: f64, step: Option<f64>) -> f64 {
	let value = value.clamp(min, max);
	let Some(step) = step else {
		return value;
	};
	let steps = ((value - min) / step).round();
	let last = ((max - min) / step).floor();
	min + steps.min(last) * step
}

fn slider() -> Component {
	Component::new(
		"Slider",
		crate::doc_str!(
			"Drags a number variable between `min` and `max`, and shows its value. Use it for a \
			 what-if the user explores, such as a monthly saving."
		),
		|props, cx| {
			let input = cx.input(props, "bind")?;
			let min = props.number("min")?;
			let max = props.number("max")?;
			if min >= max {
				return Err("`max` must be more than `min`".to_owned());
			}

			let step = optional_number(props, "step")?.map(f64::abs);
			if step.is_some_and(|step| step <= 0.0 || step > max - min) {
				return Err("`step` must be more than 0 and at most `max - min`".to_owned());
			}

			let format = Format::of(props, cx);
			let current = props.get("bind.value").as_number().unwrap_or(min);
			let value = snap(current, min, max, step);
			let name = props.text_or("label", "Value");
			let theme = cx.theme().clone();

			// The slider announces its own name and value, so the header is
			// only for the eye.
			let header = View()
				.class("flex-row gap-2 items-center min-w-0")
				.aria_hidden(true)
				.child(Text(name.clone()).class("flex-1 min-w-0"))
				.child(Text(format.shown(value)).class("font-semibold"));

			let control = if cx.widgets().controls() {
				let state = SliderState::new(min, max, value, step)
					.map_err(|error| format!("cannot slide over that range: {error}"))?;
				binds(Slider(state), &input, "number")
					.class("w-full")
					.aria_label(name)
					.aria_value_text(format.shown(value))
					.on_value_change(move |value| input.set(Value::Number(round_step(value))))
			} else {
				cx.reserve(MAX_TRACK_STOPS + 4)?;
				track(&theme, &input, (min, max, step), value, &name, &format)
			};

			Ok(View()
				.class("flex-col gap-1 min-w-0")
				.child(header)
				.child(control))
		},
	)
	.prop(Prop::variable("bind", crate::doc_str!("The number variable it changes.")).required())
	.prop(Prop::number("min", crate::doc_str!("The lowest value.")).required())
	.prop(Prop::number("max", crate::doc_str!("The highest value.")).required())
	.prop(Prop::number(
		"step",
		crate::doc_str!("The smallest change; any value between `min` and `max` when left out."),
	))
	.prop(Prop::text("label", crate::doc_str!("What it changes.")))
	.prop(format_prop())
	.prop(symbol_prop())
	.example(crate::doc_str!(
		"<Slider bind=\"saving\" min={0} max={2000} step={50} label=\"Monthly saving\" \
		 format=\"money\" />"
	))
}

/// A slider for hosts without one: a row of stops the user taps to jump to,
/// filled up to the value, between − and + buttons for single steps.
fn track(
	theme: &Theme,
	input: &Input,
	(min, max, step): (f64, f64, Option<f64>),
	value: f64,
	name: &str,
	format: &Format,
) -> Element {
	let fine = step.unwrap_or((max - min) / 100.0);

	let count = match step {
		Some(step) => (((max - min) / step).floor() as usize + 1).min(MAX_TRACK_STOPS),
		None => MAX_TRACK_STOPS,
	}
	.max(2);

	let set = |element: Element, target: f64| {
		let target = round_step(snap(target, min, max, step));
		let writer = input.clone();
		sets(element, input, &Value::Number(target))
			.on_press(move || writer.set(Value::Number(target)))
	};

	let stops = (0..count).map(|index| {
		let target = snap(
			min + (max - min) * index as f64 / (count - 1) as f64,
			min,
			max,
			step,
		);
		let reached = target <= value + fine / 2.0;
		set(
			Button("")
				.class("flex-1 h-6 rounded-md")
				.class(theme.class("bg", if reached { "accent" } else { "line" }))
				.aria_label(format!("Set {name} to {}", format.shown(target))),
			target,
		)
	});

	let nudge = |symbol: &str, direction: f64, enabled: bool, verb: &str| {
		set(
			quiet(
				theme,
				Button(symbol).class("w-8 h-8 rounded-lg font-semibold"),
			)
			.enabled(enabled)
			.aria_label(format!("{verb} {name} by {}", format.shown(fine))),
			value + direction * fine,
		)
	};

	View()
		.class("flex-row gap-2 items-center min-w-0")
		.child(nudge("−", -1.0, value > min, "Decrease"))
		.child(
			View()
				.class("flex-1 flex-row gap-1 min-w-0")
				.children(stops),
		)
		.child(nudge("+", 1.0, value < max, "Increase"))
}

fn stepper() -> Component {
	Component::new(
		"Stepper",
		crate::doc_str!(
			"Changes a number variable in steps with − and + buttons, for small counts or exact \
			 amounts; use a `<Slider>` to explore a range."
		),
		|props, cx| {
			let input = cx.input(props, "bind")?;
			let step = props.number_or("step", 1.0)?.abs();
			let min = optional_number(props, "min")?;
			let max = optional_number(props, "max")?;
			let format = Format::of(props, cx);
			let current = props.get("bind.value").as_number().unwrap_or(0.0);
			let theme = cx.theme().clone();

			let change = |direction: f64| {
				let input = input.clone();
				move || {
					let value = input.get().as_number().unwrap_or(0.0) + direction * step;
					let value = min.map_or(value, |min| value.max(min));
					let value = max.map_or(value, |max| value.min(max));
					input.set(Value::Number(round_step(value)));
				}
			};
			let target = |direction: f64| {
				let value = current + direction * step;
				let value = min.map_or(value, |min| value.max(min));
				let value = max.map_or(value, |max| value.min(max));
				Value::Number(round_step(value))
			};
			let control = |symbol: &str, enabled: bool| {
				quiet(
					&theme,
					Button(symbol).class("w-10 h-10 rounded-lg text-lg font-semibold"),
				)
				.enabled(enabled)
			};

			let mut row = View().class("flex-row gap-2 items-center min-w-0");
			if props.has("label") {
				row = row.child(Text(props.text("label")?).class("flex-1 min-w-0"));
			}

			Ok(row
				.child(
					sets(
						control("−", min.is_none_or(|min| current > min)),
						&input,
						&target(-1.0),
					)
					.aria_label(format!("Decrease by {}", format.shown(step)))
					.on_press(change(-1.0)),
				)
				.child(Text(format.shown(current)).class("min-w-[88px] text-center font-semibold"))
				.child(
					sets(
						control("+", max.is_none_or(|max| current < max)),
						&input,
						&target(1.0),
					)
					.aria_label(format!("Increase by {}", format.shown(step)))
					.on_press(change(1.0)),
				))
		},
	)
	.prop(Prop::variable("bind", crate::doc_str!("The number variable it changes.")).required())
	.prop(
		Prop::number("step", crate::doc_str!("How much one press changes it."))
			.default(crate::doc_str!("1")),
	)
	.prop(Prop::number("min", crate::doc_str!("The lowest value.")))
	.prop(Prop::number("max", crate::doc_str!("The highest value.")))
	.prop(Prop::text("label", crate::doc_str!("What it changes.")))
	.prop(format_prop())
	.prop(symbol_prop())
	.example(crate::doc_str!(
		"<Stepper bind=\"rent\" step={50} min={0} label=\"Rent\" format=\"money\" />"
	))
}

/// A labelled field, with the currency symbol beside it for an amount.
pub(crate) fn labelled(
	theme: &Theme,
	props: &Props,
	field: Element,
	symbol: Option<&str>,
) -> Result<Element, String> {
	let field = if props.has("placeholder") {
		field.placeholder(props.text("placeholder")?)
	} else {
		field
	};
	let named = if props.has("label") {
		field.aria_label(props.text("label")?)
	} else {
		field
	};
	let field = boxed_field(theme, named);
	let control = match symbol {
		Some(symbol) => View()
			.class("flex-row gap-2 items-center min-w-0")
			.child(label(theme, symbol.to_owned()).aria_hidden(true))
			.child(field.class("flex-1")),
		None => field,
	};

	if !props.has("label") {
		return Ok(control);
	}

	Ok(View()
		.class("flex-col gap-1 min-w-0")
		.child(label(theme, props.text("label")?))
		.child(control))
}

fn text_input(props: &Props, cx: &Context) -> Result<Element, String> {
	let input = cx.input(props, "bind")?;
	let theme = cx.theme().clone();
	let limit = props.number_or("max", f64::INFINITY)?.max(0.0);
	let field = binds(TextInput(), &input, "text")
		.value(display(&input.current()))
		.on_change(move |text| {
			let text = if limit.is_finite() {
				text.chars().take(limit as usize).collect()
			} else {
				text.to_owned()
			};
			input.set(Value::Text(text));
		});
	labelled(&theme, props, field, None)
}

fn number_input(props: &Props, cx: &Context) -> Result<Element, String> {
	let input = cx.input(props, "bind")?;
	let theme = cx.theme().clone();
	let format = Format::of(props, cx);
	let min = optional_number(props, "min")?;
	let max = optional_number(props, "max")?;
	let initial = match input.current() {
		// £4.50 rather than 4.5, as the amount reads everywhere else.
		Value::Number(number) => match &format {
			Format::Money(currency) if number.fract() != 0.0 => currency.typed(number),
			_ => typed(number),
		},
		other => display(&other),
	};
	let bounded = move |value: f64| {
		let value = min.map_or(value, |min| value.max(min));
		max.map_or(value, |max| value.min(max))
	};
	let mut field = binds(TextInput().keyboard(Keyboard::Decimal), &input, "number");

	for (name, bound) in [("agent-min", min), ("agent-max", max)] {
		if let Some(bound) = bound {
			field = field.data(name, typed(bound));
		}
	}

	let field = field.value(initial).on_change(move |text| {
		if let Some(value) = parse_number(text) {
			input.set(Value::Number(bounded(value)));
		} else if text.trim().is_empty() {
			input.set(Value::Number(bounded(0.0)));
		}
	});
	let symbol = match &format {
		Format::Money(currency) => Some(currency.symbol()),
		Format::Number | Format::Percent => None,
	};
	labelled(&theme, props, field, symbol)
}

fn number_field() -> Component {
	Component::new(
		"NumberField",
		crate::doc_str!(
			"A field where the user types a number into a variable, such as an amount."
		),
		|props, cx| number_input(props, cx),
	)
	.prop(
		Prop::variable("bind", crate::doc_str!("The number variable it writes."))
			.required()
			.unfollowed(),
	)
	.prop(Prop::text("label", crate::doc_str!("What to type.")))
	.prop(Prop::text(
		"placeholder",
		crate::doc_str!("Shown while the field is empty."),
	))
	.prop(Prop::number("min", crate::doc_str!("The lowest value.")))
	.prop(Prop::number("max", crate::doc_str!("The highest value.")))
	.prop(
		Prop::text(
			"format",
			crate::doc_str!("`number`, or `money` to show the currency symbol beside the field."),
		)
		.default(crate::doc_str!("number"))
		.one_of(["number", "money"]),
	)
	.prop(symbol_prop())
	.example(crate::doc_str!(
		"<NumberField bind=\"amount\" label=\"Amount\" format=\"money\" min={0} />"
	))
}

fn text_field() -> Component {
	Component::new(
		"TextField",
		crate::doc_str!("A field where the user types text into a variable, such as a note."),
		|props, cx| text_input(props, cx),
	)
	.prop(
		Prop::variable("bind", crate::doc_str!("The text variable it writes."))
			.required()
			.unfollowed(),
	)
	.prop(Prop::text("label", crate::doc_str!("What to type.")))
	.prop(Prop::text(
		"placeholder",
		crate::doc_str!("Shown while the field is empty."),
	))
	.prop(Prop::number(
		"max",
		crate::doc_str!("The most characters it takes."),
	))
}

/// A radio group name no other choice on screen shares, so each group's
/// selection stays its own.
fn radio_group() -> RadioGroup {
	static NEXT: AtomicU64 = AtomicU64::new(0);
	let id = NEXT.fetch_add(1, Ordering::Relaxed);
	RadioGroup::new(format!("agent-choice-{id}")).expect("a short printable name")
}

fn choice() -> Component {
	Component::new(
		"Choice",
		crate::doc_str!(
			"Picks one of a few options into a variable, as a row of buttons or, with \
			 `kind=\"radio\"`, a list of radio options."
		),
		|props, cx| {
			let input = cx.input(props, "bind")?;
			let options = props.list("options")?.to_vec();
			let labels = props.texts("labels")?;
			let current = props.get("bind.value").clone();
			let theme = cx.theme().clone();
			let radio = props.text_or("kind", "buttons") == "radio";
			cx.reserve(options.len() * 2)?;

			let text = |index: usize, option: &Value| {
				labels
					.get(index)
					.cloned()
					.unwrap_or_else(|| display(option))
			};

			let mut choice = View().class("flex-col gap-1 min-w-0");
			if props.has("label") {
				choice = choice.child(label(&theme, props.text("label")?));
			}

			if radio && cx.widgets().controls() {
				for (index, option) in options.iter().enumerate() {
					if options[..index].contains(option) {
						return Err(format!("lists {} twice", display(option)));
					}
				}

				let group = radio_group();
				let rows = options.into_iter().enumerate().map(|(index, option)| {
					let text = text(index, &option);
					let selected = option == current;
					let marked = sets(Radio(group.clone(), selected), &input, &option);
					let input = input.clone();
					View()
						.class("flex-row gap-2 items-center min-h-8 min-w-0")
						.child(marked.aria_label(text.clone()).on_toggle(move |checked| {
							if checked {
								input.set(option.clone());
							}
						}))
						.child(Text(text).class("flex-1 min-w-0").aria_hidden(true))
				});
				return Ok(choice.children(rows));
			}

			let buttons = options.into_iter().enumerate().map(|(index, option)| {
				let selected = option == current;
				let button = sets(
					Button(text(index, &option)).class("rounded-lg px-3 py-2"),
					&input,
					&option,
				);
				let button = if selected {
					loud(&theme, button)
				} else {
					quiet(&theme, button)
				};

				let input = input.clone();
				button.on_press(move || input.set(option.clone()))
			});

			Ok(choice.child(
				View()
					.class(if radio {
						"flex-col gap-2 min-w-0"
					} else {
						"flex-row flex-wrap gap-2 min-w-0"
					})
					.children(buttons),
			))
		},
	)
	.prop(Prop::variable("bind", crate::doc_str!("The variable it sets.")).required())
	.prop(Prop::list("options", crate::doc_str!("The values to choose between.")).required())
	.prop(Prop::list(
		"labels",
		crate::doc_str!("What each option says, in the same order; the values when left out."),
	))
	.prop(Prop::text(
		"label",
		crate::doc_str!("What is being chosen."),
	))
	.prop(
		Prop::text(
			"kind",
			crate::doc_str!(
				"`buttons`, a row for two to four short options, or `radio`, a list for longer \
				 ones."
			),
		)
		.one_of(["buttons", "radio"])
		.default(crate::doc_str!("buttons")),
	)
	.example(crate::doc_str!(
		"<Choice bind=\"plan\" options={[\"steady\", \"aggressive\"]} labels={[\"Steady\", \
		 \"Aggressive\"]} />"
	))
}

fn toggle() -> Component {
	Component::new(
		"Toggle",
		crate::doc_str!(
			"Turns a true-or-false variable on and off, as a switch or, with `kind=\"checkbox\"`, \
			 a checkbox."
		),
		|props, cx| {
			let input = cx.input(props, "bind")?;
			let on = props.get("bind.value").truthy();
			let text = props.text("label")?;
			let theme = cx.theme().clone();
			let checkbox = props.text_or("kind", "switch") == "checkbox";

			if !cx.widgets().controls() {
				return Ok(quiet(
					&theme,
					sets(
						Button(format!("{} {text}", if on { "☑" } else { "☐" })),
						&input,
						&Value::Bool(!on),
					)
					.class("rounded-lg px-3 py-2"),
				)
				.on_press(move || {
					let next = !input.get().truthy();
					input.set(Value::Bool(next));
				}));
			}

			let control = binds(
				if checkbox { Checkbox(on) } else { Switch(on) },
				&input,
				"bool",
			)
			.aria_label(text.clone())
			.on_toggle(move |checked| input.set(Value::Bool(checked)));
			let words = Text(text).class("flex-1 min-w-0").aria_hidden(true);
			let row = View().class("flex-row gap-3 items-center min-h-8 min-w-0");
			Ok(if checkbox {
				row.child(control).child(words)
			} else {
				row.child(words).child(control)
			})
		},
	)
	.prop(Prop::variable("bind", crate::doc_str!("The variable it turns on and off.")).required())
	.prop(Prop::text("label", crate::doc_str!("What it turns on.")).required())
	.prop(
		Prop::text("kind", crate::doc_str!("`switch` or `checkbox`."))
			.one_of(["switch", "checkbox"])
			.default(crate::doc_str!("switch")),
	)
	.example(crate::doc_str!(
		"<Toggle bind=\"round_up\" label=\"Round purchases up to save\" />"
	))
}
