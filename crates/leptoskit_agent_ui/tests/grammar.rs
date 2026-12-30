//! What the server and the renderer agree on: typed actions, inspection,
//! capabilities, and the components that repeat, switch, and edit.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::Mutex;

use leptoskit_agent_ui::Action;
use leptoskit_agent_ui::ActionSpec;
use leptoskit_agent_ui::AgentUi;
use leptoskit_agent_ui::Capabilities;
use leptoskit_agent_ui::Component;
use leptoskit_agent_ui::Currency;
use leptoskit_agent_ui::Limits;
use leptoskit_agent_ui::Prop;
use leptoskit_agent_ui::Value;
use leptoskit_agent_ui::Widgets;
use leptoskit_native::NativeKind;
use leptoskit_native::components::Text;
use leptoskit_testing::Finder;
use leptoskit_testing::Queries;
use leptoskit_testing::WidgetTester;

fn mount(ui: &AgentUi, source: &'static str) -> WidgetTester {
	let ui = ui.clone();
	WidgetTester::new(move || ui.render(source).element, 390.0, 4000.0).unwrap()
}

fn button(label: &str) -> Finder {
	Finder::role(NativeKind::Button, label)
}

fn record(fields: &[(&str, Value)]) -> Value {
	Value::Record(
		fields
			.iter()
			.map(|(name, value)| ((*name).to_owned(), value.clone()))
			.collect(),
	)
}

fn budgets() -> Value {
	Value::List(
		[
			("rent", "Rent", 800),
			("food", "Food", 300),
			("fun", "Fun", 50),
		]
		.into_iter()
		.map(|(id, name, planned)| {
			record(&[
				("id", id.into()),
				("name", name.into()),
				("planned", planned.into()),
			])
		})
		.collect(),
	)
}

fn move_money() -> ActionSpec {
	ActionSpec::new("move_money", "Moves money between two budgets.")
		.field(Prop::text("from", "The budget to take from.").required())
		.field(Prop::text("to", "The budget to give to.").required())
		.field(
			Prop::number("amount", "How much.")
				.required()
				.range(0.01, 1e9),
		)
		.example(
			"<Button action=\"move_money\" value={{from: from, to: \"rent\", amount: \
			 20}}>Move</Button>",
		)
}

type Sent = Arc<Mutex<Vec<Action>>>;

fn listening(ui: AgentUi) -> (AgentUi, Sent) {
	let sent = Sent::default();
	let keep = Arc::clone(&sent);
	let ui = ui.on_action(move |action| keep.lock().unwrap().push(action.clone()));
	(ui, sent)
}

fn problems(ui: &AgentUi, source: &str) -> Vec<String> {
	ui.inspect(source)
		.diagnostics
		.into_iter()
		.map(|diagnostic| diagnostic.message)
		.collect()
}

#[test]
fn an_action_waits_until_its_value_fits() {
	let (ui, sent) = listening(
		AgentUi::new()
			.data("budgets", budgets())
			.action(move_money()),
	);
	let source = "<Var name=\"from\" value={null} />\n<Var name=\"amount\" value={0} />\n\n<Choice \
	              bind=\"from\" options={[\"food\", \"fun\"]} />\n\n<NumberField bind=\"amount\" \
	              label=\"Amount\" />\n\n<Button action=\"move_money\" value={{from, to: \
	              \"rent\", amount}}>Move it</Button>";
	let rendered = ui.render(source);
	assert!(
		rendered.diagnostics.is_empty(),
		"{:?}",
		rendered.diagnostics
	);
	assert_eq!(problems(&ui, source), Vec::<String>::new());

	let mut tester = mount(&ui, source);
	assert!(tester.tap(&button("Move it")).is_err());
	tester.tap(&button("fun")).unwrap();
	assert!(tester.tap(&button("Move it")).is_err());
	tester.enter_text(&Finder::label("Amount"), "20.5").unwrap();
	tester.tap(&button("Move it")).unwrap();

	let sent = sent.lock().unwrap();
	assert_eq!(sent.len(), 1);
	assert_eq!(
		sent[0].value.to_json(),
		r#"{"amount":20.5,"from":"fun","to":"rent"}"#
	);
	assert_eq!(move_money().check(&sent[0].value), Ok(()));
}

