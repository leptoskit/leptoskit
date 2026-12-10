//! Pieces every screen builds from: a section, a field, a row, and a way to
//! send a field with Enter.

use leptoskit_auth::ErrorResponse;
use leptoskit_native::Element;
use leptoskit_native::EventOutcome;
use leptoskit_native::KeyPress;
use leptoskit_native::NativeKind;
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
	section_titled(Heading(3, title), description, body)
}

/// [`section`], whose title takes `focus` when it's asked for: where a
/// row's button goes with its row (a device signed out, an app's access
/// ended) and the section has no button of its own to go to, focus goes
/// to the section's title rather than to the page.
pub(crate) fn section_focusing(
	title: String,
	description: String,
	body: impl IntoIterator<Item = Element>,
	focus: leptoskit_native::FocusRequest,
) -> Element {
	section_titled(
		Heading(3, title).tab_index(-1).focus_on(focus),
		description,
		body,
	)
}

fn section_titled(
	title: Element,
	description: String,
	body: impl IntoIterator<Item = Element>,
) -> Element {
	let appearance = use_appearance();
	let body: Vec<Element> = body.into_iter().collect();

	// A section with nothing under its words, such as one that only says
	// why something can't be done, has no body: an empty one would only
	// add its spacing.
	View()
		.class(appearance.class(Part::Section))
		.child(
			View()
				.class(appearance.class(Part::SectionHeader))
				.child(title.class(appearance.class(Part::SectionTitle)))
				.child(Text(description).class(appearance.class(Part::SectionDescription))),
		)
		.children((!body.is_empty()).then(|| {
			View()
				.class(appearance.class(Part::SectionBody))
				.children(body)
		}))
}

/// A confirmation, such as "Saved.": a polite status that's always there,
/// empty until it has something to say, so its words are announced as they
/// arrive, which a status mounted with its words already in it isn't.
/// Empty, it takes no room.
pub(crate) fn notice(text: Option<String>) -> Element {
	match text {
		Some(text) => Status(text).class(use_appearance().class(Part::Notice)),
		None => Status("").class("absolute h-px w-px overflow-hidden"),
	}
}

/// A labelled field around `input`: a text field, or a wrapper holding one
/// with its hint. The label names the field by id, so in a browser it's
/// the field's `<label>` and a tap on it puts the cursor in the field.
pub(crate) fn field(label: String, input: Element) -> Element {
	let appearance = use_appearance();
	let (input, label_id) = labelled(input, &label);
	let mut label = Text(label).class(appearance.class(Part::Label));

	if let Some(id) = label_id {
		label = label.id(id);
	}

	View()
		.class(appearance.class(Part::Field))
		.child(label)
		.child(input)
}

