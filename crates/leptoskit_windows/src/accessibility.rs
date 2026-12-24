//! What UI Automation, and so Narrator, NVDA, and JAWS, learn about widgets.
//!
//! A standard edit, check box, radio, or progress bar speaks for itself, and
//! annotations add what ARIA says about it. Every other widget has a provider
//! here: an [`ElementProvider`] for drawn views, text, and buttons, a
//! [`SliderProvider`] for the shared slider value, and a
//! [`DecorativeProvider`] for windows that only hold or decorate others.
//! Live regions raise screen-reader notifications.
// windows-core's COM implementation macro emits these pointer conversions
// and inline attributes; the generated code is outside this crate's control.
// Neither are the names of Windows's constants, which patterns below match.
#![allow(
	clippy::ptr_as_ptr,
	clippy::borrow_as_ptr,
	clippy::ref_as_ptr,
	clippy::inline_always,
	non_upper_case_globals
)]

use std::rc::Rc;
use std::rc::Weak;

use leptoskit_native::Aria;
use leptoskit_native::Invalid;
use leptoskit_native::Live;
use leptoskit_native::NativeEvent;
use leptoskit_native::NativeKind;
use leptoskit_native::NativeProps;
use leptoskit_native::Orientation;
use leptoskit_native::Role;
use leptoskit_native::Tristate;
use windows::Win32::Foundation::E_INVALIDARG;
use windows::Win32::Foundation::E_NOINTERFACE;
use windows::Win32::Foundation::E_OUTOFMEMORY;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows::core::BOOL;
use windows::core::GUID;
use windows::core::HRESULT;
use windows::core::IUnknown;
use windows::core::IUnknownImpl;
use windows::core::Interface;
use windows::core::implement;

use crate::backend::Accessibility;
use crate::backend::Widget;
use crate::backend::is_picture;

mod set;
mod table;

pub(crate) use table::is_cell;

/// The UIA control type an explicitly declared ARIA role maps onto; `None`
/// leaves the widget kind's own.
fn control_type(role: Role) -> Option<UIA_CONTROLTYPE_ID> {
	Some(match role {
		Role::Button | Role::Switch => UIA_ButtonControlTypeId,
		Role::MenuItem | Role::MenuItemCheckbox | Role::MenuItemRadio => UIA_MenuItemControlTypeId,
		Role::Tab => UIA_TabItemControlTypeId,
		Role::TabList => UIA_TabControlTypeId,
		Role::Tree => UIA_TreeControlTypeId,
		Role::TreeItem => UIA_TreeItemControlTypeId,
		Role::Checkbox => UIA_CheckBoxControlTypeId,
		Role::Radio => UIA_RadioButtonControlTypeId,
		Role::Link => UIA_HyperlinkControlTypeId,
		Role::Img => UIA_ImageControlTypeId,
		Role::Slider => UIA_SliderControlTypeId,
		Role::SpinButton => UIA_SpinnerControlTypeId,
		Role::ProgressBar | Role::Meter => UIA_ProgressBarControlTypeId,
		Role::ScrollBar => UIA_ScrollBarControlTypeId,
		Role::TextBox | Role::SearchBox => UIA_EditControlTypeId,
		Role::ComboBox => UIA_ComboBoxControlTypeId,
		Role::List | Role::ListBox => UIA_ListControlTypeId,
		Role::ListItem | Role::Option => UIA_ListItemControlTypeId,
		Role::Grid | Role::TreeGrid => UIA_DataGridControlTypeId,
		Role::Table => UIA_TableControlTypeId,
		Role::Row | Role::Cell | Role::GridCell => UIA_DataItemControlTypeId,
		Role::ColumnHeader | Role::RowHeader => UIA_HeaderItemControlTypeId,
		Role::Dialog | Role::AlertDialog => UIA_WindowControlTypeId,
		Role::Heading | Role::Timer | Role::Marquee | Role::Time | Role::Paragraph => {
			UIA_TextControlTypeId
		}
		Role::Toolbar => UIA_ToolBarControlTypeId,
		Role::Tooltip => UIA_ToolTipControlTypeId,
		Role::Menu => UIA_MenuControlTypeId,
		Role::MenuBar => UIA_MenuBarControlTypeId,
		Role::Separator => UIA_SeparatorControlTypeId,
		Role::Document => UIA_DocumentControlTypeId,
		Role::Group
		| Role::Alert
		| Role::Log
		| Role::Status
		| Role::RadioGroup
		| Role::Region
		| Role::Form
		| Role::Search
		| Role::Main
		| Role::Navigation
		| Role::TabPanel => UIA_GroupControlTypeId,
		_ => return None,
	})
}