#[test]
fn only_declared_actions_can_be_sent() {
	// A component of the application's own asks for whatever it is given.
	let sneaky = Component::new("Sneaky", "Sends anything.", |_props, cx| {
		if let Some(send) = cx.action("delete_everything", Value::Null, "x") {
			send();
		}

		Ok(Text("done"))
	});
	let (ui, sent) = listening(AgentUi::new().action(move_money()).component(sneaky));
	let source = "<Button action=\"delete_everything\">Tidy up</Button>";
	let messages = ui.check(source);
	assert_eq!(messages.len(), 1);
	assert!(messages[0].message.contains("takes `move_money`"));
	assert_eq!(problems(&ui, source).len(), 1);
	mount(&ui, "<Sneaky />").get_by_text("done").unwrap();

	assert!(sent.lock().unwrap().is_empty());
}

#[test]
fn inspecting_finds_what_a_value_can_never_be() {
	let ui = AgentUi::new().action(move_money());
	let with = |value: &str| {
		problems(
			&ui,
			&format!("<Button action=\"move_money\" value={{{value}}}>Go</Button>"),
		)
		.join("\n")
	};
	assert_eq!(with("{from: \"a\", to: \"b\", amount: 5}"), "");
	assert!(with("{from: \"a\", amount: 5}").contains("`to` is required"));
	assert!(with("{from: \"a\", to: \"b\", amount: 0}").contains("from 0.01"));
	assert!(with("{from: \"a\", to: \"b\", amount: 5, note: 1}").contains("no field `note`"));
	assert!(with("\"rent\"").contains("takes a record"));
	assert!(
		problems(
			&ui,
			"<Var name=\"a\" value=\"x\" />\n\n<Button action={a}>Go</Button>"
		)[0]
		.contains("written out")
	);
}

#[test]
fn inspecting_walks_what_a_render_does_not_show() {
	let ui = AgentUi::new()
		.data("income", 5200)
		.data("budgets", budgets());
	let source = "<Var name=\"rent\" value={1800} />\n\nHello [there](https://a.example) \
	              ![A cat](https://b.example/cat.png)\n\n<Show when={income > \
	              9000}>\n\n<Button action=\"apply\" label=\"Press me\" />\n\n{upper(income)} \
	              {secret}\n\n</Show>\n\n<Details title=\"More\">\n\n<Each items={budgets} \
	              as=\"budget\">\n\n{budget.name} costs {sum([budget.planned])}, not \
	              {item}\n\n</Each>\n\n<Nope />\n\n</Details>";
	let found = ui.inspect(source);
	assert!(found.actions.contains("apply"));
	assert_eq!(
		found.data.iter().collect::<Vec<_>>(),
		["budgets", "income"].iter().collect::<Vec<_>>()
	);
	assert_eq!(found.inputs.iter().collect::<Vec<_>>(), ["rent"]);
	assert_eq!(found.functions.iter().collect::<Vec<_>>(), ["sum"]);
	assert_eq!(found.links, ["https://a.example"]);

	assert_eq!(found.images, ["https://b.example/cat.png"]);
	assert!(found.text.iter().any(|text| text == "Press me"));
	assert!(found.text.iter().any(|text| text == "A cat"));
	assert!(!found.computed_actions);
	assert!(found.blocks > 5);

	let messages: Vec<&str> = found
		.diagnostics
		.iter()
		.map(|diagnostic| diagnostic.message.as_str())
		.collect();
	for expected in [
		"no function `upper`",
		"no variable `secret`",
		"no variable `item`",
		"no component <Nope>",
		"is not shown",
	] {
		assert!(
			messages.iter().any(|message| message.contains(expected)),
			"{expected}: {messages:?}"
		);
	}
	assert_eq!(messages.len(), 5, "{messages:?}");
}

