//! Maps shared ARIA properties onto GTK's accessible API.
//!
//! GTK's accessible API mirrors WAI-ARIA almost one to one, so the mapping
//! is direct: properties, states, and relations keep their names, explicit
//! roles map onto `AccessibleRole` (unmapped ones read as generic), and the
//! shared resolver has already folded relationship targets into concrete
//! labels and radio positions. A live region whose text changes is announced
//! where GTK is 4.14 or newer; the function is looked up when the app runs, so
//! older releases still start it.

use std::ffi::CStr;
use std::ffi::CString;
use std::ffi::c_char;
use std::ffi::c_int;
use std::ffi::c_void;
use std::sync::OnceLock;

use gtk::AccessibleInvalidState;
use gtk::AccessibleRole;
use gtk::AccessibleTristate;
use gtk::Orientation;
use gtk::accessible;
use gtk::glib;
use gtk::glib::translate::ToGlibPtr;
use gtk::prelude::AccessibleExt;
use gtk::prelude::AccessibleExtManual;
use gtk::prelude::Cast;
use gtk::prelude::ObjectExt;
use gtk::prelude::WidgetExt;
use leptoskit_native::Aria;
use leptoskit_native::Current;
use leptoskit_native::Live;
use leptoskit_native::NativeKind;
use leptoskit_native::NativeProps;
use leptoskit_native::Role;
use leptoskit_native::Tristate;

/// The GTK role an ARIA role maps onto; unmapped roles read as generic.
pub(crate) fn role(role: Role) -> AccessibleRole {
	use AccessibleRole as Gtk;

	match role {
		Role::Alert => Gtk::Alert,
		Role::AlertDialog => Gtk::AlertDialog,
		Role::Banner => Gtk::Banner,
		Role::Application
		| Role::Article
		| Role::Blockquote
		| Role::Code
		| Role::Definition
		| Role::Deletion
		| Role::Emphasis
		| Role::Figure
		| Role::Generic
		| Role::Insertion
		| Role::Paragraph
		| Role::Strong
		| Role::Subscript
		| Role::Superscript
		| Role::Term
		| Role::Complementary
		| Role::ContentInfo => Gtk::Generic,
		Role::Button => Gtk::Button,
		Role::Caption => Gtk::Caption,
		Role::Cell => Gtk::Cell,
		Role::Checkbox => Gtk::Checkbox,
		Role::ColumnHeader => Gtk::ColumnHeader,
		Role::ComboBox => Gtk::ComboBox,
		Role::Dialog => Gtk::Dialog,
		Role::Document => Gtk::Document,
		Role::Feed => Gtk::Feed,
		Role::Form => Gtk::Form,
		Role::Grid => Gtk::Grid,
		Role::GridCell => Gtk::GridCell,
		Role::Group => Gtk::Group,
		Role::Heading => Gtk::Heading,
		Role::Img => Gtk::Img,
		Role::Link => Gtk::Link,
		Role::List => Gtk::List,
		Role::ListBox => Gtk::ListBox,
		Role::ListItem => Gtk::ListItem,
		Role::Log => Gtk::Log,
		Role::Main => Gtk::Main,
		Role::Marquee => Gtk::Marquee,
		Role::Math => Gtk::Math,
		Role::Menu => Gtk::Menu,
		Role::MenuBar => Gtk::MenuBar,
		Role::MenuItem => Gtk::MenuItem,
		Role::MenuItemCheckbox => Gtk::MenuItemCheckbox,
		Role::MenuItemRadio => Gtk::MenuItemRadio,
		Role::Meter => Gtk::Meter,
		Role::Navigation => Gtk::Navigation,
		Role::Note => Gtk::Note,
		Role::Option => Gtk::Option,
		Role::None | Role::Presentation => Gtk::Presentation,
		Role::ProgressBar => Gtk::ProgressBar,
		Role::Radio => Gtk::Radio,
		Role::RadioGroup => Gtk::RadioGroup,
		Role::Region => Gtk::Region,
		Role::Row => Gtk::Row,
		Role::RowGroup => Gtk::RowGroup,
		Role::RowHeader => Gtk::RowHeader,
		Role::ScrollBar => Gtk::Scrollbar,
		Role::Search => Gtk::Search,
		Role::SearchBox => Gtk::SearchBox,
		Role::Separator => Gtk::Separator,
		Role::Slider => Gtk::Slider,
		Role::SpinButton => Gtk::SpinButton,
		Role::Status => Gtk::Status,
		Role::Switch => Gtk::Switch,
		Role::Tab => Gtk::Tab,
		Role::Table => Gtk::Table,
		Role::TabList => Gtk::TabList,
		Role::TabPanel => Gtk::TabPanel,
		Role::TextBox => Gtk::TextBox,
		Role::Time => Gtk::Time,
		Role::Timer => Gtk::Timer,
		Role::Toolbar => Gtk::Toolbar,
		Role::Tooltip => Gtk::Tooltip,
		Role::Tree => Gtk::Tree,
		Role::TreeGrid => Gtk::TreeGrid,
		Role::TreeItem => Gtk::TreeItem,
	}
}

