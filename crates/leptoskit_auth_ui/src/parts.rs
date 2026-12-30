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
				.map(|c| {
					if c.is_alphanumeric() {
						c.to_ascii_lowercase()
					} else {
						'-'
					}
				})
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

		input
			.aria_invalid(self.invalid())
			.aria_described_by(described)
	}

	/// What went wrong, for under the field. A refusal moves focus to the
	/// field, whose description says it then, so it's plain words, heard
	/// once; but when it was sent with Enter in the field, focus is there
	/// already and doesn't move, so it's an alert ([`focus_stays`]).
	pub(crate) fn said(&self) -> Option<Element> {
		let appearance = use_appearance();

		self.words.clone().map(|words| {
			// The same box either way, its words inside it, as an alert's are.
			let said = if focus_stays(self.id) {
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
	marked_row(None, title, badges, details, actions)
}

/// A [`row`] with `mark`, such as a person's picture, before its words.
pub(crate) fn marked_row(
	mark: Option<Element>,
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
		.children(mark)
		.child(text)
		.children((!actions.is_empty()).then(|| {
			View()
				.class(appearance.class(Part::RowActions))
				.children(actions)
		}))
}

/// Where a form was sent from.
#[derive(Debug, Clone, Copy)]
enum SentFrom {
	/// Its button.
	Button,
	/// Enter in its only field that can be refused, where focus already is.
	OnlyField,
	/// Enter in one of its fields, named by the id of the field's refusal,
	/// when the form has more than one that can be refused.
	Field(&'static str),
}

/// Where the latest form was sent from. A refusal of what was typed is said
/// differently when focus won't move to it ([`FieldRefusal::said`]). One for
/// every form, as one is sent at a time.
static SENT_FROM: std::sync::Mutex<SentFrom> = std::sync::Mutex::new(SentFrom::Button);

fn sent_from(from: SentFrom) {
	if let Ok(mut sent) = SENT_FROM.lock() {
		*sent = from;
	}
}

/// Whether focus stays where the form was sent from when the field whose
/// refusal is `id` is refused: the form was sent with Enter in that field,
/// or in the form's only field ([`on_enter`]).
fn focus_stays(id: &str) -> bool {
	SENT_FROM.lock().is_ok_and(|sent| match *sent {
		SentFrom::Field(field) => field == id,
		SentFrom::OnlyField => true,
		SentFrom::Button => false,
	})
}

/// `send`, for a form's button: the form was sent from the button, so a
/// refusal of a field moves focus there ([`FieldRefusal::said`]).
pub(crate) fn pressed(
	send: impl Fn() + Send + Sync + 'static,
) -> impl Fn() + Send + Sync + 'static {
	move || {
		sent_from(SentFrom::Button);
		send();
	}
}

/// A key handler that runs `send` when Enter is pressed, for a form's only
/// field that can be refused, or a field of a form that has none.
pub(crate) fn on_enter(
	send: impl Fn() + Send + Sync + 'static,
) -> impl Fn(&KeyPress) -> EventOutcome + Send + Sync + 'static {
	enter(SentFrom::OnlyField, send)
}

/// [`on_enter`] for one of several fields of a form, whose refusal is
/// `refusal` (the id its [`FieldRefusal`] gives, or `""` for a field that
/// isn't refused): a refusal of another field moves focus there, so it
/// isn't said as an alert as well.
pub(crate) fn on_enter_in(
	refusal: &'static str,
	send: impl Fn() + Send + Sync + 'static,
) -> impl Fn(&KeyPress) -> EventOutcome + Send + Sync + 'static {
	enter(SentFrom::Field(refusal), send)
}

fn enter(
	from: SentFrom,
	send: impl Fn() + Send + Sync + 'static,
) -> impl Fn(&KeyPress) -> EventOutcome + Send + Sync + 'static {
	move |press| {
		if press.key == "Enter" && !press.shift && !press.ctrl && !press.alt && !press.meta {
			sent_from(from);
			send();
			EventOutcome::Handled
		} else {
			EventOutcome::Unhandled
		}
	}
}

