//! `Choice`: one of a few things, as a radio group of framed options, such
//! as a plan, a role on a project or an organisation. Every form that asks
//! for one shares it, so choosing works and looks the same everywhere.

use leptoskit::native::Role;
use leptoskit::native::Tristate;
use leptoskit::prelude::*;

use super::KeyAction;
use super::focus_ring;
use super::problem_described;
use crate::style;

/// One of the things to choose from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choosable<T> {
	/// What's chosen.
	pub value: T,
	/// The end of its control's id, such as `developer`.
	pub key: String,
	/// What it's called.
	pub name: String,
}

/// The choice, from its form.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice<T> {
	/// What its controls' ids start with, such as `project-person-role`.
	pub id: String,
	/// What's being chosen, such as "Role".
	pub label: String,
	/// What there is to choose from, in order.
	pub options: Vec<Choosable<T>>,
	/// Which of them is chosen, if any.
	pub chosen: Option<T>,
	/// Whether one must be chosen.
	pub required: bool,
	/// What's wrong with the choice, such as none made: said under the
	/// options, and read with the one focus goes to.
	pub problem: Option<String>,
	/// What the choice means, said under the options and read with the one
	/// focus lands on.
	pub note: Option<String>,
	/// Whether it can be changed: not while its form is being sent.
	pub enabled: bool,
}

impl<T: Clone + PartialEq + Send + Sync + 'static> Choice<T> {
	/// The options as a radio group with its label over it, and what's wrong
	/// and what it means under it. `choose` changes the form, and Escape
	/// anywhere in it does `cancel`, when given. `focus` moves keyboard focus
	/// to the group's Tab stop once: the chosen option, or the first. `ring`
	/// is the screen's focus ring signal.
	pub fn build(
		&self,
		ring: RwSignal<Option<String>>,
		choose: impl Fn(T) + Clone + Send + Sync + 'static,
		cancel: Option<KeyAction>,
		focus: FocusRequest,
	) -> Element {
		let current = self
			.options
			.iter()
			.position(|option| Some(&option.value) == self.chosen.as_ref());
		let problem_id = format!("{}-problem", self.id);
		let note_id = format!("{}-note", self.id);
		// What the Tab stop is described by: the problem, then the note.
		let described: Vec<String> = self
			.problem
			.as_ref()
			.map(|_| problem_id.clone())
			.into_iter()
			.chain(self.note.as_ref().map(|_| note_id.clone()))
			.collect();
		// Busy, the choices keep focus and ignore presses, rather than go
		// away from under it.
		let enabled = self.enabled;
		let options = self
			.options
			.iter()
			.enumerate()
			.map(|(index, option)| {
				let selected = current == Some(index);
				// One Tab stop for the group, the checked option or else the
				// first; the arrow keys move between options and check the
				// one they reach.
				let stop = current.unwrap_or(0) == index;
				let id = format!("{}-{}", self.id, option.key);
				let mut control = Pressable(option.name.clone())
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
						let value = option.value.clone();
						move || {
							if enabled {
								choose(value.clone());
							}
						}
					})
					.child(super::choice_mark(selected))
					.child(Text(option.name.clone()));

				// Focus lands on the Tab stop, which reads what's wrong.
				if stop {
					control = control.focus_on(focus);

					if !described.is_empty() {
						control = control.aria_described_by(described.clone());
					}
				}

				focus_ring(ring, &id, control)
			})
			.collect::<Vec<_>>();
		let values: Vec<T> = self
			.options
			.iter()
			.map(|option| option.value.clone())
			.collect();
		// On a phone, a grid of two, or when there are three, a line they
		// share by the width of their names (`style::document_css`), so none
		// sits alone beside an empty cell, each name centred in its cell;
		// one column under 340px, where three names don't fit across, each
		// at the column's start so the rings line up (`style::document_css`);
		// in a row from 640px.
		let group = View()
			.class(if values.len() == 3 {
				"grid grid-cols-3 gap-2 sm:flex sm:flex-row sm:flex-wrap"
			} else {
				"grid grid-cols-2 gap-2 sm:flex sm:flex-row sm:flex-wrap"
			})
			.role(Role::RadioGroup)
			.accessibility_label(self.label.clone())
			.aria_required(self.required)
			.on_key(move |key| {
				if let Some(cancel) = &cancel
					&& key.is("Escape", false, false, false)
				{
					cancel();
					return EventOutcome::Handled;
				}

				if enabled && let Some(next) = super::radio_step(key, current, values.len()) {
					choose(values[next].clone());
					focus.request();
					return EventOutcome::Handled;
				}

				EventOutcome::Unhandled
			})
			.children(options);

		View()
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
					.map(|problem| problem_described(problem).id(problem_id)),
			)
			.children(
				self.note
					.clone()
					.map(|note| Text(note).id(note_id).class(style::MUTED)),
			)
	}
}
