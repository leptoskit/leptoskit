# Interfaces from agents

An assistant inside your app often has more to say than text fits. A budgeting assistant wants to show where the month's money went, let the user try a lower rent and see what is left, and offer to apply the change. You can't ship a new build for every answer it might give, and you shouldn't run code it writes.

`leptoskit_agent_ui` lets the agent answer with an interface anyway. The agent writes Markdown with components in it, the way MDX mixes them, and your app renders that text as native interface while it runs:

```mdx
Here is where your month stands. Change the rent to see what is left.

<Var name="rent" value={1800} />
<Let name="left" value={income - rent - groceries} />

<Stat label="Left to spend" value={left} format="money" />

<Slider bind="rent" min={1000} max={2500} step={50} label="Rent" format="money" />

<Chart type="donut" labels={["Rent", "Groceries", "Left"]} values={[rent, groceries, max(left, 0)]} format="money" />

<Button action="apply" value={rent}>Use this rent</Button>
```

When the user drags the slider, the figure and the chart follow at once, without asking the agent again. The document is data, not code. It can lay out text, show figures and charts, declare variables the user changes, compute with formulas that follow those variables, and offer buttons. It can't run anything, reach your app's state beyond what you share, or do anything when a button is pressed: your app decides that.

Because the documents are text, an app already in the stores shows them without an update. The interpreter is part of your app's interface bundle, so it reaches published apps with an ordinary [code push](05-code-push.md), and after that every new document is just a message from the agent.

## Install

```toml
[dependencies]
leptoskit = { version = "0.4", features = ["agent-ui"] }
```

Or depend on `leptoskit_agent_ui` directly.

## Show an answer

Create one `AgentUi` for the conversation and keep it: it holds the variables the user changes, so their input survives the agent sending the document again. Then render the agent's answer, which can still be streaming in:

```rust,ignore
use leptoskit::agent_ui::AgentUi;
use leptoskit::prelude::*;

#[component]
pub fn Assistant(ui: AgentUi, answer: RwSignal<String>) -> Element {
	ScrollView()
		.class("p-4")
		.child(ui.view(move || answer.get()))
}

let ui = AgentUi::new()
	.data("income", 4200)
	.data("groceries", 600)
	.on_action(move |action| send_to_agent(action));
```

`ui.view` follows the signal, so the answer redraws as text arrives. A component the agent has opened and not closed yet shows with the text it has so far. Only the parts that read a variable redraw when the user changes it, without a new message from the agent.

`ui.render(text)` renders one document and also returns its `diagnostics` and whether it was `partial`.

## Teach the agent the language

`ui.reference()` returns the language reference as Markdown: the syntax, the formula functions, your shared data, and every component with its props and an example. Put it in the agent's instructions, or in the skill it loads.

The reference describes the components registered when you call it. When a code push adds a component, the agent learns about it from the same update.

## Get answers back

A button sends an `Action` to your `on_action` handler, with the button's `action` name, its `value`, its label, and the value of every variable:

```rust,ignore
let ui = AgentUi::new().on_action(move |action| {
	match action.name.as_str() {
		// Saving a budget is your app's decision, not the agent's.
		"apply" => confirm_and_save_rent(&action.value),
		// Anything else goes back to the agent as the user's reply.
		_ => send_to_agent(format!("{}: {}", action.label, action.value)),
	}
});
```

Without a handler, buttons that send actions are disabled.

### Say which actions you take

Left alone, a document can name any action, and your handler has to guess what the agent meant by it. Declare the actions your app takes, and the agent, the document, and your server share one description of each:

```rust,ignore
use leptoskit::agent_ui::{ActionSpec, AgentUi, Prop};

let move_money = ActionSpec::new(
	"move_money",
	"Moves money between two budgets. The app asks the user to confirm.",
)
.field(Prop::text("from", "The budget to take from.").required())
.field(Prop::text("to", "The budget to give to.").required())
.field(Prop::number("amount", "How much.").required().range(0.01, 1_000_000.0));

let ui = AgentUi::new()
	.action(move_money.clone())
	.on_action(move |action| confirm_move(&action.value));
```

A document sends the fields as a record, in double braces:

```mdx
<Button action="move_money" value={{from: chosen, to: "rent", amount}}>
  Move it
</Button>
```

- The reference lists every declared action with its fields, so the agent knows what a button can do.
- Any other action is refused, with a message that names the ones you take.
- A button waits, disabled, until its value fits: here, until the user has chosen a budget and typed an amount.
- `action.check(&value)` checks a value again. Call it on your server when the press arrives, because it came from a device.

A declared action still does nothing by itself. Your handler decides, and for anything that matters it should show the user what is about to happen in your app's own words.

A button can also change a variable on its own, with `set` and `to`, for interactions that need no reply.

When a document has problems, such as a misspelled component, a formula that reads a variable that doesn't exist, or a chart with more labels than values, the part that failed shows a short note in its place and the rest renders. `ui.check(text)` lists the problems with their line and column. Send them back to the agent so it can fix the document. Turn the notes off for people who aren't the document's author with `.show_errors(false)`.

