//! Charts: every kind, their axes, and what they refuse to draw.

use leptoskit_agent_ui::AgentUi;
use leptoskit_agent_ui::Limits;
use leptoskit_agent_ui::Widgets;
use leptoskit_native::Color;
use leptoskit_testing::Finder;
use leptoskit_testing::Queries;
use leptoskit_testing::WidgetTester;

fn mount(ui: &AgentUi, source: &'static str) -> WidgetTester {
	let ui = ui.clone();
	WidgetTester::new(move || ui.render(source).element, 390.0, 3000.0).unwrap()
}

fn messages(ui: &AgentUi, source: &str) -> Vec<String> {
	ui.check(source)
		.into_iter()
		.map(|diagnostic| diagnostic.message)
		.collect()
}

#[test]
fn bars_label_their_values_and_axis() {
	let ui = AgentUi::new();
	let source = "<Chart title=\"Spending\" labels={[\"Rent\", \"Food\", \"Fun\"]} values={[1800, \
	              600, 200]} format=\"money\" />\n";
	assert_eq!(messages(&ui, source), [] as [String; 0]);
	let tester = mount(&ui, source);
	tester.get_by_text("Spending").unwrap();
	tester.get_by_text("Rent").unwrap();
	assert_eq!(tester.get_all_by_text("$1.8K").unwrap().len(), 2);
}

#[test]
fn bars_with_negative_values_draw_two_sides() {
	let ui = AgentUi::new();
	let source = "<Chart type=\"bar\" labels={[\"Jan\", \"Feb\"]}>\n\n<Series name=\"In\" \
	              values={[4200, 4300]} />\n\n<Series name=\"Out\" values={[-3900, -4500]} \
	              />\n\n</Chart>\n";
	let rendered = ui.render(source);
	assert!(
		rendered.diagnostics.is_empty(),
		"{:?}",
		rendered.diagnostics
	);
	let tester = mount(&ui, source);
	tester.get_by_text("In").unwrap();
	tester.get_by_text("Out").unwrap();
	// Several series have no value tips, only a legend.
	tester.get_by_text("Jan").unwrap();
}

/// A year of months does not fit under a phone's chart, where each used to be
/// cut to its first letter.
#[test]
fn months_share_labels_and_names_do_not() {
	let ui = AgentUi::new();
	let year = r#"<Chart labels={["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"]} values={range(12)} />"#;
	let tester = mount(&ui, year);
	for month in ["Jan", "Mar", "Nov"] {
		tester.get_by_text(month).unwrap();
	}
	assert!(tester.query_all_by_text("Feb").is_empty());

	let names = r#"<Chart labels={["Groceries", "Eating out", "Transport", "Clothes", "Holiday", "Bills"]} values={range(6)} />"#;
	let tester = mount(&ui, names);
	for name in ["Groceries", "Eating out", "Bills"] {
		tester.get_by_text(name).unwrap();
	}
}

#[test]
fn many_bars_thin_their_labels() {
	let ui = AgentUi::new();
	let source = "<Chart labels={range(30)} values={range(30)} height={400} />\n";
	let rendered = ui.render(source);
	assert!(
		rendered.diagnostics.is_empty(),
		"{:?}",
		rendered.diagnostics
	);
	let tester = mount(&ui, source);
	assert_eq!(tester.get_all_by_text("0").unwrap().len(), 2);
}

/// Every sixth of thirty-one days is named, which leaves one bar to the last
/// name: too narrow for a date, which would be drawn a letter to a line.
#[test]
fn a_last_label_without_room_is_left_out() {
	let ui = AgentUi::new();
	let labels: Vec<String> = (1..=31).map(|day| format!("{day} Dec")).collect();
	let days: &'static str =
		Box::leak(format!("<Chart labels={{{labels:?}}} values={{range(31)}} />").into_boxed_str());
	let tester = mount(&ui, days);
	for day in ["1 Dec", "7 Dec", "25 Dec"] {
		tester.get_by_text(day).unwrap();
	}
	assert!(tester.query_all_by_text("31 Dec").is_empty());
}

