//! Maps shared ARIA properties onto `NSAccessibility`.
//!
//! Native controls already describe themselves to `VoiceOver`; this module
//! carries what apps declare: names and descriptions, explicit roles, the
//! states AppKit models (selected, expanded, required), range values, and
//! live-region announcements. Plain containers become one accessibility
//! element when named, like React Native's `accessible`, and `aria-hidden`
//! removes an element from the accessibility tree while it stays visible.

use leptoskit_native::Live;
use leptoskit_native::NativeKind;
use leptoskit_native::NativeProps;
use leptoskit_native::Role;
use leptoskit_native::Tristate;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::NSAccessibility;
use objc2_app_kit::NSAccessibilityAnnouncementKey;
use objc2_app_kit::NSAccessibilityAnnouncementRequestedNotification;
use objc2_app_kit::NSAccessibilityButtonRole;
use objc2_app_kit::NSAccessibilityCellRole;
use objc2_app_kit::NSAccessibilityCheckBoxRole;
use objc2_app_kit::NSAccessibilityComboBoxRole;
use objc2_app_kit::NSAccessibilityGridRole;
use objc2_app_kit::NSAccessibilityGroupRole;
use objc2_app_kit::NSAccessibilityHelpTagRole;
use objc2_app_kit::NSAccessibilityImageRole;
use objc2_app_kit::NSAccessibilityIncrementorRole;
use objc2_app_kit::NSAccessibilityLevelIndicatorRole;
use objc2_app_kit::NSAccessibilityLinkRole;
use objc2_app_kit::NSAccessibilityListRole;
use objc2_app_kit::NSAccessibilityMenuBarRole;
use objc2_app_kit::NSAccessibilityMenuItemRole;
use objc2_app_kit::NSAccessibilityMenuRole;
use objc2_app_kit::NSAccessibilityOrientation;
use objc2_app_kit::NSAccessibilityOutlineRole;
use objc2_app_kit::NSAccessibilityPostNotificationWithUserInfo;
use objc2_app_kit::NSAccessibilityPriorityKey;
use objc2_app_kit::NSAccessibilityPriorityLevel;
use objc2_app_kit::NSAccessibilityProgressIndicatorRole;
use objc2_app_kit::NSAccessibilityRadioButtonRole;
use objc2_app_kit::NSAccessibilityRadioGroupRole;
use objc2_app_kit::NSAccessibilityRole;
use objc2_app_kit::NSAccessibilityRowRole;
use objc2_app_kit::NSAccessibilityScrollBarRole;
use objc2_app_kit::NSAccessibilitySliderRole;
use objc2_app_kit::NSAccessibilitySplitterRole;
use objc2_app_kit::NSAccessibilitySwitchSubrole;
use objc2_app_kit::NSAccessibilityTabButtonSubrole;
use objc2_app_kit::NSAccessibilityTabGroupRole;
use objc2_app_kit::NSAccessibilityTableRole;
use objc2_app_kit::NSAccessibilityTextFieldRole;
use objc2_app_kit::NSAccessibilityToggleSubrole;
use objc2_app_kit::NSAccessibilityToolbarRole;
use objc2_app_kit::NSControl;
use objc2_app_kit::NSScrollView;
use objc2_app_kit::NSTextView;
use objc2_app_kit::NSView;
use objc2_foundation::NSArray;
use objc2_foundation::NSDictionary;
use objc2_foundation::NSNumber;
use objc2_foundation::NSString;
use objc2_foundation::ns_string;

