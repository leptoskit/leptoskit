//! Maps shared ARIA properties onto `UIAccessibility`.
//!
//! Native controls report their own traits and values; this module carries
//! what apps declare: hints from descriptions, values from human-readable
//! range text, traits for declared roles on plain views, modal isolation,
//! and hidden semantics. Live regions announce their resolved text through
//! the announcement notification when it changes.

use std::ffi::c_char;
use std::ffi::c_void;
use std::sync::OnceLock;

use leptoskit_native::NativeKind;
use leptoskit_native::NativeProps;
use leptoskit_native::Role;
use leptoskit_native::Tristate;
use objc2::MainThreadMarker;
use objc2::MainThreadOnly;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::runtime::NSObjectProtocol;
use objc2::sel;
use objc2_foundation::NSString;
use objc2_ui_kit::NSObjectUIAccessibility;
use objc2_ui_kit::NSObjectUIAccessibilityContainer;
use objc2_ui_kit::UIAccessibilityAnnouncementNotification;
use objc2_ui_kit::UIAccessibilityContainerType;
use objc2_ui_kit::UIAccessibilityExpandedStatus;
use objc2_ui_kit::UIAccessibilityFocusedElement;
use objc2_ui_kit::UIAccessibilityIsVoiceOverRunning;
use objc2_ui_kit::UIAccessibilityLayoutChangedNotification;
use objc2_ui_kit::UIAccessibilityNotificationVoiceOverIdentifier;
use objc2_ui_kit::UIAccessibilityPostNotification;
use objc2_ui_kit::UIAccessibilityScreenChangedNotification;
use objc2_ui_kit::UIAccessibilityTraitAdjustable;
use objc2_ui_kit::UIAccessibilityTraitButton;
use objc2_ui_kit::UIAccessibilityTraitHeader;
use objc2_ui_kit::UIAccessibilityTraitImage;
use objc2_ui_kit::UIAccessibilityTraitLink;
use objc2_ui_kit::UIAccessibilityTraitNotEnabled;
use objc2_ui_kit::UIAccessibilityTraitSearchField;
use objc2_ui_kit::UIAccessibilityTraitSelected;
use objc2_ui_kit::UIAccessibilityTraitStaticText;
use objc2_ui_kit::UIAccessibilityTraitUpdatesFrequently;
use objc2_ui_kit::UIAccessibilityTraits;
use objc2_ui_kit::UILabel;
use objc2_ui_kit::UIView;

/// The traits a declared role adds to a plain view or a pressable.
pub(crate) fn traits(role: Role) -> UIAccessibilityTraits {
	// SAFETY: UIKit exports these immutable trait bit flags.
	unsafe {
		match role {
			Role::Button
			| Role::MenuItem
			| Role::MenuItemRadio
			| Role::Option
			| Role::Radio
			| Role::Tab
			| Role::TreeItem => UIAccessibilityTraitButton,
			// As `UISwitch` reports itself: `VoiceOver` reads the value as on or
			// off.
			Role::Checkbox | Role::MenuItemCheckbox | Role::Switch => {
				UIAccessibilityTraitButton | toggle_button()
			}
			Role::Link => UIAccessibilityTraitLink,
			Role::Heading => UIAccessibilityTraitHeader,
			Role::Img => UIAccessibilityTraitImage,
			Role::Search | Role::SearchBox => UIAccessibilityTraitSearchField,
			Role::Slider | Role::SpinButton | Role::ScrollBar => UIAccessibilityTraitAdjustable,
			Role::Alert
			| Role::Feed
			| Role::Log
			| Role::Marquee
			| Role::Meter
			| Role::ProgressBar
			| Role::Status
			| Role::Timer => UIAccessibilityTraitUpdatesFrequently,
			Role::Article
			| Role::Code
			| Role::Definition
			| Role::Emphasis
			| Role::Note
			| Role::Paragraph
			| Role::Strong
			| Role::Term
			| Role::Time
			| Role::Tooltip => UIAccessibilityTraitStaticText,
			_ => 0,
		}
	}
}

/// `UIAccessibilityTraitToggleButton`, or no trait before iOS 17, which added
/// it. Linking the constant would stop apps launching on the older systems this
/// crate supports, so it is looked up by name.
pub(crate) fn toggle_button() -> UIAccessibilityTraits {
	/// Searches every library the app has loaded.
	const RTLD_DEFAULT: *mut c_void = std::ptr::without_provenance_mut(-2_isize as usize);
	static TRAIT: OnceLock<UIAccessibilityTraits> = OnceLock::new();

	unsafe extern "C" {
		fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
	}

	// SAFETY: the name is a C string, and UIKit exports it as an immutable
	// trait bit flag that lives as long as the app.
	*TRAIT.get_or_init(|| unsafe {
		dlsym(RTLD_DEFAULT, c"UIAccessibilityTraitToggleButton".as_ptr())
			.cast::<UIAccessibilityTraits>()
			.as_ref()
			.copied()
			.unwrap_or_default()
	})
}