/// The UIA control type of a widget kind that declares no role.
fn kind_control_type(kind: NativeKind) -> UIA_CONTROLTYPE_ID {
	match kind {
		NativeKind::Button | NativeKind::Pressable => UIA_ButtonControlTypeId,
		NativeKind::Text | NativeKind::TextRun | NativeKind::RichText => UIA_TextControlTypeId,
		NativeKind::ActivityIndicator => UIA_ProgressBarControlTypeId,
		kind if is_picture(kind) => UIA_ImageControlTypeId,
		_ => UIA_GroupControlTypeId,
	}
}

/// The UIA heading level for an `aria-level`, one to nine.
fn heading_level(level: u32) -> i32 {
	match level {
		1 => HeadingLevel1,
		2 => HeadingLevel2,
		3 => HeadingLevel3,
		4 => HeadingLevel4,
		5 => HeadingLevel5,
		6 => HeadingLevel6,
		7 => HeadingLevel7,
		8 => HeadingLevel8,
		_ => HeadingLevel9,
	}
	.0
}

/// The widget, while its windows still exist.
fn living(widget: &Weak<Widget>) -> windows::core::Result<Rc<Widget>> {
	widget
		.upgrade()
		.filter(|widget| widget.alive.get())
		.ok_or_else(|| HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32).into())
}

/// The system's own account of a widget's window: its place on the screen,
/// its parent, and whether it is enabled.
fn host(widget: &Weak<Widget>, hwnd: HWND) -> windows::core::Result<IRawElementProviderSimple> {
	living(widget)?;
	// SAFETY: A live retained widget owns this HWND on its COM apartment.
	unsafe { UiaHostProviderFromHwnd(hwnd) }
}

/// Takes a window out of what a screen reader visits: one that groups or
/// decorates others, or that the app hides.
#[implement(IRawElementProviderSimple, Agile = false)]
pub(crate) struct DecorativeProvider {
	pub widget: Weak<Widget>,
	pub hwnd: HWND,
}

impl IRawElementProviderSimple_Impl for DecorativeProvider_Impl {
	fn ProviderOptions(&self) -> windows::core::Result<ProviderOptions> {
		Ok(ProviderOptions_ServerSideProvider | ProviderOptions_UseComThreading)
	}

	fn GetPatternProvider(&self, _pattern: UIA_PATTERN_ID) -> windows::core::Result<IUnknown> {
		Err(E_NOINTERFACE.into())
	}

	fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> windows::core::Result<VARIANT> {
		living(&self.widget)?;

		if property == UIA_IsControlElementPropertyId || property == UIA_IsContentElementPropertyId
		{
			return Ok(VARIANT::from(false));
		}

		if property == UIA_NamePropertyId {
			// The widget's own element has the name; repeating it here would
			// double every element in the tree.
			return Ok(VARIANT::from(""));
		}

		Ok(VARIANT::default())
	}

	fn HostRawElementProvider(&self) -> windows::core::Result<IRawElementProviderSimple> {
		host(&self.widget, self.hwnd)
	}
}

/// Speaks for a widget whose window alone says too little: a drawn view, a
/// text, or a button with a role or a state of its own.
#[implement(
	IRawElementProviderSimple,
	IInvokeProvider,
	IToggleProvider,
	IExpandCollapseProvider,
	ISelectionItemProvider,
	IGridProvider,
	ITableProvider,
	IGridItemProvider,
	ITableItemProvider,
	Agile = false
)]
pub(crate) struct ElementProvider {
	pub widget: Weak<Widget>,
	pub hwnd: HWND,
}

/// Whether [`ElementProvider`] speaks for `hwnd`. Other standard controls
/// already describe their values and states to Windows.
pub(crate) fn speaks_for(widget: &Widget, hwnd: HWND) -> bool {
	hwnd == widget.element_window()
		&& (widget.control.is_none()
			|| matches!(
				widget.kind,
				NativeKind::Button
					| NativeKind::Pressable
					| NativeKind::Text
					| NativeKind::TextRun
					| NativeKind::RichText
			))
}

