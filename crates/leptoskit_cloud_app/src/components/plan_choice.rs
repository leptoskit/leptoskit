//! `PlanChoice`: a plan from the catalogue and how many days it lasts. The
//! operator screen's three forms (an invite, letting someone in, a grant)
//! share it, so a plan is chosen the same way everywhere.

use std::sync::Arc;

use leptoskit::native::Keyboard;
use leptoskit::native::SubmitLabel;
use leptoskit::prelude::*;

use super::Choice;
use super::Choosable;
use super::field_focused_hinted;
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
	pub fn build(
		&self,
		console: &Console,
		choose: impl Fn(Option<String>) + Clone + Send + Sync + 'static,
		type_days: impl Fn(&str) + Send + Sync + 'static,
		submit: KeyAction,
		cancel: Option<KeyAction>,
		focus: Option<FocusRequest>,
	) -> Element {
		let mut chooser = Choice {
			id: format!("{}-plan", self.id),
			label: self.label.clone(),
			options: self
				.none
				.iter()
				.map(|none| Choosable {
					value: None,
					key: "none".to_owned(),
					name: none.clone(),
				})
				.chain(self.plans.iter().map(|(slug, name)| Choosable {
					value: Some(slug.clone()),
					key: slug.clone(),
					name: name.clone(),
				}))
				.collect(),
			// With no usual plan to fall back on, none chosen is no option
			// chosen.
			chosen: Some(self.chosen.clone()),
			// Without a usual plan to fall back on, a plan must be chosen.
			required: self.none.is_none(),
			problem: self.problem.clone(),
			note: self.note.clone(),
			enabled: self.enabled,
		}
		.build(
			console.focus,
			choose,
			cancel.clone(),
			focus.unwrap_or_default(),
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