/// `element`, or the text field it wraps, named by the label `label`: the
/// field keeps its id, or gets one from the label's words, and the label's
/// id is returned.
fn labelled(mut element: Element, label: &str) -> (Element, Option<String>) {
	if takes_text(element.kind) {
		let id = element.props.id.clone().unwrap_or_else(|| {
			let words: String = label
				.chars()
				.map(|c| if c.is_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
				.collect();
			format!("lk-field-{}", words.trim_matches('-'))
		});
		let label_id = format!("{id}-label");
		return (
			element.id(id).aria_labelled_by([label_id.clone()]),
			Some(label_id),
		);
	}

	let Some(index) = element
		.children
		.iter()
		.position(|child| takes_text(child.kind))
	else {
		return (element, None);
	};
	let (child, label_id) = labelled(element.children.remove(index), label);
	element.children.insert(index, child);
	(element, label_id)
}

/// Whether a field of `kind` is typed into.
fn takes_text(kind: NativeKind) -> bool {
	matches!(
		kind,
		NativeKind::TextInput
			| NativeKind::TextArea
			| NativeKind::PasswordInput
			| NativeKind::NumberInput
	)
}

/// What went wrong, if anything.
pub(crate) fn problem(error: Option<ErrorResponse>) -> Option<Element> {
	let appearance = use_appearance();
	let messages = use_messages();

	error.map(|error| Alert(messages.error(&error)).class(appearance.class(Part::Alert)))
}

/// The refusals of a code someone typed.
pub(crate) const CODE_REFUSALS: &[&str] = &["invalid_code"];
/// The refusals of an email address someone typed.
pub(crate) const EMAIL_REFUSALS: &[&str] = &[
	"invalid_email",
	"already_added",
	"email_in_use",
	"address_not_allowed",
];
/// The refusals of a password someone typed.
pub(crate) const PASSWORD_REFUSALS: &[&str] = &["invalid_password", "weak_password"];

/// Whether `error` refuses what was typed into a field whose refusals are
/// `codes`.
pub(crate) fn refuses(error: Option<&ErrorResponse>, codes: &[&str]) -> bool {
	error.is_some_and(|error| codes.contains(&error.error.as_str()))
}

/// What a form's refusal means for one of its fields.
///
/// A refusal of what was typed (a wrong code, an address that isn't one or
/// is taken, a password or a name the rules refuse) is the field's: it's
/// said under the field, which is marked invalid and names it as its
/// description. Any other, such as a rate limit or a server that couldn't
/// be reached, is the form's own ([`form_problem`]): nothing in the field
/// is wrong, so the field is left as it was typed.
pub(crate) struct FieldRefusal {
	words: Option<String>,
	id: &'static str,
}

impl FieldRefusal {
	/// `error`, when it refuses what was typed into a field whose refusals
	/// are `codes`; `id` is what the field names as its description.
	pub(crate) fn of(error: Option<&ErrorResponse>, codes: &[&str], id: &'static str) -> Self {
		let words = refuses(error, codes)
			.then(|| error.map(|error| use_messages().error(error)))
			.flatten();
		Self { words, id }
	}

	/// The same refusal in `words`, said for this field's kind of code or
	/// value rather than in the shared words for its code.
	pub(crate) fn saying_instead(mut self, words: String) -> Self {
		if self.words.is_some() {
			self.words = Some(words);
		}
		self
	}

	/// What went wrong with what was typed, said by the form itself, such
	/// as a password shorter than the rules allow.
	pub(crate) fn saying(words: Option<String>, id: &'static str) -> Self {
		Self { words, id }
	}

	/// Whether the field is marked invalid.
	pub(crate) fn invalid(&self) -> bool {
		self.words.is_some()
	}

	/// `input`, marked invalid and described by what went wrong when that
	/// was the field's, and by `also` (a hint or a notice about it).
	pub(crate) fn mark(&self, input: Element, also: &[&str]) -> Element {
		let described: Vec<String> = self
			.words
			.as_ref()
			.map(|_| self.id)
			.into_iter()
			.chain(also.iter().copied())
			.map(str::to_owned)
			.collect();

		input.aria_invalid(self.invalid()).aria_described_by(described)
	}

	/// What went wrong, for under the field. A refusal moves focus to the
	/// field, whose description says it then, so it's plain words, heard
	/// once; but when it was sent with Enter in the field, focus is there
	/// already and doesn't move, so it's an alert ([`sent_from_field`]).
	pub(crate) fn said(&self) -> Option<Element> {
		let appearance = use_appearance();

		self.words.clone().map(|words| {
			// The same box either way, its words inside it, as an alert's are.
			let said = if sent_from_field() {
				Alert(words)
			} else {
				View().child(Text(words))
			};
			said.id(self.id).class(appearance.class(Part::FieldError))
		})
	}
}

/// A form's own refusal: `error`, unless it refuses what was typed into
/// one of the form's fields, whose refusals are `fields`, where
/// [`FieldRefusal`] says it.
pub(crate) fn form_problem(error: Option<ErrorResponse>, fields: &[&[&str]]) -> Option<Element> {
	error
		.filter(|error| !fields.iter().any(|codes| refuses(Some(error), codes)))
		.and_then(|error| problem(Some(error)))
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

/// Whether the latest form was sent with Enter in one of its fields,
/// where focus already is, rather than with its button: a refusal of what
/// was typed is said differently then ([`FieldRefusal::said`]). One for
/// every form, as one is sent at a time.
static FROM_FIELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// [`FROM_FIELD`].
fn sent_from_field() -> bool {
	FROM_FIELD.load(std::sync::atomic::Ordering::Relaxed)
}

/// `send`, for a form's button: the form was sent from the button, so a
/// refusal of a field moves focus there ([`FieldRefusal::said`]).
pub(crate) fn pressed(send: impl Fn() + Send + Sync + 'static) -> impl Fn() + Send + Sync + 'static {
	move || {
		FROM_FIELD.store(false, std::sync::atomic::Ordering::Relaxed);
		send();
	}
}

/// A key handler that runs `send` when Enter is pressed, for a field that
/// sends its form.
pub(crate) fn on_enter(
	send: impl Fn() + Send + Sync + 'static,
) -> impl Fn(&KeyPress) -> EventOutcome + Send + Sync + 'static {
	move |press| {
		if press.key == "Enter" && !press.shift && !press.ctrl && !press.alt && !press.meta {
			FROM_FIELD.store(true, std::sync::atomic::Ordering::Relaxed);
			send();
			EventOutcome::Handled
		} else {
			EventOutcome::Unhandled
		}
	}
}

/// The tabs between a drop-in page's sections, such as Profile and
/// Security: a tab list named `name`, each section a tab that says whether
/// it's chosen and which panel it shows (`panel`), the chosen one alone in
/// the Tab order, and the arrow keys moving between them, choosing as they
/// go. `focus` is kept across draws, so the newly chosen tab takes focus.
pub(crate) fn section_tabs(
	name: String,
	labels: &[String],
	showing: usize,
	pages: leptoskit_reactive::RwSignal<usize>,
	focus: leptoskit_native::FocusRequest,
	panel: &str,
) -> Element {
	use leptoskit_native::Role;
	use leptoskit_reactive::Set;

	let appearance = use_appearance();
	let count = labels.len();

	View()
		.class(appearance.class(Part::Navigation))
		.role(Role::TabList)
		.aria_label(name)
		.on_key(move |press: &KeyPress| {
			if press.shift || press.ctrl || press.alt || press.meta || count == 0 {
				return EventOutcome::Unhandled;
			}
			let next = match press.key.as_str() {
				"ArrowRight" | "ArrowDown" => (showing + 1) % count,
				"ArrowLeft" | "ArrowUp" => (showing + count - 1) % count,
				"Home" => 0,
				"End" => count - 1,
				_ => return EventOutcome::Unhandled,
			};
			pages.set(next);
			focus.request();
			EventOutcome::Handled
		})
		.children(labels.iter().enumerate().map(|(index, label)| {
			let current = index == showing;
			let tab = Button(label.clone())
				.role(Role::Tab)
				.aria_selected(current)
				.aria_controls([panel.to_owned()])
				.tab_index(if current { 0 } else { -1 })
				.on_press(move || pages.set(index))
				.class(appearance.class(if current {
					Part::NavigationItemActive
				} else {
					Part::NavigationItem
				}));

			if current { tab.focus_on(focus) } else { tab }
		}))
}