/// The AppKit role an ARIA role maps onto, if a close one exists; otherwise
/// the ARIA name becomes the role description.
fn ns_role(role: Role) -> Option<&'static NSAccessibilityRole> {
	// SAFETY: AppKit exports these immutable role-name statics.
	unsafe {
		match role {
			// `apply` adds the subrole that makes it a switch, as `NSSwitch`
			// reports itself.
			Role::Button | Role::Switch => Some(NSAccessibilityButtonRole),
			Role::Checkbox | Role::MenuItemCheckbox => Some(NSAccessibilityCheckBoxRole),
			// `apply` adds the subrole that makes it a tab, as a tab of
			// `NSTabView` reports itself.
			Role::MenuItemRadio | Role::Radio | Role::Tab => Some(NSAccessibilityRadioButtonRole),
			Role::RadioGroup => Some(NSAccessibilityRadioGroupRole),
			Role::Slider => Some(NSAccessibilitySliderRole),
			Role::SpinButton => Some(NSAccessibilityIncrementorRole),
			Role::TextBox | Role::SearchBox => Some(NSAccessibilityTextFieldRole),
			Role::ComboBox => Some(NSAccessibilityComboBoxRole),
			Role::ScrollBar => Some(NSAccessibilityScrollBarRole),
			Role::ProgressBar => Some(NSAccessibilityProgressIndicatorRole),
			Role::Meter => Some(NSAccessibilityLevelIndicatorRole),
			Role::Img => Some(NSAccessibilityImageRole),
			Role::Link => Some(NSAccessibilityLinkRole),
			// `NSAccessibilityHeadingRole` only exists from macOS 26, and
			// linking it would stop apps launching on the older systems they
			// support. `VoiceOver` has long understood this value from web
			// content.
			Role::Heading => Some(ns_string!("AXHeading")),
			Role::List => Some(NSAccessibilityListRole),
			Role::Menu => Some(NSAccessibilityMenuRole),
			Role::MenuBar => Some(NSAccessibilityMenuBarRole),
			Role::MenuItem => Some(NSAccessibilityMenuItemRole),
			Role::Toolbar => Some(NSAccessibilityToolbarRole),
			Role::Table => Some(NSAccessibilityTableRole),
			Role::Row => Some(NSAccessibilityRowRole),
			Role::Cell | Role::ColumnHeader | Role::GridCell | Role::RowHeader => {
				Some(NSAccessibilityCellRole)
			}
			Role::Grid | Role::TreeGrid => Some(NSAccessibilityGridRole),
			Role::Tree => Some(NSAccessibilityOutlineRole),
			Role::Group => Some(NSAccessibilityGroupRole),
			Role::Separator => Some(NSAccessibilitySplitterRole),
			Role::Tooltip => Some(NSAccessibilityHelpTagRole),
			Role::TabList => Some(NSAccessibilityTabGroupRole),
			_ => None,
		}
	}
}

/// Whether `VoiceOver` finds a control. Most of AppKit's leave that to their
/// cell.
fn set_found(view: &NSView, found: bool) {
	if let Some(cell) = view.downcast_ref::<NSControl>().and_then(NSControl::cell) {
		cell.setAccessibilityElement(found);
	} else if view.downcast_ref::<NSTextView>().is_some() {
		view.setAccessibilityElement(found);

		if let Some(scroll) = view.enclosingScrollView() {
			scroll.setAccessibilityElement(found);
		}
	}
}

