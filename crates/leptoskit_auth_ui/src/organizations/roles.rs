//! Choosing a role: a button with the role's name, which opens a menu of
//! the roles to choose from.

use leptoskit_auth::RoleInfo;
use leptoskit_native::Current;
use leptoskit_native::Element;
use leptoskit_native::HasPopup;
use leptoskit_native::Placement;
use leptoskit_native::components::Button;
use leptoskit_native::components::Popover;
use leptoskit_native::components::Pressable;
use leptoskit_native::components::Text;
use leptoskit_reactive::Get;
use leptoskit_reactive::GetUntracked;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::Set;

use crate::Element as Part;
use crate::use_appearance;
use crate::use_messages;

/// Which role menu is open, by its button's `id`: one at a time.
pub(super) type OpenMenu = RwSignal<Option<String>>;

/// A role chooser named `label`, showing `current`, whose menu offers
/// `roles` and runs `pick` with the one chosen. `id` names its button, and
/// must be unique on the screen.
pub(super) fn role_menu(
	id: &str,
	label: String,
	current: &str,
	roles: &[RoleInfo],
	open: OpenMenu,
	enabled: bool,
	pick: impl Fn(String) + Clone + Send + Sync + 'static,
) -> [Element; 2] {
	let appearance = use_appearance();
	let messages = use_messages();
	let menu = format!("{id}-menu");
	let showing = enabled && open.get().as_deref() == Some(id);
	let shown = messages.organization_role(current);
	let toggle = {
		let id = id.to_owned();
		move || {
			let showing = open.get_untracked().as_deref() == Some(id.as_str());
			open.set((!showing).then(|| id.clone()));
		}
	};
	let button = Pressable(label.clone())
		.id(id)
		.enabled(enabled)
		.aria_has_popup(HasPopup::Menu)
		.aria_expanded(showing)
		.aria_controls([menu.clone()])
		.aria_description(shown.clone())
		.on_press(toggle)
		.class(appearance.class(Part::SecondaryButton))
		.child(Text(shown).aria_hidden(true));
	let choices: Vec<Element> = if showing {
		roles
			.iter()
			.map(|role| {
				let pick = pick.clone();
				let name = role.name.clone();

				Button(messages.organization_role(&role.name))
					.aria_current(if role.name == current {
						Current::True
					} else {
						Current::False
					})
					.on_press(move || {
						open.set(None);
						pick(name.clone());
					})
					.class(appearance.class(Part::MenuItem))
			})
			.collect()
	} else {
		Vec::new()
	};
	let popover = Popover(id, showing)
		.id(menu)
		.placement(Placement::BelowStart)
		.aria_label(label)
		.on_dismiss(move || open.set(None))
		.class(appearance.class(Part::Menu))
		.children(choices);

	[button, popover]
}
