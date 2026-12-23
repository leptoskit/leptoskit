//! Components that show things: lists, badges, and small graphics.

use std::fmt::Write as _;

use leptoskit_native::components::Text;
use leptoskit_native::components::View;

use crate::builtins::amount_of;
use crate::builtins::label;
use crate::builtins::meter;
use crate::builtins::quiet;
use crate::builtins::tone;
use crate::chart;
use crate::format::Format;
use crate::format::format_prop;
use crate::format::symbol_prop;
use crate::registry::Component;
use crate::registry::Content;
use crate::registry::Prop;

/// The most cells a `<Heatmap>` draws: a year of days, with room for the
/// blanks before it starts.
const MAX_CELLS: usize = 420;

/// How strongly a `<Heatmap>` cell shows, from the smallest value to the
/// largest.
const STRENGTHS: [&str; 5] = [
	// Fainter than the first step on a light ground and on a dark one.
	"bg-line/40",
	"bg-accent/25",
	"bg-accent/50",
	"bg-accent/75",
	"bg-accent",
];

pub(crate) fn each() -> Component {
	Component::new(
		"Each",
		doc_str!(
			"Repeats its content for every item of a list, such as a row for each account. The \
			 content reads the item by the name in `as`. Pressing something inside it knows \
			 which item it is on."
		),
		|props, cx| {
			let rows = cx.take_children();

			if rows.is_empty() {
				let empty = props.text_or("empty", "");
				return Ok(if empty.is_empty() {
					View().class("hidden")
				} else {
					label(cx.theme(), empty)
				});
			}

			Ok(View()
				.class(if props.bool_or("wrap", false) {
					"flex-row flex-wrap gap-2 min-w-0 max-w-full"
				} else {
					"flex-col gap-2 min-w-0"
				})
				.children(rows))
		},
	)
	.prop(
		Prop::list(
			"items",
			doc_str!("The list, such as your data's `accounts`."),
		)
		.required(),
	)
	.prop(Prop::text("as", doc_str!("What the content calls the item.")).default(doc_str!("item")))
	.prop(Prop::text(
		"index",
		doc_str!("What the content calls the item's position, counted from 0."),
	))
	.prop(
		Prop::number("limit", doc_str!("The most items to show."))
			.default(doc_str!("50"))
			.range(0.0, 200.0),
	)
	.prop(Prop::text(
		"empty",
		doc_str!("What to say when the list is empty."),
	))
	.prop(
		Prop::bool(
			"wrap",
			doc_str!("Lays the items side by side, wrapping onto more lines."),
		)
		.default(doc_str!("false")),
	)
	.children(doc_str!("What each item shows."))
	.example(doc_str!(
		"<Each items={accounts} as=\"account\" empty=\"No accounts yet.\">\n  <Item \
		 title={account.name} value={account.balance} format=\"money\" />\n</Each>"
	))
	.content(Content::Each)
	.inert()
}

pub(crate) fn badge() -> Component {
	Component::new(
		"Badge",
		doc_str!("A word or two that marks a state, such as `Paid` or `Due soon`."),
		|props, cx| {
			let role = match props.text_or("tone", "muted").as_str() {
				"muted" => "muted",
				named => tone(named),
			};
			let theme = cx.theme();
			Ok(quiet(
				theme,
				View().class("self-start rounded-full px-2 py-0.5 min-w-0"),
			)
			.child(
				Text(props.text("text")?)
					.class("text-xs font-semibold")
					.class(theme.class("text", role)),
			))
		},
	)
	.prop(Prop::text("text", doc_str!("What it says.")).required())
	.prop(
		Prop::text(
			"tone",
			doc_str!("The colour: `muted`, `accent`, `positive`, `warning`, or `negative`."),
		)
		.default(doc_str!("muted"))
		.one_of(["muted", "accent", "positive", "warning", "negative"]),
	)
	.example(doc_str!("<Badge text=\"Due soon\" tone=\"warning\" />"))
	.inert()
}