/// Applies the accessibility properties of one widget beyond its label.
pub(crate) fn apply(view: &UIView, props: &NativeProps, kind: NativeKind, mtm: MainThreadMarker) {
	let aria = props.aria();

	let hint = aria.description.as_deref().map(NSString::from_str);
	view.setAccessibilityHint(hint.as_deref(), mtm);

	let value = aria
		.value_text
		.as_deref()
		.map(NSString::from_str)
		.or_else(|| {
			let custom = matches!(
				aria.role,
				Some(Role::Checkbox | Role::MenuItemCheckbox | Role::Switch)
			);
			// A switch is always on or off, and off until the app says otherwise.
			let off = (aria.role == Some(Role::Switch)).then_some(Tristate::False);
			custom
				.then_some(aria.checked.or(off))
				.flatten()
				.or(aria.pressed)
				.map(|checked| match checked {
					Tristate::True => "1",
					Tristate::False => "0",
					// As WebKit reports it: `VoiceOver` has the word.
					Tristate::Mixed => "2",
				})
				.map(NSString::from_str)
		});
	view.setAccessibilityValue(value.as_deref(), mtm);

	view.setAccessibilityElementsHidden(aria.is_hidden(), mtm);
	// Set on every apply: a reused view that stops being modal must release
	// VoiceOver, not keep hiding its siblings.
	view.setAccessibilityViewIsModal(aria.modal == Some(true), mtm);
	set_expanded(view, aria.expanded, mtm);

	if kind == NativeKind::Pressable {
		view.setIsAccessibilityElement(!aria.is_hidden(), mtm);
		view.setAccessibilityTraits(pressable_traits(props), mtm);
	}

	// Other controls report their own traits; declared roles restyle plain
	// views.
	if matches!(
		kind,
		NativeKind::View | NativeKind::ScrollView | NativeKind::Text | NativeKind::TextRun
	) && let Some(role) = aria.role
	{
		let mut role_traits = traits(role);

		if aria.is_chosen() {
			// SAFETY: as above.
			role_traits |= unsafe { UIAccessibilityTraitSelected };
		}

		view.setAccessibilityTraits(role_traits, mtm);
	}
}

/// Says whether what a control opens is open, which iOS 18 added a state for.
/// Before that `VoiceOver` has no words for it that UIKit would translate.
fn set_expanded(view: &UIView, expanded: Option<bool>, mtm: MainThreadMarker) {
	if view.respondsToSelector(sel!(setAccessibilityExpandedStatus:)) {
		view.setAccessibilityExpandedStatus(
			match expanded {
				Some(true) => UIAccessibilityExpandedStatus::Expanded,
				Some(false) => UIAccessibilityExpandedStatus::Collapsed,
				None => UIAccessibilityExpandedStatus::Unsupported,
			},
			mtm,
		);
	}
}

/// What `VoiceOver` calls a plain view that holds other elements: it says the
/// name of a group or landmark on the way in, and where a list starts and ends.
fn container(props: &NativeProps) -> UIAccessibilityContainerType {
	match props.aria().role {
		Some(
			Role::Feed
			| Role::List
			| Role::ListBox
			| Role::Menu
			| Role::MenuBar
			| Role::TabList
			| Role::Tree,
		) => UIAccessibilityContainerType::List,
		Some(role) if role.is_landmark() => UIAccessibilityContainerType::Landmark,
		_ if is_named(props) => UIAccessibilityContainerType::SemanticGroup,
		_ => UIAccessibilityContainerType::None,
	}
}

/// The traits of a pressable: a button, unless its role is another control.
fn pressable_traits(props: &NativeProps) -> UIAccessibilityTraits {
	let aria = props.aria();
	let role = aria.role.map_or(0, traits);

	// SAFETY: UIKit exports these immutable trait bit flags.
	unsafe {
		let mut all = if role == 0 {
			UIAccessibilityTraitButton
		} else {
			role
		};

		if aria.pressed.is_some() {
			all |= toggle_button();
		}

		if aria.is_chosen() {
			all |= UIAccessibilityTraitSelected;
		}

		if props.enabled == Some(false) {
			all |= UIAccessibilityTraitNotEnabled;
		}

		all
	}
}

/// Whether an element has an accessible name.
fn is_named(props: &NativeProps) -> bool {
	props
		.accessibility_label
		.as_deref()
		.is_some_and(|label| !label.is_empty())
}

/// Whether a view is one accessibility element. UIKit hides everything inside
/// such a view, so a named one that holds other elements is only when its role
/// reads as one thing.
pub(crate) fn is_element(props: &NativeProps, holds_elements: bool) -> bool {
	is_named(props)
		&& props
			.aria()
			.role
			.map_or(!holds_elements, Role::reads_as_one)
}