## Accept documents someone else wrote

A document your agent just wrote for this user is one thing. A document the user saved last month, or that another user shared, deserves a closer look before you show it. `ui.inspect(text)` reads a whole document without rendering it, including content that is not showing yet, and tells you what it uses:

```rust,ignore
let found = ui.inspect(shared);

let allowed = found.diagnostics.is_empty()
	&& !found.computed_actions
	&& found.links.is_empty()
	&& found.data.is_subset(&data_the_user_agreed_to);
```

`found.actions` and `found.data` are what to ask the user's permission for. `found.text` holds every word the document could show, so you can refuse a shared one that asks for a password or carries a web address.

## Write for the app the user has

An installed app keeps the components it was built with while your server moves on. Send what the app can show along with the question, and write with that:

```rust,ignore
use leptoskit::agent_ui::Capabilities;

// In the app: a short text, safe in a header or a request field.
let sent = ui.capabilities().to_string();

// On the server: a renderer without whatever that app lacks.
let client: Capabilities = sent.parse()?;
let ui = server_ui().narrowed(&client);
```

The narrowed renderer's reference teaches the agent only the components, props, and functions that app has, and `inspect` catches a document that uses anything else. `ui.grammar()` returns the same description as data, for a tool that completes or validates documents.

## Share your data

`.data(name, value)` gives documents a read-only variable: a number, text, a list, or a record such as a budget. Records read as `budget.rent` and lists of records feed `<DataTable rows={transactions} />` or `pluck(transactions, "amount")`. `ui.set_data(name, value)` updates it later, and everything that reads it follows. A document can't change your data or declare a variable with the same name.

`.currency(Currency::new("£").code("GBP"))` sets the currency every amount shows in, whatever symbol the document writes, so a document can never label pounds as dollars.

## Add your own components

Register components the agent can use by name. Their description and props go into the reference:

```rust,ignore
use leptoskit::agent_ui::{AgentUi, Component, Prop};

let ui = AgentUi::new().component(
	Component::new(
		"Envelope",
		"A spending envelope: how much of a category's budget is spent.",
		|props, _cx| {
			let name = props.text("name")?;
			let spent = props.number("spent")?;
			let limit = props.number("limit")?;
			Ok(EnvelopeCard::builder()
				.name(name)
				.spent(spent)
				.limit(limit)
				.build())
		},
	)
	.prop(Prop::text("name", "The category.").required())
	.prop(Prop::number("spent", "Spent so far this month.").required())
	.prop(Prop::number("limit", "The month's budget.").required())
	.example(r#"<Envelope name="Groceries" spent={412} limit={600} />"#),
);
```

A component whose props read variables renders again when they change. `.without("Chart")` removes a component, built-in or yours.

## Match your app's look

A document never names a colour. The agent styles with Tailwind classes and colour roles, such as `bg-surface`, `text-muted`, and `border-accent/40`, and each role takes your app's colour in light and dark appearance:

```mdx
<View class="flex-row items-center gap-3 rounded-xl p-4 bg-surface">
  <Text class="flex-1 font-semibold">Groceries</Text>
  <Text class={left < 0 ? "text-negative" : "text-positive"}>
    {money(left)}
  </Text>
</View>
```

| Role                              | For                                                |
| --------------------------------- | -------------------------------------------------- |
| `accent`, `on-accent`             | Primary buttons, selected options, links, meters   |
| `positive`, `warning`, `negative` | Good news, something to watch, bad news            |
| `surface`, `line`                 | Behind cards and fields; dividers and chart tracks |
| `muted`                           | Labels, captions, and axis values                  |
| `series-1` to `series-8`          | Chart series, in order                             |

