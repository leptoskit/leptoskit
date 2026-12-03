//! `PlanChoice`: a plan from the catalogue and how many days it lasts. The
//! operator screen's three forms (an invite, letting someone in, a grant)
//! share it, so a plan is chosen the same way everywhere.

use std::sync::Arc;

use leptoskit::native::Keyboard;
use leptoskit::native::Role;
use leptoskit::native::Tristate;
use leptoskit::prelude::*;

use super::field;
use super::focus_ring;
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
	/// Whether it can be changed: not while its form is being sent.
	pub enabled: bool,
}

impl PlanChoice {
	/// The choices as a radio group, then the days once a plan is chosen.
	/// `choose` and `type_days` change the form; Enter in the days field
	/// does `submit`, and Escape anywhere in it does `cancel`, when given.
	/// `focus` moves keyboard focus to the chosen option once, when given.
	pub fn build(
		&self,
		console: &Console,
		choose: impl Fn(Option<String>) + Clone + Send + Sync + 'static,
		type_days: impl Fn(&str) + Send + Sync + 'static,
		submit: KeyAction,
		cancel: Option<KeyAction>,
		focus: Option<FocusRequest>,
	) -> Element {
		let options = self
			.none
			.iter()
			.map(|none| (None, none.clone()))
			.chain(
				self.plans
					.iter()
					.map(|(slug, name)| (Some(slug.clone()), name.clone())),
			)
			.map(|(slug, name)| {
				let selected = slug == self.chosen;
				let id = format!("{}-plan-{}", self.id, slug.as_deref().unwrap_or("none"));
				let mut choice = Pressable(name.clone())
					.role(Role::Radio)
					.enabled(self.enabled)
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
						move || choose(slug.clone())
					})
					.children(selected.then(|| Text("✓").aria_hidden(true)))
					.child(Text(name));

				if selected && let Some(request) = focus {
					choice = choice.focus_on(request);
				}

				focus_ring(console.focus, &id, choice)
			});
		let escape = cancel.clone();
		let group = View()
			.class("flex-row flex-wrap gap-2")
			.role(Role::RadioGroup)
			.accessibility_label(self.label.clone())
			.on_key(move |key| {
				if let Some(cancel) = &escape
					&& key.is("Escape", false, false, false)
				{
					cancel();
					return EventOutcome::Handled;
				}

				EventOutcome::Unhandled
			})
			.children(options);
		let mut chooser = View()
			.class("flex-col gap-1.5 w-full")
			.child(
				Text(self.label.clone())
					.class(style::LABEL)
					.aria_hidden(true),
			)
			.child(group);

		if self.chosen.is_some() {
			let typing = console.typing;
			let input = TextInput()
				.value(self.days.clone())
				.keyboard(Keyboard::Number)
				.placeholder("Until it's taken away")
				.autocomplete("off")
				.enabled(self.enabled)
				.on_change(move |text: &str| type_days(text))
				.on_key(move |key| {
					if key.is("Enter", false, false, false) {
						submit();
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

			chooser = chooser.child(
				field(
					&format!("{}-days", self.id),
					&self.days_label,
					input,
					self.days_problem.as_deref(),
				)
				.class("max-w-[240px]"),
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