pub(crate) fn item() -> Component {
	Component::new(
		"Item",
		doc_str!(
			"One line of a list: a title with a quieter caption under it, an amount or text on \
			 the right, and optionally a meter below. Content between its tags, such as a \
			 `<Badge>` or a `<Button>`, sits at the end of the line."
		),
		|props, cx| {
			cx.reserve(8)?;
			let theme = cx.theme().clone();
			let format = Format::of(props, cx);
			let mut words = View()
				.class("flex-col flex-1 min-w-0")
				.child(Text(props.text("title")?).class("min-w-0"));

			if props.has("caption") {
				words = words.child(label(&theme, props.text("caption")?));
			}

			let mut line = View()
				.class("flex-row gap-3 items-center min-w-0")
				.child(words);

			if props.has("value") {
				let value = Text(format.value(props.get("value"))).class("font-semibold");
				line = line.child(match props.text_or("tone", "").as_str() {
					"" => value,
					"muted" => value.class(theme.class("text", "muted")),
					named => value.class(theme.class("text", tone(named))),
				});
			}

			let end = cx.take_children();
			if !end.is_empty() {
				line = line.child(View().class("flex-row gap-2 items-center").children(end));
			}

			if !props.has("max") {
				return Ok(line.class("min-h-8"));
			}

			let value = props.number("value")?;
			let max = props.number("max")?;
			let fraction = if max > 0.0 { value / max } else { 0.0 };
			let role = if max > 0.0 && value > max {
				"negative"
			} else {
				tone(&props.text_or("tone", "accent"))
			};
			Ok(View().class("flex-col gap-1.5 min-w-0").child(line).child(
				meter(&theme, fraction.clamp(0.0, 1.0) as f32, role, "h-1.5").aria_hidden(true),
			))
		},
	)
	.prop(Prop::text("title", doc_str!("What the line is about.")).required())
	.prop(Prop::text(
		"caption",
		doc_str!("A quieter line under the title."),
	))
	.prop(Prop::any(
		"value",
		doc_str!("The amount, number, or text on the right."),
	))
	.prop(Prop::number(
		"max",
		doc_str!("Draws a meter under the line: how much of `max` the `value` is."),
	))
	.prop(format_prop())
	.prop(symbol_prop())
	.prop(
		Prop::text(
			"tone",
			doc_str!("Colours the value: `accent`, `positive`, `warning`, `negative`, or `muted`."),
		)
		.one_of(["accent", "positive", "warning", "negative", "muted"]),
	)
	.children(doc_str!("What sits at the end of the line."))
	.example(doc_str!(
		"<Item title=\"Rent\" caption=\"Due 1 March\" value={1200} format=\"money\" />"
	))
	.inert()
}

pub(crate) fn sparkline() -> Component {
	Component::new(
		"Sparkline",
		doc_str!(
			"A small line without axes, for the shape of a run of numbers beside its name; use a \
			 `<Chart>` when the reader needs the values."
		),
		|props, cx| {
			let values = props.numbers("values")?;
			let height = props.number_or("height", 32.0)?.clamp(16.0, 96.0) as f32;
			let role = tone(&props.text_or("tone", "accent"));
			cx.reserve(if cx.widgets().vectors() {
				2
			} else {
				values.len() + 1
			})?;
			let name = props.text_or("label", "Trend");
			let format = Format::of(props, cx);
			let ends = match (values.first(), values.last()) {
				(Some(first), Some(last)) => {
					format!(
						"{name}: {} to {}",
						format.shown(*first),
						format.shown(*last)
					)
				}
				_ => return Err("`values` is empty".to_owned()),
			};
			Ok(chart::sparkline(cx, &values, role, height)?.aria_label(ends))
		},
	)
	.prop(Prop::list("values", doc_str!("The numbers, oldest first.")).required())
	.prop(Prop::text(
		"label",
		doc_str!("What the numbers are, for screen readers."),
	))
	.prop(
		Prop::number("height", doc_str!("Its height."))
			.default(doc_str!("32"))
			.range(16.0, 96.0),
	)
	.prop(
		Prop::text(
			"tone",
			doc_str!("The line: `accent`, `positive`, `warning`, or `negative`."),
		)
		.default(doc_str!("accent"))
		.one_of(["accent", "positive", "warning", "negative"]),
	)
	.prop(format_prop())
	.prop(symbol_prop())
	.example(doc_str!(
		"<Sparkline values={pluck(months, \"spent\")} label=\"Spent each month\" \
		 format=\"money\" />"
	))
	.inert()
}

pub(crate) fn gauge() -> Component {
	Component::new(
		"Gauge",
		doc_str!(
			"A ring that fills toward a goal, with the share in the middle, such as how much of a \
			 savings goal is there."
		),
		|props, cx| {
			let value = props.number("value")?;
			let max = props.number_or("max", 100.0)?;
			if max <= 0.0 {
				return Err("`max` must be more than 0".to_owned());
			}

			cx.reserve(7)?;
			let theme = cx.theme().clone();
			let format = Format::of(props, cx);
			let share = value / max;
			let role = tone(&props.text_or("tone", "accent"));
			let fraction = share.clamp(0.0, 1.0) as f32;
			let percent = format!("{}%", (share * 100.0).round());
			let amounts = amount_of(&format, value, max);
			// The ring has the percentage in it already.
			let repeats = matches!(format, Format::Percent);
			let mut words = View().class("flex-col gap-0.5 min-w-0");

			if props.has("label") {
				words = words.child(Text(props.text("label")?).class("font-semibold"));
			}

			if !repeats || !cx.widgets().vectors() {
				words = words.child(label(&theme, amounts.clone()));
			}
			let mut name = format!("{}: {percent}", props.text_or("label", "Gauge"));
			if !repeats {
				let _ = write!(name, ", {amounts}");
			}

			if !cx.widgets().vectors() {
				return Ok(View()
					.class("flex-col gap-1.5 min-w-0")
					.aria_label(name)
					.child(words)
					.child(meter(&theme, fraction, role, "h-2")));
			}

			Ok(View()
				.class("flex-row gap-4 items-center min-w-0")
				.aria_label(name)
				.child(
					chart::ring(&theme, fraction, role, 72.0)?
						.child(Text(percent).class("text-sm font-semibold text-center")),
				)
				.child(words.class("flex-1")))
		},
	)
	.prop(Prop::number("value", doc_str!("How much there is.")).required())
	.prop(Prop::number("max", doc_str!("The goal.")).default(doc_str!("100")))
	.prop(Prop::text("label", doc_str!("What is measured.")))
	.prop(format_prop())
	.prop(symbol_prop())
	.prop(
		Prop::text(
			"tone",
			doc_str!("The fill: `accent`, `positive`, `warning`, or `negative`."),
		)
		.default(doc_str!("accent"))
		.one_of(["accent", "positive", "warning", "negative"]),
	)
	.example(doc_str!(
		"<Gauge label=\"Holiday\" value={650} max={1000} format=\"money\" />"
	))
	.inert()
}