/// The wait between codes sent to one address, as the sign-in page keeps
/// it: for [`RESEND_AFTER`] seconds after a code went, a press of "Send a
/// new code" says how long is left instead of sending, so a person never
/// meets the network's rate limit by pressing again.
#[derive(Clone, Copy)]
pub(crate) struct ResendWait {
	/// Seconds until another code may go.
	left: leptoskit_reactive::RwSignal<u32>,
	/// Which countdown is current, so a newer send stops an older one.
	generation: leptoskit_reactive::RwSignal<u64>,
	/// Whether "Send a new code" was pressed during this wait: the wait is
	/// shown, counting down, from then until the next code goes.
	shown: leptoskit_reactive::RwSignal<bool>,
	/// What's being said aloud, for a moment.
	said: leptoskit_reactive::RwSignal<Option<String>>,
	/// Which of the things said is current, so an older one's silence
	/// doesn't cut a newer one short.
	said_generation: leptoskit_reactive::RwSignal<u64>,
}

/// Seconds between codes to one address, as the sign-in page waits.
pub(crate) const RESEND_AFTER: u32 = 30;

impl ResendWait {
	pub(crate) fn new() -> Self {
		Self {
			left: leptoskit_reactive::RwSignal::new(0),
			generation: leptoskit_reactive::RwSignal::new(0),
			shown: leptoskit_reactive::RwSignal::new(false),
			said: leptoskit_reactive::RwSignal::new(None),
			said_generation: leptoskit_reactive::RwSignal::new(0),
		}
	}

	/// A code just went: the wait starts again.
	pub(crate) fn sent(&self) {
		use leptoskit_reactive::GetUntracked;
		use leptoskit_reactive::Set;
		use leptoskit_reactive::Update;

		self.said.set(None);
		self.shown.set(false);
		self.left.set(RESEND_AFTER);
		self.generation
			.update(|generation| *generation = generation.wrapping_add(1));
		let this = *self;
		let generation = self.generation.get_untracked();
		leptoskit_reactive::spawn_local(async move {
			loop {
				let slept = leptoskit_query::try_sleep(std::time::Duration::from_secs(1))
					.await
					.is_ok();
				if this.generation.try_get_untracked() != Some(generation) {
					return;
				}

				// Without a timer there's no counting down: the server's
				// own limit is the wait then.
				let left = if slept {
					this.left.get_untracked().saturating_sub(1)
				} else {
					0
				};

				this.left.set(left);
				if left == 0 {
					// Whoever pressed during the wait hears that it's over.
					if this.shown.get_untracked() {
						let messages = use_messages();
						this.say(move |_| messages.resend_ready());
					}
					return;
				}
			}
		});
	}

	/// Says `words` aloud once, through a status nobody sees, then clears
	/// it, so reading the page back later finds the figure on screen, not
	/// a stale one. The status is emptied for a moment first, so a second
	/// press with the same words is said again; the words are made then,
	/// from the seconds left at that moment, so they say what the figure on
	/// screen says.
	fn say(&self, words: impl FnOnce(u32) -> String + 'static) {
		use leptoskit_reactive::GetUntracked;
		use leptoskit_reactive::Set;
		use leptoskit_reactive::Update;

		self.said.set(None);
		self.said_generation
			.update(|generation| *generation = generation.wrapping_add(1));
		let this = *self;
		let generation = self.said_generation.get_untracked();
		leptoskit_reactive::spawn_local(async move {
			let current = || this.said_generation.try_get_untracked() == Some(generation);
			let slept = leptoskit_query::try_sleep(std::time::Duration::from_millis(150))
				.await
				.is_ok();
			if !current() {
				return;
			}

			this.said.set(Some(words(this.left.get_untracked())));
			if slept
				&& leptoskit_query::try_sleep(std::time::Duration::from_secs(3))
					.await
					.is_ok() && current()
			{
				this.said.set(None);
			}
		});
	}

	/// `send`, for "Send a new code": during the wait it says how long is
	/// left instead.
	pub(crate) fn press(
		&self,
		send: impl Fn() + Send + Sync + 'static,
	) -> impl Fn() + Send + Sync + 'static {
		use leptoskit_reactive::GetUntracked;
		use leptoskit_reactive::Set;

