//! Choosing one of a few: a button showing the choice, which opens a menu
//! of the others, such as a member's role or how people at a domain join.

use leptoskit_auth::RoleInfo;
use leptoskit_native::Current;
use leptoskit_native::Element;
use leptoskit_native::FocusRequest;
use leptoskit_native::Placement;
use leptoskit_native::Role;
use leptoskit_native::components::Button;
use leptoskit_native::components::Popover;
use leptoskit_native::components::Pressable;
use leptoskit_native::components::Text;
use leptoskit_reactive::Get;
use leptoskit_reactive::GetUntracked;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::Set;
use leptoskit_reactive::With;

use crate::Element as Part;
use crate::use_appearance;
use crate::use_messages;

/// Which menu is open, by its button's `id`: one at a time. A pick closes
/// its menu and takes focus back to the chooser's button, so it isn't lost
/// with the menu.
#[derive(Clone, Copy)]
pub(super) struct OpenMenu {
	open: RwSignal<Option<String>>,
	/// The chooser whose menu a pick closed last.
	picked: RwSignal<Option<String>>,
	/// Moves focus, once, to that chooser's button.
	back: FocusRequest,
}

impl OpenMenu {
	/// No menu open.
	pub(super) fn new() -> Self {
		Self {
			open: RwSignal::new(None),
			picked: RwSignal::new(None),
			back: FocusRequest::new(),
		}
	}

	/// Opens the menu of the button `id`, or closes every menu.
	pub(super) fn set(&self, id: Option<String>) {
		self.open.set(id);
	}
}

/// One entry of a [`choice_menu`].
pub(super) struct Choice<T> {
	/// What it's called.
	pub(super) label: String,
	/// What choosing it passes on.
	pub(super) value: T,
	/// Whether it's the one chosen now.
	pub(super) current: bool,
}

/// A chooser named `label`, showing `shown`, whose list offers `choices`
/// and runs `pick` with the one chosen. `id` names its button, and must be
/// unique on the screen. `enabled` says whether it can be changed at all;
/// while `busy`, a choice is being saved: the button keeps its focus and
/// says so, and opens nothing until the save is done.
///
/// It's a disclosure: a button that shows a group of buttons, one per
/// choice, the chosen one marked current. A menu would promise arrow keys
/// and checked items; this promises only what it does.
#[expect(
	clippy::too_many_arguments,
	reason = "each chooser names its own label, value, choices and state"
)]
pub(super) fn choice_menu<T: Clone + Send + Sync + 'static>(
	id: &str,
	label: String,
	shown: String,
	choices: Vec<Choice<T>>,
	open: OpenMenu,
	enabled: bool,
	busy: bool,
	pick: impl Fn(T) + Clone + Send + Sync + 'static,
) -> [Element; 2] {
	let appearance = use_appearance();
	let menu = format!("{id}-menu");
	let showing = enabled && !busy && open.open.get().as_deref() == Some(id);
	let picked_here = open.picked.with(|picked| picked.as_deref() == Some(id));
	let toggle = {
		let id = id.to_owned();
		move || {
			if busy {
				return;
			}

			let showing = open.open.get_untracked().as_deref() == Some(id.as_str());
			open.open.set((!showing).then(|| id.clone()));
		}
	};
	// Named by what it sets and its value, so the words on it are in its
	// name and speech input can say them (WCAG 2.5.3).
	let button = Pressable(format!("{label}: {shown}"))
		.id(id)
		.enabled(enabled)
		.aria_busy(busy)
		.aria_expanded(showing)
		.aria_controls([menu.clone()])
		.on_press(toggle)
		.class(appearance.class(Part::SecondaryButton))
		.child(Text(shown).aria_hidden(true));
	let button = if picked_here {
		button.focus_on(open.back)
	} else {
		button
	};
	let entries: Vec<Element> = if showing {
		choices
			.into_iter()
			.map(|choice| {
				let pick = pick.clone();
				let value = choice.value;
				let id = id.to_owned();

				Button(choice.label)
					.aria_current(if choice.current {
						Current::True
					} else {
						Current::False
					})
					.on_press(move || {
						open.open.set(None);
						open.picked.set(Some(id.clone()));
						open.back.request();
						pick(value.clone());
					})
					.class(appearance.class(Part::MenuItem))
			})
			.collect()
	} else {
		Vec::new()
	};

	let popover = Popover(id, showing)
		.id(menu)
		.role(Role::Group)
		.placement(Placement::BelowStart)
		.aria_label(label)
		.on_dismiss(move || open.open.set(None))
		.class(appearance.class(Part::Menu))
		.children(entries);

	[button, popover]
}

/// A role chooser named `label`, showing `current`, whose menu offers
/// `roles` and runs `pick` with the one chosen.
#[expect(
	clippy::too_many_arguments,
	reason = "each chooser names its own label, value, choices and state"
)]
pub(super) fn role_menu(
	id: &str,
	label: String,
	current: &str,
	roles: &[RoleInfo],
	open: OpenMenu,
	enabled: bool,
	busy: bool,
	pick: impl Fn(String) + Clone + Send + Sync + 'static,
) -> [Element; 2] {
	let messages = use_messages();
	let choices = roles
		.iter()
		.map(|role| Choice {
			label: messages.organization_role(&role.name),
			value: role.name.clone(),
			current: role.name == current,
		})
		.collect();

	choice_menu(
		id,
		label,
		messages.organization_role(current),
		choices,
		open,
		enabled,
		busy,
		pick,
	)
}