/// Whether pressing the widget does something.
fn presses(kind: NativeKind) -> bool {
	matches!(kind, NativeKind::Button | NativeKind::Pressable)
}

/// The on, off, or mixed state of a toggle, check box, or switch. A radio is
/// selected instead.
fn toggle_state(aria: &Aria) -> Option<ToggleState> {
	if matches!(aria.role, Some(Role::Radio | Role::MenuItemRadio)) {
		return None;
	}

	let toggles = matches!(
		aria.role,
		Some(Role::Checkbox | Role::Switch | Role::MenuItemCheckbox)
	);
	let state = aria
		.checked
		.or(aria.pressed)
		.or_else(|| toggles.then_some(Tristate::False))?;

	Some(match state {
		Tristate::True => ToggleState_On,
		Tristate::False => ToggleState_Off,
		Tristate::Mixed => ToggleState_Indeterminate,
	})
}

/// Whether the widget is the chosen one, for a widget that can be chosen.
fn selection(aria: &Aria) -> Option<bool> {
	let selectable = aria.selected.is_some()
		|| matches!(
			aria.role,
			Some(Role::Tab | Role::Option | Role::Radio | Role::MenuItemRadio)
		);

	selectable.then(|| aria.is_chosen())
}

fn expand_state(aria: &Aria) -> Option<ExpandCollapseState> {
	aria.expanded.map(|expanded| {
		if expanded {
			ExpandCollapseState_Expanded
		} else {
			ExpandCollapseState_Collapsed
		}
	})
}

/// The ARIA states that have no UI Automation property of their own, written
/// the way browsers write them: `current=page;busy=true`.
fn aria_properties(aria: &Aria) -> String {
	let mut properties = Vec::new();

	if let Some(current) = aria.current {
		properties.push(format!("current={}", current.as_str()));
	}

	if let Some(popup) = aria.has_popup {
		properties.push(format!("haspopup={}", popup.as_str()));
	}

	for (name, value) in [
		("busy", aria.busy),
		("modal", aria.modal),
		("readonly", aria.read_only),
	] {
		if let Some(value) = value {
			properties.push(format!("{name}={value}"));
		}
	}

	properties.join(";")
}

/// What ARIA says about a widget, for the properties every provider shares.
fn aria_property(property: UIA_PROPERTY_ID, aria: &Aria, kind: NativeKind) -> Option<VARIANT> {
	Some(match property {
		UIA_AriaRolePropertyId => VARIANT::from(aria.role?.wire_name()),
		UIA_AriaPropertiesPropertyId => {
			let properties = aria_properties(aria);

			if properties.is_empty() {
				return None;
			}

			VARIANT::from(properties.as_str())
		}
		UIA_LocalizedControlTypePropertyId => VARIANT::from(aria.role_description.as_deref()?),
		UIA_HelpTextPropertyId => VARIANT::from(aria.description.as_deref()?),
		UIA_ItemStatusPropertyId => VARIANT::from(aria.value_text.as_deref()?),
		UIA_HeadingLevelPropertyId if aria.effective_role(kind) == Some(Role::Heading) => {
			// A heading without a level is a second-level one, as on the web.
			VARIANT::from(heading_level(aria.level.unwrap_or(2)))
		}
		UIA_LevelPropertyId if aria.effective_role(kind) != Some(Role::Heading) => {
			VARIANT::from(aria.level? as i32)
		}
		UIA_LiveSettingPropertyId => VARIANT::from(match aria.effective_live(kind) {
			Live::Assertive => Assertive.0,
			Live::Polite => Polite.0,
			Live::Off => return None,
		}),
		UIA_PositionInSetPropertyId => VARIANT::from(aria.pos_in_set? as i32),
		UIA_SizeOfSetPropertyId => VARIANT::from(aria.set_size? as i32),
		UIA_IsRequiredForFormPropertyId => VARIANT::from(aria.required?),
		UIA_IsDataValidForFormPropertyId => VARIANT::from(aria.invalid? == Invalid::False),
		UIA_IsDialogPropertyId => {
			VARIANT::from(matches!(aria.role?, Role::Dialog | Role::AlertDialog))
		}
		UIA_OrientationPropertyId => VARIANT::from(match aria.orientation? {
			Orientation::Horizontal => OrientationType_Horizontal.0,
			Orientation::Vertical => OrientationType_Vertical.0,
		}),
		_ => return None,
	})
}