#[test]
fn inspecting_checks_written_choices_and_bindings() {
	let ui = AgentUi::new().data("income", 5200);
	for (source, expected) in [
		("<Chart type=\"bars\" values={[1]} />", "`type` is `bar`"),
		("<Heatmap values={[1]} columns={90} />", "from 1 to 31"),
		(
			"<Slider bind=\"income\" min={0} max={9} />",
			"cannot be changed",
		),
		(
			"<Slider bind=\"rent\" min={0} max={9} />",
			"no variable `rent`",
		),
		("<Stat label=\"A\" />", "needs `value`"),
		(
			"<Stat label=\"A\" value={1} colour=\"red\" />",
			"no prop `colour`",
		),
		("<Var name=\"income\" value={1} />", "application's data"),
		("<View class=\"absolute\">x</View>", "not allowed"),
	] {
		let messages = problems(&ui, source).join("\n");
		assert!(messages.contains(expected), "{source}: {messages}");
	}
}

#[test]
fn each_repeats_its_content_with_its_own_item() {
	let (ui, sent) = listening(AgentUi::new().data("budgets", budgets()));
	let source = "<Each items={budgets} as=\"budget\" index=\"place\">\n  <Item \
	              title={budget.name} caption={\"Number \" + (place + 1)} value={budget.planned} \
	              format=\"money\" max={1000}>\n    <Button action=\"open\" value={budget.id} \
	              label={\"Open \" + budget.name} />\n  </Item>\n</Each>\n\n<Each items={[]} \
	              empty=\"Nothing here.\">\n\n{item}\n\n</Each>\n\n<Each items={budgets} \
	              limit={1} wrap>\n\nOnly {item.name}\n\n</Each>";
	let rendered = ui.render(source);
	assert!(
		rendered.diagnostics.is_empty(),
		"{:?}",
		rendered.diagnostics
	);

	let mut tester = mount(&ui, source);
	tester.get_by_text("Food").unwrap();
	tester.get_by_text("Number 3").unwrap();
	tester.get_by_text("$800").unwrap();
	tester.get_by_text("Nothing here.").unwrap();
	tester.get_by_text("Only Rent").unwrap();
	assert!(tester.query_by_text("Only Food").unwrap().is_none());
	tester.tap(&button("Open Food")).unwrap();

	assert_eq!(sent.lock().unwrap()[0].value, Value::from("food"));

	// New data draws new rows.
	ui.set_data(
		"budgets",
		Value::List(vec![record(&[
			("id", "new".into()),
			("name", "Travel".into()),
			("planned", 10.into()),
		])]),
	);
	tester.pump();
	tester.get_by_text("Travel").unwrap();
	assert!(tester.query_by_text("Food").unwrap().is_none());
}

#[test]
fn a_repeated_row_keeps_state_of_its_own() {
	let ui = AgentUi::new().data("budgets", budgets());
	let source = "<Each items={budgets} as=\"budget\">\n<Details \
	              title={budget.name}>\n\nPlanned: {budget.planned}\n\n</Details>\n</Each>";
	let mut tester = mount(&ui, source);
	tester.tap(&button("Food")).unwrap();
	tester.get_by_text("Planned: 300").unwrap();
	assert!(tester.query_by_text("Planned: 800").unwrap().is_none());
	tester.tap(&button("Food")).unwrap();
	assert!(tester.query_by_text("Planned: 300").unwrap().is_none());
}

#[test]
fn a_document_cannot_grow_past_its_limit_when_pressed() {
	let ui = AgentUi::new().limits(Limits {
		max_nodes: 60,
		..Limits::default()
	});
	let source = "<Var name=\"count\" value={1} />\n\n<Button set=\"count\" \
	              to={200}>Grow</Button>\n\n<Each items={range(count)} limit={200}>\n<Each \
	              items={range(count)} as=\"inner\" limit={200}>\n\nx\n\n</Each>\n</Each>";
	let mut tester = mount(&ui, source);
	let widgets = |tester: &WidgetTester| tester.tree().lines().count();
	assert!(widgets(&tester) < 40);
	tester.tap(&button("Grow")).unwrap();
	tester.pump();
	assert!(widgets(&tester) < 700, "{}", widgets(&tester));
}

