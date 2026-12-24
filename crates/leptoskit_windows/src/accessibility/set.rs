//! Where an item is among its fellows, which browsers count for an app too.

use super::*;

fn is_menu_item(role: Role) -> bool {
	matches!(
		role,
		Role::MenuItem | Role::MenuItemCheckbox | Role::MenuItemRadio
	)
}

/// Whether two elements with these roles are counted together.
fn belong_together(one: Role, other: Role) -> bool {
	one == other || is_menu_item(one) && is_menu_item(other)
}

/// Whether `around` holds the set that `item` is counted in.
fn holds(around: Role, item: Role) -> bool {
	match item {
		Role::Tab => around == Role::TabList,
		Role::Option => around == Role::ListBox,
		Role::ListItem => around == Role::List,
		Role::Radio => around == Role::RadioGroup,
		item => is_menu_item(item) && matches!(around, Role::Menu | Role::MenuBar),
	}
}

fn role(widget: &Widget) -> Option<Role> {
	widget.props.borrow().aria().role
}

/// The items of one set inside `widget`, in order, without those of a set
/// further in.
fn items(widget: &Widget, item: Role, found: &mut Vec<Rc<Widget>>) {
	for child in widget.children.borrow().iter() {
		match role(child) {
			Some(role) if belong_together(role, item) => {
				if child.visible() && !child.presentational() {
					found.push(Rc::clone(child));
				}
			}
			Some(role) if holds(role, item) => {}
			_ => items(child, item, found),
		}
	}
}

/// Which item of its set `widget` is, counted from 1, and how many there are.
/// `None` when it is in no set.
pub(super) fn place(widget: &Widget) -> Option<(i32, i32)> {
	let item = role(widget)?;
	let mut around = widget.parent.borrow().upgrade()?;

	while !role(&around).is_some_and(|around| holds(around, item)) {
		let next = around.parent.borrow().upgrade()?;
		around = next;
	}

	let mut found = Vec::new();
	items(&around, item, &mut found);
	let index = found
		.iter()
		.position(|other| std::ptr::eq(&raw const **other, widget))?;

	Some((
		i32::try_from(index).ok()? + 1,
		i32::try_from(found.len()).ok()?,
	))
}
