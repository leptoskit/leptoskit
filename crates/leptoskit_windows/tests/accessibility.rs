//! What a screen reader is told about real windows, asked the way Narrator and
//! NVDA ask: through UI Automation, from outside the window's own thread.
#![cfg(target_os = "windows")]
#![allow(
	unsafe_code,
	reason = "UI Automation's client interfaces are COM objects"
)]

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::PoisonError;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::time::Duration;
use std::time::Instant;

use leptoskit_native::Current;
use leptoskit_native::Element;
use leptoskit_native::Invalid;
use leptoskit_native::NativeSurface;
use leptoskit_native::Role;
use leptoskit_native::SelectOption;
use leptoskit_native::SliderState;
use leptoskit_native::components::*;
use leptoskit_windows::WindowsBackend;
use leptoskit_windows::WindowsWindow;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::CLSCTX_INPROC_SERVER;
use windows::Win32::System::Com::COINIT_MULTITHREADED;
use windows::Win32::System::Com::CoCreateInstance;
use windows::Win32::System::Com::CoInitializeEx;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::CHILDID_SELF;
use windows::Win32::UI::WindowsAndMessaging::MWMO_INPUTAVAILABLE;
use windows::Win32::UI::WindowsAndMessaging::MsgWaitForMultipleObjectsEx;
use windows::Win32::UI::WindowsAndMessaging::OBJID_CLIENT;
use windows::Win32::UI::WindowsAndMessaging::QS_ALLINPUT;
use windows::core::Interface;

/// How long the client may take to answer before the test fails.
const PATIENCE: Duration = Duration::from_secs(60);

/// Held while a client asks. UI Automation answers one of two clients that
/// start in the same process at the same time with "Unspecified error".
static ASKING: Mutex<()> = Mutex::new(());

/// UI Automation leaves out a window without a size, so what only has a name
/// gets a height.
fn app(open: &Arc<AtomicBool>) -> Element {
	let expanded = open.load(Ordering::SeqCst);
	let pressed = Arc::clone(open);

	View().class("w-full h-full p-4 gap-2").children([
		Text("Settings").role(Role::Heading).aria_level(1),
		Pressable("Details")
			.aria_expanded(expanded)
			.aria_description("Shows the rest")
			.on_press(move || {
				pressed.fetch_xor(true, Ordering::SeqCst);
			})
			.child(Text("Details, drawn")),
		View().role(Role::TabList).aria_label("Sections").children([
			Pressable("General")
				.role(Role::Tab)
				.aria_selected(true)
				.class("h-8"),
			Pressable("Privacy")
				.role(Role::Tab)
				.aria_selected(false)
				.class("h-8"),
		]),
		Button("Bold").aria_pressed(true),
		Pressable("Home")
			.role(Role::Link)
			.aria_current(Current::Page)
			.class("h-8"),
		View()
			.role(Role::Dialog)
			.aria_label("Delete it?")
			.child(Text("This cannot be undone")),
		View()
			.role(Role::Link)
			.aria_label("Read more")
			.child(Text("Drawn inside the link")),
		View().child(Text("In a plain view")),
		View().aria_hidden(true).child(Text("Only for show")),
		TextInput()
			.aria_label("Email")
			.aria_description("We never share it")
			.aria_required(true)
			.aria_invalid(Invalid::True),
		Select()
			.aria_label("Country")
			.value("dk")
			.option_item(SelectOption::new("no", "Norway").group("Europe"))
			.option_item(SelectOption::new("dk", "Denmark").group("Europe")),
		ColorPicker().aria_label("Ink").value("#2563eb"),
	])
}

/// One element as UI Automation describes it.
#[derive(Clone, Debug)]
struct Heard {
	name: String,
	value: String,
	control: UIA_CONTROLTYPE_ID,
	heading: i32,
	help: String,
	aria: String,
	role: String,
	/// Which of these hold: "dialog", "required", "invalid", "focusable".
	traits: Vec<&'static str>,
	expanded: Option<ExpandCollapseState>,
	toggled: Option<ToggleState>,
	selected: Option<bool>,
	/// Which one of how many it is, both 0 when it isn't counted.
	place: [i32; 2],
}

