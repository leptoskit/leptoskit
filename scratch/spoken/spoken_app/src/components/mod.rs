//! Pieces every page shares.

use leptoskit::prelude::*;
use leptoskit::reactive::RwSignal;

/// The classes of a plain button.
pub const BUTTON: &str = "rounded-lg bg-indigo-700 px-4 py-3 text-white min-h-12";
/// The classes of a text field.
pub const FIELD: &str =
	"rounded-lg border border-slate-500 bg-white px-3 h-12 w-full text-slate-900";

/// A page: its title, what the last action did, and its parts. The line about
/// the last action is plain text on purpose, so a screen reader says nothing
/// about it by itself.
pub fn page(
	title: &str,
	last: RwSignal<String>,
	parts: impl IntoIterator<Item = Element>,
) -> Element {
	View()
		.class("gap-5 p-5 bg-white text-slate-900")
		.child(Heading(1, title.to_owned()).class("text-3xl font-bold"))
		.child(
			Text(move || format!("Last action: {}", last.get()))
				.id("last-action")
				.class("text-base text-slate-700"),
		)
		.children(parts)
}

/// A second-level heading.
pub fn section(title: &str) -> Element {
	Heading(2, title.to_owned()).class("text-xl font-semibold pt-3")
}

/// The signal behind the line about the last action.
pub fn last_action() -> RwSignal<String> {
	remember(|| "none".to_owned())
}
