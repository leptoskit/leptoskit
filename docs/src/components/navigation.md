# Navigation and layout

Clear navigation, switching controls, disclosures, and structured status tiles share the same builder model as primitive widgets. Every component below carries WAI-ARIA landmarks and states so keyboard and screen-reader users get native behavior on the web, desktop, mobile, and terminal.

## Live interactive studio

Switch billing intervals in the `SegmentedControl`, page through results in `Pagination`, expand and collapse sections in `Accordion`, and inspect `Breadcrumb`, `Avatar`, `StatCard`, `EmptyState`, and `Link` with `target`/`rel`.

<Gallery>
	<Play app="gallery" start="?screen=navigation" title="Navigation studio" description="The Navigation and Layout studio with StatCards, Breadcrumb trail, SegmentedControl, Pagination, Avatar sizes, external Link, Accordion FAQ, and EmptyState." width="1200" height="800">Accessible navigation, disclosure, and summary components built from shared primitives. Pick another billing interval or open an accordion section.</Play>
</Gallery>

## Navigation & disclosure builders

```rust
use leptoskit::prelude::*;

#[component]
pub fn WorkspaceHeader(
	interval: String,
	page: usize,
	open_faq: Option<usize>,
	on_interval: impl Fn(&str) + Send + Sync + 'static,
	on_page: impl Fn(usize) + Send + Sync + 'static,
	on_faq: impl Fn(Option<usize>) + Send + Sync + 'static,
) -> Element {
	View()
		.class("gap-4")
		.child(Breadcrumb(&[
			BreadcrumbItem::link("Workspace", "/"),
			BreadcrumbItem::link("Billing", "/billing"),
			BreadcrumbItem::current("Invoices"),
		]))
		.child(SegmentedControl(
			"Billing interval",
			&[
				SegmentedOption::new("monthly", "Monthly"),
				SegmentedOption::new("yearly", "Yearly"),
				SegmentedOption::new("enterprise", "Enterprise"),
			],
			&interval,
			on_interval,
		))
		.child(Pagination(page, 5, on_page))
		.child(
			Link("View pricing guide", "https://leptoskit.dev")
				.target(LinkTarget::NewTab)
				.rel("external")
				.class("text-sm font-semibold text-indigo-600"),
		)
		.child(Accordion(
			"billing-faq",
			vec![
				AccordionItem::new(
					"proration",
					"How does proration work?",
					Text("Plan changes prorate automatically by the hour.")
						.class("text-sm"),
				),
				AccordionItem::new(
					"cancel",
					"Can I cancel any time?",
					Text(
						"Yes, subscriptions stay active through the end of the period.",
					)
					.class("text-sm"),
				),
			],
			open_faq,
			on_faq,
		))
}
```

## Safe external links (`Link`, `target`, and `rel`)

`Link(label, href)` builds an accessible link (`<a href>` on the web; external link opener on native when the `links` feature is enabled). Setting `.target(LinkTarget::NewTab)` automatically merges `noopener noreferrer` into `rel` on the web so new-tab links are safe by default without manual boilerplate. You can also set `.target(LinkTarget::Parent)`, `.target(LinkTarget::Top)`, `.target_name("frame")`, and additional `.rel("nofollow external")` tokens on any `Pressable` or `Link`.

## Display & summary components

```rust
use leptoskit::prelude::*;

#[component]
pub fn SummaryRow(on_create: impl Fn() + Send + Sync + 'static) -> Element {
	View()
		.class("gap-4")
		.child(
			View()
				.class("grid grid-cols-1 md:grid-cols-3 gap-4")
				.child(StatCard(
					"Active users",
					"12,480",
					Some("+14% this month"),
				))
				.child(StatCard("Error rate", "0.02%", Some("Healthy")))
				.child(StatCard("P95 latency", "38 ms", None)),
		)
		.child(
			View()
				.class("flex-row items-center gap-3")
				.child(Avatar("Ada Lovelace", None, AvatarSize::Sm))
				.child(Avatar("Grace Hopper", None, AvatarSize::Md))
				.child(Avatar("Alan Turing", None, AvatarSize::Lg)),
		)
		.child(EmptyState(
			"No webhooks configured",
			"Create a webhook to receive deployment status events.",
			Some(
				Button("Add webhook")
					.class(
						"px-4 py-2 rounded-lg bg-slate-900 text-white text-sm",
					)
					.on_press(on_create),
			),
		))
}
```

For full route navigation (file routes, tabs, stacks, and drawers), see [File routes](../guide/10-file-routes.md). For keyboard-roving `Tabs`, `Menu`, and `ComboBox` primitives, see [Accessible components](../guide/16-accessible-components.md).