#[test]
fn a_tall_chart_is_capped_and_a_short_one_raised() {
	let ui = AgentUi::new();

	for height in [10, 1000] {
		let source: &'static str = Box::leak(
			format!("<Chart labels={{[\"A\"]}} values={{[1]}} height={{{height}}} />\n")
				.into_boxed_str(),
		);
		let tester = mount(&ui, source);
		let chart = tester.get_by_label("Chart. A 1").unwrap();
		assert!(chart.frame.height <= 500.0, "{height}: {:?}", chart.frame);
	}
}

#[test]
fn lines_and_areas_handle_one_point_and_both_signs() {
	let ui = AgentUi::new();
	for (kind, values, labels) in [
		("line", "[5]", "[\"A\"]"),
		("area", "[5]", "[\"A\"]"),
		("line", "[100, -100, 50]", "[\"A\", \"B\", \"C\"]"),
		("area", "[100, -100, 50]", "[\"A\", \"B\", \"C\"]"),
	] {
		let source: &'static str = Box::leak(
			format!(
				"<Chart type=\"{kind}\" labels={{{labels}}} values={{{values}}} format=\"money\" \
				 />\n"
			)
			.into_boxed_str(),
		);
		let rendered = ui.render(source);
		assert!(
			rendered.diagnostics.is_empty(),
			"{kind} {values}: {:?}",
			rendered.diagnostics
		);
		let tester = mount(&ui, source);
		tester.get_by_text("A").unwrap();
	}
}

#[test]
fn a_line_without_labels_still_draws() {
	let ui = AgentUi::new();
	let source = "<Chart type=\"line\" values={[1, 2, 3]} />\n";
	assert_eq!(messages(&ui, source), [] as [String; 0]);
	let tester = mount(&ui, source);
	let chart = tester.get_by_label("Chart. 1, 2, 3").unwrap();
	assert!(chart.frame.height > 0.0);
}

#[test]
fn pies_and_donuts_split_a_whole() {
	let ui = AgentUi::new();

	for kind in ["pie", "donut"] {
		let source: &'static str = Box::leak(
			format!(
				"<Chart type=\"{kind}\" labels={{[\"Rent\", \"Food\"]}} values={{[600, 400]}} \
				 format=\"money\" />\n"
			)
			.into_boxed_str(),
		);
		let rendered = ui.render(source);
		assert!(
			rendered.diagnostics.is_empty(),
			"{kind}: {:?}",
			rendered.diagnostics
		);
		let tester = mount(&ui, source);
		tester.get_by_text("60%").unwrap();
		tester.get_by_text("40%").unwrap();
	}

	// One slice is a whole circle, drawn as two halves.
	let source = "<Chart type=\"donut\" values={[10]} />\n";
	let rendered = ui.render(source);
	assert!(
		rendered.diagnostics.is_empty(),
		"{:?}",
		rendered.diagnostics
	);
	let tester = mount(&ui, source);
	tester.get_by_text("Slice 1").unwrap();
	tester.get_by_text("100%").unwrap();
}

/// A share given as a percentage says so once.
#[test]
fn a_pie_of_percentages_writes_each_once() {
	for widgets in [Widgets::All, Widgets::Basic] {
		let ui = AgentUi::new().widgets(widgets);
		let tester = mount(
			&ui,
			"<Chart type=\"pie\" labels={[\"Rent\", \"Food\"]} values={[0.68, 0.32]} \
			 format=\"percent\" />\n",
		);
		assert_eq!(tester.find_all(&Finder::text("68%")).len(), 1);
	}
}

#[test]
fn pies_without_vectors_list_their_parts() {
	let ui = AgentUi::new().widgets(Widgets::Basic);
	let source = "<Chart type=\"pie\" labels={[\"Rent\", \"Food\"]} values={[600, 400]} \
	              format=\"money\" />\n";
	let rendered = ui.render(source);
	assert!(
		rendered.diagnostics.is_empty(),
		"{:?}",
		rendered.diagnostics
	);
	let tester = mount(&ui, source);
	tester.get_by_text("$600").unwrap();
	tester.get_by_text("60%").unwrap();
}