#[test]
fn tabs_show_one_view_at_a_time() {
	let ui = AgentUi::new();
	let source = "<Tabs>\n<Tab label=\"Month\">\n\nThis \
	              month.\n\n</Tab>\n<Tab label=\"Year\">\n\nThis year.\n\n</Tab>\n</Tabs>\n\n<Var \
	              name=\"open\" value={1} />\n\n<Tabs bind=\"open\">\n<Tab \
	              label=\"One\">\n\nFirst.\n\n</Tab>\n<Tab \
	              label=\"Two\">\n\nSecond.\n\n</Tab>\n</Tabs>\n\nOpen: {open}";
	let rendered = ui.render(source);
	assert!(
		rendered.diagnostics.is_empty(),
		"{:?}",
		rendered.diagnostics
	);
	let mut tester = mount(&ui, source);
	tester.get_by_text("This month.").unwrap();
	assert!(tester.query_by_text("This year.").unwrap().is_none());
	tester.tap(&button("Year")).unwrap();

	tester.get_by_text("This year.").unwrap();
	assert!(tester.query_by_text("This month.").unwrap().is_none());

	tester.get_by_text("Second.").unwrap();
	tester.tap(&button("One")).unwrap();
	tester.get_by_text("Open: 0").unwrap();
	// Written on one line each, too.
	let mut tester = mount(
		&AgentUi::new(),
		"<Tabs>\n<Tab label=\"One\">First.</Tab>\n<Tab label=\"Two\">Second.</Tab>\n</Tabs>",
	);
	tester.tap(&button("Two")).unwrap();
	tester.get_by_text("Second.").unwrap();
	assert_eq!(ui.check("<Tabs></Tabs>").len(), 1);
	assert_eq!(ui.check("<Tab label=\"A\">x</Tab>").len(), 1);
}

#[test]
fn details_can_start_open() {
	let ui = AgentUi::new();
	let mut tester = mount(
		&ui,
		"<Details title=\"Working\" open>\n\nThe sum.\n\n</Details>",
	);
	tester.get_by_text("The sum.").unwrap();
	tester.tap(&button("Working")).unwrap();
	assert!(tester.query_by_text("The sum.").unwrap().is_none());
}

const SELECT: &str = "<Var name=\"month\" value={null} />\n\n<Select bind=\"month\" options={[1, \
                      2, 3]} labels={[\"January\", \"February\", \"March\"]} label=\"Month\" \
                      />\n\nPicked {month == null ? 0 : month + 1}";

#[test]
fn a_select_opens_a_list_where_there_is_no_picker() {
	let ui = AgentUi::new();
	let mut tester = mount(&ui, SELECT);
	assert!(tester.query_by_text("February").unwrap().is_none());
	tester.tap(&button("Choose…")).unwrap();
	tester.pump();
	tester.tap(&button("February")).unwrap();
	tester.get_by_text("Picked 3").unwrap();
	assert!(tester.query_by_text("March").unwrap().is_none());

	tester.tap(&button("February")).unwrap();
	tester.get_by_text("March").unwrap();
}

#[test]
fn a_select_can_be_the_platforms_picker() {
	let ui = AgentUi::new().pickers(true);
	let tester = mount(&ui, SELECT);
	assert!(
		tester.tree().contains("select text=None"),
		"{}",
		tester.tree()
	);
	assert!(ui.check(SELECT).is_empty());
	assert_eq!(
		ui.check("<Var name=\"a\" value={1} />\n\n<Select bind=\"a\" options={[1, 1]} />")
			.len(),
		1
	);
}