/// Asks UI Automation from its own thread, as a screen reader does.
struct Client {
	automation: IUIAutomation,
	window: IUIAutomationElement,
}

impl Client {
	fn new(window: isize) -> windows::core::Result<Self> {
		// SAFETY: This thread owns its apartment, and the window outlives the
		// client because the test joins this thread first.
		unsafe {
			CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
			let automation: IUIAutomation =
				CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
			let window = automation.ElementFromHandle(HWND(window as *mut _))?;
			Ok(Self { automation, window })
		}
	}

	/// The elements a screen reader stops at.
	fn elements(&self) -> windows::core::Result<Vec<IUIAutomationElement>> {
		// SAFETY: Every interface belongs to this thread's apartment.
		unsafe {
			let found = self.window.FindAll(
				TreeScope_Descendants,
				&self.automation.ControlViewCondition()?,
			)?;
			(0..found.Length()?)
				.map(|index| found.GetElement(index))
				.collect()
		}
	}

	fn named(&self, name: &str) -> windows::core::Result<IUIAutomationElement> {
		for element in self.elements()? {
			// SAFETY: As in `elements`.
			if unsafe { element.CurrentName() }? == name {
				return Ok(element);
			}
		}

		panic!("no element is named {name:?}: {:#?}", self.listen()?);
	}

	fn listen(&self) -> windows::core::Result<Vec<Heard>> {
		self.elements()?
			.into_iter()
			.map(|element| {
				// SAFETY: As in `elements`.
				unsafe {
					let expand: windows::core::Result<IUIAutomationExpandCollapsePattern> =
						element.GetCurrentPatternAs(UIA_ExpandCollapsePatternId);
					let toggle: windows::core::Result<IUIAutomationTogglePattern> =
						element.GetCurrentPatternAs(UIA_TogglePatternId);
					let selection: windows::core::Result<IUIAutomationSelectionItemPattern> =
						element.GetCurrentPatternAs(UIA_SelectionItemPatternId);

					let dialog = element.GetCurrentPropertyValue(UIA_IsDialogPropertyId)?;
					let traits = [
						("dialog", bool::try_from(&dialog).unwrap_or(false)),
						("required", element.CurrentIsRequiredForForm()?.as_bool()),
						("invalid", !element.CurrentIsDataValidForForm()?.as_bool()),
						("focusable", element.CurrentIsKeyboardFocusable()?.as_bool()),
					];

					Ok(Heard {
						name: element.CurrentName()?.to_string(),
						value: element
							.GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(
								UIA_LegacyIAccessiblePatternId,
							)
							.and_then(|pattern| pattern.CurrentValue())
							.unwrap_or_default()
							.to_string(),
						control: element.CurrentControlType()?,
						heading: i32::try_from(
							&element.GetCurrentPropertyValue(UIA_HeadingLevelPropertyId)?,
						)
						.unwrap_or(0),
						help: element.CurrentHelpText()?.to_string(),
						aria: element.CurrentAriaProperties()?.to_string(),
						role: element.CurrentAriaRole()?.to_string(),
						traits: traits
							.into_iter()
							.filter_map(|(name, holds)| holds.then_some(name))
							.collect(),
						expanded: expand
							.and_then(|pattern| pattern.CurrentExpandCollapseState())
							.ok(),
						toggled: toggle.and_then(|pattern| pattern.CurrentToggleState()).ok(),
						selected: selection
							.and_then(|pattern| pattern.CurrentIsSelected())
							.map(windows::core::BOOL::as_bool)
							.ok(),
						place: [
							count(&element, UIA_PositionInSetPropertyId)?,
							count(&element, UIA_SizeOfSetPropertyId)?,
						],
					})
				}
			})
			.collect()
	}
}

