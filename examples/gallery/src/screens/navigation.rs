//! Navigation, Disclosure, Layout & Composable UI Kit showcase.

use leptoskit::prelude::*;

use super::components::ACTION;
use super::components::CARD;
use super::components::StudioFrame;
use super::components::StudioHeader;
use crate::ScreenState;

/// Interactive showcase of `Breadcrumb`, `SegmentedControl`, `Accordion`,
/// `Pagination`, `Avatar`, `StatCard`, `EmptyState`, and `Link` (`target` &
/// `rel`).
#[component]
pub fn Screen(state: &ScreenState) -> Element {
	let billing = state.draft_or("billing_interval", "yearly");
	let current_page = state.page();
	let open_faq = state.accordion();

	let document = ScrollView()
		.class("w-full h-full")
		.child(StudioHeader(
			"03 / NAVIGATION & LAYOUT",
			"Composable UI kit",
			"Switch billing intervals, browse pages and open a question.",
		))
		.child(
			View()
				.class("p-3 lg:p-6 gap-4 lg:gap-5 pb-safe-offset-6")
				.child(
					View()
						.class("grid grid-cols-1 md:grid-cols-3 gap-3 lg:gap-5")
						.child(StatCard("Components", "45+", Some("Primitives + Kit")))
						.child(StatCard("Targets", "7", Some("Web, macOS, iOS, Android, Linux, Win32, TUI")))
						.child(StatCard("JS runtime", "0 KB", Some("Direct Rust/Wasm DOM"))),
				)
				.child(
					View()
						.class("grid grid-cols-1 lg:grid-cols-2 gap-4 lg:gap-5")
						.child(
							View()
								.class(CARD)
								.child(Heading(2, "Navigation controls").class("text-xl font-bold text-slate-900"))
								.child(Text("Breadcrumb").class("text-sm font-semibold text-slate-700"))
								.child(Breadcrumb(&[
									BreadcrumbItem::link("Workspace", "/"),
									BreadcrumbItem::link("Design System", "/components"),
									BreadcrumbItem::current("Navigation"),
								]))
								.child(
									View()
										.class("gap-3 pt-4 border-t border-slate-200")
										.child(
											Text(format!("Billing interval: {billing}"))
												.class("text-sm font-semibold text-slate-700"),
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
										.class("gap-3 pt-4 border-t border-slate-200")
										.child(
											Text(format!("Viewing page {current_page} of 5"))
												.class("text-sm font-semibold text-slate-700"),
										)
										.child(Pagination(current_page, 5, state.set_page())),
								)
								.child(
									View()
										.class("flex-row flex-wrap items-center gap-3 pt-4 border-t border-slate-200")
										.child(Avatar("Ada Lovelace", None, AvatarSize::Sm))
										.child(Avatar("Grace Hopper", None, AvatarSize::Md))
										.child(Avatar("Alan Turing", None, AvatarSize::Lg))
										.child(
											Link("Read docs ↗", "https://leptoskit.dev")
												.target(LinkTarget::NewTab)
												.rel("external")
												.class("min-h-11 justify-center px-3 rounded-lg bg-indigo-50 text-sm font-semibold text-indigo-800"),
										),
								),
						)
						.child(
							View()
								.class(CARD)
								.child(Heading(2, "Questions & empty state").class("text-xl font-bold text-slate-900"))
								.child(Accordion(
									"gallery-faq",
									vec![
										AccordionItem::new(
											"web",
											"Does it render HTML?",
											Text("Yes. Forms, inputs, buttons and dialogs render as HTML elements with server rendering and hydration.").class("text-sm text-slate-700 leading-relaxed"),
										),
										AccordionItem::new(
											"native",
											"Which native platforms?",
											Text("iOS, Android, macOS, Linux and Windows use platform widgets through native backends or the Swift and Kotlin bridges.").class("text-sm text-slate-700 leading-relaxed"),
										),
										AccordionItem::new(
											"tui",
											"Can it run in a terminal?",
											Text("Yes. leptoskit_tui renders the same screen with keyboard and mouse support.").class("text-sm text-slate-700 leading-relaxed"),
										),
									],
									open_faq,
									state.set_accordion(),
								))
								.child(EmptyState(
									"No custom plugins yet",
									format!("Install a bridge plugin to extend this view. Counter: {}", state.count()),
									Some(
										Button("Increment counter")
											.class(ACTION)
											.on_press(state.adjust_count(1)),
									),
								)),
						),
				),
		);

	StudioFrame(document)
}