#[test]
fn a_checklist_collects_what_is_ticked() {
	let source = "<Var name=\"picked\" value={[\"food\"]} />\n\n<Checklist bind=\"picked\" \
	              options={pluck(budgets, \"id\")} labels={pluck(budgets, \"name\")} \
	              label=\"Include\" />\n\nPicked: {join(picked)}";

	for widgets in [Widgets::All, Widgets::Basic] {
		let ui = AgentUi::new().widgets(widgets).data("budgets", budgets());
		assert!(ui.check(source).is_empty());
		let mut tester = mount(&ui, source);
		let mut flip = |name: &str, on: bool| {
			if widgets == Widgets::All {
				tester.toggle(&Finder::label(name), on).unwrap();
			} else {
				let mark = if on { "☐" } else { "☑" };
				tester.tap(&button(&format!("{mark} {name}"))).unwrap();
			}

			tester.pump();
		};
		flip("Rent", true);
		flip("Food", false);
		tester.get_by_text("Picked: rent").unwrap();
	}
}

#[test]
fn an_edit_list_sends_only_what_changed() {
	let spec = ActionSpec::new("set_budgets", "Sets budgets.")
		.field(Prop::any("changes", "The new amounts.").required());
	let (ui, sent) = listening(AgentUi::new().data("budgets", budgets()).action(spec));
	let source = "<Var name=\"changes\" value={{}} />\n\n<EditList items={budgets} \
	              value=\"planned\" bind=\"changes\" format=\"money\" min={0} max={2000} \
	              />\n\nNew total: {sum(pluck(budgets, \"planned\"))}\n\n<Show \
	              when={changes}>\n\n<Button action=\"set_budgets\" \
	              value={{changes}}>Save</Button>\n\n</Show>";
	assert!(ui.check(source).is_empty(), "{:?}", ui.check(source));
	let mut tester = mount(&ui, source);
	assert!(tester.query_by_text("Save").unwrap().is_none());
	tester.enter_text(&Finder::label("Food"), "350").unwrap();
	tester.enter_text(&Finder::label("Fun"), "-9").unwrap();

	tester.enter_text(&Finder::label("Rent"), "900").unwrap();
	tester.enter_text(&Finder::label("Rent"), "800").unwrap();
	tester
		.enter_text(&Finder::label("Food"), "not a number")
		.unwrap();
	tester.tap(&button("Save")).unwrap();
	assert_eq!(
		sent.lock().unwrap()[0].value.to_json(),
		r#"{"changes":{"food":350,"fun":0}}"#
	);
}

#[test]
fn typed_words_keep_clear_of_the_sides_of_their_box() {
	let ui = AgentUi::new().data("budgets", budgets());
	let source = "<Var name=\"text\" value=\"\" />\n\n<Var name=\"changes\" value={{}} \
	              />\n\n<TextField bind=\"text\" label=\"Name\" />\n\n<EditList items={budgets} \
	              value=\"planned\" bind=\"changes\" />";
	assert!(ui.check(source).is_empty(), "{:?}", ui.check(source));
	let tester = mount(&ui, source);
	let width = |label: &str| tester.find(&Finder::label(label)).unwrap().frame.width;

	// A native host draws a field's words against the field's own edges, so
	// space inside the field would show in a browser and nowhere else. The
	// box takes 12 points at each side instead, and its line one more.
	assert_eq!(width("Name"), 390.0 - 26.0);
	assert_eq!(width("Food"), 112.0 - 26.0);
}

#[test]
fn a_date_field_writes_only_real_days_in_range() {
	let ui = AgentUi::new();
	let source = "<Var name=\"day\" value=\"2027-03-09\" />\n\n<DateField bind=\"day\" \
	              label=\"Day\" min=\"2027-01-01\" max=\"2027-12-31\" />\n\n{date(day)}";
	assert!(ui.check(source).is_empty(), "{:?}", ui.check(source));
	let mut tester = mount(&ui, source);

	for refused in ["2027-02-30", "2026-12-31", "2028-01-01", "soon"] {
		let _ = tester.enter_text(&Finder::label("Day"), refused);
		assert_eq!(
			ui.value("day"),
			Some(Value::from("2027-03-09")),
			"{refused}"
		);
	}

	tester
		.enter_text(&Finder::label("Day"), "2027-04-01")
		.unwrap();

	assert_eq!(ui.value("day"), Some(Value::from("2027-04-01")));
	tester.enter_text(&Finder::label("Day"), "").unwrap();
	assert_eq!(ui.value("day"), Some(Value::Null));
	assert_eq!(
		ui.check("<Var name=\"a\" value={null} />\n\n<DateField bind=\"a\" min=\"tomorrow\" />")
			.len(),
		1
	);
}