Each role reads the [theme variable](03-configuration.md#theme) of the same name, and in dark appearance the one ending in `-dark`, falling back to the light one. So the theme you already set in `leptoskit.toml` restyles every document, and the built-in components with it:

```toml
[theme.colors]
accent = "#0f766e"
accent-dark = "#2dd4bf"
surface = "#f4efe6"
surface-dark = "#2a2620"
```

A role your app doesn't set shows a default chosen to read well on light and dark backgrounds; the chart series are a colour-blind-safe order with separate light and dark steps. Text keeps your app's own colour. Dark appearance switches on the device without a new render.

When your theme already uses other names, point a role at them, and add roles of your own for the agent to use:

```rust,ignore
use leptoskit::agent_ui::{AgentUi, Theme};
use leptoskit::prelude::Color;

let ui = AgentUi::new().theme(
	Theme::default()
		// Read `--brand`, and `--brand-dark` in dark appearance.
		.variable("accent", "brand")
		// Documents can now write `bg-savings` and `text-savings`.
		.color(
			"savings",
			Color::rgba(15, 118, 110, 255),
			Color::rgba(45, 212, 191, 255),
			"Money set aside.",
		),
);
```

To give a built-in component your own shape, finish what it draws: `.finish("Card", |card, _props| card.class("rounded-3xl border-2 border-line"))`.

The reference lists every role, so the agent knows yours. A `class` can also be a formula, as in the example above, and your own components can use roles too, with `cx.style("bg-surface p-4")`.

## Built-in components

| Purpose         | Components                                                                                                                                       |
| --------------- | ------------------------------------------------------------------------------------------------------------------------------------------------ |
| Building blocks | `View`, `Text`, `Pressable`, for layouts the others don't cover                                                                                  |
| Layout          | `Stack`, `Row`, `Card`, `Callout`, `Divider`, `Show`, `Tabs` with `Tab`, `Details` (opens and closes)                                            |
| Lists           | `Each` repeats its content for every item of your data; `Item` is one line; `DataTable`                                                          |
| Figures         | `Stat`, `Progress`, `Gauge`, `Badge`, `Spinner`, `Chart` with `Series`, `Sparkline`, `Heatmap`                                                   |
| State           | `Var` (an input), `Let` (a formula)                                                                                                              |
| Input           | `Slider`, `Stepper`, `NumberField`, `TextField`, `DateField`, `Choice` (buttons or radios), `Select`, `Checklist`, `Toggle` (switch or checkbox) |
| Editing         | `EditList`, a number beside every name, which sends only what the user changed                                                                   |
| Actions         | `Button`, `Pressable`                                                                                                                            |

`Pressable` makes a whole card or row one button, such as a card for each plan the user can pick. It holds text, figures, and layout, but not other buttons or inputs, because no platform lets one control sit inside another.

Inside an `<Each>`, a button knows which row it is on, so one line of the document gives every account its own button:

```mdx
<Each items={accounts} as="account" empty="No accounts yet.">
  <Item title={account.name} value={account.balance} format="money">
    <Button action="open" value={account.id}>Open</Button>
  </Item>
</Each>
```

Charts draw bars, bars on their side, lines, areas, pies, and donuts, stacked or side by side and against a target, with series colours that stay distinguishable for colour-blind readers. Formulas cover arithmetic, comparisons, lists and records, filtering, sorting, and grouping, totals and averages, running totals, compounding growth, dates, and money and percentage formatting; the reference lists every function.

## What a document can't do

- Run code. Formulas are expressions with a fixed set of functions and a fixed amount of work each, so they always finish quickly.
- Change your data, or any variable it did not declare.
- Act on a button press. Presses reach your handler, which decides, and only the actions you declared can be sent.
- Lay content over your interface. Classes such as `fixed`, `absolute`, `z-50`, and negative margins are refused, so a document can't draw a fake dialog over a real one. Scrolling classes are refused too: a document scrolls with your screen.
- Load an image or open a link. Images show their description unless you allow their address with `.allow_images(|url| url.starts_with("https://cdn.example.com/"))`, and links show as text.
- Grow without bound. `Limits` caps a document's size, elements, variables, list lengths, and chart points; past them, the rest is left out with a note. The caps hold when a list grows because the user pressed something.

## Platforms

A document renders on the web, iOS, Android, macOS, Windows, Linux, and in the terminal. Sliders, switches, checkboxes, radios, and spinners are the platform's own controls, so they feel native and work with screen readers. A slider stays under the user's finger while everything that reads its value follows.

If you target a minimal custom host or experimental HarmonyOS shell with a narrower widget set, configure `Widgets` on `AgentUi` so controls degrade gracefully to basic buttons and stops:

```rust,ignore
use leptoskit::agent_ui::{AgentUi, Widgets};

let ui = AgentUi::new().widgets(Widgets::Basic);
```

| Shell                                                  | Setting                    | What changes                                                                                                                    |
| ------------------------------------------------------ | -------------------------- | ------------------------------------------------------------------------------------------------------------------------------- |
| Web, macOS, iOS, Android, Windows, Linux, and terminal | `Widgets::All` (default)   | Uses native sliders, switches, checkboxes, radios, spinners, and vector charts.                                                 |
| Custom minimal host without form controls              | `Widgets::WithoutControls` | Sliders render as discrete stops with −/+ buttons; switches, checkboxes, and radios render as buttons; spinners render as text. |
| HarmonyOS (experimental)                               | `Widgets::Basic`           | As above, and line/area charts render as columns, pies/donuts as amounts and shares, and `Pressable` as a labelled button.      |

The agent writes the same document for every shell, and the reference doesn't change.

A `<Select>` is a list that opens under a button on every platform. On the web, and in app shells generated by LeptosKit 0.5 or later, `.pickers(true)` draws the platform's own picker instead. Windows has none yet.

- On the web and in the terminal, bold, italic, and link colour show inside a paragraph. The other platforms draw a paragraph in one style, with all of its words.
- In the terminal, bar charts draw in cells, while line, area, pie, and donut charts draw a placeholder texture; their legend and labels still show.
- Links and inline code take the light-appearance colour of their role, because a run of text has a fixed colour.