fn count(element: &IUIAutomationElement, property: UIA_PROPERTY_ID) -> windows::core::Result<i32> {
	// SAFETY: As in `Client::elements`.
	Ok(i32::try_from(&unsafe { element.GetCurrentPropertyValue(property) }?).unwrap_or(0))
}

/// What the client learned: everything before, and the disclosure's state
/// after it asked to expand and after the app redrew.
struct Answers {
	before: Vec<Heard>,
	/// The name of what "This cannot be undone" is in.
	around: String,
	after: Option<ExpandCollapseState>,
}

impl Answers {
	/// The only element with this name, before anything was asked of the app.
	fn heard(&self, name: &str) -> Heard {
		let found = self
			.before
			.iter()
			.filter(|heard| heard.name == name)
			.collect::<Vec<_>>();
		assert_eq!(found.len(), 1, "{name:?} in {:#?}", self.before);
		found[0].clone()
	}
}

fn ask(window: isize) -> windows::core::Result<Answers> {
	let client = Client::new(window)?;
	let before = client.listen()?;
	let details = client.named("Details")?;
	// SAFETY: As in `Client::elements`.
	let around = unsafe {
		let warning = client.named("This cannot be undone")?;
		let walker = client.automation.ControlViewWalker()?;
		walker.GetParentElement(&warning)?.CurrentName()?
	};

	// SAFETY: As in `Client::elements`.
	let after = unsafe {
		let pattern: IUIAutomationExpandCollapsePattern =
			details.GetCurrentPatternAs(UIA_ExpandCollapsePatternId)?;
		pattern.Expand()?;
		let asked = Instant::now();

		loop {
			let state = pattern.CurrentExpandCollapseState()?;

			if state == ExpandCollapseState_Expanded || asked.elapsed() > PATIENCE / 2 {
				break Some(state);
			}

			std::thread::sleep(Duration::from_millis(20));
		}
	};

	Ok(Answers {
		before,
		around: around.to_string(),
		after,
	})
}

/// Shows the app in a real window and lets the client listen to it.
fn listen_to(open: &Arc<AtomicBool>) -> Answers {
	let state = Arc::clone(open);

	show(move || app(&state), ask)
}