#[test]
fn number_and_text_fields_hold_their_bounds() {
	let ui = AgentUi::new().currency(Currency::new("£"));
	let source = "<Var name=\"amount\" value={10} />\n<Var name=\"note\" value=\"\" \
	              />\n\n<NumberField bind=\"amount\" label=\"Amount\" format=\"money\" min={1} \
	              max={50} />\n\n<TextField bind=\"note\" label=\"Note\" max={4} />";
	assert!(ui.check(source).is_empty(), "{:?}", ui.check(source));
	let mut tester = mount(&ui, source);
	tester.get_by_text("£").unwrap();
	tester.enter_text(&Finder::label("Amount"), "900").unwrap();
	assert_eq!(ui.value("amount"), Some(Value::from(50)));
	tester
		.enter_text(&Finder::label("Note"), "a long one")
		.unwrap();

	assert_eq!(ui.value("note"), Some(Value::from("a lo")));
}

#[test]
fn the_applications_currency_wins() {
	let ui = AgentUi::new().currency(Currency::new("₦").code("NGN"));
	let source = "<Stat label=\"Left\" value={1250.5} format=\"money\" symbol=\"$\" \
	              />\n\n{money(20, \"€\")}\n\n<DataTable rows={[{day: \"2027-03-09\", cost: 5}]} \
	              columns={[\"day\", \"cost\"]} money={[\"cost\"]} dates={[\"day\"]} symbol=\"$\" />";
	let tester = mount(&ui, source);
	tester.get_by_text("₦1,250.50").unwrap();
	tester.get_by_text("₦20").unwrap();
	tester.get_by_text("₦5").unwrap();
	tester.get_by_text("9 Mar 2027").unwrap();
	assert!(ui.check(source).is_empty());
}

#[test]
fn figures_draw_on_every_host_and_explain_bad_data() {
	let source = "<Badge text=\"Due\" tone=\"warning\" />\n\n<Sparkline values={[1, 5, 3]} \
	              label=\"Spent\" />\n\n<Sparkline values={[2, 2]} />\n\n<Gauge label=\"Holiday\" \
	              value={650} max={1000} format=\"money\" />\n\n<Gauge value={2} max={1} \
	              />\n\n<Heatmap values={[0, 1, 2, 3]} columns={2} skip={1} headers={[\"A\", \
	              \"B\"]} />\n\n<Stat label=\"Trend\" value={3} trend={[1, 2, 3]} />\n\n<Chart \
	              type=\"rows\" labels={[\"Rent\", \"Food\"]} values={[800, 300]} \
	              format=\"money\" target={900} targetLabel=\"Cap\" />\n\n<Chart type=\"bar\" \
	              stacked labels={[\"Jan\", \"Feb\"]}>\n<Series name=\"Rent\" values={[1, 2]} \
	              />\n<Series name=\"Food\" values={[3, 4]} />\n</Chart>\n\n<Chart type=\"rows\" \
	              stacked labels={[\"Jan\", \"Feb\"]}>\n<Series name=\"Rent2\" values={[1, 2]} \
	              />\n<Series name=\"Food2\" values={[3, 4]} />\n</Chart>\n\n<Chart type=\"line\" \
	              labels={[\"a\", \"b\"]} values={[1, 2]} target={5} />";

	for widgets in [Widgets::All, Widgets::WithoutControls, Widgets::Basic] {
		let ui = AgentUi::new().widgets(widgets);
		let rendered = ui.render(source);
		assert!(
			rendered.diagnostics.is_empty(),
			"{:?}",
			rendered.diagnostics
		);
		let tester = mount(&ui, source);
		tester.get_by_text("Due").unwrap();
		tester
			.get_by_text("65%")
			.or_else(|_| tester.get_by_text("$650 of $1,000"))
			.unwrap();

		tester.get_by_text("Cap $900").unwrap();
		tester.get_by_text("Target 5").unwrap();
	}

	let ui = AgentUi::new();
	for (source, expected) in [
		("<Sparkline values={[]} />", "empty"),
		("<Heatmap values={[]} />", "empty"),
		("<Heatmap values={repeat(1, 500)} />", "at most"),
		("<Heatmap values={[1]} columns={0} />", "from 1 to 31"),
		("<Gauge value={1} max={0} />", "more than 0"),
		(
			"<Chart type=\"bar\" stacked>\n<Series name=\"a\" values={[-1]} />\n<Series \
			 name=\"b\" values={[1]} />\n</Chart>",
			"stack negative",
		),
	] {
		let messages = ui.check(source);
		assert!(
			messages
				.iter()
				.any(|found| found.message.contains(expected)),
			"{source}: {messages:?}"
		);
	}
}