/// The role a control gets when it is made: the app's, or one that GTK leaves
/// out. `None` keeps the role GTK gives the widget.
pub(crate) fn created_role(kind: NativeKind, props: &NativeProps) -> Option<AccessibleRole> {
	let aria = props.aria();
	let button = matches!(kind, NativeKind::Button | NativeKind::Pressable)
		&& aria.role.is_none_or(|role| role == Role::Button);

	// A screen reader says whether a button is pressed only for a toggle
	// button. GTK has had that role since 4.10.
	if button && aria.pressed.is_some() && (gtk::major_version(), gtk::minor_version()) >= (4, 10) {
		return Some(TOGGLE_BUTTON);
	}

	aria.role
		.map(role)
		.or_else(|| (kind == NativeKind::ActivityIndicator).then_some(AccessibleRole::ProgressBar))
}

/// `GTK_ACCESSIBLE_ROLE_TOGGLE_BUTTON`, which the bindings name only when they
/// are built for GTK 4.10 or newer.
pub(crate) const TOGGLE_BUTTON: AccessibleRole = AccessibleRole::__Unknown(78);

fn tristate(value: Tristate) -> AccessibleTristate {
	match value {
		Tristate::True => AccessibleTristate::True,
		Tristate::False => AccessibleTristate::False,
		Tristate::Mixed => AccessibleTristate::Mixed,
	}
}

/// Applies the accessibility properties of one widget beyond its label, and
/// takes back what `before` said and `props` no longer does.
///
/// The caller has already applied the accessible label; native range
/// controls keep their own values unless the app spells them out.
pub(crate) fn apply(
	control: &gtk::Widget,
	before: Option<&Aria>,
	props: &NativeProps,
	kind: NativeKind,
) {
	let aria = props.aria();

	if let Some(before) = before {
		take_back(control, before, aria);
	}

	apply_properties(control, aria, kind);
	apply_states(control, aria);
	apply_relations(control, aria);
}

/// Resets what a widget said before and no longer says.
fn take_back(control: &gtk::Widget, before: &Aria, aria: &Aria) {
	use gtk::AccessibleProperty as Property;
	use gtk::AccessibleRelation as Relation;
	use gtk::AccessibleState as State;

	for (property, dropped) in [
		(
			Property::Description,
			before.description.is_some() && aria.description.is_none(),
		),
		(
			Property::RoleDescription,
			before.role_description.is_some() && aria.role_description.is_none(),
		),
		(
			Property::Level,
			before.level.is_some() && aria.level.is_none(),
		),
		(
			Property::Orientation,
			before.orientation.is_some() && aria.orientation.is_none(),
		),
		(
			Property::ReadOnly,
			before.read_only.is_some() && aria.read_only.is_none(),
		),
		(
			Property::Required,
			before.required.is_some() && aria.required.is_none(),
		),
		(
			Property::Modal,
			before.modal.is_some() && aria.modal.is_none(),
		),
		(
			Property::ValueText,
			before.value_text.is_some() && aria.value_text.is_none(),
		),
	] {
		if dropped {
			control.reset_property(property);
		}
	}

	for (state, dropped) in [
		(
			State::Checked,
			before.checked.is_some() && aria.checked.is_none(),
		),
		(
			State::Pressed,
			before.pressed.is_some() && aria.pressed.is_none(),
		),
		(
			State::Selected,
			selected(before).is_some() && selected(aria).is_none(),
		),
		(
			State::Expanded,
			before.expanded.is_some() && aria.expanded.is_none(),
		),
		(State::Busy, before.busy.is_some() && aria.busy.is_none()),
		(
			State::Invalid,
			before.invalid.is_some() && aria.invalid.is_none(),
		),
		(
			State::Hidden,
			before.hidden.is_some() && aria.hidden.is_none(),
		),
	] {
		if dropped {
			control.reset_state(state);
		}
	}

	for (relation, dropped) in [
		(
			Relation::PosInSet,
			before.pos_in_set.is_some() && aria.pos_in_set.is_none(),
		),
		(
			Relation::SetSize,
			before.set_size.is_some() && aria.set_size.is_none(),
		),
	] {
		if dropped {
			control.reset_relation(relation);
		}
	}
}