#[test]
fn many_points_are_summarized_short() {
	let ui = AgentUi::new();
	let source = "<Chart type=\"line\" values={range(30)} />\n";
	let tester = mount(&ui, source);
	let label = tester
		.get_by_label(
			"Chart. 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, \
			 22, 23, …",
		)
		.unwrap();
	assert!(label.frame.height > 0.0);
}

#[test]
fn a_chart_explains_every_thing_it_cannot_draw() {
	let ui = AgentUi::new();
	let cases = [
		("<Chart />", "needs `values`"),
		(
			"<Chart>\n\n<Series name=\"a\" values={[1]} />\n\n<Series name=\"b\" values={[1, 2]} \
			 />\n\n</Chart>",
			"same number of values",
		),
		(
			"<Chart>\n\n<Series name=\"a\" values={[1]} />\n\n<Series name=\"b\" values={[1]} \
			 />\n\n<Series name=\"c\" values={[1]} />\n\n<Series name=\"d\" values={[1]} \
			 />\n\n<Series name=\"e\" values={[1]} />\n\n<Series name=\"f\" values={[1]} \
			 />\n\n<Series name=\"g\" values={[1]} />\n\n<Series name=\"h\" values={[1]} \
			 />\n\n<Series name=\"i\" values={[1]} />\n\n</Chart>",
			"at most 8 series",
		),
		("<Chart values={[]} />", "has no values"),
		(
			"<Chart values={[pow(10, 308) * 10]} />",
			"must be finite numbers",
		),
		("<Chart type=\"radar\" values={[1]} />", "`type`"),
		(
			"<Chart type=\"pie\" values={[1, 2, 3, 4, 5, 6, 7, 8, 9]} />",
			"at most 8 slices",
		),
		("<Chart type=\"pie\" values={[0, 0]} />", "total above zero"),
		(
			"<Chart type=\"pie\" values={[1, -2]} />",
			"cannot show negative values",
		),
	];

	for (source, expected) in cases {
		let messages = messages(&ui, source);
		assert!(
			messages.iter().any(|message| message.contains(expected)),
			"{source}: {messages:?}"
		);
	}
}

#[test]
fn axis_values_compact_billions() {
	let ui = AgentUi::new();
	let source = "<Chart type=\"bar\" values={[2000000000, 1000000000]} />\n";
	let rendered = ui.render(source);
	assert_eq!(
		rendered.diagnostics,
		[] as [leptoskit_agent_ui::Diagnostic; 0]
	);
	let tester = mount(&ui, source);
	assert!(tester.tree().contains("2B"), "{}", tester.tree());
}

#[test]
fn an_all_zero_chart_still_draws() {
	let ui = AgentUi::new();
	let source = "<Chart type=\"line\" values={[0, 0]} />\n";
	let rendered = ui.render(source);
	assert!(
		rendered.diagnostics.is_empty(),
		"{:?}",
		rendered.diagnostics
	);
}

#[test]
fn a_zero_slice_leaves_a_gap() {
	let ui = AgentUi::new();
	let source = "<Chart type=\"pie\" values={[1, 0]} labels={[\"One\", \"None\"]} />\n";
	let rendered = ui.render(source);
	assert!(
		rendered.diagnostics.is_empty(),
		"{:?}",
		rendered.diagnostics
	);
	let tester = mount(&ui, source);
	tester.get_by_text("One").unwrap();
	tester.get_by_text("None").unwrap();

	let plain = AgentUi::new().widgets(Widgets::Basic);
	let source = "<Chart type=\"pie\" values={[1, 0]} />\n";
	let tester = mount(&plain, source);
	tester.get_by_text("Slice 1").unwrap();
}

#[test]
fn a_chart_stops_at_the_point_limit() {
	let ui = AgentUi::new().limits(Limits {
		max_chart_points: 5,
		..Limits::default()
	});
	let messages = messages(&ui, "<Chart values={range(6)} />\n");
	assert!(
		messages
			.iter()
			.any(|message| message.contains("at most 5 points")),
		"{messages:?}"
	);
}

