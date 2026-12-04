//! Pieces every screen builds from: a section, a field, a row, and a way to
//! send a field with Enter.

use leptoskit_auth::ErrorResponse;
use leptoskit_native::Element;
use leptoskit_native::EventOutcome;
use leptoskit_native::KeyPress;
use leptoskit_native::components::Alert;
use leptoskit_native::components::Button;
use leptoskit_native::components::Heading;
use leptoskit_native::components::Status;
use leptoskit_native::components::Text;
use leptoskit_native::components::View;

use crate::Element as Part;
use crate::use_appearance;
use crate::use_messages;

/// A part of a page, such as "Email addresses": its title and description
/// beside (or above) what it holds.
pub(crate) fn section(
	title: String,
	description: String,
	body: impl IntoIterator<Item = Element>,
) -> Element {
	let appearance = use_appearance();

	View()
		.class(appearance.class(Part::Section))
		.child(
			View()
				.class(appearance.class(Part::SectionHeader))
				.child(Heading(3, title).class(appearance.class(Part::SectionTitle)))
				.child(Text(description).class(appearance.class(Part::SectionDescription))),
		)
		.child(
			View()
				.class(appearance.class(Part::SectionBody))
				.children(body),
		)
}

/// A labelled field around `input`.
pub(crate) fn field(label: String, input: Element) -> Element {
	let appearance = use_appearance();

	View()
		.class(appearance.class(Part::Field))
		.child(Text(label).class(appearance.class(Part::Label)))
		.child(input)
}

/// What went wrong, if anything.
pub(crate) fn problem(error: Option<ErrorResponse>) -> Option<Element> {
	let appearance = use_appearance();
	let messages = use_messages();

	error.map(|error| Alert(messages.error(&error)).class(appearance.class(Part::Alert)))
}

/// What a section shows while its list hasn't come: what went wrong, and
/// a button that tries again, or that it's loading.
pub(crate) fn unloaded(
	error: Option<ErrorResponse>,
	retry: impl Fn() + Send + Sync + 'static,
) -> Element {
	let appearance = use_appearance();
	let messages = use_messages();

	match error {
		Some(error) => View()
			.class(appearance.class(Part::Form))
			.child(Alert(messages.error(&error)).class(appearance.class(Part::Alert)))
			.child(
				Button(messages.try_again())
					.on_press(retry)
					.class(appearance.class(Part::SecondaryButton)),
			),
		None => Status(messages.loading()).class(appearance.class(Part::Loading)),
	}
}

/// A small label, such as "Primary".
pub(crate) fn badge(label: String) -> Element {
	Text(label).class(use_appearance().class(Part::Badge))
}

/// One thing in a section: its title with any badges, the lines under it,
/// and its buttons.
pub(crate) fn row(
	title: String,
	badges: impl IntoIterator<Item = String>,
	details: impl IntoIterator<Item = String>,
	actions: impl IntoIterator<Item = Element>,
) -> Element {
	let appearance = use_appearance();
	let actions: Vec<Element> = actions.into_iter().collect();
	let text = View()
		.class(appearance.class(Part::RowText))
		.child(
			View()
				.class(appearance.class(Part::RowHeading))
				.child(Text(title).class(appearance.class(Part::RowTitle)))
				.children(badges.into_iter().map(badge)),
		)
		.children(
			details
				.into_iter()
				.map(|detail| Text(detail).class(appearance.class(Part::RowDetail))),
		);

	View()
		.class(appearance.class(Part::Row))
		.child(text)
		.children((!actions.is_empty()).then(|| {
			View()
				.class(appearance.class(Part::RowActions))
				.children(actions)
		}))
}

/// A key handler that runs `send` when Enter is pressed, for a field that
/// sends its form.
pub(crate) fn on_enter(
	send: impl Fn() + Send + Sync + 'static,
) -> impl Fn(&KeyPress) -> EventOutcome + Send + Sync + 'static {
	move |press| {
		if press.key == "Enter" && !press.shift && !press.ctrl && !press.alt && !press.meta {
			send();
			EventOutcome::Handled
		} else {
			EventOutcome::Unhandled
		}
	}
}