/// What a live region says when it changes from `before` to `props`, and how
/// urgently. A region that has just appeared speaks only when it is urgent, as
/// on the web, so a status line doesn't read itself out as a screen opens.
fn announcement(
	before: Option<&NativeProps>,
	props: &NativeProps,
	kind: NativeKind,
) -> Option<(String, Live)> {
	let live = props.aria().effective_live(kind);

	if live == Live::Off || before.is_none() && live != Live::Assertive {
		return None;
	}

	let text = props.aria().live_text.as_deref()?;
	let said = before.and_then(|before| before.aria().live_text.as_deref());

	(!text.is_empty() && said != Some(text)).then(|| (text.to_owned(), live))
}

/// Has a screen reader say what a live region has to say, once the change from
/// `before` to `props` is on screen.
pub(crate) fn announce(
	control: &gtk::Widget,
	before: Option<&NativeProps>,
	props: &NativeProps,
	kind: NativeKind,
) {
	let Some((text, live)) = announcement(before, props, kind) else {
		return;
	};
	let control = control.downgrade();

	// A new alert is shown when the frame it arrives in is.
	glib::idle_add_local_once(move || {
		if let Some(control) = control.upgrade() {
			say(&control, &text, live);
		}
	});
}

/// Has a screen reader say `text` for a control that is on screen.
pub(crate) fn say(control: &gtk::Widget, text: &str, live: Live) {
	// GTK drops what a widget announces until a screen reader has visited it.
	// The window is known from the start, so it speaks for them.
	if control.is_mapped()
		&& let Some(window) = control.root()
	{
		announce_now(window.upcast_ref(), text, live);
	}
}

/// `gtk_accessible_announce`, and its `GtkAccessibleAnnouncementPriority` as
/// the integer it is.
type Announce = unsafe extern "C" fn(*mut gtk::ffi::GtkAccessible, *const c_char, c_int);

const ANNOUNCE: &CStr = c"gtk_accessible_announce";
const PRIORITY_MEDIUM: c_int = 1;
const PRIORITY_HIGH: c_int = 2;

#[allow(unsafe_code)]
fn announce_now(window: &gtk::Widget, text: &str, live: Live) {
	static FOUND: OnceLock<Option<Announce>> = OnceLock::new();

	let found = FOUND.get_or_init(|| {
		// SAFETY: The name is a C string, and GTK stays loaded for as long as
		// the process runs.
		let symbol = unsafe { libc::dlsym(libc::RTLD_DEFAULT, ANNOUNCE.as_ptr()) };
		// SAFETY: GTK has had a function of this name with this signature
		// since 4.14, and nothing else exports it.
		(!symbol.is_null()).then(|| unsafe { std::mem::transmute::<*mut c_void, Announce>(symbol) })
	});
	let Some(announce) = found else { return };
	// Text may hold a NUL, which C reads as its end.
	let Ok(text) = CString::new(text.replace('\0', " ")) else {
		return;
	};
	let priority = if live == Live::Assertive {
		PRIORITY_HIGH
	} else {
		PRIORITY_MEDIUM
	};

	// SAFETY: The window and the text outlive the call, which copies the text.
	unsafe {
		announce(
			window.upcast_ref::<gtk::Accessible>().to_glib_none().0,
			text.as_ptr(),
			priority,
		);
	}
}

fn apply_properties(control: &gtk::Widget, aria: &Aria, kind: NativeKind) {
	let mut properties = Vec::new();

	if let Some(description) = aria.description.as_deref() {
		properties.push(accessible::Property::Description(description));
	}

	if let Some(description) = aria.role_description.as_deref() {
		properties.push(accessible::Property::RoleDescription(description));
	}

	if let Some(level) = aria.level {
		properties.push(accessible::Property::Level(level as i32));
	}

	if let Some(orientation) = aria.orientation {
		properties.push(accessible::Property::Orientation(match orientation {
			leptoskit_native::Orientation::Horizontal => Orientation::Horizontal,
			leptoskit_native::Orientation::Vertical => Orientation::Vertical,
		}));
	}

	if let Some(read_only) = aria.read_only {
		properties.push(accessible::Property::ReadOnly(read_only));
	}

	if let Some(required) = aria.required {
		properties.push(accessible::Property::Required(required));
	}

	if let Some(modal) = aria.modal {
		properties.push(accessible::Property::Modal(modal));
	}

	if let Some(text) = aria.value_text.as_deref() {
		properties.push(accessible::Property::ValueText(text));
	}

	let native_range = matches!(
		kind,
		NativeKind::Slider | NativeKind::LinearProgressIndicator | NativeKind::ActivityIndicator
	);

	if !native_range {
		if let Some(value) = aria.value_now {
			properties.push(accessible::Property::ValueNow(value));
		}

		if let Some(value) = aria.value_min {
			properties.push(accessible::Property::ValueMin(value));
		}

		if let Some(value) = aria.value_max {
			properties.push(accessible::Property::ValueMax(value));
		}
	}

	if !properties.is_empty() {
		control.update_property(&properties);
	}
}

