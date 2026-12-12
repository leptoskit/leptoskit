//! The pieces every screen is built from, in Commonplace's colors: paper,
//! ink, and an amber accent, with a dark version of each.

use leptoskit::prelude::*;

/// The page's background and text.
pub const PAGE: &str = "flex-1 h-screen text-base leading-normal bg-stone-50 text-stone-900 \
	 dark:bg-stone-950 dark:text-stone-100";
/// Quieter text: dates, counts, hints.
pub const QUIET: &str = "text-sm leading-normal text-stone-600 dark:text-stone-300";

/// A text link with room to tap.
pub(crate) const LINK: &str = "min-h-11 justify-center self-start font-medium text-amber-800 \
	 dark:text-amber-300 hover:text-amber-700 dark:hover:text-amber-200";

/// Distinguishes destructive actions from ordinary secondary controls.
pub(crate) const DANGER: &str = "text-red-700 dark:text-red-300";

/// A screen's heading.
#[component]
pub fn Title(text: impl Into<String>) -> Element {
	Heading(1, text.into())
		.class("font-serif text-2xl sm:text-3xl leading-tight font-semibold tracking-tight")
}

/// A section's heading.
#[component]
pub fn Section(text: impl Into<String>) -> Element {
	Heading(2, text.into()).class("font-serif text-xl font-semibold leading-tight")
}

/// A raised box that groups related things.
#[component]
pub fn PanelCard() -> Element {
	View().class(
		"gap-3 rounded-xl border border-stone-200 bg-white p-4 sm:p-5 dark:border-stone-800 \
		 dark:bg-stone-900",
	)
}

/// A labeled text field. `on_change` gets each new value.
#[component]
pub fn Field(
	label: &str,
	value: &str,
	placeholder: &str,
	on_change: impl Fn(&str) + Send + Sync + 'static,
) -> Element {
	View()
		.class("gap-1")
		.child(Text(label).class("text-sm font-medium"))
		.child(
			TextInput()
				.accessibility_label(label)
				.value(value)
				.placeholder(placeholder)
				.class(
					"min-w-0 min-h-11 rounded-lg border border-stone-400 bg-white px-3 py-2 \
					 text-base focus-visible:border-amber-700 dark:border-stone-500 \
					 dark:bg-stone-900",
				)
				.on_change(on_change),
		)
}

/// The main action on a screen.
#[component]
pub fn Primary(label: &str, enabled: bool, on_press: impl Fn() + Send + Sync + 'static) -> Element {
	Button(label)
		.enabled(enabled)
		.class(
			"min-h-11 rounded-lg bg-amber-700 px-4 py-2 font-semibold text-white \
			 hover:bg-amber-800 active:bg-amber-900",
		)
		.class(if enabled { "" } else { "opacity-50" })
		.on_press(on_press)
}

/// Any other action.
#[component]
pub fn Secondary(label: &str, on_press: impl Fn() + Send + Sync + 'static) -> Element {
	Button(label)
		.class(
			"min-h-11 rounded-lg border border-stone-300 px-3 py-2 text-sm font-medium \
			 hover:bg-stone-100 dark:border-stone-600 dark:hover:bg-stone-800",
		)
		.on_press(on_press)
}

/// A failure, read out by screen readers as soon as it appears.
#[component]
pub fn Problem(message: &str) -> Element {
	Alert(message)
		.class("rounded-lg bg-red-100 px-3 py-2 text-red-900 dark:bg-red-950 dark:text-red-100")
}

/// Shown while something loads.
#[component]
pub fn Loading(what: &str) -> Element {
	Status(format!("Loading {what}…")).class(QUIET)
}

/// Shown where a screen belongs to the browser extension.
#[component]
pub fn ExtensionOnly() -> Element {
	View()
		.class("gap-2")
		.child(Title("Part of the browser extension"))
		.child(Text(
			"This screen opens in the Commonplace browser extension: in its popup, its side \
						 panel, or on the pages you read.",
		))
}

/// The projects to clip into, with the chosen one marked.
#[component]
pub fn ProjectPicker(
	projects: &[commonplace_shared::ProjectSummary],
	chosen: Option<commonplace_shared::ProjectId>,
	on_pick: impl Fn(commonplace_shared::ProjectId) + Clone + Send + Sync + 'static,
) -> Element {
	if projects.is_empty() {
		return Text("Start a project in Commonplace first.").class(QUIET);
	}

	View().class("flex-row flex-wrap gap-2").children(
		projects
			.iter()
			.map(|summary| {
				let id = summary.project.id;
				let on_pick = on_pick.clone();
				let selected = chosen == Some(id);
				let label = if selected {
					format!("{} (chosen)", summary.project.title)
				} else {
					summary.project.title.clone()
				};

				Button(label)
					.aria_pressed(selected)
					.class("min-h-11 max-w-full rounded-full px-3 py-2 text-sm")
					.class(if selected {
						"bg-amber-700 font-semibold text-white"
					} else {
						"border border-stone-300 dark:border-stone-600"
					})
					.on_press(move || on_pick(id))
			})
			.collect::<Fragment>(),
	)
}