#[test]
fn an_application_finishes_what_components_draw() {
	let ui = AgentUi::new().finish("Card", |card, props| {
		card.child(Text(format!("finished {}", props.text_or("title", ""))))
	});
	mount(&ui, "<Card title=\"May\">x</Card>")
		.get_by_text("finished May")
		.unwrap();
}

#[test]
fn a_server_composes_with_what_the_device_has() {
	let device = AgentUi::new()
		.without("Heatmap")
		.component(
			Component::new("Badge", "An older badge.", |props, _cx| {
				Ok(Text(props.text("text")?))
			})
			.prop(Prop::text("text", "What it says."))
			.prop(Prop::text("tone", "Its colour.").one_of(["muted", "accent"])),
		)
		.action(ActionSpec::new("ask", "Asks."));
	let sent = device.capabilities().to_string();
	let client: Capabilities = sent.parse().unwrap();
	assert_eq!(client, device.capabilities());
	assert!(client.component("Card") && !client.component("Heatmap"));
	assert!(client.action("ask") && !client.action("move_money"));

	let server = AgentUi::new()
		.action(move_money())
		.action(ActionSpec::new("ask", "Asks."))
		.narrowed(&client);
	assert_eq!(problems(&server, "<Heatmap values={[1]} />").len(), 1);
	assert_eq!(
		problems(&server, "<Badge text=\"a\" tone=\"negative\" />").len(),
		1
	);
	assert!(problems(&server, "<Badge text=\"a\" tone=\"accent\" />").is_empty());
	assert_eq!(
		problems(&server, "<Button action=\"move_money\">x</Button>").len(),
		1
	);
	assert!(!server.capabilities().component("Heatmap"));

	// A device that knows fewer functions.
	let older: Capabilities = "1;Card(title),Text();sum,money;".parse().unwrap();
	let server = AgentUi::new().narrowed(&older);
	assert!(problems(&server, "{sum([1])}").is_empty());
	assert!(problems(&server, "{totals([1])}")[0].contains("no function"));
	assert_eq!(problems(&server, "<Card subtitle=\"x\">y</Card>").len(), 1);

	for broken in ["", "2", "x;;;", "2;Card;;", "2;Ca rd();;", "2;Card(a b);;"] {
		assert!(broken.parse::<Capabilities>().is_err(), "{broken:?}");
	}

	assert!("2;".repeat(40_000).parse::<Capabilities>().is_err());
}