/// Whether the element reads as selected, for one that says either way. GTK
/// has no word for the current page or step, so that is the selected one.
fn selected(aria: &Aria) -> Option<bool> {
	let current = aria
		.current
		.is_some_and(|current| current != Current::False);

	if current { Some(true) } else { aria.selected }
}

fn apply_states(control: &gtk::Widget, aria: &Aria) {
	let mut states = Vec::new();

	if let Some(checked) = aria.checked {
		states.push(accessible::State::Checked(tristate(checked)));
	}

	if let Some(pressed) = aria.pressed {
		states.push(accessible::State::Pressed(tristate(pressed)));
	}

	if let Some(selected) = selected(aria) {
		states.push(accessible::State::Selected(Some(selected)));
	}

	if let Some(expanded) = aria.expanded {
		states.push(accessible::State::Expanded(Some(expanded)));
	}

	if let Some(busy) = aria.busy {
		states.push(accessible::State::Busy(busy));
	}

	if let Some(invalid) = aria.invalid {
		states.push(accessible::State::Invalid(match invalid {
			leptoskit_native::Invalid::False => AccessibleInvalidState::False,
			leptoskit_native::Invalid::True => AccessibleInvalidState::True,
			leptoskit_native::Invalid::Grammar => AccessibleInvalidState::Grammar,
			leptoskit_native::Invalid::Spelling => AccessibleInvalidState::Spelling,
		}));
	}

	if let Some(hidden) = aria.hidden {
		states.push(accessible::State::Hidden(hidden));
	}

	if !states.is_empty() {
		control.update_state(&states);
	}
}

fn apply_relations(control: &gtk::Widget, aria: &Aria) {
	let mut relations = Vec::new();

	if let Some(position) = aria.pos_in_set {
		relations.push(accessible::Relation::PosInSet(position as i32));
	}

	if let Some(size) = aria.set_size {
		relations.push(accessible::Relation::SetSize(size as i32));
	}

	if !relations.is_empty() {
		control.update_relation(&relations);
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn region(role: Role, text: &str) -> NativeProps {
		let mut props = NativeProps::default();
		props.aria_mut().role = Some(role);
		props.aria_mut().live_text = Some(text.to_owned());
		props
	}

	fn hears(before: Option<&NativeProps>, props: &NativeProps) -> Option<(String, Live)> {
		announcement(before, props, NativeKind::View)
	}

	#[test]
	fn a_status_speaks_when_its_text_changes() {
		let saving = region(Role::Status, "Saving");
		let saved = region(Role::Status, "Saved");

		assert_eq!(hears(None, &saving), None);
		assert_eq!(
			hears(Some(&saving), &saved),
			Some(("Saved".to_owned(), Live::Polite))
		);
		assert_eq!(hears(Some(&saved), &saved), None);
		assert_eq!(hears(Some(&saved), &region(Role::Status, "")), None);
	}

	#[test]
	fn an_alert_speaks_as_soon_as_it_appears() {
		let failed = region(Role::Alert, "Payment failed");

		assert_eq!(
			hears(None, &failed),
			Some(("Payment failed".to_owned(), Live::Assertive))
		);
		assert_eq!(hears(Some(&failed), &failed), None);
	}

	#[test]
	fn the_current_page_reads_as_the_selected_one() {
		let says = |chosen: Option<bool>, current: Option<Current>| {
			let mut props = NativeProps::default();
			props.aria_mut().selected = chosen;
			props.aria_mut().current = current;
			selected(props.aria())
		};

		assert_eq!(says(None, Some(Current::Page)), Some(true));
		assert_eq!(says(Some(false), Some(Current::Step)), Some(true));
		assert_eq!(says(Some(true), None), Some(true));
		assert_eq!(says(None, Some(Current::False)), None);
		assert_eq!(says(None, None), None);
	}

	#[test]
	fn a_region_that_is_not_live_stays_quiet() {
		let before = region(Role::Group, "One");
		let after = region(Role::Group, "Two");

		assert_eq!(hears(Some(&before), &after), None);
	}
}