/// What a provider of ours answers. UI Automation takes no answer about
/// validity for "not valid", so a widget is valid until the app says otherwise.
fn provided_property(property: UIA_PROPERTY_ID, aria: &Aria, kind: NativeKind) -> VARIANT {
	aria_property(property, aria, kind).unwrap_or_else(|| {
		if property == UIA_IsDataValidForFormPropertyId {
			VARIANT::from(true)
		} else {
			VARIANT::default()
		}
	})
}

/// Whether a screen reader stops at the widget. A view that only arranges
/// others has nothing to say; its children do.
fn is_element(widget: &Widget, props: &NativeProps) -> bool {
	match props.aria().role {
		Some(Role::None | Role::Presentation | Role::Generic) => props.names_itself(),
		Some(_) => true,
		None => {
			widget.control.is_some()
				|| props.names_itself()
				|| is_picture(widget.kind)
				|| widget.kind == NativeKind::ActivityIndicator
		}
	}
}

impl ElementProvider_Impl {
	/// Presses the widget the way a click does.
	fn press(&self) -> windows::core::Result<()> {
		let widget = living(&self.widget)?;

		if !presses(widget.kind) {
			return Err(HRESULT(UIA_E_NOTSUPPORTED as i32).into());
		}

		if !widget.interactive() {
			return Err(HRESULT(UIA_E_ELEMENTNOTENABLED as i32).into());
		}

		widget.sink.emit(&widget, NativeEvent::Press);
		widget.restore_control();
		Ok(())
	}

	/// Presses the widget unless it already is in the wanted state.
	fn press_unless(&self, reached: impl FnOnce(&Aria) -> bool) -> windows::core::Result<()> {
		if reached(living(&self.widget)?.props.borrow().aria()) {
			return Ok(());
		}

		self.press()
	}
}

impl IRawElementProviderSimple_Impl for ElementProvider_Impl {
	fn ProviderOptions(&self) -> windows::core::Result<ProviderOptions> {
		Ok(ProviderOptions_ServerSideProvider | ProviderOptions_UseComThreading)
	}

	fn GetPatternProvider(&self, pattern: UIA_PATTERN_ID) -> windows::core::Result<IUnknown> {
		let widget = living(&self.widget)?;
		let props = widget.props.borrow();
		let aria = props.aria();

		match pattern {
			UIA_TogglePatternId if toggle_state(aria).is_some() => {
				self.to_interface::<IToggleProvider>().cast()
			}
			UIA_ExpandCollapsePatternId if aria.expanded.is_some() => {
				self.to_interface::<IExpandCollapseProvider>().cast()
			}
			UIA_SelectionItemPatternId if selection(aria).is_some() => {
				self.to_interface::<ISelectionItemProvider>().cast()
			}
			// A toggle is toggled, so that a screen reader says its state.
			UIA_InvokePatternId if presses(widget.kind) && toggle_state(aria).is_none() => {
				self.to_interface::<IInvokeProvider>().cast()
			}
			UIA_GridPatternId if table::is_table(aria.role) => {
				self.to_interface::<IGridProvider>().cast()
			}
			UIA_TablePatternId if table::is_table(aria.role) => {
				self.to_interface::<ITableProvider>().cast()
			}
			UIA_GridItemPatternId if table::is_in_table(&widget) => {
				self.to_interface::<IGridItemProvider>().cast()
			}
			UIA_TableItemPatternId if table::is_in_table(&widget) => {
				self.to_interface::<ITableItemProvider>().cast()
			}
			_ => Err(E_NOINTERFACE.into()),
		}
	}

	fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> windows::core::Result<VARIANT> {
		let widget = living(&self.widget)?;
		let props = widget.props.borrow();
		let aria = props.aria();

		Ok(match property {
			UIA_IsControlElementPropertyId | UIA_IsContentElementPropertyId => {
				VARIANT::from(is_element(&widget, &props))
			}
			UIA_ControlTypePropertyId => VARIANT::from(
				aria.role
					.filter(|_| !table::is_plain_row(&props))
					.and_then(control_type)
					.unwrap_or_else(|| kind_control_type(widget.kind))
					.0,
			),
			UIA_NamePropertyId => {
				let name = props
					.accessibility_label
					.as_deref()
					.or(props.text.as_deref());

				match name {
					Some(name) => VARIANT::from(name),
					None if is_cell(aria.role) || widget.is_named_by_text() => {
						VARIANT::from(words(&widget).as_str())
					}
					// The window's own text is the name.
					None => VARIANT::default(),
				}
			}
			UIA_IsKeyboardFocusablePropertyId => {
				VARIANT::from(presses(widget.kind) && widget.interactive())
			}
			UIA_HasKeyboardFocusPropertyId => {
				// SAFETY: UI Automation calls on the thread that owns the window.
				VARIANT::from(unsafe { GetFocus() } == self.hwnd)
			}
			UIA_PositionInSetPropertyId | UIA_SizeOfSetPropertyId
				if aria.pos_in_set.is_none() && aria.set_size.is_none() =>
			{
				set::place(&widget).map_or_else(VARIANT::default, |(place, size)| {
					VARIANT::from(if property == UIA_SizeOfSetPropertyId {
						size
					} else {
						place
					})
				})
			}
			property => provided_property(property, aria, widget.kind),
		})
	}

	fn HostRawElementProvider(&self) -> windows::core::Result<IRawElementProviderSimple> {
		host(&self.widget, self.hwnd)
	}
}

impl IInvokeProvider_Impl for ElementProvider_Impl {
	fn Invoke(&self) -> windows::core::Result<()> {
		self.press()
	}
}

impl IToggleProvider_Impl for ElementProvider_Impl {
	fn Toggle(&self) -> windows::core::Result<()> {
		self.press()
	}

	fn ToggleState(&self) -> windows::core::Result<ToggleState> {
		let widget = living(&self.widget)?;
		let props = widget.props.borrow();
		Ok(toggle_state(props.aria()).unwrap_or(ToggleState_Off))
	}
}

impl IExpandCollapseProvider_Impl for ElementProvider_Impl {
	fn Expand(&self) -> windows::core::Result<()> {
		self.press_unless(|aria| aria.expanded == Some(true))
	}

	fn Collapse(&self) -> windows::core::Result<()> {
		self.press_unless(|aria| aria.expanded != Some(true))
	}

	fn ExpandCollapseState(&self) -> windows::core::Result<ExpandCollapseState> {
		let widget = living(&self.widget)?;
		let props = widget.props.borrow();
		Ok(expand_state(props.aria()).unwrap_or(ExpandCollapseState_LeafNode))
	}
}

impl ISelectionItemProvider_Impl for ElementProvider_Impl {
	fn Select(&self) -> windows::core::Result<()> {
		self.press_unless(Aria::is_chosen)
	}

	fn AddToSelection(&self) -> windows::core::Result<()> {
		self.press_unless(Aria::is_chosen)
	}

	fn RemoveFromSelection(&self) -> windows::core::Result<()> {
		self.press_unless(|aria| !aria.is_chosen())
	}

	fn IsSelected(&self) -> windows::core::Result<BOOL> {
		Ok(living(&self.widget)?
			.props
			.borrow()
			.aria()
			.is_chosen()
			.into())
	}

	fn SelectionContainer(&self) -> windows::core::Result<IRawElementProviderSimple> {
		// The list or tab list around it is an element of its own already.
		Err(windows::core::Error::empty())
	}
}

/// The ARIA facts a standard control can't know, added to what it already
/// tells Windows.
const ANNOTATIONS: [(GUID, UIA_PROPERTY_ID); 7] = [
	(HelpText_Property_GUID, UIA_HelpTextPropertyId),
	// The same words for NVDA, which reads these controls through MSAA.
	(PROPID_ACC_DESCRIPTION, UIA_HelpTextPropertyId),
	(ItemStatus_Property_GUID, UIA_ItemStatusPropertyId),
	(LiveSetting_Property_GUID, UIA_LiveSettingPropertyId),
	(
		LocalizedControlType_Property_GUID,
		UIA_LocalizedControlTypePropertyId,
	),
	(
		IsRequiredForForm_Property_GUID,
		UIA_IsRequiredForFormPropertyId,
	),
	(
		IsDataValidForForm_Property_GUID,
		UIA_IsDataValidForFormPropertyId,
	),
];

/// Every fact a control may have been given, to take back with the control.
pub(crate) const CONTROL_FACTS: [GUID; 10] = [
	PROPID_ACC_NAME,
	PROPID_ACC_STATE,
	PROPID_ACC_VALUE,
	PROPID_ACC_DESCRIPTION,
	HelpText_Property_GUID,
	ItemStatus_Property_GUID,
	LiveSetting_Property_GUID,
	LocalizedControlType_Property_GUID,
	IsRequiredForForm_Property_GUID,
	IsDataValidForForm_Property_GUID,
];