/// Shows `root` in a real window while a client asks about it.
fn show<T: Send + 'static>(
	root: impl Fn() -> Element + 'static,
	ask: impl FnOnce(isize) -> windows::core::Result<T> + Send + 'static,
) -> T {
	let _asking = ASKING.lock().unwrap_or_else(PoisonError::into_inner);
	let window = WindowsWindow::new("Accessibility", 480, 640).unwrap();
	let mut backend = WindowsBackend::new().unwrap();
	backend.set_dpi(window.dpi());
	let surface = Rc::new(RefCell::new(NativeSurface::new(backend)));
	let (width, height) = window.client_size().unwrap();
	surface.borrow_mut().set_viewport(width, height);
	surface.borrow_mut().set_root(&root());
	let weak = Rc::downgrade(&surface);
	surface
		.borrow_mut()
		.backend_mut()
		.set_event_listener(Rc::new(move |id, event| {
			let surface = weak.upgrade().expect("the surface outlives its window");
			let mut surface = surface.borrow_mut();
			surface.dispatch_event(id, &event);
			surface.set_root(&root());
		}));
	window
		.mount(surface.borrow().backend(), surface.borrow().root().unwrap())
		.unwrap();
	window.show();
	window.pump_messages();

	let handle = window.handle().0 as isize;
	let (sender, receiver) = mpsc::channel();
	let client = std::thread::spawn(move || {
		let _ = sender.send(ask(handle));
	});
	let started = Instant::now();
	let answers = loop {
		// Each question arrives as a message, and there are thousands. Waiting
		// for one, as an app does, answers it at once; a sleep of any length
		// would add up.
		// SAFETY: It waits for this thread's own messages, and no handles.
		unsafe { MsgWaitForMultipleObjectsEx(None, 20, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
		window.pump_messages();

		match receiver.try_recv() {
			Ok(answers) => break answers.unwrap(),
			Err(mpsc::TryRecvError::Empty) => {
				assert!(started.elapsed() < PATIENCE, "UI Automation never answered");
			}
			Err(mpsc::TryRecvError::Disconnected) => {
				client.join().unwrap();
				unreachable!("the client sends its answers before it ends");
			}
		}
	};
	client.join().unwrap();
	answers
}

#[test]
fn a_screen_reader_hears_names_roles_and_states() {
	let open = Arc::new(AtomicBool::new(false));
	let answers = listen_to(&open);
	let heard = |name: &str| answers.heard(name);

	let title = heard("Settings");
	assert_eq!(title.control, UIA_TextControlTypeId);
	assert_eq!(title.heading, HeadingLevel1.0);

	let details = heard("Details");
	assert_eq!(details.control, UIA_ButtonControlTypeId);
	assert_eq!(details.expanded, Some(ExpandCollapseState_Collapsed));
	assert_eq!(details.help, "Shows the rest");
	assert_eq!(details.traits, ["focusable"]);
	assert_eq!(answers.after, Some(ExpandCollapseState_Expanded));
	assert!(open.load(Ordering::SeqCst), "expanding presses the button");

	assert_eq!(heard("Sections").control, UIA_TabControlTypeId);
	let general = heard("General");
	assert_eq!(general.control, UIA_TabItemControlTypeId);
	assert_eq!(general.selected, Some(true));
	assert_eq!(heard("Privacy").selected, Some(false));
	assert_eq!(
		["General", "Privacy", "Home"].map(|name| heard(name).place),
		[[1, 2], [2, 2], [0, 0]],
		"tabs are counted, a link is in no set"
	);

	assert_eq!(heard("Bold").toggled, Some(ToggleState_On));

	let home = heard("Home");
	assert_eq!(home.control, UIA_HyperlinkControlTypeId);
	assert_eq!(home.role, "link");
	assert_eq!(home.aria, "current=page");

	assert_eq!(heard("Delete it?").traits, ["dialog"]);
	heard("This cannot be undone");
	heard("Read more");
	heard("In a plain view");

	assert_eq!(answers.around, "Delete it?");

	// Everything in the app, from its first element to its list; after it come
	// what Windows has in a list, and the window's own title bar and buttons.
	let read = answers
		.before
		.iter()
		.map(|heard| heard.name.as_str())
		.take(13)
		.collect::<Vec<_>>();
	assert_eq!(
		read,
		[
			"Settings",
			"Details",
			"Sections",
			"General",
			"Privacy",
			"Bold",
			"Home",
			"Delete it?",
			"This cannot be undone",
			"Read more",
			"In a plain view",
			"Email",
			"Country",
		]
	);

	let email = heard("Email");
	assert_eq!(email.control, UIA_EditControlTypeId);
	assert_eq!(email.help, "We never share it");
	assert_eq!(email.traits, ["required", "invalid", "focusable"]);
}

/// A window's class, description, and value as MSAA has them, which is where
/// NVDA reads the controls that Windows draws.
fn through_msaa(element: &IUIAutomationElement) -> windows::core::Result<[String; 3]> {
	let mut control = std::ptr::null_mut();

	// SAFETY: As in `Client::elements`. On success, `control` holds the one
	// reference to the interface that was asked for.
	unsafe {
		AccessibleObjectFromWindow(
			element.CurrentNativeWindowHandle()?,
			OBJID_CLIENT.0 as u32,
			&IAccessible::IID,
			&raw mut control,
		)?;
		let control = IAccessible::from_raw(control);
		let itself = VARIANT::from(CHILDID_SELF as i32);

		Ok([
			element.CurrentClassName()?.to_string(),
			control.get_accDescription(&itself)?.to_string(),
			control
				.get_accValue(&itself)
				.unwrap_or_default()
				.to_string(),
		])
	}
}

#[test]
fn nvda_hears_what_the_app_adds() {
	let form = || {
		View().class("w-full h-full p-4 gap-2").children([
			TextInput()
				.aria_label("Email")
				.aria_description("We never share it"),
			Slider(SliderState::new(0.0, 100.0, 40.0, None).unwrap())
				.aria_label("Volume")
				.aria_description("For this room only")
				.aria_value_text("Quiet"),
			Button("Bold").aria_pressed(true),
		])
	};
	let [email, volume, bold] = show(form, |window| {
		let client = Client::new(window)?;
		Ok([
			through_msaa(&client.named("Email")?)?,
			through_msaa(&client.named("Volume")?)?,
			through_msaa(&client.named("Bold")?)?,
		])
	});

	assert_eq!(email[1], "We never share it");
	assert_eq!(volume[1..], ["For this room only", "Quiet"]);
	assert_eq!(bold[0], "Leptoskit.NativeButton", "NVDA would not ask us");
}

#[test]
fn a_screen_reader_hears_what_a_picker_shows() {
	let answers = listen_to(&Arc::new(AtomicBool::new(false)));

	let country = answers.heard("Country");
	assert_eq!(country.control, UIA_ComboBoxControlTypeId);
	assert_eq!(country.value, "Denmark");
	assert_eq!(country.expanded, Some(ExpandCollapseState_Collapsed));

	let ink = answers.heard("Ink");
	assert_eq!(ink.control, UIA_ButtonControlTypeId);
	assert_eq!(ink.value, "#2563eb");
}

/// Two rows of a table with three, as a long one has only what is in view.
fn planets() -> Element {
	let row = |index: &str, role, cells: [Element; 2]| {
		View()
			.role(Role::Row)
			.aria_attr("aria-rowindex", index)
			.class("flex-row h-8")
			.children(cells.map(|cell| cell.role(role).class("w-32")))
	};

	View()
		.role(Role::Table)
		.aria_label("Planets")
		.aria_attr("aria-rowcount", "3")
		.child(row(
			"1",
			Role::ColumnHeader,
			[
				View().child(Text("Name")),
				View().aria_label("Moons").child(Button("Moons")),
			],
		))
		.child(View().role(Role::RowGroup).child(row(
			"3",
			Role::Cell,
			[
				View().child(Text("Mars")),
				View().children([Text("2"), Text("known")]),
			],
		)))
}

/// What a screen reader says of a cell on the way to it.
#[derive(Debug, Eq, PartialEq)]
struct Place {
	name: String,
	row: i32,
	column: i32,
	headers: Vec<String>,
	table: String,
}

struct Table {
	rows: i32,
	columns: i32,
	headers: Vec<String>,
	cells: Vec<Place>,
	/// Whether the row that isn't in view has a cell.
	missing: bool,
	outside: bool,
}

fn names(elements: &IUIAutomationElementArray) -> windows::core::Result<Vec<String>> {
	// SAFETY: As in `Client::elements`.
	unsafe {
		(0..elements.Length()?)
			.map(|index| Ok(elements.GetElement(index)?.CurrentName()?.to_string()))
			.collect()
	}
}

fn ask_the_table(window: isize) -> windows::core::Result<Table> {
	let client = Client::new(window)?;
	let element = client.named("Planets")?;

	// SAFETY: As in `Client::elements`.
	unsafe {
		let grid: IUIAutomationGridPattern = element.GetCurrentPatternAs(UIA_GridPatternId)?;
		let table: IUIAutomationTablePattern = element.GetCurrentPatternAs(UIA_TablePatternId)?;
		let place = |row, column| {
			let cell = grid.GetItem(row, column)?;
			let item: IUIAutomationGridItemPattern =
				cell.GetCurrentPatternAs(UIA_GridItemPatternId)?;
			let headers: IUIAutomationTableItemPattern =
				cell.GetCurrentPatternAs(UIA_TableItemPatternId)?;

			Ok(Place {
				name: cell.CurrentName()?.to_string(),
				row: item.CurrentRow()?,
				column: item.CurrentColumn()?,
				headers: names(&headers.GetCurrentColumnHeaderItems()?)?,
				table: item.CurrentContainingGrid()?.CurrentName()?.to_string(),
			})
		};
		let cells = [(0, 0), (0, 1), (2, 0), (2, 1)]
			.into_iter()
			.map(|(row, column)| place(row, column))
			.collect::<windows::core::Result<_>>()?;

		Ok(Table {
			rows: grid.CurrentRowCount()?,
			columns: grid.CurrentColumnCount()?,
			headers: names(&table.GetCurrentColumnHeaders()?)?,
			cells,
			missing: grid.GetItem(1, 0).is_ok(),
			outside: grid.GetItem(3, 0).is_ok(),
		})
	}
}

#[test]
fn a_screen_reader_knows_where_it_is_in_a_table() {
	let table = show(planets, ask_the_table);
	let place = |name: &str, row, column, headers: &[&str]| Place {
		name: name.to_owned(),
		row,
		column,
		headers: headers.iter().map(ToString::to_string).collect(),
		table: "Planets".to_owned(),
	};

	assert_eq!((table.rows, table.columns), (3, 2));
	assert_eq!(table.headers, ["Name", "Moons"]);
	assert_eq!(
		table.cells,
		[
			place("Name", 0, 0, &[]),
			place("Moons", 0, 1, &[]),
			place("Mars", 2, 0, &["Name"]),
			place("2 known", 2, 1, &["Moons"]),
		]
	);
	assert!(!table.missing && !table.outside);
}

#[test]
fn a_table_is_read_cell_by_cell() {
	let heard = show(planets, |window| Client::new(window)?.listen());
	let read = heard
		.iter()
		.map(|heard| (heard.name.as_str(), heard.control))
		.take(11)
		.collect::<Vec<_>>();

	assert_eq!(
		read,
		[
			("Planets", UIA_TableControlTypeId),
			// A row says nothing, so a screen reader goes on to its cells.
			("", UIA_GroupControlTypeId),
			("Name", UIA_HeaderItemControlTypeId),
			("Moons", UIA_HeaderItemControlTypeId),
			("Moons", UIA_ButtonControlTypeId),
			("", UIA_GroupControlTypeId),
			("", UIA_GroupControlTypeId),
			("Mars", UIA_DataItemControlTypeId),
			("2 known", UIA_DataItemControlTypeId),
			("2", UIA_TextControlTypeId),
			("known", UIA_TextControlTypeId),
		]
	);
}

#[test]
fn a_list_item_goes_by_its_text() {
	let item = || View().role(Role::ListItem).class("shrink-0");
	let list = move || {
		View()
			.role(Role::List)
			.aria_label("Fruit")
			.class("w-full h-full")
			.children([
				item().child(Text("Apples")),
				item().children([Text("Pears"), Text("three left")]),
				item().children([Text("Plums"), Button("Remove")]),
				item().aria_label("Figs, dried").child(Text("Figs")),
			])
	};
	let heard = show(list, |window| Client::new(window)?.listen());
	let read = heard
		.iter()
		.map(|heard| (heard.name.as_str(), heard.place))
		.take(10)
		.collect::<Vec<_>>();

	assert_eq!(
		read,
		[
			("Fruit", [0, 0]),
			("Apples", [1, 4]),
			("Pears three left", [2, 4]),
			("Pears", [0, 0]),
			("three left", [0, 0]),
			("", [3, 4]),
			("Plums", [0, 0]),
			("Remove", [0, 0]),
			("Figs, dried", [4, 4]),
			("Figs", [0, 0]),
		]
	);
}