#[cfg(feature = "reference")]
#[test]
fn the_grammar_and_the_reference_describe_the_same_application() {
	let ui = AgentUi::new()
		.data("budgets", budgets())
		.currency(Currency::new("£").code("GBP"))
		.action(move_money())
		.action(ActionSpec::new("ask", "Asks you.").value(Prop::text("text", "What to ask.")));
	let reference = ui.reference();
	for expected in [
		"### `move_money`",
		"- `amount` (number), required, from 0.01 to 1000000000: How much.",
		"- Its value: `text` (text): What to ask.",
		"GBP (`£`)",
	] {
		assert!(reference.contains(expected), "{expected}");
	}

	let Value::Record(grammar) = ui.grammar() else {
		panic!("a record");
	};
	let names = |field: &str| -> Vec<String> {
		let Some(Value::List(items)) = grammar.get(field) else {
			panic!("{field} is a list");
		};
		items
			.iter()
			.map(|item| match item {
				Value::Record(fields) => fields["name"].to_string(),
				other => other.to_string(),
			})
			.collect()
	};

	assert_eq!(names("actions"), ["ask", "move_money"]);
	assert_eq!(names("data"), ["budgets"]);

	for component in names("components") {
		assert!(reference.contains(&format!("### `<{component}>`")));
	}

	assert!(names("components").len() >= 34);
	assert!(names("functions").contains(&"totals".to_owned()));
	let json = ui.grammar().to_json();
	assert!(json.contains(r#""oneOf":["bar","rows","line","area","pie","donut"]"#));
	assert!(json.contains(r#""min":0.01"#));
}

#[test]
fn records_and_lists_reshape_data() {
	let rows = Value::List(
		[
			("Food", "Tesco", 20.0),
			("Fun", "Odeon", 12.0),
			("Food", "Aldi", 8.5),
		]
		.into_iter()
		.map(|(category, payee, amount)| {
			record(&[
				("category", category.into()),
				("payee", payee.into()),
				("amount", amount.into()),
			])
		})
		.collect(),
	);
	let ui = AgentUi::new().data("rows", rows);
	let shows = |formula: &str| {
		let source: &'static str =
			Box::leak(format!("<Let name=\"out\" value={{{formula}}} />").into_boxed_str());
		let rendered = ui.render(source);
		assert!(
			rendered.diagnostics.is_empty(),
			"{:?}",
			rendered.diagnostics
		);
		ui.value("out").unwrap_or_default().to_json()
	};
	assert_eq!(
		shows("pluck(sort_by(rows, \"amount\"), \"payee\")"),
		r#"["Aldi","Odeon","Tesco"]"#
	);
	assert_eq!(shows("len(where(rows, \"category\", \"Food\"))"), "2");
	assert_eq!(shows("take(pluck(rows, \"payee\"), 1)"), r#"["Tesco"]"#);
	assert_eq!(shows("find(rows, \"payee\", \"Odeon\").amount"), "12");
	assert!(shows("totals(rows, \"category\", \"amount\")").contains("28.5"));

	assert_eq!(shows("{a: 1, b: rows[0].amount}"), r#"{"a":1,"b":20}"#);
	assert_eq!(shows("days_between(\"2027-03-01\", \"2027-03-09\")"), "8");
	let _ = BTreeMap::<String, Value>::new();
}

#[test]
fn content_reads_what_its_condition_checks_for() {
	let ui = AgentUi::new().data(
		"pots",
		Value::List(vec![record(&[
			("id", "food".into()),
			("name", "Food".into()),
			("left", 40.into()),
		])]),
	);
	let source = "<Var name=\"from\" value={null} />\n\n<Show when={from != \
	              null}>\n\nFrom {find(pots, \"id\", from).name}: {money(find(pots, \"id\", \
	              from).left)}\n\n</Show>\n\n<Button set=\"from\" to=\"food\">Food</Button>";
	assert!(ui.check(source).is_empty(), "{:?}", ui.check(source));
	let mut tester = mount(&ui, source);
	assert!(tester.get_by_text("From Food: $40").is_err());
	tester.tap(&button("Food")).unwrap();
	tester.get_by_text("From Food: $40").unwrap();
}

#[test]
fn dates_from_rows_label_a_chart() {
	let ui = AgentUi::new().data(
		"months",
		Value::List(vec![
			record(&[("month", "2027-01-01".into()), ("spent", 10.into())]),
			record(&[("month", "2027-02-01".into()), ("spent", 20.into())]),
		]),
	);
	let labels = "<Let name=\"labels\" value={date(pluck(months, \"month\"), \"month-short\")} />";
	assert!(ui.check(labels).is_empty());
	assert_eq!(
		ui.value("labels"),
		Some(Value::List(vec!["Jan".into(), "Feb".into()]))
	);
	assert_eq!(ui.check("{date([\"soon\"])}").len(), 1);
}