/// Makes a named picture or drawing one image, or what its role says. An
/// unnamed one is decorative.
pub(crate) fn apply_picture(view: &UIView, props: &NativeProps, mtm: MainThreadMarker) {
	view.setIsAccessibilityElement(is_element(props, false), mtm);
	view.setAccessibilityTraits(traits(props.aria().role.unwrap_or(Role::Img)), mtm);
}

/// Makes a plain view one element, or a named place that holds others.
pub(crate) fn apply_container(
	view: &UIView,
	props: &NativeProps,
	holds_elements: bool,
	mtm: MainThreadMarker,
) {
	view.setIsAccessibilityElement(is_element(props, holds_elements), mtm);
	// VoiceOver stops at an empty landmark and finds none of what it lies over.
	let in_the_way = !holds_elements && props.aria().role.is_some_and(Role::is_landmark);
	view.setAccessibilityContainerType(
		if in_the_way {
			UIAccessibilityContainerType::None
		} else {
			container(props)
		},
		mtm,
	);
}

/// The view under the `VoiceOver` cursor.
pub(crate) fn cursor() -> Option<Retained<UIView>> {
	if !UIAccessibilityIsVoiceOverRunning() {
		return None;
	}

	// SAFETY: UIKit exports this immutable identifier.
	let focused = UIAccessibilityFocusedElement(Some(unsafe {
		UIAccessibilityNotificationVoiceOverIdentifier
	}))?;

	focused.downcast().ok()
}

/// Whether the view under the `VoiceOver` cursor is the selected one of its
/// group, or `None` for any other view.
pub(crate) fn selected_under_cursor(view: &UIView, mtm: MainThreadMarker) -> Option<bool> {
	// SAFETY: UIKit exports this immutable trait bit flag.
	cursor()
		.is_some_and(|focused| std::ptr::eq(&raw const *focused, view))
		.then(|| view.accessibilityTraits(mtm) & unsafe { UIAccessibilityTraitSelected } != 0)
}

/// The view inside `view` that shows its name, as the title of a dialog does.
pub(crate) fn title(view: &UIView) -> Option<Retained<UIView>> {
	let name = view.accessibilityLabel(view.mtm())?;

	first(view, &|part| {
		part.downcast_ref::<UILabel>()
			.and_then(UILabel::text)
			.or_else(|| part.accessibilityLabel(part.mtm()))
			.is_some_and(|words| words.isEqualToString(&name))
	})
}

/// The first view inside `view` that `VoiceOver` stops at.
pub(crate) fn first_element(view: &UIView) -> Option<Retained<UIView>> {
	first(view, &|part| part.isAccessibilityElement(part.mtm()))
}

fn first(view: &UIView, wanted: &dyn Fn(&UIView) -> bool) -> Option<Retained<UIView>> {
	view.subviews().iter().find_map(|part| {
		if part.isHidden() || part.accessibilityElementsHidden(part.mtm()) {
			None
		} else if wanted(&part) {
			Some(part)
		} else {
			first(&part, wanted)
		}
	})
}

/// Tells `VoiceOver` that another screen is up, and where to start. Unless it
/// is told where, it starts where it was the last time that screen was up.
pub(crate) fn change_screen(view: Option<&UIView>) {
	let argument = view.map(|view| -> &AnyObject { view });
	// SAFETY: the screen-changed notification takes the element to move to,
	// if any, and UIKit exports this immutable notification constant.
	unsafe {
		UIAccessibilityPostNotification(UIAccessibilityScreenChangedNotification, argument);
	}
}

/// Moves the `VoiceOver` cursor to a view.
pub(crate) fn move_cursor(view: &UIView) {
	let argument: &AnyObject = view;
	// SAFETY: the layout-changed notification takes the element to move to,
	// and UIKit exports this immutable notification constant.
	unsafe {
		UIAccessibilityPostNotification(UIAccessibilityLayoutChangedNotification, Some(argument));
	}
}

/// Tells `VoiceOver` that things came or went, or its next swipe passes over
/// what a press just opened. Its cursor stays where it is.
pub(crate) fn rearranged() {
	// SAFETY: the layout-changed notification takes no element, and UIKit
	// exports this immutable notification constant.
	unsafe {
		UIAccessibilityPostNotification(UIAccessibilityLayoutChangedNotification, None);
	}
}

/// Announces live-region text to assistive technology.
pub(crate) fn announce(text: &str) {
	let argument: Retained<AnyObject> = NSString::from_str(text).into();
	// SAFETY: the announcement notification takes a string argument, and
	// UIKit exports this immutable notification constant.
	unsafe {
		UIAccessibilityPostNotification(UIAccessibilityAnnouncementNotification, Some(&argument));
	}
}