/// Applies the accessibility properties of one widget.
pub(super) fn apply(view: &NSView, props: &NativeProps, kind: NativeKind) {
	// `VoiceOver` should know the text that takes the keyboard by the app's
	// name, and not the scroll view around it.
	let text = view
		.downcast_ref::<NSScrollView>()
		.filter(|_| kind == NativeKind::TextArea)
		.and_then(NSScrollView::documentView);
	let view = text.as_deref().unwrap_or(view);
	let aria = props.aria();
	set_found(view, !aria.is_hidden());
	let label = props
		.accessibility_label
		.as_deref()
		.map(NSString::from_str)
		.or_else(|| (kind == NativeKind::ActivityIndicator).then(|| NSString::from_str("Loading")));
	view.setAccessibilityLabel(label.as_deref());

	if aria.is_hidden() {
		view.setAccessibilityElement(false);

		return;
	}

	if kind == NativeKind::Pressable {
		// The app may stop hiding it, or take back its role.
		view.setAccessibilityElement(true);
		// SAFETY: AppKit exports this immutable role-name static.
		view.setAccessibilityRole(Some(unsafe { NSAccessibilityButtonRole }));
		view.setAccessibilityRoleDescription(None);
	}

	let help = aria.description.as_deref().map(NSString::from_str);
	view.setAccessibilityHelp(help.as_deref());

	if let Some(role) = aria.role {
		if let Some(ns_role) = ns_role(role) {
			view.setAccessibilityRole(Some(ns_role));
		} else {
			// A bare custom view reports itself as unknown; unmapped roles
			// read best as a named group.
			let description = aria.role_description.as_deref().unwrap_or(role.wire_name());
			// SAFETY: AppKit exports this immutable role-name static.
			view.setAccessibilityRole(Some(unsafe { NSAccessibilityGroupRole }));
			view.setAccessibilityRoleDescription(Some(&NSString::from_str(description)));
		}
	} else if let Some(description) = aria.role_description.as_deref() {
		view.setAccessibilityRoleDescription(Some(&NSString::from_str(description)));
	}

	// A toggle button is a checkbox of its own kind, as an `NSButton` that
	// stays pressed reports itself.
	if aria.pressed.is_some() {
		// SAFETY: AppKit exports this immutable role-name static.
		view.setAccessibilityRole(Some(unsafe { NSAccessibilityCheckBoxRole }));
	}

	// SAFETY: AppKit exports these immutable subrole-name statics.
	let subrole = unsafe {
		if aria.role == Some(Role::Switch) {
			Some(NSAccessibilitySwitchSubrole)
		} else if aria.role == Some(Role::Tab) {
			Some(NSAccessibilityTabButtonSubrole)
		} else if aria.pressed.is_some() {
			Some(NSAccessibilityToggleSubrole)
		} else {
			None
		}
	};

	if subrole.is_some() || kind == NativeKind::Pressable {
		view.setAccessibilitySubrole(subrole);
	}

	let value: Option<Retained<AnyObject>> = aria
		.value_text
		.as_deref()
		.map(|text| NSString::from_str(text).into())
		.or_else(|| {
			checked_value(aria.role, aria.checked)
				.or_else(|| (aria.role == Some(Role::Tab)).then(|| aria.is_chosen().into()))
				.or_else(|| aria.pressed.map(tristate_value))
				.map(|state| NSNumber::new_isize(state).into())
		});

	if value.is_some() || kind == NativeKind::Pressable {
		// SAFETY: a string is a valid accessibility value object for any
		// role that accepts one, a number is one for a checkbox, and none
		// clears it.
		unsafe {
			let _: () = msg_send![view, setAccessibilityValue: value.as_deref()];
		}
	}

	view.setAccessibilitySelected(aria.is_chosen());
	view.setAccessibilityRequired(aria.required == Some(true));

	// Setting it at all says that the element opens something.
	if let Some(expanded) = aria.expanded {
		view.setAccessibilityExpanded(expanded);
	} else if view.isAccessibilityExpanded() {
		view.setAccessibilityExpanded(false);
	}

	if let Some(orientation) = aria.orientation {
		view.setAccessibilityOrientation(match orientation {
			leptoskit_native::Orientation::Horizontal => NSAccessibilityOrientation::Horizontal,
			leptoskit_native::Orientation::Vertical => NSAccessibilityOrientation::Vertical,
		});
	}

	// Controls describe themselves; plain containers and text become
	// accessibility elements exactly when they carry semantics.
	if matches!(
		kind,
		NativeKind::View | NativeKind::ScrollView | NativeKind::Text | NativeKind::TextRun
	) {
		view.setAccessibilityEnabled(props.enabled != Some(false));
		let element = aria.role.is_some()
			|| label.is_some()
			|| help.is_some()
			|| aria.live.is_some()
			|| aria.live_text.is_some();
		view.setAccessibilityElement(element);

		if label.is_some() && aria.role.is_some_and(Role::reads_as_one) {
			let children = NSArray::new();
			// SAFETY: an empty array is always a valid children list.
			unsafe { view.setAccessibilityChildren(Some(&children)) };
		} else if element && aria.role.is_none() && kind == NativeKind::View {
			// A bare custom view reports itself as unknown.
			// SAFETY: AppKit exports this immutable role-name static.
			view.setAccessibilityRole(Some(unsafe { NSAccessibilityGroupRole }));
		}
	} else if kind == NativeKind::Vector {
		// A named drawing is an image; an unnamed one is decoration.
		let element = aria.role.is_some() || label.is_some();
		view.setAccessibilityElement(element);

		if element && aria.role.is_none() {
			// SAFETY: AppKit exports this immutable role-name static.
			view.setAccessibilityRole(Some(unsafe { NSAccessibilityImageRole }));
		}
	}
}

