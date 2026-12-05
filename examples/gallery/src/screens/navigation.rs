//! Navigation, Disclosure, Layout & Composable UI Kit showcase.

use leptoskit::prelude::*;

use crate::ScreenState;

/// Interactive showcase of `Breadcrumb`, `SegmentedControl`, `Accordion`,
/// `Pagination`, `Avatar`, `StatCard`, `EmptyState`, and `Link` (`target` &
/// `rel`).
#[component]
pub fn Screen(state: &ScreenState) -> Element {
	let billing = state.draft_or("billing_interval", "yearly");
	let current_page = state.page();
	let open_faq = state.accordion();

	ScrollView()
		.class("w-full h-full bg-slate-100 text-slate-900")
		.child(
			View()
				.class("px-6 pb-3 bg-white pt-safe-offset-4 gap-1 border-b border-slate-200")
				.child(Text("03 / NAVIGATION & LAYOUT").class("text-xs font-semibold text-indigo-600"))
				.child(Heading(1, "Composable UI Kit").class("text-2xl font-bold text-slate-900"))
				.child(
					Text("Accessible navigation, disclosure, and display components that run unchanged everywhere.")
						.class("text-sm text-slate-500"),
				),
		)
		.child(
			View()
				.class("p-6 gap-5 pb-safe-offset-4")
				.child(
					View()
						.class("grid grid-cols-1 lg:grid-cols-3 gap-4")
						.child(StatCard("Components", "45+", Some("Primitives + Kit")))
						.child(StatCard("Targets", "7", Some("Web, macOS, iOS, Android, Linux, Win32, TUI")))
						.child(StatCard("JS runtime", "0 KB", Some("Direct Rust/Wasm DOM"))),
				)
				.child(
					View()
						.class("grid grid-cols-1 lg:grid-cols-2 gap-5")
						.child(
							View()
								.class("p-5 bg-white rounded-xl gap-4 border border-slate-200")
								.child(Heading(2, "Breadcrumb, Segments & Pagination").class("text-lg font-semibold"))
								.child(Breadcrumb(&[
									BreadcrumbItem::link("Workspace", "/"),
									BreadcrumbItem::link("Design System", "/components"),
									BreadcrumbItem::current("Navigation"),
								]))
								.child(
									View()
										.class("gap-2")
										.child(
											Text(format!("Billing interval: {billing}"))
												.class("text-xs font-semibold text-slate-600"),
										)
										.child(SegmentedControl(
											"Billing interval",
											&[
												SegmentedOption::new("monthly", "Monthly"),
												SegmentedOption::new("yearly", "Yearly (save 20%)"),
												SegmentedOption::new("enterprise", "Enterprise"),
											],
											&billing,
											state.set_draft("billing_interval"),
										)),
								)
								.child(
									View()
										.class("gap-2")
										.child(
											Text(format!("Viewing page {current_page} of 5"))
												.class("text-xs font-semibold text-slate-600"),
										)
										.child(Pagination(current_page, 5, state.set_page())),
								)
								.child(
									View()
										.class("flex-row flex-wrap items-center gap-3 pt-2 border-t border-slate-200")
										.child(Avatar("Ada Lovelace", None, AvatarSize::Sm))
										.child(Avatar("Grace Hopper", None, AvatarSize::Md))
										.child(Avatar("Alan Turing", None, AvatarSize::Lg))
										.child(
											Link("Read docs ↗", "https://leptoskit.dev")
												.target(LinkTarget::NewTab)
												.rel("external")
												.class("text-sm font-semibold text-indigo-600"),
										),
								),
						)
						.child(
							View()
								.class("p-5 bg-white rounded-xl gap-4 border border-slate-200")
								.child(Heading(2, "Accordion & Empty State").class("text-lg font-semibold"))
								.child(Accordion(
									"gallery-faq",
									vec![
										AccordionItem::new(
											"web",
											"Does this render real HTML on the web?",
											Text("Yes — forms, inputs, selects, buttons, dialogs, and landmarks emit native HTML elements with SSR and hydration.").class("text-sm text-slate-600"),
										),
										AccordionItem::new(
											"native",
											"What about iOS, Android, macOS, Linux, and Windows?",
											Text("Every component lowers to real platform widgets via the native backends and Swift/Kotlin bridge renderers.").class("text-sm text-slate-600"),
										),
										AccordionItem::new(
											"tui",
											"Can the exact same screen run in a terminal?",
											Text("Yes — leptoskit_tui renders the same Element tree with keyboard navigation and mouse support.").class("text-sm text-slate-600"),
										),
									],
									open_faq,
									state.set_accordion(),
								))
								.child(EmptyState(
									"No custom plugins yet",
									"Install a bridge plugin or register a custom widget to extend this view.",
									Some(
										Button("Increment counter")
											.class("px-4 py-2 rounded-lg bg-slate-900 text-white text-sm font-semibold")
											.on_press(state.adjust_count(1)),
									),
								)),
						),
				),
		)
}
