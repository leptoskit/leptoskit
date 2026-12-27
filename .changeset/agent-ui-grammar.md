---
"leptoskit_agent_ui": minor
"leptoskit_mcp": patch
---

# Give agent interfaces a grammar the server understands

An app can now declare the actions a document's buttons may send, check a document before showing it, and compose for the app version the user has installed. Nothing an existing app calls has changed.

- `AgentUi::action(ActionSpec)` declares an action and the fields it takes. The reference teaches the agent each one, a button that names anything else is refused, and a button whose value does not fit yet waits disabled. `ActionSpec::check` checks the value again on a server.
- `AgentUi::inspect` reads a whole document without rendering it, hidden branches included: the actions, data, functions, links, and words it uses, and what is wrong with it.
- `AgentUi::capabilities` is a short text an app sends its server. `AgentUi::narrowed` limits the server's reference and checks to it. `AgentUi::grammar` returns the reference as data.
- New components: `Each`, `Item`, `Tabs` with `Tab`, `Details`, `Badge`, `Gauge`, `Sparkline`, `Heatmap`, `Select`, `DateField`, `Checklist`, and `EditList`, which edits a number beside every name and sends only what changed.
- `Chart` draws `rows`, stacks its series with `stacked`, and compares them with a `target`. `Stat` takes a `trend`, `NumberField` takes `min`, `max`, and `format`, `TextField` takes `max`, and `DataTable` takes `dates`.
- Formulas take records, `{from: account, amount: 20}`, and gain `take`, `where`, `find`, `sort_by`, `totals`, `keys`, `values`, `date`, and `days_between`. `date` writes a whole date, a month, or only the day, for a chart of a month's days.
- Reading a field of `null` gives `null`, `<Show>` evaluates its content only while its condition holds, and `date` takes a list, so a document copes with data that has no rows yet. `sum`, `avg`, `min`, and `max` leave `null` out, and nothing is above or below it.
- `AgentUi::currency` fixes the currency every amount shows in, `AgentUi::finish` restyles what a built-in component draws, `AgentUi::pickers` uses the platform's own picker for `Select`, and `Prop` takes `one_of`, `range`, `whole`, and `max_chars`.
- A button's label works out the formulas in it, `Move {money(amount)}`, and follows them. `Component::label` gives an app's own component the same.
- A long name under a chart is cut to its bar's width instead of running into the next one.
- Month names under a narrow chart are written under every second or third bar instead of being cut to a letter or two.
- A bar below zero has its value written above the line, and a row below zero has a colour of its own. A chart with a `target` leaves out the values its line would cross.
- `Heatmap` ranks its squares, so one large day no longer leaves the rest alike, and `<Row equal>` gives its items one height as well as one width.
- `<Each wrap>` inside a `<Row>` wraps instead of running off a phone's edge, and a pie of percentages writes each one once.
- A `Stat` whose `delta` is zero shows it quietly, without an arrow.
- A long sentence with a formula or a link in it wraps inside its card, and a `NumberField` for money starts as `4.50`.
- A document that grows when the user presses something now stays within `Limits::max_nodes` too.
- `Text` tags in a `<Row>`, one to a line, are the row's items, so a heading written that way stands above its column. A `class` such as `flex-1` also holds for a component that follows a variable.
- A `DataTable` gives a column with long words more of the width and sets amounts to the right, `Progress` and `Gauge` write a share once as `42%`, and an input inside a `Card` has a line around it.
- `AgentUiViews` draws the new inputs in MCP Apps hosts.