/// The value of a custom checkbox-style control, which AppKit's own controls
/// report as a number: `VoiceOver` says it in the user's language, and as on
/// or off for a switch.
fn checked_value(role: Option<Role>, checked: Option<Tristate>) -> Option<isize> {
	let custom = matches!(
		role,
		Some(Role::Checkbox | Role::MenuItemCheckbox | Role::Switch)
	);

	if !custom {
		return None;
	}

	// A switch is always on or off, and off until the app says otherwise.
	let checked = checked.or_else(|| (role == Some(Role::Switch)).then_some(Tristate::False));

	checked.map(tristate_value)
}

fn tristate_value(state: Tristate) -> isize {
	match state {
		Tristate::False => 0,
		Tristate::True => 1,
		Tristate::Mixed => 2,
	}
}

/// Whether a view is a hint, such as a `Tooltip`.
pub(super) fn is_hint(view: &NSView) -> bool {
	// SAFETY: Every view answers this method of the `NSAccessibility`
	// protocol, and AppKit exports the role's name.
	unsafe {
		let role: Option<Retained<NSString>> = msg_send![view, accessibilityRole];
		role.is_some_and(|role| *role == *NSAccessibilityHelpTagRole)
	}
}

/// The label of a view, or else the text that is its value.
pub(super) fn own_words(view: &NSView) -> Option<String> {
	// SAFETY: As in `is_hint`. A value can be any object.
	let (label, value): (Option<Retained<NSString>>, Option<Retained<AnyObject>>) = unsafe {
		(
			msg_send![view, accessibilityLabel],
			msg_send![view, accessibilityValue],
		)
	};

	label
		.or_else(|| value.and_then(|value| value.downcast::<NSString>().ok()))
		.map(|own| own.to_string())
		.filter(|own| !own.is_empty())
}

/// Announces live-region text as a screen-reader notification.
///
/// Polite announcements use AppKit's low priority so they wait for current
/// speech; assertive ones use high priority and interrupt it.
pub(super) fn announce(view: &NSView, text: &str, live: Live) {
	let priority = match live {
		Live::Assertive => NSAccessibilityPriorityLevel::High,
		_ => NSAccessibilityPriorityLevel::Low,
	};

	let announcement: Retained<AnyObject> = NSString::from_str(text).into();
	let priority: Retained<AnyObject> = NSNumber::new_isize(priority.0).into();
	let info;
	// SAFETY: AppKit exports these immutable user-info keys, and the
	// dictionary holds exactly the announcement string and its priority.
	unsafe {
		let keys = [NSAccessibilityAnnouncementKey, NSAccessibilityPriorityKey];
		let values = [&*announcement, &*priority];
		info = NSDictionary::from_slices(&keys, &values);
		NSAccessibilityPostNotificationWithUserInfo(
			view,
			NSAccessibilityAnnouncementRequestedNotification,
			Some(&info),
		);
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn switches_are_buttons_that_are_on_or_off() {
		// SAFETY: AppKit exports this immutable role-name static.
		assert_eq!(
			ns_role(Role::Switch),
			Some(unsafe { NSAccessibilityButtonRole })
		);

		for (checked, value) in [
			(None, 0),
			(Some(Tristate::False), 0),
			(Some(Tristate::True), 1),
		] {
			assert_eq!(checked_value(Some(Role::Switch), checked), Some(value));
		}
	}

	#[test]
	fn only_checkbox_style_roles_have_a_checked_value() {
		assert_eq!(
			checked_value(Some(Role::Checkbox), Some(Tristate::Mixed)),
			Some(2)
		);
		assert_eq!(checked_value(Some(Role::Checkbox), None), None);
		assert_eq!(
			checked_value(Some(Role::Button), Some(Tristate::True)),
			None
		);
		assert_eq!(checked_value(None, Some(Tristate::True)), None);
	}
}