pub(crate) fn heatmap() -> Component {
	Component::new(
		"Heatmap",
		doc_str!(
			"A grid of squares, stronger where the number is larger than the others, such as \
			 spending on each day of a month: seven columns, one row a week. In dark mode a \
			 stronger square is a lighter one, so never write that darker means more."
		),
		|props, cx| {
			let values = props.numbers("values")?;
			let columns = props.number_or("columns", 7.0)?;
			if !(1.0..=31.0).contains(&columns) {
				return Err("`columns` must be from 1 to 31".to_owned());
			}

			let columns = columns as usize;
			let blanks = props.number_or("skip", 0.0)?.clamp(0.0, 30.0) as usize;
			let headers = props.texts("headers")?;
			if values.iter().any(|value| !value.is_finite()) {
				return Err("`values` must be finite numbers".to_owned());
			}

			if values.is_empty() {
				return Err("`values` is empty".to_owned());
			}

			if values.len() + blanks > MAX_CELLS {
				return Err(format!("draws at most {MAX_CELLS} squares"));
			}

			let lines = (values.len() + blanks).div_ceil(columns);
			cx.reserve(lines * (columns + 1) + headers.len() + 6)?;
			let theme = cx.theme().clone();
			let format = Format::of(props, cx);
			let largest = values.iter().copied().fold(0.0, f64::max);
			let smallest = values.iter().copied().fold(f64::INFINITY, f64::min);
			let styles = STRENGTHS.map(|classes| cx.style(classes));
			// A square's step is its place among the others, so that one very
			// large number does not leave all the rest looking the same.
			let mut above: Vec<f64> = values
				.iter()
				.copied()
				.filter(|value| *value > 0.0)
				.collect();
			above.sort_by(f64::total_cmp);
			let strength = |value: f64| {
				let place = above.partition_point(|other| *other <= value);
				(place * 4).div_ceil(above.len().max(1))
			};
			let mut grid = View().class("flex-col gap-1 min-w-0").aria_label(format!(
				"{}: from {} to {}",
				props.text_or("label", "Heatmap"),
				format.shown(smallest),
				format.shown(largest)
			));

			if !headers.is_empty() {
				grid = grid.child(
					View()
						.class("flex-row gap-1 min-w-0")
						.aria_hidden(true)
						.children(headers.into_iter().take(columns).map(|header| {
							label(&theme, header).class("flex-1 min-w-0 text-xs text-center")
						})),
				);
			}

			for line in 0..lines {
				let cells = (0..columns).map(|column| {
					let cell = View().class("flex-1 h-5 rounded min-w-0");
					match (line * columns + column)
						.checked_sub(blanks)
						.and_then(|index| values.get(index))
					{
						Some(value) => cell.class(&styles[strength(*value)]),
						None => cell,
					}
				});
				grid = grid.child(
					View()
						.class("flex-row gap-1 min-w-0")
						.aria_hidden(true)
						.children(cells),
				);
			}

			Ok(grid.child(
				View()
					.class("flex-row justify-between min-w-0")
					.aria_hidden(true)
					.child(label(&theme, format.compact(smallest)).class("text-xs"))
					.child(label(&theme, format.compact(largest)).class("text-xs")),
			))
		},
	)
	.prop(Prop::list("values", doc_str!("The numbers, in reading order.")).required())
	.prop(
		Prop::number("columns", doc_str!("Squares in a row."))
			.default(doc_str!("7"))
			.range(1.0, 31.0)
			.whole(),
	)
	.prop(
		Prop::number(
			"skip",
			doc_str!(
				"Blank squares before the first, so a month starts on its own weekday: 2 when it \
				 starts on a Wednesday."
			),
		)
		.default(doc_str!("0"))
		.range(0.0, 30.0)
		.whole(),
	)
	.prop(Prop::list(
		"headers",
		doc_str!("Column titles, such as the days of the week."),
	))
	.prop(Prop::text("label", doc_str!("What the numbers are.")))
	.prop(format_prop())
	.prop(symbol_prop())
	.example(doc_str!(
		"<Heatmap values={pluck(days, \"spent\")} skip={2} headers={[\"M\", \"T\", \"W\", \"T\", \
		 \"F\", \"S\", \"S\"]} label=\"Spent each day\" format=\"money\" />"
	))
	.inert()
}
