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
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::NSString;
use objc2_ui_kit::NSObjectUIAccessibility;
use objc2_ui_kit::UIAccessibilityAnnouncementNotification;
use objc2_ui_kit::UIAccessibilityLayoutChangedNotification;
use objc2_ui_kit::UIAccessibilityPostNotification;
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
use objc2_ui_kit::UIView;

/// The traits a declared role adds to a plain view or a pressable.
pub(crate) fn traits(role: Role) -> UIAccessibilityTraits {
	// SAFETY: UIKit exports these immutable trait bit flags.
	unsafe {
		match role {
			Role::Button
			| Role::MenuItem
			| Role::MenuItemCheckbox
			| Role::MenuItemRadio
			| Role::Option
			| Role::Tab
			| Role::TreeItem => UIAccessibilityTraitButton,
			// As `UISwitch` reports itself: `VoiceOver` reads the value as on or
			// off.
			Role::Switch => UIAccessibilityTraitButton | toggle_button(),
			Role::Link => UIAccessibilityTraitLink,
			Role::Heading => UIAccessibilityTraitHeader,
			Role::Img => UIAccessibilityTraitImage,
			Role::Search | Role::SearchBox => UIAccessibilityTraitSearchField,
			Role::Slider | Role::SpinButton | Role::ScrollBar | Role::Meter => {
				UIAccessibilityTraitAdjustable
			}
			Role::Alert | Role::Log | Role::Marquee | Role::Status | Role::Timer | Role::Feed => {
				UIAccessibilityTraitUpdatesFrequently
			}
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
fn toggle_button() -> UIAccessibilityTraits {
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
				.map(|checked| match checked {
					Tristate::True => "1",
					Tristate::False => "0",
					Tristate::Mixed => "mixed",
				})
				.map(NSString::from_str)
		});
	view.setAccessibilityValue(value.as_deref(), mtm);

	view.setAccessibilityElementsHidden(aria.is_hidden(), mtm);
	// Set on every apply: a reused view that stops being modal must release
	// VoiceOver, not keep hiding its siblings.
	view.setAccessibilityViewIsModal(aria.modal == Some(true), mtm);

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

		if aria.selected == Some(true) {
			// SAFETY: as above.
			role_traits |= unsafe { UIAccessibilityTraitSelected };
		}

		view.setAccessibilityTraits(role_traits, mtm);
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

		if aria.selected == Some(true) {
			all |= UIAccessibilityTraitSelected;
		}

		if props.enabled == Some(false) {
			all |= UIAccessibilityTraitNotEnabled;
		}

		all
	}
}

/// Whether a plain view becomes a single accessibility element, like React
/// Native's `accessible`.
pub(crate) fn is_element(props: &NativeProps) -> bool {
	props.aria().role.is_some()
		|| props.accessibility_label.is_some()
		|| props.aria().description.is_some()
		|| props.aria().live.is_some()
}

/// Moves the `VoiceOver` cursor to a view, as after a change of screen.
pub(crate) fn move_cursor(view: &UIView) {
	let argument: &AnyObject = view;
	// SAFETY: the layout-changed notification takes the element to move to,
	// and UIKit exports this immutable notification constant.
	unsafe {
		UIAccessibilityPostNotification(UIAccessibilityLayoutChangedNotification, Some(argument));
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