#[test]
fn a_series_outside_a_chart_says_where_it_belongs() {
	let ui = AgentUi::new();
	let messages = messages(&ui, "<Series name=\"a\" values={[1]} />\n");
	assert!(
		messages
			.iter()
			.any(|message| message.contains("belongs inside a <Chart>")),
		"{messages:?}"
	);
}

#[test]
fn charts_format_percent_and_plain_axes() {
	let ui = AgentUi::new();

	for format in ["percent", "number"] {
		let source: &'static str = Box::leak(
			format!(
				"<Chart type=\"line\" labels={{[\"A\", \"B\"]}} values={{[0.25, 0.5]}} \
				 format=\"{format}\" />\n"
			)
			.into_boxed_str(),
		);
		let rendered = ui.render(source);
		assert!(
			rendered.diagnostics.is_empty(),
			"{format}: {:?}",
			rendered.diagnostics
		);
	}
}

#[test]
fn money_shows_the_currency_symbol_a_document_names() {
	leptoskit_native::reactive::Owner::new().with(|| {
		let ui = AgentUi::new();
		let rendered = ui.render(
			"<Stat label=\"Saved\" value={1500} format=\"money\" symbol=\"£\" />\n<Chart \
			 labels={[\"A\", \"B\"]} values={[1200, 2500000]} format=\"money\" symbol=\"€\" />",
		);
		assert!(
			rendered.diagnostics.is_empty(),
			"{:?}",
			rendered.diagnostics
		);
		let text = format!("{:?}", rendered.element);
		assert!(text.contains("£1,500"), "{text}");
		assert!(text.contains("€2.5M"), "{text}");
		assert!(!text.contains('$'), "{text}");
	});
}

/// The backgrounds of the boxes `height` tall, in reading order.
fn boxes(tester: &WidgetTester, height: f32) -> Vec<Option<Color>> {
	let surface = tester.surface();
	let mut found = Vec::new();
	let mut pending: Vec<_> = surface.root().into_iter().collect();
	while let Some(id) = pending.pop() {
		if surface
			.frame(id)
			.is_some_and(|frame| (frame.height - height).abs() < 0.01)
		{
			found.push(surface.props(id).background);
		}
		pending.extend(surface.children(id).iter().rev().copied());
	}
	found
}

/// One rent day among small ones used to leave every other day alike.
#[test]
fn a_heatmap_ranks_its_squares_and_leaves_nothing_faintest() {
	let ui = AgentUi::new();
	let tester = mount(&ui, "<Heatmap values={[0, 18, 91, 40, 950]} columns={5} />");
	// The first is the row that holds them.
	let squares = &boxes(&tester, 20.0)[1..];
	assert_eq!(squares.len(), 5);
	for (one, other) in [(0, 1), (1, 2), (1, 3), (2, 3), (2, 4)] {
		assert_ne!(squares[one], squares[other], "{one} and {other}");
	}
}

#[test]
fn a_target_takes_the_place_of_the_values_it_would_cross() {
	let ui = AgentUi::new();
	let plain = mount(&ui, "<Chart labels={[\"Jan\", \"Feb\"]} values={[3, 7]} />");
	plain.get_by_text("3").unwrap();
	let aimed = mount(
		&ui,
		"<Chart labels={[\"Jan\", \"Feb\"]} values={[3, 7]} target={5} />",
	);
	aimed.get_by_text("Target 5").unwrap();
	assert!(aimed.query_by_text("3").unwrap().is_none());
}

#[test]
fn a_row_below_zero_has_a_colour_of_its_own() {
	let ui = AgentUi::new();
	let tester = mount(
		&ui,
		"<Chart type=\"rows\" labels={[\"Rent\", \"Food\"]} values={[20, -20]} />",
	);
	let bars = boxes(&tester, 10.0);
	assert_eq!(bars.len(), 2);
	assert_ne!(bars[0], bars[1]);
}