/// Adds a control's description and form state to what Windows knows about it,
/// and takes back what `before` said and `props` no longer does.
pub(crate) fn annotate_control(
	accessibility: &Accessibility,
	control: HWND,
	kind: NativeKind,
	before: &Aria,
	aria: &Aria,
) {
	for (annotation, property) in ANNOTATIONS {
		if let Some(value) = aria_property(property, aria, kind) {
			accessibility.annotate(control, annotation, &value);
		} else if aria_property(property, before, kind).is_some() {
			accessibility.retract(control, &[annotation]);
		}
	}
}

/// Tells a listening screen reader which states a committed update changed,
/// so it says "expanded" or "selected" while the widget has the focus.
pub(crate) fn report_changes(widget: &Rc<Widget>, before: &Aria) {
	let hwnd = widget.element_window();

	// SAFETY: A query without arguments.
	if !speaks_for(widget, hwnd) || !unsafe { UiaClientsAreListening() }.as_bool() {
		return;
	}

	let props = widget.props.borrow();
	let aria = props.aria();
	let mut changes = Vec::new();
	let mut compare = |property, old: Option<i32>, new: Option<i32>| {
		if old != new {
			let value = |state: Option<i32>| state.map_or_else(VARIANT::default, VARIANT::from);
			changes.push((property, value(old), value(new)));
		}
	};
	compare(
		UIA_ToggleToggleStatePropertyId,
		toggle_state(before).map(|state| state.0),
		toggle_state(aria).map(|state| state.0),
	);
	compare(
		UIA_ExpandCollapseExpandCollapseStatePropertyId,
		expand_state(before).map(|state| state.0),
		expand_state(aria).map(|state| state.0),
	);

	if before.value_text != aria.value_text {
		let value =
			|aria| aria_property(UIA_ItemStatusPropertyId, aria, widget.kind).unwrap_or_default();
		changes.push((UIA_ItemStatusPropertyId, value(before), value(aria)));
	}

	if selection(before) != selection(aria) {
		let value = |aria| VARIANT::from(selection(aria).unwrap_or(false));
		changes.push((
			UIA_SelectionItemIsSelectedPropertyId,
			value(before),
			value(aria),
		));
	}

	let selected = selection(before) == Some(false) && selection(aria) == Some(true);
	// A client may ask for the new state before the calls below return.
	drop(props);

	let provider: IRawElementProviderSimple = ElementProvider {
		widget: Rc::downgrade(widget),
		hwnd,
	}
	.into();

	for (property, old, new) in changes {
		// SAFETY: The provider and both values outlive the call.
		let _ = unsafe { UiaRaiseAutomationPropertyChangedEvent(&provider, property, &old, &new) };
	}

	if selected {
		// SAFETY: The provider outlives the call.
		let _ =
			unsafe { UiaRaiseAutomationEvent(&provider, UIA_SelectionItem_ElementSelectedEventId) };
	}
}

/// Raises a screen-reader notification when a live region's resolved text
/// changed. Call before committing the new props, so the widget still holds
/// the previously announced text.
pub(crate) fn announce_live(widget: &Rc<Widget>, props: &NativeProps) {
	let before = widget.props.borrow();
	let news = props.aria().news(before.aria(), widget.kind);

	if let Some((text, live)) = news {
		say(widget, text, live);
	}
}

/// All the text in an element: what a cell, an item or a hint says.
pub(crate) fn words(widget: &Widget) -> String {
	let mut found = Vec::new();

	for child in widget.children.borrow().iter() {
		let props = child.props.borrow();

		if props.aria().is_hidden() || props.hidden == Some(true) {
			continue;
		}

		let own = props
			.accessibility_label
			.as_deref()
			.or(props.text.as_deref());
		let said = own.map_or_else(|| words(child), str::to_owned);

		if !said.is_empty() {
			found.push(said);
		}
	}

	found.join(" ")
}