		let this = *self;
		move || {
			let left = this.left.get_untracked();

			if left > 0 {
				this.shown.set(true);
				let messages = use_messages();
				this.say(move |left| match left {
					0 => messages.resend_ready(),
					left => messages.resend_wait_said(left),
				});
			} else {
				send();
			}
		}
	}

	/// The wait, under the buttons, once a press came during it: the time
	/// left, counting down to the second, then "You can send a new one
	/// now.", as words on the page that reading finds as they are. Beside
	/// them a status nobody sees says the press's words, and the end of the
	/// wait, once each as they come. Before a press both take no room, as
	/// [`notice`] doesn't.
	pub(crate) fn status(&self) -> Element {
		use leptoskit_reactive::Get;

		let shown = self.shown.get();
		let left = self.left.get();
		let seen = shown.then(|| match left {
			0 => use_messages().resend_ready(),
			left => use_messages().resend_wait(left),
		});

		// A reader reads the figure as a clock time, so while it counts it
		// reads the time in words instead ("24 seconds").
		let read = (shown && left > 0).then(|| use_messages().resend_wait_said(left));
		let hidden = "absolute h-px w-px overflow-hidden";
		let appearance = use_appearance();
		let hint = || appearance.class(Part::Hint);
		// Where the line holds the clock as the messages write it, only the
		// clock is hidden from reading and the words for it sit beside it,
		// so a touch reader finds the line where it's seen; a line an app
		// words its own way is read in its said words instead.
		let clock = format!("{}:{:02}", left / 60, left % 60);

		let line = match (&seen, &read) {
			(Some(words), Some(said)) => {
				// "You can send a new one in" is shown and said alike; what
				// follows it is "0:28." to the eye and "28 seconds." aloud.
				let shared = words
					.find(&clock)
					.map(|at| words[..at].trim_end())
					.filter(|before| !before.is_empty() && said.starts_with(before));
				match shared {
					Some(before) => View()
						.class("flex-row flex-wrap gap-x-1")
						.child(Text(before.to_owned()).class(hint()))
						.child(
							Text(words[before.len()..].trim_start().to_owned())
								.class(hint())
								.aria_hidden(true),
						)
						.child(Text(said[before.len()..].trim_start().to_owned()).class(hidden)),
					None => View()
						.child(Text(words.clone()).class(hint()).aria_hidden(true))
						.child(Text(said.clone()).class(hidden)),
				}
			}
			(Some(words), None) => View().child(Text(words.clone()).class(hint())),
			(None, _) => View().child(Text(String::new()).class(hidden)),
		};

		View()
			.class(if seen.is_some() { "" } else { hidden })
			// Named, so an app's own look can set it close under the buttons
			// it answers.
			.test_id("resend-wait")
			.child(Status(self.said.get().unwrap_or_default()).class(hidden))
			.child(line)
	}
}

/// A pick-one group named `name`, of `count` options drawn by `option`
/// (given its index and whether it's checked): each a radio that says
/// whether it's checked, the checked one alone in the Tab order, and the
/// arrow keys moving between them, checking as they go, as
/// [`section_tabs`] moves between tabs. `focus` is kept across draws, so
/// the newly checked option takes focus. `class` lays the options out.
pub(crate) fn pick_one(
	name: String,
	class: &str,
	count: usize,
	checked: usize,
	focus: leptoskit_native::FocusRequest,
	check: impl Fn(usize) + Send + Sync + 'static,
	option: impl Fn(usize, bool) -> Element,
) -> Element {
	use leptoskit_native::Role;

	View()
		.class(class)
		// A look may draw the unchecked options as empty rings.
		.test_id("pick-one")
		.role(Role::RadioGroup)
		.aria_label(name)
		.on_key(move |press: &KeyPress| {
			if press.shift || press.ctrl || press.alt || press.meta || count == 0 {
				return EventOutcome::Unhandled;
			}
			let next = match press.key.as_str() {
				"ArrowRight" | "ArrowDown" => (checked + 1) % count,
				"ArrowLeft" | "ArrowUp" => (checked + count - 1) % count,
				_ => return EventOutcome::Unhandled,
			};

			check(next);
			focus.request();
			EventOutcome::Handled
		})
		.children((0..count).map(|index| {
			let on = index == checked;
			let radio = option(index, on)
				.role(Role::Radio)
				.aria_checked(on)
				.tab_index(if on { 0 } else { -1 });

			if on { radio.focus_on(focus) } else { radio }
		}))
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
