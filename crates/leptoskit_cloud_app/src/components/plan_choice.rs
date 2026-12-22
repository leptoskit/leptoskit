//! `PlanChoice`: a plan from the catalogue and how many days it lasts. The
//! operator screen's three forms (an invite, letting someone in, a grant)
//! share it, so a plan is chosen the same way everywhere.

use std::sync::Arc;

use leptoskit::native::Keyboard;
use leptoskit::native::Role;
use leptoskit::native::SubmitLabel;
use leptoskit::native::Tristate;
use leptoskit::prelude::*;

use super::field_focused_hinted;
use super::focus_ring;
use super::problem_described;
use crate::console::Console;
use crate::style;

/// The longest a plan may be given for, in days: the server's limit.
pub const MAX_DAYS: u32 = leptoskit_cloud::operator::MAX_GRANT_DAYS;

/// Something a key does: submit the form, or close it.
pub type KeyAction = Arc<dyn Fn() + Send + Sync>;

/// Typed days as the server takes them: none when left empty, or a whole
/// number from 1 to [`MAX_DAYS`].
///
/// # Errors
///
/// The sentence the form shows for anything else.
pub fn plan_days(typed: &str) -> Result<Option<u32>, String> {
	let typed = typed.trim();

	if typed.is_empty() {
		return Ok(None);
	}

	typed
		.parse::<u32>()
		.ok()
		.filter(|days| (1..=MAX_DAYS).contains(days))
		.map(Some)
		.ok_or_else(|| "Days are a whole number from 1 to 3,650.".to_owned())
}

/// The chooser's state, from its form.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanChoice {
	/// What its controls' ids start with, such as `operator-invite`.
	pub id: String,
	/// What the plan is for, such as "Plan it grants (optional)".
	pub label: String,
	/// The catalogue's plans: slug and name.
	pub plans: Vec<(String, String)>,
	/// The plan chosen, if any.
	pub chosen: Option<String>,
	/// When a plan is optional, what choosing none is called, such as
	/// "No plan".
	pub none: Option<String>,
	/// The days, as typed.
	pub days: String,
	/// The days field's label, shown once a plan is chosen.
	pub days_label: String,
	/// What's wrong with the days.
	pub days_problem: Option<String>,
	/// What's wrong with the choice, such as none made: said under the
	/// choices, and read with the one focus goes to.
	pub problem: Option<String>,
	/// What the choice means, said under the choices and read with the one
	/// focus lands on, such as what the usual plan is.
	pub note: Option<String>,
	/// Moves focus to the days field, for a problem with them.
	pub days_focus: Option<FocusRequest>,
	/// Where Enter in the days field goes, when a field follows it: the
	/// key then says Next. With none, Enter sends the form.
	pub days_next: Option<FocusRequest>,
	/// Whether it can be changed: not while its form is being sent.
	pub enabled: bool,
}