/// Has a screen reader say `text` for a widget.
pub(crate) fn say(widget: &Rc<Widget>, text: &str, live: Live) {
	let provider: IRawElementProviderSimple = DecorativeProvider {
		widget: Rc::downgrade(widget),
		hwnd: widget.frame,
	}
	.into();
	let processing = if live == Live::Assertive {
		NotificationProcessing_ImportantAll
	} else {
		NotificationProcessing_All
	};

	let text = windows_core::BSTR::from(text);
	let activity = windows_core::BSTR::from("leptoskit aria-live");
	// SAFETY: the provider is a live COM object retained for this call, and
	// the strings outlive it.
	let _ = unsafe {
		UiaRaiseNotificationEvent(
			&provider,
			NotificationKind_Other,
			processing,
			&text,
			&activity,
		)
	};
}

#[implement(IRawElementProviderSimple, IRangeValueProvider, Agile = false)]
pub(crate) struct SliderProvider {
	pub widget: Weak<Widget>,
	pub hwnd: HWND,
}

impl SliderProvider_Impl {
	fn widget(&self) -> windows::core::Result<Rc<Widget>> {
		living(&self.widget)
	}

	fn state(&self) -> windows::core::Result<leptoskit_native::SliderState> {
		Ok(self.widget()?.props.borrow().slider.unwrap_or_default())
	}
}

impl IRawElementProviderSimple_Impl for SliderProvider_Impl {
	fn ProviderOptions(&self) -> windows::core::Result<ProviderOptions> {
		Ok(ProviderOptions_ServerSideProvider | ProviderOptions_UseComThreading)
	}

	fn GetPatternProvider(&self, pattern: UIA_PATTERN_ID) -> windows::core::Result<IUnknown> {
		if pattern == UIA_RangeValuePatternId {
			return self.to_interface::<IRangeValueProvider>().cast();
		}

		Err(E_NOINTERFACE.into())
	}

	fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> windows::core::Result<VARIANT> {
		let widget = self.widget()?;

		if property == UIA_ControlTypePropertyId {
			return Ok(VARIANT::from(UIA_SliderControlTypeId.0));
		}

		if property == UIA_IsRangeValuePatternAvailablePropertyId {
			return Ok(VARIANT::from(true));
		}

		if property == UIA_IsControlElementPropertyId || property == UIA_IsContentElementPropertyId
		{
			return Ok(VARIANT::from(true));
		}

		if property == UIA_IsEnabledPropertyId {
			return Ok(VARIANT::from(widget.interactive()));
		}

		if property == UIA_NamePropertyId {
			return Ok(VARIANT::from(
				widget
					.props
					.borrow()
					.accessibility_label
					.as_deref()
					.unwrap_or(""),
			));
		}

		let props = widget.props.borrow();
		Ok(provided_property(property, props.aria(), widget.kind))
	}

	fn HostRawElementProvider(&self) -> windows::core::Result<IRawElementProviderSimple> {
		host(&self.widget, self.hwnd)
	}
}

impl IRangeValueProvider_Impl for SliderProvider_Impl {
	fn SetValue(&self, value: f64) -> windows::core::Result<()> {
		let widget = self.widget()?;

		if !widget.interactive() {
			return Err(HRESULT(UIA_E_ELEMENTNOTENABLED as i32).into());
		}

		let state = self.state()?;

		if !value.is_finite() || value < state.min() || value > state.max() {
			return Err(E_INVALIDARG.into());
		}

		let value = state
			.proposed_value(value)
			.expect("finite proposal has a canonical slider value");
		widget
			.sink
			.emit(&widget, NativeEvent::ValueChange { value });
		widget.restore_control();
		Ok(())
	}

	fn Value(&self) -> windows::core::Result<f64> {
		Ok(self.state()?.value())
	}

	fn IsReadOnly(&self) -> windows::core::Result<BOOL> {
		Ok((!self.widget()?.interactive()).into())
	}

	fn Maximum(&self) -> windows::core::Result<f64> {
		Ok(self.state()?.max())
	}

	fn Minimum(&self) -> windows::core::Result<f64> {
		Ok(self.state()?.min())
	}

	fn LargeChange(&self) -> windows::core::Result<f64> {
		let state = self.state()?;
		let span = state.max() - state.min();
		Ok(state
			.step()
			.map_or(span / 10.0, |step| step.min(span / 10.0) * 10.0))
	}

	fn SmallChange(&self) -> windows::core::Result<f64> {
		let state = self.state()?;
		Ok(state.step().unwrap_or((state.max() - state.min()) / 100.0))
	}
}
