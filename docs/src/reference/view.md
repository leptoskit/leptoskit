# `#[component]`, `#[derive(Props)]`, and `#[slot]`

`leptoskit::prelude` exports uppercase builder components (`View`, `Text`, `Button`, …) together with three attributes/derives for writing reusable components without a template macro:

- `#[component]` marks an uppercase function as a component, wrapping it in `DevTools` component scoping and generating a compile-time-checked `Name::builder()`.
- `#[derive(Props)]` derives a typestate props builder for an explicit prop struct, supporting optional props, defaults, `Into` conversions, children, and slots.
- `#[slot]` defines a typed slot struct with its own builder for passing structured regions into a component.

```rust
use leptoskit::prelude::*;

#[slot]
pub struct CardHeader {
	#[prop(into)]
	pub title: String,
	#[prop(optional, into)]
	pub subtitle: Option<String>,
}

#[derive(Props)]
pub struct CardProps {
	#[prop(slot)]
	pub header: CardHeader,
	#[prop(optional)]
	pub children: Children,
}

/// A bordered card with a typed header slot and body children.
#[component]
pub fn Card(props: CardProps) -> Element {
	View()
		.class("flex-col gap-3 rounded-xl border border-slate-200 p-4")
		.child(
			View()
				.class("flex-col gap-0.5")
				.child(Text(props.header.title).class("text-base font-semibold"))
				.children(
					props
						.header
						.subtitle
						.map(|sub| Text(sub).class("text-sm text-slate-500")),
				),
		)
		.children(props.children)
}

let card = Card::builder()
	.header(
		CardHeader::builder()
			.title("Wi-Fi")
			.subtitle("Home 5G")
			.build(),
	)
	.child(Text("Connected"))
	.build();
```

## Explicit prop structs and direct calls

Passing an explicit `#[derive(Props)]` struct into a `#[component]` function gives you both styles:

- **Builder call:** `Card::builder().header(...).child(...).build()` with compile-time checking of required fields and `#[diagnostic::on_unimplemented]` errors naming any missing prop.
- **Direct struct call:** `Card(CardProps { header, children })` when you already have a props struct value.

If a component's single parameter is not named `props`, pass `#[component(props)]` to opt into prop-struct mode explicitly. Positional parameter components (`#[component] pub fn Badge(#[prop(into)] label: String) -> Element`) also continue to work and expose both positional `Badge(label)` and `Badge::builder().label("New").build()`.

## Prop attributes

| Attribute on field / parameter                     | Behaviour on the generated builder                                                    |
| -------------------------------------------------- | ------------------------------------------------------------------------------------- |
| `title: String`                                    | Required. Omitting `.title(...)` is a compile error naming the missing prop.          |
| `#[prop(into)] title: String`                      | Accepts `impl Into<String>`, such as `.title("Wi-Fi")`.                               |
| `#[prop(optional)] detail: Option<String>`         | Optional (`None` by default); setter strips `Option` and accepts `String`.            |
| `#[prop(optional)] dense: bool`                    | Optional (`Default::default()` when omitted).                                         |
| `#[prop(optional_no_strip)] icon: Option<Element>` | Optional (`None` by default); setter accepts `Option<Element>` directly.              |
| `#[prop(default = 4)] gap: u8`                     | Optional; evaluates the default expression when omitted.                              |
| `#[prop(slot)] header: CardHeader`                 | Single required slot. Wrap in `Option<T>` with `#[prop(optional, slot)]` if optional. |
| `#[prop(slot)] items: Vec<TabItem>`                | Repeated slot; call `.items(item)` multiple times or `.extend_items(iter)`.           |
| `children: Children`                               | Accepts `.child(view)` (repeatable) or `.children(fragment)`.                         |

## Built-in components

Every built-in component is an uppercase Rust function returning an `Element`, styled with `.class("...")` and chained builder methods:

```rust
View()
	.class("flex-row items-center gap-3 p-4")
	.child(Text("Count: 3").class("text-lg font-semibold"))
	.child(Button("Save").class("rounded-lg px-4 py-2").on_press(save))
```

Put all properties before `.child(...)` / `.children(...)` so trees read cleanly top-down (`leptoskit lint` enforces this with `children_last`). Use `Fragment` to hold sibling elements without a wrapper `View`, or `.collect::<Fragment>()` from an iterator.

## Islands

Mark a component as a partial-hydration island with `#[component(island)]` (or shorthand `#[island]`), and opt into lazy code-split hydration with `#[component(island, lazy)]` (or `#[island(lazy)]`).

## Reactivity

Screens rebuild whenever their state changes on native, or update reactively in place on the web. In the browser, mount reactive screens with `leptoskit::web::mount_element_to_body(move || ...)` (or `leptoskit::web::hydrate_element_body(move || ...)` when hydrating SSR `Element` trees), and use `remember(|| initial)` for state that persists across rebuilds inside a screen function, as [shared components](../guide/07-shared-components.md#keep-a-screens-own-state-across-rebuilds) explains.