impl PlanChoice {
	/// The choices as a radio group, then the days once a plan is chosen.
	/// `choose` and `type_days` change the form; Enter in the days field
	/// does `submit`, and Escape anywhere in it does `cancel`, when given.
	/// `focus` moves keyboard focus to the group's Tab stop once, when given:
	/// the chosen option, or the first.
	#[expect(
		clippy::too_many_lines,
		reason = "one group of options, its keys and its marks, in the order it draws"
	)]
	pub fn build(
		&self,
		console: &Console,
		choose: impl Fn(Option<String>) + Clone + Send + Sync + 'static,
		type_days: impl Fn(&str) + Send + Sync + 'static,
		submit: KeyAction,
		cancel: Option<KeyAction>,
		focus: Option<FocusRequest>,
	) -> Element {
		let order: Vec<(Option<String>, String)> = self
			.none
			.iter()
			.map(|none| (None, none.clone()))
			.chain(
				self.plans
					.iter()
					.map(|(slug, name)| (Some(slug.clone()), name.clone())),
			)
			.collect();
		let current = order.iter().position(|(slug, _)| *slug == self.chosen);
		// One Tab stop for the group, the checked option or else the first;
		// the arrow keys move between options and check the one they reach.
		let focus = focus.unwrap_or_default();
		let problem_id = format!("{}-plan-problem", self.id);
		let note_id = format!("{}-plan-note", self.id);
		// What the Tab stop is described by: the problem, then the note.
		let described: Vec<String> = self
			.problem
			.as_ref()
			.map(|_| problem_id.clone())
			.into_iter()
			.chain(self.note.as_ref().map(|_| note_id.clone()))
			.collect();
		let options = order
			.iter()
			.cloned()
			.enumerate()
			.map(|(index, (slug, name))| {
				let selected = slug == self.chosen;
				let stop = current.unwrap_or(0) == index;
				let id = format!("{}-plan-{}", self.id, slug.as_deref().unwrap_or("none"));
				// Busy, the choices keep focus and ignore presses, rather than
				// go away from under it.
				let enabled = self.enabled;
				let mut choice = Pressable(name.clone())
					.role(Role::Radio)
					.tab_index(if stop { 0 } else { -1 })
					.aria_busy(!enabled)
					.aria_checked(if selected {
						Tristate::True
					} else {
						Tristate::False
					})
					.class(if selected {
						style::CHOICE_SELECTED
					} else {
						style::CHOICE
					})
					.test_id(&id)
					.on_press({
						let choose = choose.clone();
						move || {
							if enabled {
								choose(slug.clone());
							}
						}
					})
					.child(crate::components::choice_mark(selected))
					.child(Text(name));

				// Focus lands on the Tab stop, which reads what's wrong.
				if stop {
					choice = choice.focus_on(focus);

					if !described.is_empty() {
						choice = choice.aria_described_by(described.clone());
					}
				}

				focus_ring(console.focus, &id, choice)
			})
			.collect::<Vec<_>>();
		let escape = cancel.clone();
		let enabled = self.enabled;
		let slugs: Vec<Option<String>> = order.into_iter().map(|(slug, _)| slug).collect();
		// On a phone, a grid of two, or when there are three, a line they
		// share by the width of their names (`style::document_css`), so none
		// sits alone beside an empty cell, each name centred in its cell;
		// one column under 340px, where three names don't fit across, each
		// at the column's start so the rings line up (`style::document_css`);
		// in a row from 640px.
		let group = View()
			.class(if slugs.len() == 3 {
				"grid grid-cols-3 gap-2 sm:flex sm:flex-row sm:flex-wrap"
			} else {
				"grid grid-cols-2 gap-2 sm:flex sm:flex-row sm:flex-wrap"
			})
			.role(Role::RadioGroup)
			.accessibility_label(self.label.clone())
			// Without a usual plan to fall back on, a plan must be chosen.
			.aria_required(self.none.is_none())
			.on_key(move |key| {
				if let Some(cancel) = &escape
					&& key.is("Escape", false, false, false)
				{
					cancel();
					return EventOutcome::Handled;
				}

				if enabled && let Some(next) = super::radio_step(key, current, slugs.len()) {
					choose(slugs[next].clone());
					focus.request();
					return EventOutcome::Handled;
				}

				EventOutcome::Unhandled
			})
			.children(options);
		let mut chooser = View()
			.class("flex-col gap-1.5 w-full")
			.child(
				Text(self.label.clone())
					.class(style::FIELD_LABEL_ABOVE)
					.aria_hidden(true),
			)
			.child(group)
			.children(
				self.problem
					.as_deref()
					.map(|problem| problem_described(problem).id(problem_id.clone())),
			)
			.children(
				self.note
					.clone()
					.map(|note| Text(note).id(note_id.clone()).class(style::MUTED)),
			);

		// Shown once a plan is chosen; where there's no usual plan to fall
		// back on, from the start, so the card's "for as long as you say"
		// has its field in sight.
		if self.chosen.is_some() || self.none.is_none() {
			let typing = console.typing;
			let next = self.days_next;
			let input = TextInput()
				.submit_label(if next.is_some() {
					SubmitLabel::Next
				} else {
					SubmitLabel::Go
				})
				.value(self.days.clone())
				.keyboard(Keyboard::Number)
				.autocomplete("off")
				.read_only(!self.enabled)
				.on_change(move |text: &str| type_days(text))
				.on_key(move |key| {
					if key.is("Enter", false, false, false) {
						match next {
							Some(next) => next.request(),
							None => submit(),
						}
						return EventOutcome::Handled;
					}

					if let Some(cancel) = &cancel
						&& key.is("Escape", false, false, false)
					{
						cancel();
						return EventOutcome::Handled;
					}

					EventOutcome::Unhandled
				})
				.on(NativeEventSlot::Focus, move |_| {
					typing.set(true);
					EventOutcome::Unhandled
				})
				.on(NativeEventSlot::Blur, move |_| {
					typing.set(false);
					EventOutcome::Unhandled
				});
			let input = match self.days_focus {
				Some(days) => input.focus_on(days),
				None => input,
			};
			// A count: in the mono face and as wide as Operator's other counts.
			let input = input.class(style::MONO).class(style::NUMBER_INPUT);

			chooser = chooser.child(
				field_focused_hinted(
					&format!("{}-days", self.id),
					&self.days_label,
					input,
					self.days_problem.as_deref(),
					// What an empty field means stays said as it's typed in,
					// as the invite's expiry says it.
					Text("Left empty, it lasts until it's revoked.").class(style::MUTED),
				)
				// A field of its own under the choices, as far from them as
				// the form's fields are from each other.
				.class("mt-3"),
			);
		}

		chooser
	}
}

#[cfg(test)]
mod tests {
	use super::plan_days;

	#[test]
	fn days_are_a_whole_number_from_one_to_ten_years() {
		assert_eq!(plan_days(""), Ok(None));
		assert_eq!(plan_days(" 30 "), Ok(Some(30)));
		assert_eq!(plan_days("3650"), Ok(Some(3_650)));
		assert!(plan_days("0").is_err());
		assert!(plan_days("3651").is_err());
		assert!(plan_days("a month").is_err());
	}
}
