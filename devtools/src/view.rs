//! The screens, built from leptoskit components.
//!
//! [`screen`] draws the whole interface from a [`Model`]: a header with the
//! connection and the sessions, then either the Elements view (the element
//! tree, and an inspector for the selected element) or one of the app's
//! views (route, queries, mutations, forms, state, calls, commits), which
//! take the full width. Controls run the actions in [`crate::store`].
//!
//! Everything is drawn in the shared design language's working register
//! ([`crate::style`]): the text face for what a person reads, the mono for
//! what the app reports, hairlines between rows, and state shown with an
//! icon, a word and a state colour, never colour alone.

use leptoskit::native::Current;
use leptoskit::native::EventOutcome;
use leptoskit::native::FocusRequest;
use leptoskit::native::Paint;
use leptoskit::native::PathData;
use leptoskit::native::Role;
use leptoskit::native::Stroke;
use leptoskit::native::VectorPath;
use leptoskit::native::ViewBox;
use leptoskit::native::shortcut::Shortcut;
use leptoskit::native::shortcut::use_shortcut;
use leptoskit::prelude::*;
use leptoskit_devtools_protocol::CallStatus;
use leptoskit_devtools_protocol::Capability;
use leptoskit_devtools_protocol::Frame;
use leptoskit_devtools_protocol::MatchKey;
use leptoskit_devtools_protocol::Node;
use leptoskit_devtools_protocol::SessionId;
use leptoskit_devtools_protocol::Value;

use crate::hub;
use crate::model::Connection;
use crate::model::Desktop;
use crate::model::Live;
use crate::model::Model;
use crate::model::Moment;
use crate::model::Panel;
use crate::model::Row;
use crate::model::node_ref_text;
use crate::model::platform_name;
use crate::store;
use crate::style;
use crate::style::BODY;
use crate::style::BUTTON;
use crate::style::BUTTON_ON;
use crate::style::BUTTON_QUIET;
use crate::style::CARD;
use crate::style::CODE;
use crate::style::CODE_QUIET;
use crate::style::DATA;
use crate::style::DATA_QUIET;
use crate::style::EYEBROW;
use crate::style::FIELD;
use crate::style::FIELD_MONO;
use crate::style::HINT;
use crate::style::KEYCAP;
use crate::style::LINE;
use crate::style::MONO;
use crate::style::TITLE;

pub(crate) use crate::style::PAGE;

/// The most lines of JSON a value shows.
const MAX_JSON_LINES: usize = 200;

/// The widest a JSON array or object is printed on one line.
const INLINE_JSON: usize = 48;

/// The id of the region the view tabs control.
const VIEW_PANEL: &str = "devtools-view";

/// The id of the region the inspector's tabs control.
const INSPECTOR_PANEL: &str = "devtools-inspector";

/// The interface, from the current state.
#[must_use]
pub fn page() -> Element {
	style::install();
	store::read(screen)
}

/// The interface for `model`.
#[must_use]
pub fn screen(model: &Model) -> Element {
	// The search field's focus lives here, so a shortcut reaches it from
	// any view.
	let search = FocusRequest::new();
	shortcuts(search);
	name_the_tab(model);

	let body = match &model.desktop {
		Some(desktop) if desktop.editing || model.hub.is_none() => connect_screen(model, desktop),
		_ => View()
			.class("flex-1 min-h-0 flex-row")
			.children((!model.embed && !model.sessions.is_empty()).then(|| sidebar(model)))
			.child(main(model, search)),
	};

	// In the browser panel the shell already has a bar, so the session and
	// the connection move into the row of view tabs.
	let headed = !model.embed || model.session().is_none();
	View()
		.class(PAGE)
		.class("flex-col")
		.children(headed.then(|| header(model)))
		// The notice keeps its slot when there is none, so one arriving
		// doesn't rebuild the layout under it and lose focus.
		.child(
			model
				.notice
				.as_deref()
				.map_or_else(|| View().class("hidden"), notice),
		)
		.child(body)
		.child(keys_sheet(model))
}

/// The browser tab's title names what it shows, so a tab, a window list
/// and a screen reader say "Calls · iOS · iPhone 17 · commonplace" rather
/// than only "leptoskit devtools".
fn name_the_tab(model: &Model) {
	#[cfg(feature = "web")]
	{
		let title = match model.session() {
			Some(live) if !model.embed => format!(
				"{} · {} · {} — leptoskit devtools",
				model.panel.label(),
				live.label(),
				live.info.hello.app
			),
			_ => "leptoskit devtools".to_owned(),
		};

		if let Some(document) = web_sys::window().and_then(|window| window.document())
			&& document.title() != title
		{
			document.set_title(&title);
		}
	}
	#[cfg(not(feature = "web"))]
	let _ = model;
}

thread_local! {
	/// The shown list's filter field, for Ctrl+F on a list view.
	static LIST_FIELD: std::cell::Cell<Option<FocusRequest>> = const { std::cell::Cell::new(None) };
	/// The Pick button, which the picking shortcut focuses from any view.
	static PICK: std::cell::Cell<Option<FocusRequest>> = const { std::cell::Cell::new(None) };
	/// The row whose details the shown list shows, picked or not.
	static SHOWN: std::cell::RefCell<Option<(Panel, String)>> = const { std::cell::RefCell::new(None) };
	/// The shown list's or tree's selected row, which takes focus after a
	/// switch to another session from inside a pane.
	static ROW: std::cell::Cell<Option<FocusRequest>> = const { std::cell::Cell::new(None) };
	/// The selected view's tab, which takes focus when a key steps views.
	static TAB: std::cell::Cell<Option<FocusRequest>> = const { std::cell::Cell::new(None) };
	/// How the list being built is sorted, in words, as its sorted column
	/// header says it: the list's own description repeats it.
	static SORTED: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// The views in tab order: Elements, then the app's.
fn view_order() -> Vec<Panel> {
	std::iter::once(Panel::Node).chain(Panel::APP).collect()
}

/// Moves to the next or previous view, as Ctrl+] and Ctrl+[ do from
/// anywhere in the shown session, and puts focus on its tab.
fn step_view(by: isize) {
	let order = view_order();
	let (current, elements) = store::peek(|model| {
		let at = if model.panel.is_element() {
			0
		} else {
			order
				.iter()
				.position(|panel| *panel == model.panel)
				.unwrap_or(0)
		};

		(at, model.panel.is_element())
	});
	let next = (current as isize + by).rem_euclid(order.len() as isize) as usize;

	if !(next == 0 && elements) {
		store::panel(order[next]);
	}

	if let Some(tab) = TAB.with(std::cell::Cell::get) {
		tab.request();
	}
}

/// Shows another session, then puts focus on its selected row, so focus
/// isn't left on a control whose meaning just changed.
fn switch_to(id: &SessionId) {
	store::follow(|| store::switch(id));

	if let Some(row) = ROW.with(std::cell::Cell::get) {
		row.request();
	}
}

/// The list and row whose details show now, whether picked by hand or
/// chosen because nothing was: the app's changes keep it shown, rather than
/// a newer failure taking its place.
pub fn shown_row() -> Option<(Panel, String)> {
	SHOWN.with(|cell| cell.borrow().clone())
}

/// The keys that work wherever focus is: Escape stops picking, ⌘⇧C or
/// Ctrl+Shift+C picks, ⌘F / Ctrl+F filters what is shown: the list on a
/// list view, the tree elsewhere, and ⌘[ / ⌘] or Ctrl+[ / Ctrl+] step
/// through the views. A single character never works
/// page-wide, so typing can't trip it: / works only from the tree or a list.
fn shortcuts(search: FocusRequest) {
	// Find means filter what is shown: a list's own field on a list view,
	// the tree's search everywhere else.
	let find = move || {
		let panel = store::peek(|model| model.panel);
		let list = LIST_FIELD.with(std::cell::Cell::get);

		match list {
			Some(field) if !panel.is_element() && panel != Panel::Route => field.request(),
			_ => {
				if !panel.is_element() {
					store::panel(Panel::Node);
				}

				search.request();
			}
		}
	};
	use_shortcut(Shortcut::key("Escape"), || {
		store::cancel_pick();
	});
	// Picking starts on the elements view: focus goes to Pick, pressed,
	// so it isn't left behind on a list that has gone.
	let pick = FocusRequest::new();
	PICK.with(|cell| cell.set(Some(pick)));
	use_shortcut(Shortcut::primary("c").shift(), move || {
		let can = store::peek(|model| {
			model
				.session()
				.is_some_and(|live| live.has(Capability::Picking))
		});
		if can {
			store::pick();
			pick.request();
		}
	});
	use_shortcut(Shortcut::primary("f"), find);
	use_shortcut(Shortcut::primary("["), || step_view(-1));
	use_shortcut(Shortcut::primary("]"), || step_view(1));

	use_shortcut(Shortcut::key("?").shift().unless_typing(), || {
		if !store::peek(|model| model.question_key_off) {
			store::show_keys(true);
		}
	});
}

/// A key on the sheet: a word on a keycap, or a drawn arrow.
#[derive(Clone, Copy)]
enum Cap {
	/// Ctrl, or Cmd on a Mac.
	Primary,
	/// Alt, or Option on a Mac.
	Alt,
	Word(&'static str),
	Arrow(&'static str),
}

/// The keys, how a reader says them, and what they do, as the sheet lists
/// them.
const KEYS: [(&[Cap], &str, &str); 17] = [
	(
		&[Cap::Primary, Cap::Word("[")],
		"{primary} plus left bracket",
		"The view before",
	),
	(
		&[Cap::Primary, Cap::Word("]")],
		"{primary} plus right bracket",
		"The view after",
	),
	(
		&[Cap::Primary, Cap::Word("F")],
		"{primary} plus F",
		"Filter the list, or search the tree",
	),
	(
		&[Cap::Word("/")],
		"Slash",
		"The same, from the tree or a list",
	),
	(
		&[Cap::Primary, Cap::Word("Shift"), Cap::Word("C")],
		"{primary} plus Shift plus C",
		"Pick an element in the app",
	),
	(
		&[Cap::Arrow(UP), Cap::Arrow(DOWN)],
		"Up or Down arrow",
		"The row before or after",
	),
	(
		&[Cap::Word("PgUp"), Cap::Word("PgDn")],
		"Page Up or Page Down",
		"Ten rows up or down",
	),
	(
		&[Cap::Word("Home"), Cap::Word("End")],
		"Home or End",
		"The first or last row",
	),
	(
		&[Cap::Arrow(LEFT), Cap::Arrow(ARROW)],
		"Left or Right arrow",
		"Fold or unfold a tree row",
	),
	(
		&[Cap::Alt, Cap::Arrow(UP), Cap::Arrow(DOWN)],
		"{alt} plus Up or Down arrow",
		"The row before or after that differs on another platform",
	),
	(
		&[Cap::Alt, Cap::Arrow(LEFT)],
		"{alt} plus Left arrow",
		"Back to where you followed a link from",
	),
	(
		&[Cap::Word("A–Z")],
		"A letter",
		"The next row that starts with it",
	),
	(
		&[Cap::Word("Enter")],
		"Enter",
		"Into a row's details, or a tree row's classes",
	),
	(
		&[Cap::Word("Shift"), Cap::Word("Enter")],
		"Shift plus Enter",
		"The search match before",
	),
	(
		&[Cap::Word("Esc")],
		"Escape",
		"Back to the row; stop picking; clear a search",
	),
	(
		&[Cap::Primary, Cap::Word("Enter")],
		"{primary} plus Enter",
		"Apply classes, or save an edit",
	),
	(&[Cap::Word("?")], "Question mark", "This list of keys"),
];

/// Whether this device's shortcuts take ⌘ rather than Control.
fn on_a_mac() -> bool {
	let mut press = leptoskit::native::KeyPress::new("k");
	press.meta = true;
	press.is_primary()
}

/// The shortcut key as hints name it: Cmd on a Mac, Ctrl elsewhere.
fn primary_key() -> &'static str {
	if on_a_mac() { "Cmd" } else { "Ctrl" }
}

/// The sheet of keys: every key that works anywhere, with what it does.
/// `?` opens it from anywhere but a text field, and so does Keys in the
/// header. The whole card scrolls, so at any zoom every key can be reached.
fn keys_sheet(model: &Model) -> Element {
	let mac = on_a_mac();
	let (primary, spoken) = if mac {
		("Cmd", "Command")
	} else {
		("Ctrl", "Control")
	};
	let alt = if mac { "Option" } else { "Alt" };
	let keycap = |cap: Cap| {
		match cap {
		Cap::Primary | Cap::Alt | Cap::Word(_) => Text(match cap {
			Cap::Word(word) => word.to_owned(),
			Cap::Alt => alt.to_owned(),
			_ => primary.to_owned(),
		})
		.class(KEYCAP)
		.class("text-[var(--dt-ink)]"),
		Cap::Arrow(path) => View()
			.class("h-[22px] w-6 items-center justify-center rounded border border-[var(--dt-surface-line)] bg-[var(--dt-paper)]")
			.child(line_icon(path, "", "h-3 w-3 text-[var(--dt-ink)]")),
	}
	};
	let mut sheet = Modal(model.keys_open).role(Role::Dialog);

	// Closed, it holds nothing to name it or take focus.
	if model.keys_open {
		sheet = sheet
			.aria_labelled_by(["dt-keys-title"])
			.initial_focus("dt-keys-close");
	}

	sheet
		.class(
			"items-center justify-center bg-[var(--dt-scrim)] px-4 py-8 max-[480px]:px-2 max-[480px]:py-2",
		)
		.on_dismiss(|| store::show_keys(false))
		// Closed, it holds nothing, so nothing in it answers a search by
		// name.
		.children(model.keys_open.then(|| {
			// A card edged in full ink, so it holds against the scrim. Its
			// title and Close stay put; only the list scrolls, so at any
			// zoom every key can be reached and Close never goes.
			View()
				.class(
					CARD.replace(style::EDGE, "border-[var(--dt-ink)]")
						.replace(" p-3", "")
						.replace("gap-3 ", ""),
				)
				.class("w-full max-w-[34rem] max-h-full overflow-hidden")
				.child(
					View()
						.class(
							"h-14 shrink-0 flex-row items-center gap-3 border-b px-5 max-[480px]:px-4",
						)
						.class(LINE)
						.child(
							Heading(2, "Keyboard keys")
								.id("dt-keys-title")
								.class(TITLE)
								.class("flex-1"),
						)
						.child(
							Button("Close")
								.id("dt-keys-close")
								.class(BUTTON_QUIET)
								.on_press(|| store::show_keys(false)),
						),
				)
				.child(
					ScrollView()
						.role(Role::Region)
						.aria_labelled_by(["dt-keys-title"])
						.tab_index(0)
						.class("flex-1 min-h-0")
						.child(
							View()
								.role(Role::List)
								.class("px-5 pb-3 max-[480px]:px-4")
								.children(KEYS.iter().enumerate().map(|(index, (caps, said, what))| {
									View()
										.role(Role::ListItem)
										.class(
											"min-h-9 flex-row items-center gap-x-4 py-1.5 max-[480px]:gap-x-3",
										)
										// Rules between rows; the card's own
										// edge closes the last.
										.class(if index + 1 < KEYS.len() { "border-b" } else { "" })
										.class(LINE)
										// Read as words: the keys spelled out,
										// then what they do.
										.child(
											Text(format!(
												"{}: ",
												said.replace("{primary}", spoken).replace("{alt}", alt)
											))
											.class(
												"absolute left-0 top-0 h-px w-px overflow-hidden text-[13px]",
											),
										)
										.child(
											View()
												.class(
													"w-36 shrink-0 flex-row flex-wrap items-center gap-1 max-[480px]:w-28",
												)
												.aria_hidden(true)
												.children(caps.iter().map(|cap| keycap(*cap))),
										)
										.child(
											Text((*what).to_owned())
												.class(BODY)
												.class("min-w-0 flex-1"),
										)
								})),
						),
				)
				// A key pressed alone that works from anywhere can be
				// turned off, for speech and switch input.
				.child(
					View()
						.class(
							"shrink-0 flex-row flex-wrap items-center gap-x-3 gap-y-1 border-t px-5 py-2 max-[480px]:px-4",
						)
						.class(LINE)
						.child(
							Text(if model.question_key_off {
								"The question mark alone is off: open this list from the Keys button."
							} else {
								"The question mark alone opens this list from anywhere."
							})
							.class(HINT)
							.class("min-w-0 flex-1"),
						)
						.child({
							let on = model.question_key_off;
							Pressable(if on {
								"Turn on the question mark key"
							} else {
								"Turn off the question mark key"
							})
							.class(BUTTON_QUIET)
							.class("shrink-0")
							.child(Text(if on { "Turn on" } else { "Turn off" }).class("text-[15px]"))
							.on_press(move || store::question_key(on))
						}),
				)
		}))
}

/// Keys in the header: opens the sheet of keyboard keys.
/// In the panel, and on a page under 640px, it is the keycap alone.
fn keys_button(compact: bool) -> Element {
	Pressable("Keys, question mark")
		.aria_description("Lists every key DevTools answers. Shortcut: question mark.")
		.class(BUTTON_QUIET)
		.class("shrink-0 gap-1.5 max-[640px]:px-1.5")
		.class(if compact { "px-1.5" } else { "" })
		.children((!compact).then(|| {
			Text("Keys")
				.class("text-[13px] text-[var(--dt-quiet)]")
				.class("max-[640px]:hidden")
		}))
		.child(
			Text("?")
				.class(MONO)
				.class(KEYCAP)
				.class("text-[var(--dt-quiet)]")
				.aria_hidden(true),
		)
		.on_press(|| store::show_keys(true))
}

// The connect screen.

fn connect_screen(model: &Model, desktop: &Desktop) -> Element {
	ConnectScreen(ConnectScreenProps {
		address: desktop.address.clone(),
		draft: desktop.draft.clone(),
		connection: model.connection.clone(),
		hub_version: model.hub.as_ref().map(|hub| hub.version.clone()),
		error: desktop.error.clone(),
		can_return: desktop.editing && model.hub.is_some(),
	})
}

/// Props for [`ConnectScreen`].
#[derive(Props)]
struct ConnectScreenProps {
	address: String,
	draft: String,
	connection: Connection,
	hub_version: Option<String>,
	error: Option<String>,
	can_return: bool,
}

/// Standalone desktop connect screen: hub address field, connection state, and
/// instructions for starting a hub when none answers.
#[component]
fn ConnectScreen(props: ConnectScreenProps) -> Element {
	let parsed = hub::native::parse_hub_address(&props.draft);
	let valid = parsed.is_ok();

	let (tone, status_text) = match (&props.connection, &props.hub_version) {
		(Connection::Connecting, _) => (Tone::Info, format!("Connecting to {}…", props.address)),
		(Connection::Live, Some(version)) => (
			Tone::Good,
			format!("Connected to leptoskit {version} at {}", props.address),
		),
		(Connection::Live, None) => (Tone::Good, format!("Connected to {}", props.address)),
		(Connection::Lost, _) => (Tone::Warn, format!("No hub answered at {}", props.address)),
	};

	let hint = parsed.err().map(str::to_owned).or(props.error);
	let missing_hub = props.connection == Connection::Lost || props.hub_version.is_none();
	let connect = Button("Connect")
		.enabled(valid)
		.aria_description(if valid {
			"Connect to the hub at this address."
		} else {
			"Enter a hub address such as http://127.0.0.1:7340."
		})
		.on_press(store::connect_hub);

	View()
		.test_id("connect-screen")
		.role(Role::Main)
		.class("flex-1 items-center justify-center p-6")
		.child(
			View()
				.class(CARD)
				.class("w-full max-w-lg gap-5 p-6")
				.child(
					View()
						.class("gap-2")
						.child(mark(28.0))
						.child(
							Heading(2, "Connect to a DevTools hub")
								.class("text-2xl leading-tight text-[var(--dt-ink)]"),
						)
						.child(status_line(tone, Status(status_text).class(BODY))),
				)
				.child(
					View()
						.class("gap-2")
						// The field's own label; the field names itself.
						.child(Text("HUB ADDRESS").class(EYEBROW).aria_hidden(true))
						.child(
							View()
								.class("flex-row flex-wrap items-center gap-2")
								.child(
									TextInput()
										.class(FIELD_MONO)
										.class("flex-1 min-w-48")
										.accessibility_label("Hub address")
										.placeholder(hub::native::DEFAULT_ADDRESS)
										.aria_invalid(!valid)
										.value(props.draft)
										.on_change(store::edit_hub_address)
										.on_submit(store::connect_hub),
								)
								.child(if valid {
									primary(connect)
								} else {
									connect.class(BUTTON)
								})
								.children(props.can_return.then(|| {
									Button("Back").class(BUTTON).on_press(store::close_connect)
								})),
						)
						.children(hint.map(|message| {
							status_line(Tone::Warn, Text(message).class(state_text(Tone::Warn)))
						})),
				)
				.children(missing_hub.then(|| {
					View()
						.class("gap-2 border-t pt-4")
						.class(LINE)
						.child(eyebrow("START A HUB"))
						.child(
							Text(
								"Run leptoskit dev in your app's folder to start the DevTools hub:",
							)
							.class(BODY),
						)
						.child(command("leptoskit dev"))
						.child(
							Text(format!(
								"It listens at {} by default (use --devtools-port to change it). \
								 The debugger connects automatically as soon as the hub answers.",
								hub::native::DEFAULT_ADDRESS,
							))
							.class(HINT),
						)
						.children((props.connection == Connection::Lost).then(|| {
							Button("Try again")
								.class(BUTTON)
								.class("self-start")
								.on_press(store::retry_hub)
						}))
				})),
		)
}

// The header.

fn header(model: &Model) -> Element {
	let title = if model.desktop.is_some() {
		"leptoskit debugger"
	} else {
		"leptoskit devtools"
	};

	let desktop_bar = model.desktop.as_ref().map(|desktop| {
		View()
			.class("shrink-0 flex-row items-center gap-2")
			.child(
				Text(desktop.address.clone())
					.class(DATA_QUIET)
					.class("max-[700px]:hidden"),
			)
			.children((!desktop.editing && model.hub.is_some()).then(|| {
				Button("Change hub")
					.class(BUTTON)
					.on_press(store::open_connect)
			}))
	});

	let showing_sessions = model
		.desktop
		.as_ref()
		.is_none_or(|desktop| !desktop.editing)
		&& !model.sessions.is_empty();
	// The panel lists its sessions as chips until one is picked; under 700px
	// a picker replaces them, so no chip is ever cut. A window too narrow
	// for the sidebar names its sessions in a picker.
	let chips = (showing_sessions && model.embed)
		.then(|| session_strip(model).class("min-w-0 shrink max-[700px]:hidden"));
	let picker = showing_sessions.then(|| {
		session_picker(model).class(if model.embed {
			"hidden max-[700px]:flex min-w-28 max-w-64 max-[480px]:flex-1 max-[480px]:max-w-none"
		} else {
			"hidden max-[1440px]:flex w-72 min-w-28 shrink max-[800px]:w-auto max-[800px]:flex-1 max-[800px]:max-w-80"
		})
	});

	let (brand, tool) = title.split_once(' ').unwrap_or((title, ""));
	View()
		.role(Role::Banner)
		.class("relative shrink-0 flex-row items-center gap-3 border-b bg-[var(--dt-surface)] px-4 max-[480px]:gap-2 max-[480px]:px-3")
		.class(if model.embed { "h-10" } else { "h-12" })
		.class(LINE)
		// The page's heading is read whole; the wordmark beside it puts the
		// brand in ink and the tool's name in quiet, and under 800px gives
		// its room to the session picker.
		.child(
			Heading(1, title).class("absolute left-0 top-0 h-px w-px overflow-hidden text-[13px]"),
		)
		.children((!model.embed).then(|| mark(24.0).aria_hidden(true)))
		.children((!model.embed).then(|| {
			View()
				.class("shrink-0 flex-row items-center gap-1.5 max-[800px]:hidden")
				.aria_hidden(true)
				.child(Text(brand.to_owned()).class("text-lg leading-none text-[var(--dt-ink)]"))
				.child(Text(tool.to_owned()).class("text-lg leading-none text-[var(--dt-quiet)]"))
		}))
		.children(model.hub.as_ref().filter(|_| !model.embed).map(|hub| {
			// The version goes with the wordmark it belongs to.
			Text(hub.version.clone())
				.class(DATA_QUIET)
				.class("shrink-0 max-[960px]:hidden")
		}))
		// The session first and its connection after it, so a change of
		// word never moves the picker.
		.children(chips)
		.children(picker)
		.child(connection(model))
		.child(View().class("flex-1 max-[800px]:hidden"))
		.children(desktop_bar)
		// Under 360px the "?" key alone opens the sheet, so the session's
		// name and "Live" keep their room.
		.child(keys_button(model.embed).class("max-[800px]:ml-auto max-[360px]:hidden"))
		.children((!model.embed).then(appearance_toggle))
}

/// The change stream's state: an icon, a word, and its colour.
fn connection(model: &Model) -> Element {
	let (tone, word) = match model.connection {
		Connection::Connecting => (Tone::Info, "Connecting…"),

		Connection::Live if model.sessions.is_empty() => (Tone::Good, "Hub running"),
		Connection::Live => (Tone::Good, "Live"),
		Connection::Lost => (Tone::Warn, "Reconnecting…"),
	};

	View()
		.class("shrink-0 flex-row items-center gap-1.5")
		.child(icon(tone))
		// State is a mark and a word; on a phone a long word is read but
		// not shown, so the session picker keeps its room, and the band
		// under the views says it in full.
		.child(
			// Not a live region: the one announcer says each change once.
			Text(word)
				.class(format!("text-[13px] {}", state_text(tone)))
				.class(match model.connection {
					// "Live" is short enough to show at every width.
					Connection::Live => "",
					Connection::Lost if model.desktop.is_none() => {
						"max-[480px]:absolute max-[480px]:h-px max-[480px]:w-px max-[480px]:overflow-hidden"
					}

					_ => {
						"max-[360px]:absolute max-[360px]:h-px max-[360px]:w-px max-[360px]:overflow-hidden"
					}
				}),
		)
}

fn appearance_toggle() -> Element {
	use leptoskit::appearance::Appearance;

	let appearance = leptoskit::appearance::get();

	let current = match appearance {
		Appearance::System => "System",
		Appearance::Light => "Light",
		Appearance::Dark => "Dark",
	};

	// Drawn in ink: Cloud's sun and moon, or a disc half light and half
	// dark for the device's own.
	let drawn = match appearance {
		Appearance::Light => line_icon(SUN, "", "h-4 w-4 text-[var(--dt-ink)]"),
		Appearance::Dark => line_icon(MOON, "", "h-4 w-4 text-[var(--dt-ink)]"),
		Appearance::System => line_icon(DISC, HALF_DISC, "h-4 w-4 text-[var(--dt-ink)]"),
	};

	Pressable(format!("Theme: {current}"))
		.aria_description("Switches between the device's appearance, light, and dark.")
		.class(BUTTON_QUIET)
		.class("shrink-0 gap-1")
		.child(drawn.class("mr-1"))
		.child(Text("Theme:").class("text-[13px] text-[var(--dt-quiet)] max-[800px]:hidden"))
		// The word keeps one width, so the icon stays put as it cycles; on a
		// phone the icon says it, and the name still does.
		.child(
			Text(current)
				.class("min-w-[3.25rem] text-[13px] text-[var(--dt-ink)]")
				.class("max-[480px]:hidden"),
		)
		.on_press(store::cycle_appearance)
}

/// The sessions as a row of chips, for the panel and narrow windows.
fn session_strip(model: &Model) -> Element {
	let shown = model.session().map(|live| live.info.hello.app.clone());
	let apps = model.apps();
	// A chip names its app only beside another app's chips.
	let several = apps.len() > 1;
	ScrollView()
		.class("flex-row items-center gap-2")
		.role(Role::Group)
		.aria_label("Sessions")
		.children(apps.into_iter().flat_map(|(app, sessions)| {
			let named = several && shown.as_deref() != Some(app);
			sessions.into_iter().map(move |live| {
				let label = if named {
					format!("{app} · {}", live.label())
				} else {
					live.label()
				};

				session_chip(model, live, label)
			})
		}))
}

fn session_chip(model: &Model, live: &Live, label: String) -> Element {
	let id = live.info.id.clone();
	let shown = model.current.as_ref() == Some(&id);
	let failed = failures(model, live);
	Pressable(health_label(&label, failed))
		.class("min-h-7 shrink-0 flex-row items-center gap-2 rounded-full cursor-pointer")
		// The shown one takes the thicker pen, and pads by that much less,
		// so its neighbours stay put as the choice moves.
		.class(if shown {
			"border-2 border-[var(--dt-ink)] bg-[var(--dt-mark)] px-[11.5px]"
		} else {
			"border-[1.5px] border-[var(--dt-control-line)] px-3 hover:bg-[var(--dt-hover)]"
		})
		.aria_current(if shown { Current::True } else { Current::False })
		.child(platform_dot(live))
		.child(Text(label).class("text-[13px] text-[var(--dt-ink)]"))
		.children((failed > 0).then(|| failure_badge(failed)))
		.on_press(move || store::switch(&id))
}

/// The sessions as a picker, for a panel or a window too narrow for the
/// sidebar. The shown session's failures sit beside it as a badge, so its
/// name is never cut to fit them; the others say theirs in their names.
fn session_picker(model: &Model) -> Element {
	let current = model
		.current
		.as_ref()
		.map(|id| id.0.clone())
		.unwrap_or_default();
	let apps = model.apps();
	let several = apps.len() > 1;
	let shown_failed = model.session().map_or(0, |live| failures(model, live));
	let shown = current.clone();
	let options = apps.into_iter().flat_map(move |(app, sessions)| {
		let current = shown.clone();
		sessions.into_iter().map(move |live| {
			let name = if several {
				format!("{app} · {}", live.label())
			} else {
				live.label()
			};
			let label = match failures(model, live) {
				failed if failed > 0 && live.info.id.0 != current => {
					format!("{name} ({failed} failed)")
				}

				_ => name,
			};

			SelectOption::new(live.info.id.0.clone(), label)
		})
	});
	let mut picker = Select()
		.class(FIELD)
		.class("min-w-0 flex-1 pt-1 pb-0 truncate")
		.accessibility_label("Session")
		.value(current);

	if shown_failed > 0 {
		picker = picker.aria_description(format!("{shown_failed} failed"));
	}

	for option in options {
		picker = picker.option_item(option);
	}

	View()
		.class("min-w-0 flex-row items-center gap-2")
		.child(picker.on_change(|id| store::switch(&SessionId::new(id))))
		// On a phone the name gets the room: the picker already says how
		// many failed.
		.children((shown_failed > 0).then(|| {
			failure_badge(shown_failed)
				.aria_hidden(true)
				.class("max-[480px]:hidden")
		}))
}

/// How many of a session's queries, values and calls failed.
fn failures(model: &Model, live: &Live) -> usize {
	Panel::APP
		.into_iter()
		.filter(|panel| supports(live, *panel))
		.map(|panel| counts(model, live, panel).1)
		.sum()
}

fn health_label(label: &str, failed: usize) -> String {
	match failed {
		0 => label.to_owned(),
		failed => format!("{label}, {failed} failed"),
	}
}

/// A failure count: the bad icon and the number on the bad wash, so it
/// never reads as "times".
fn failure_badge(failed: usize) -> Element {
	View()
		.class("shrink-0 flex-row items-center gap-1 rounded-full bg-[var(--dt-bad-wash)] px-1.5")
		.aria_hidden(true)
		.child(icon(Tone::Bad))
		.child(
			Text(failed.to_string())
				.class(MONO)
				.class("text-[12px] leading-snug tabular-nums text-[var(--dt-bad)]"),
		)
}

fn notice(message: &str) -> Element {
	View()
		.class("shrink-0 flex-row items-center gap-2 border-y-2 border-[var(--dt-warn)] bg-[var(--dt-warn-wash)] px-3 py-1.5")
		.child(icon(Tone::Warn))
		.child(Alert(message).class("flex-1 text-[15px] text-[var(--dt-ink)]"))
		.child(
			Button("Dismiss")
				.class(BUTTON_QUIET)
				.on_press(store::dismiss),
		)
}

// The sessions.

fn sidebar(model: &Model) -> Element {
	let body =
		model.apps().into_iter().map(|(app, sessions)| {
			let count = sessions.len();
			View()
				.class("gap-1")
				.child(
					// The app's name sits on the line of the view tabs beside it.
					View()
						.class("h-10 flex-row items-center gap-2 px-4")
						.child(
							Heading(2, app.to_uppercase())
								.class(EYEBROW)
								.accessibility_label(app),
						)
						.child(Text(plural(count, "session", "sessions")).class(DATA_QUIET)),
				)
				// A list, so a reader hears how many sessions the app has and
				// where the shown one sits among them.
				.child(
					View()
						.role(Role::List)
						.aria_label(format!("{app} sessions"))
						.class("gap-1")
						.children(sessions.into_iter().map(|live| {
							View().role(Role::ListItem).child(session_row(model, live))
						})),
				)
		});

	View()
		.role(Role::Navigation)
		.aria_label("Sessions")
		.class("w-60 shrink-0 border-r bg-[var(--dt-surface)] max-[1440px]:hidden")
		.class(LINE)
		.child(
			ScrollView()
				.class("flex-1 pr-2 pb-4")
				.child(View().class("gap-4").children(body)),
		)
}

fn session_row(model: &Model, live: &Live) -> Element {
	let id = live.info.id.clone();
	let shown = model.current.as_ref() == Some(&id);
	let earlier = model.superseded(live);
	let label = live.label();
	let failed = failures(model, live);

	Pressable(health_label(
		&if earlier {
			format!("{label}, an earlier load")
		} else {
			label.clone()
		},
		failed,
	))
	.class("relative min-h-8 flex-row items-center gap-2 rounded-r-lg pl-4 pr-2 cursor-pointer")
	.class(if shown {
		"bg-[var(--dt-mark)]"
	} else {
		"hover:bg-[var(--dt-hover)]"
	})
	.aria_current(if shown { Current::True } else { Current::False })
	.children(shown.then(|| {
		View()
			.class("absolute left-0 top-0 bottom-0 w-[3px] bg-[var(--dt-ink)]")
			.aria_hidden(true)
	}))
	.child(platform_dot(live))
	.child(
		// A long name wraps rather than losing its device, whatever the
		// reader's text spacing.
		Text(label)
			.class("flex-1 min-w-0 py-1 text-[15px] leading-tight")
			.class(if earlier {
				"text-[var(--dt-quiet)]"
			} else {
				"text-[var(--dt-ink)]"
			}),
	)
	.children(earlier.then(|| Text("earlier").class(DATA_QUIET)))
	.children((failed > 0).then(|| failure_badge(failed)))
	.on_press(move || store::switch(&id))
}

fn platform_dot(live: &Live) -> Element {
	View()
		.class("h-2 w-2 shrink-0 rounded-full")
		.class(style::platform_tint(live.info.hello.platform))
		.aria_hidden(true)
}

// The main area: view tabs, then the view.

fn main(model: &Model, search: FocusRequest) -> Element {
	let Some(live) = model.session() else {
		// Centred, but scrolling in a window too short for it, so its top is
		// never out of reach above the header.
		return View()
			.role(Role::Main)
			.class("relative flex-1 min-w-0 min-h-0")
			.child(announcer(model))
			.child(
				ScrollView().class("flex-1").child(
					View()
						.class("min-h-full items-center justify-center p-6")
						.child(waiting(model)),
				),
			);
	};

	let body = if model.panel.is_element() {
		elements_view(model, live, search)
	} else {
		app_view(model, live)
	};

	// In the browser panel the shell's bar replaces the header, so the
	// page keeps its heading here, unseen.
	let heading = model.embed.then(|| {
		Heading(1, "leptoskit devtools")
			.class("absolute left-0 top-0 h-px w-px overflow-hidden text-[13px]")
	});

	View()
		.role(Role::Main)
		.class("relative flex-1 min-w-0 min-h-0")
		.children(heading)
		.child(announcer(model))
		// Picking says Escape stops it, wherever focus is; native hosts
		// don't deliver shortcuts yet, so the key is heard here too. Ctrl+[
		// and Ctrl+] (⌘ on a Mac) step through the views, as they step
		// through a browser's own developer tools.
		.on_key(|key| {
			if key.key == "Escape" && store::cancel_pick() {
				return EventOutcome::Handled;
			}

			// Back from wherever a link left focus, except in a field,
			// where the same keys move by word.
			if key.alt
				&& key.key == "ArrowLeft"
				&& !key.shift
				&& !key.is_primary()
				&& !in_a_field()
				&& go_back()
			{
				return EventOutcome::Handled;
			}
			if (key.ctrl || key.meta) && !key.alt && !key.shift {
				match key.key.as_str() {
					"[" => step_view(-1),
					"]" => step_view(1),
					_ => return EventOutcome::Unhandled,
				}
				return EventOutcome::Handled;
			}

			EventOutcome::Unhandled
		})
		.child(view_tabs(model, live))
		.child(lost_band(model))
		.child(
			View()
				.id(VIEW_PANEL)
				.role(Role::TabPanel)
				.aria_label(if model.panel.is_element() {
					"Elements"
				} else {
					model.panel.label()
				})
				.class("flex-1 min-h-0")
				.child(body),
		)
}

fn waiting(model: &Model) -> Element {
	if model.embed && !model.waited {
		return empty(
			"Finding this tab's app",
			"Waiting for the DevTools panel to name this tab's app.",
			None,
		);
	}

	if model.sessions.is_empty() {
		return first_run(
			model.said.as_deref(),
			model
				.hub
				.as_ref()
				.map(|hub| hub.root.as_str())
				.filter(|root| !root.is_empty()),
		);
	}

	empty(
		"Choose a session",
		"Pick one of the app's sessions to inspect it.",
		None,
	)
}

/// The hub with no apps yet: the one place the working register shows the
/// mark and a display heading.
fn first_run(said: Option<&str>, root: Option<&str>) -> Element {
	let inline = |text: &str| {
		Text(text.to_owned())
			.class(DATA)
			.class("rounded bg-[var(--dt-sunken)] px-1")
	};
	View()
		.class(CARD)
		.class("w-full max-w-lg gap-4 self-center p-6")
		.child(mark(40.0))
		.child(
			Heading(2, "Waiting for your app")
				.class("text-[2rem] leading-tight text-[var(--dt-ink)]"),
		)
		.child(
			Text(
				"Open the app on the web, or start it on a simulator or device. Each platform \
				 appears here as it connects, and stays here while you inspect another.",
			)
			.class(BODY),
		)
		.child(terminal(
			said,
			&[
				"leptoskit dev --platform ios",
				"leptoskit dev --platform android",
				"leptoskit dev --platform macos",
			],
		))
		// The folder the hub serves, so a wrong one shows at once.
		.children(root.map(|root| {
			View()
				.class("-mb-2 flex-row flex-wrap items-center gap-x-1")
				.child(Text("Watching").class(HINT))
				.child(inline(root).class("min-w-0 shrink"))
		}))
		.child(
			View()
				.class("flex-row flex-wrap items-center gap-x-1")
				.child(Text("Wrong project? Run").class(HINT))
				.child(inline("leptoskit dev"))
				.child(
					Text("in your app's folder.")
						.class(HINT)
						.class("min-w-0 shrink"),
				),
		)
}

/// The views: Elements, then each of the app's.
fn view_tabs(model: &Model, live: &Live) -> Element {
	let focus = FocusRequest::new();
	TAB.with(|cell| cell.set(Some(focus)));
	let elements_on = model.panel.is_element();
	let mut tabs = vec![tab(
		"Elements",
		elements_on,
		true,
		None,
		0,
		&focus,
		VIEW_PANEL,
		move || {
			if !store::peek(|model| model.panel.is_element()) {
				store::panel(Panel::Node);
			}
		},
	)];

	tabs.extend(Panel::APP.into_iter().map(|panel| {
		let (count, failed) = counts(model, live, panel);
		let tab = tab(
			panel.label(),
			model.panel == panel,
			supports(live, panel),
			count,
			failed,
			&focus,
			VIEW_PANEL,
			move || store::panel(panel),
		);
		// A row of tabs too long for its pane scrolls; the selected one,
		// reached by a key or a link, is scrolled into view.
		if model.panel == panel {
			revealed(model.reveal, tab)
		} else {
			tab
		}
	}));

	// Every view stays reachable: one the session doesn't report says so,
	// and offers the sessions that do.
	let order = view_order();
	let current = if elements_on {
		0
	} else {
		order
			.iter()
			.position(|panel| *panel == model.panel)
			.unwrap_or(0)
	};

	// Under 640px no row of tabs fits: a picker names the views instead.
	let mut views = Select()
		.class(FIELD)
		.class("hidden max-[640px]:flex min-w-0 pt-1 pb-0")
		.accessibility_label("View")
		.value(if elements_on {
			"Elements"
		} else {
			model.panel.label()
		});

	for panel in &order {
		let label = if panel.is_element() {
			"Elements"
		} else {
			panel.label()
		};

		let (_, failed) = counts(model, live, *panel);
		views = views.option_item(SelectOption::new(
			label,
			if failed > 0 {
				format!("{label} ({failed} failed)")
			} else {
				label.to_owned()
			},
		));
	}

	let views = views.on_change(|label| {
		let panel = Panel::APP
			.into_iter()
			.find(|panel| panel.label() == label)
			.unwrap_or(Panel::Node);
		if !(panel == Panel::Node && store::peek(|model| model.panel.is_element())) {
			store::panel(panel);
		}
	});

	let strip = tab_strip("Views", tabs, focus, move |step| {
		let next = match step {
			Step::By(by) => (current as isize + by).rem_euclid(order.len() as isize) as usize,
			Step::First => 0,
			Step::Last => order.len() - 1,
		};

		// Elements keeps whichever of its views shows.
		if !(next == 0 && store::peek(|model| model.panel.is_element())) {
			store::panel(order[next]);
		}
	});
	// The step keys work from anywhere; the tabs are where they are said.
	let strip = strip.aria_description(format!(
		"{key}+[ and {key}+] step through the views from anywhere.",
		key = primary_key()
	));

	if !model.embed {
		return View()
			.class("h-10 shrink-0 flex-row items-center border-b")
			.class(LINE)
			.child(strip.class("h-full min-w-0 flex-1 px-2 max-[640px]:hidden"))
			.child(views.class("mx-4 flex-1"));
	}

	// The panel has no header of its own: the connection and the session
	// start this row, or sit above it where the row is too short for both.
	// They come first in the page too, so reading and Tab order match what
	// is on screen at every width.
	View()
		.class("shrink-0 flex-row items-center border-b max-[1100px]:flex-col max-[1100px]:items-stretch")
		.class(LINE)
		.child(
			View()
				.class("h-10 shrink-0 flex-row items-center gap-3 border-r pl-4 pr-3 max-[1100px]:border-r-0 max-[1100px]:border-b max-[1100px]:pr-4")
				.class(LINE)
				.child(
					session_picker(model)
						.class("w-60 max-[1100px]:w-auto max-[1100px]:flex-1 max-[1100px]:max-w-96"),
				)
				.child(connection(model))
				// Keys sits with the session, so the tabs keep their row's
				// whole width; stacked, it ends the session's row.
				.child(keys_button(true).class("max-[1100px]:ml-auto")),
		)
		.child(
			View()
				.class("h-10 shrink-0 min-w-0 flex-1 max-[1100px]:flex-none flex-row items-center")
				.child(strip.class("h-full min-w-0 flex-1 px-2 max-[640px]:hidden"))
				.child(views.class("mx-4 flex-1")),
		)
}

/// How many of a view's items the session holds, and how many failed:
/// for calls and commits, since the list was last cleared.
fn counts(model: &Model, live: &Live, panel: Panel) -> (Option<usize>, usize) {
	let failed = |values: &std::collections::BTreeMap<String, Value>| {
		values
			.values()
			.filter(|value| status_of(value).is_some_and(|status| status == "error"))
			.count()
	};
	let since = model
		.cleared
		.get(&(live.info.id.clone(), panel))
		.copied()
		.unwrap_or(0);
	let calls = || {
		live.view
			.calls
			.iter()
			.filter(|call| call.started_ms >= since)
	};
	let attempts = || {
		live.view
			.rpc
			.iter()
			.filter(|attempt| attempt.started_ms >= since)
	};

	match panel {
		Panel::Queries => (Some(live.view.queries.len()), failed(&live.view.queries)),
		Panel::Mutations => (
			Some(live.view.mutations.len()),
			failed(&live.view.mutations),
		),
		Panel::Forms => (Some(live.view.forms.len()), 0),
		Panel::State => (Some(live.view.state.len()), 0),
		Panel::Calls => (
			Some(calls().count() + attempts().count()),
			calls()
				.filter(|call| call.status == CallStatus::Error)
				.count() + attempts().filter(|attempt| attempt.error.is_some()).count(),
		),
		Panel::Commits => (
			Some(
				live.view
					.commits
					.iter()
					.filter(|commit| commit.at_ms >= since)
					.count(),
			),
			0,
		),
		Panel::Node | Panel::Styles | Panel::Route => (None, 0),
	}
}

/// Whether the session reports what a panel shows.
fn supports(live: &Live, panel: Panel) -> bool {
	live.reports(panel)
}

/// One tab: its word, its count, and how many of those failed.
#[allow(
	clippy::too_many_arguments,
	reason = "a tab is drawn from all of these"
)]
fn tab(
	label: &str,
	on: bool,
	enabled: bool,
	count: Option<usize>,
	failed: usize,
	focus: &FocusRequest,
	controls: &str,
	press: impl Fn() + Send + Sync + 'static,
) -> Element {
	// The name reads as the tab looks: "Queries 3", then what failed.
	let mut name = label.to_owned();

	if let Some(count) = count.filter(|_| enabled) {
		name.push_str(&format!(" {count}"));
	}

	// A tab the session can't show has no badge, so its name has none.
	let failed = if enabled { failed } else { 0 };

	if failed > 0 {
		name.push_str(&format!(", {failed} failed"));
	}

	let mut tab = Pressable(name)
		.role(Role::Tab)
		.aria_selected(on)
		.aria_controls([controls.to_owned()])
		.tab_index(if on { 0 } else { -1 })
		.class(
			"relative h-full shrink-0 flex-row items-center gap-1.5 px-2 max-[700px]:px-1.5 cursor-pointer",
		)
		.child(
			Text(label.to_owned())
				.class("text-[15px] max-[700px]:text-[14px]")
				.class(if on {
					"text-[var(--dt-ink)]"
				} else {
					"text-[var(--dt-quiet)]"
				}),
		)
		// Counts give way before any tab does; failure counts never do.
		.children(count.filter(|_| enabled).map(|count| {
			Text(count.to_string())
				.class(DATA_QUIET)
				.class("max-[800px]:hidden")
		}))
		.children((failed > 0).then(|| failure_badge(failed)))
		.children(on.then(|| {
			View()
				.class("absolute bottom-0 left-2 right-2 h-0.5 rounded-full bg-[var(--dt-coral)]")
				.class("max-[700px]:left-1.5 max-[700px]:right-1.5")
				.aria_hidden(true)
		}))
		.on_press(press);

	if on {
		tab = tab.focus_on(focus);
	}

	if !enabled {
		tab = tab.aria_description("This session doesn't report it.");
	}

	tab
}

/// Where an arrow key moves along a row of tabs.
#[derive(Clone, Copy)]
enum Step {
	By(isize),
	First,
	Last,
}

/// A row of tabs that the arrow keys move along.
fn tab_strip(
	label: &str,
	tabs: Vec<Element>,
	focus: FocusRequest,
	step: impl Fn(Step) + Send + Sync + 'static,
) -> Element {
	ScrollView()
		.role(Role::TabList)
		.aria_label(label)
		.class("shrink-0 flex-row items-stretch")
		.children(tabs)
		.on_key(move |key| {
			let by = match key.key.as_str() {
				"ArrowRight" => Step::By(1),
				"ArrowLeft" => Step::By(-1),
				"Home" => Step::First,
				"End" => Step::Last,
				_ => return EventOutcome::Unhandled,
			};

			step(by);
			focus.request();
			EventOutcome::Handled
		})
}

// Elements: the tree and the inspector.

fn elements_view(model: &Model, live: &Live, search: FocusRequest) -> Element {
	// Focus moves between the tree and the inspector: Enter on a row goes
	// to its classes, and a breadcrumb goes back to the row it selects.
	let focus = Focus {
		tree: FocusRequest::new(),
		classes: FocusRequest::new(),
	};
	View()
		.class("flex-1 min-h-0 flex-row max-[800px]:flex-col")
		.child(tree_column(model, live, search, focus))
		.child(inspector(model, live, focus))
}

/// The width of one character of the mono face at 13px: every part of a
/// tree row is set in it, so a row knows its parts' widths before layout.
const MONO_ADVANCE: f32 = 7.8;

/// How a tree row's classes fit the tree's width: each class's media
/// classes that hide it, whole, when the tree is too narrow for it, and the
/// "+N" counts, one for each number of classes showing, each visible only
/// at the widths where that many show. The indent, the chevron, the
/// component and kind, a little of the text and the size are counted, so a
/// deep row gives its classes up sooner than a shallow one.
struct RowFit {
	classes: Vec<String>,
	more: Vec<(usize, String)>,
	size: String,
	/// The model's reveal serial, for the selected row.
	reveal: u64,
	/// Where the element differs on the app's other platforms, in words,
	/// such as "differs on Android · Pixel 9, not on macOS".
	elsewhere: Option<String>,
	/// The classes in the order the row shows them: while searching, the
	/// first that matches comes first, so the reason a row matched is
	/// never hidden in "+2".
	order: Vec<usize>,
	/// The search, lowercased, whose matches the row marks.
	search: Option<String>,
	/// How many characters of the element's text fit beside the rest, once
	/// the tree is measured: the text is cut there, at a word.
	text_chars: Option<usize>,
}

impl RowFit {
	fn new(model: &Model, row: &Row<'_>, elsewhere: Option<String>) -> Self {
		let node = row.node;
		let search = Some(model.search.trim().to_lowercase())
			.filter(|search| !search.is_empty() && row.matched);
		let mut order: Vec<usize> = (0..node.classes.len()).collect();

		if let Some(search) = &search
			&& let Some(at) = node
				.classes
				.iter()
				.position(|class| class.to_lowercase().contains(search.as_str()))
		{
			order.remove(at);
			order.insert(0, at);
		}
		let chars = |text: &str| text.chars().count() as f32 * MONO_ADVANCE;

		let gap = 6.0;
		// The row's own frame: its indent, the disclosure, the item's
		// padding, and the gap before the spacer that pushes the size to
		// the end.
		let mut fixed = 8.0 + row.depth as f32 * 16.0 + 24.0 + 8.0 + 12.0 + gap;

		if let Some(component) = row.component {
			fixed += chars(component) + 2.0 * MONO_ADVANCE + gap;
		}

		fixed += chars(&node.kind);
		// The mark of a difference elsewhere, only on rows that carry it.
		if elsewhere.is_some() {
			fixed += gap + 8.0 + 12.0;
		}

		// The size shows from 480px of tree.
		let size_px = node
			.frame
			.as_ref()
			.map_or(0.0, |frame| gap + 8.0 + chars(&size_text(frame)));
		let text_len = node
			.text
			.as_deref()
			.map_or(0, |text| text.trim().chars().count());
		// Classes give way to keep a word of the text, or a short text
		// whole, quotes and all.
		#[allow(clippy::cast_precision_loss, reason = "a few characters")]
		let text_reserve = if text_len > 0 {
			gap + 48.0_f32.max((text_len + 2).min(12) as f32 * MONO_ADVANCE)
		} else {
			0.0
		};

		let count = node.classes.len();
		let widths: Vec<f32> = order
			.iter()
			.map(|at| &node.classes[*at])
			.take(SHOWN_CLASSES)
			.map(|class| gap + chars(class) + MONO_ADVANCE)
			.collect();
		let plus = |shown: usize| {
			if shown < count {
				gap + chars(&format!("+{}", count - shown))
			} else {
				0.0
			}
		};
		let mut needs = Vec::new();
		let mut used = fixed + text_reserve;

		for (index, width) in widths.iter().enumerate() {
			used += width;
			let without = used + plus(index + 1);
			let with = without + size_px;
			// Under 480px the size is hidden, so a class needs less there.
			let need = if with < 480.0 { without } else { with };
			needs.push(need.ceil() as u32);
		}

		// What the row's other parts leave the text at the measured width.
		#[allow(
			clippy::cast_possible_truncation,
			clippy::cast_sign_loss,
			clippy::cast_precision_loss,
			reason = "a few hundred pixels"
		)]
		let text_chars = model.list_width.map(|width| {
			let shown = needs.iter().take_while(|need| **need <= width).count();
			let used = fixed
				+ if width >= 480 { size_px } else { 0.0 }
				+ widths.iter().take(shown).sum::<f32>()
				+ plus(shown);
			let room = width as f32 - used - gap;
			// Less its quotes and the "…" a cut adds.
			((room / MONO_ADVANCE).floor().max(0.0) as usize).saturating_sub(3)
		});
		let classes = needs
			.iter()
			.map(|need| when_under(model, *need, "hidden"))
			.collect();
		// With `shown` classes showing, the rest are counted.
		let more = (0..=needs.len())
			.filter(|shown| *shown < count)
			.map(|shown| {
				let low = if shown == 0 { 0 } else { needs[shown - 1] };
				let high = needs.get(shown).copied().unwrap_or(u32::MAX);
				(count - shown, outside(model, low, high, "hidden"))
			})
			.collect();
		Self {
			classes,
			more,
			size: when_under(model, 480, "hidden"),
			reveal: model.reveal,
			elsewhere,
			order,
			search,
			text_chars,
		}
	}
}

/// `text` in `colour`, with the characters that match `search` marked in
/// sun, the language's highlighter, as a find in a page marks them.
fn marked(text: &str, search: Option<&str>, colour: &str) -> Element {
	let lower = text.to_lowercase();
	let found = search
		.filter(|search| !search.is_empty() && lower.len() == text.len())
		.and_then(|search| lower.find(search).map(|at| (at, at + search.len())))
		.filter(|(at, end)| text.is_char_boundary(*at) && text.is_char_boundary(*end));
	let Some((at, end)) = found else {
		return Text(text.to_owned()).class(colour);
	};
	View()
		.class("min-w-0 flex-row items-center")
		.children((at > 0).then(|| Text(text[..at].to_owned()).class("shrink-0").class(colour)))
		.child(
			Text(text[at..end].to_owned())
				.class("shrink-0 rounded-sm bg-[var(--dt-sun)] text-[var(--dt-on-accent)]"),
		)
		.children((end < text.len()).then(|| {
			Text(text[end..].to_owned())
				.class("min-w-0 truncate")
				.class(colour)
		}))
}

/// Where focus can be sent in the elements view.
#[derive(Clone, Copy)]
struct Focus {
	/// The selected tree row.
	tree: FocusRequest,
	/// The classes field.
	classes: FocusRequest,
}

fn tree_column(model: &Model, live: &Live, search: FocusRequest, focus: Focus) -> Element {
	View()
		.class(style::LIST_PANE)
		// A pane of its own for each view, so it is measured as it mounts.
		.key("tree")
		.on_layout(|rect| store::list_width(rect.width))
		// The view's heading, for those who move by headings.
		.child(
			Heading(2, "Elements")
				.class("absolute left-0 top-0 h-px w-px overflow-hidden text-[13px]"),
		)
		.child(tree_toolbar(model, live, search, focus.tree))
		// The hint keeps its place when hidden, so the tree after it isn't
		// rebuilt, and focus in it isn't lost, when picking starts or stops.
		.child(picking_hint(model, live).unwrap_or_else(|| View().class("hidden")))
		.child(
			ScrollView()
				.class("flex-1 py-1")
				.child(tree_rows(model, live, focus))
				.on_key(move |key| {
					if key.key == "/" && !key.is_primary() {
						search.request();
						EventOutcome::Handled
					} else {
						EventOutcome::Unhandled
					}
				}),
		)
}

fn tree_toolbar(model: &Model, live: &Live, field: FocusRequest, tree: FocusRequest) -> Element {
	let can_pick = live.has(Capability::Picking);
	let searching = !model.search.trim().is_empty();
	let place = searching.then(|| model.match_position());
	// In a tree as narrow as a phone's, the field keeps its room for the
	// words typed: a shorter prompt, and the count and Clear packed close.
	let narrow = model.list_width.is_some_and(|width| width < 480);

	// One name whether on or off: its pressed state says which, and the
	// hint under the toolbar says what to do.
	let pick = Button("Pick")
		// 28px in the 40px strip, so the focus ring shows whole.
		.class(in_strip(if !can_pick {
			style::BUTTON_OFF
		} else if model.picking {
			BUTTON_ON
		} else {
			BUTTON
		}))
		.enabled(can_pick)
		.aria_pressed(model.picking)
		.aria_description(if can_pick {
			format!(
				"Choose an element in the app to select it here. Escape stops. Shortcut: {}+Shift+C.",
				primary_key()
			)
		} else {
			"This session can't pick elements.".to_owned()
		})
		.on_press(store::pick);

	let pick = match PICK.with(std::cell::Cell::get) {
		Some(focus) => pick.focus_on(focus),
		None => pick,
	};

	View()
		.class(style::STRIP)
		.child(pick)
		.child(
			View()
				.class("relative flex-1 min-w-24 max-[360px]:min-w-16 max-w-[36rem]")
				.child(
					TextInput()
						.class(in_strip(FIELD))
						// Room inside for the count and Clear while searching,
						// so starting a search never widens the toolbar.
						.class(match (searching, narrow) {
							(true, false) => "w-full pr-24",
							(true, true) => "w-full pr-16",
							// The "/" key shows from 480px; under it the words
							// have its room.
							(false, _) => "w-full pr-8 max-[480px]:pr-3",
						})
						.accessibility_label("Search the tree")
						.aria_description(format!(
							"Enter moves to the next match, Shift+Enter to the one before. Shortcut: slash, or {}+F.",
							primary_key()
						))
						.placeholder(if narrow { "Search" } else { "Search the tree" })
						.value(model.search.clone())
						.focus_on(field)
						.on_change(store::search)
						.on_key(move |key| match key.key.as_str() {
							"Enter" if store::search_step(!key.shift) => EventOutcome::Handled,
							// Down goes to the selected row: the current
							// match while searching, or the first match
							// when none is selected yet.
							"ArrowDown" => {
								if store::peek(|model| {
									model.selected.is_none() && !model.search.trim().is_empty()
								}) {
									store::search_step(true);
								}

								tree.request();
								EventOutcome::Handled
							}
							"Escape" if store::cancel_pick() => EventOutcome::Handled,
							"Escape" if store::peek(|model| !model.search.is_empty()) => {
								store::search("");
								EventOutcome::Handled
							}
							// With nothing to clear, back to the tree.
							"Escape" => {
								tree.request();
								EventOutcome::Handled
							}

							_ => EventOutcome::Unhandled,
						}),
				)
				.children((!searching).then(|| {
					// The key that reaches this field from anywhere.
					View()
						.class("absolute right-2 top-0 bottom-0 justify-center max-[480px]:hidden")
						.aria_hidden(true)
						.child(Text("/").class(KEYCAP).class("text-[var(--dt-quiet)]"))
				}))
				.children(searching.then(|| {
					// The count, short, and Clear, inside the field.
					View()
						.class("absolute right-1 top-0 bottom-0 flex-row items-center gap-0.5")
						.child(
							Text(
								place.map_or_else(String::new, |(at, count)| match (at, count) {
									(_, 0) => "0".to_owned(),
									(Some(at), count) => format!("{at}/{count}"),
									(None, count) => count.to_string(),
								}),
							)
							.class(DATA_QUIET)
							.class("tabular-nums")
							.aria_hidden(true),
						)
						.child(
							Pressable("Clear the search")
								.class(
									"h-6 w-6 items-center justify-center rounded cursor-pointer hover:bg-[var(--dt-hover)]",
								)
								.child(line_icon(CROSS, "", "h-3 w-3 text-[var(--dt-quiet)]"))
								.on_press(move || {
									store::search("");
									field.request();
								}),
						)
				})),
		)
		// The count's live region is there while the search is empty too,
		// so the first count is heard; the field shows it short.
		.child(
			// It names the match selected, so stepping through matches is
			// heard as well as seen.
			Status(
				place.map_or_else(String::new, |(at, count)| match (at, count) {
					(_, 0) => "No matches".to_owned(),
					(Some(at), count) => {
						let selected = model.selected.as_ref().map(|selection| &selection.node);
						let name = model
							.rows()
							.iter()
							.find(|row| Some(&row.node.id) == selected)
							.map(|row| row_label(row.node, row.component))
							.unwrap_or_default();
						format!("{at} of {count}: {name}")
					}

					(None, count) => format!(
						"{}. Enter selects the first.",
						plural(count, "match", "matches")
					),
				}),
			)
			.class("absolute left-0 top-0 h-px w-px overflow-hidden text-[13px]"),
		)
		.children(place.filter(|(_, count)| *count > 1).map(|_| {
			Text("Enter for the next")
				.class(HINT)
				.class("shrink-0")
				.class(when_under(model, 640, "hidden"))
		}))
		// The tree's warning mark, keyed in words where it shows, so it
		// never stands alone without one.
		.children(
			place
				.is_none()
				.then(|| {
					let elsewhere = differences(model, live);
					let marked = model
						.rows()
						.iter()
						.filter(|row| elsewhere(row.node).is_some())
						.count();
					// Where the selected row is among the marked ones.
					let here = model.selected.as_ref().and_then(|selection| {
						model
							.rows()
							.iter()
							.filter(|row| elsewhere(row.node).is_some())
							.position(|row| row.node.id == selection.node)
					});
					(marked > 0).then(|| {
						differs_stepper(model, marked, here, "tree", || {
							next_difference(true, false);
						})
					})
				})
				.flatten(),
		)
		.child(
			Button("Refresh")
				.class(in_strip(BUTTON))
				.class("ml-auto")
				.aria_description("Ask the app for a fresh snapshot.")
				.on_press(store::refresh),
		)
}

/// The toolbar's key to the warn marks of rows that differ on another
/// platform, and the way through them: "2 of 3 differ on other platforms",
/// or the mark and "2/3" in a narrow list. Pressing it selects the next,
/// keeping focus on it so it can be pressed again.
fn differs_stepper(
	model: &Model,
	marked: usize,
	here: Option<usize>,
	list: &str,
	press: impl Fn() + Send + Sync + 'static,
) -> Element {
	let words = match (marked, here) {
		(1, _) => "1 differs on another platform".to_owned(),
		(_, Some(here)) => format!("{} of {marked} differ on other platforms", here + 1),
		(_, None) => format!("{marked} differ on other platforms"),
	};

	let short = match here {
		Some(here) if marked > 1 => format!("{}/{marked}", here + 1),
		_ => marked.to_string(),
	};

	// In a narrow list it keeps its place as the mark and the count, with
	// the same name.
	let compact = model.list_width.is_some_and(|width| width < 640);
	Pressable(format!("{words}: select the next"))
		.aria_description(format!(
			"Selects the next row marked as different, in {list} order. Shortcut: {}+Down arrow in the {list}.",
			if on_a_mac() { "Option" } else { "Alt" }
		))
		.class(in_strip(BUTTON_QUIET))
		.class("mr-1 shrink-0 gap-1.5 px-1.5")
		.child(icon(Tone::Warn))
		.child(
			Text(if compact { short } else { words })
				.class("text-[13px] text-[var(--dt-ink)]")
				.class(if compact { MONO } else { "" })
				.class(LINK_RULE),
		)
		.on_press(press)
}

/// A list row marked as differing on another platform: its place in the
/// list, key, spoken name and why.
type Marked = (usize, String, String, String);

/// The next marked row after `at` (or before it, going back), wrapping
/// round, and its place among the marked ones.
fn step_marked(marked: &[Marked], at: Option<usize>, forward: bool) -> Option<(usize, &Marked)> {
	if marked.is_empty() {
		return None;
	}
	let step = if forward {
		marked
			.iter()
			.position(|(index, ..)| at.is_none_or(|at| *index > at))
			.unwrap_or(0)
	} else {
		marked
			.iter()
			.rposition(|(index, ..)| at.is_none_or(|at| *index < at))
			.unwrap_or(marked.len() - 1)
	};

	Some((step, &marked[step]))
}

/// A row's spoken name up to its first comma: the name it is known by.
fn first_part(label: &str) -> &str {
	label.split(", ").next().unwrap_or(label)
}

/// Selects the next tree row, after the selected one, whose element differs
/// or is missing on another platform, and says which and why. From the
/// keyboard in the tree, focus follows to the row, which reads its own name
/// and why; from the toolbar's stepper, focus stays there and the row's
/// name and why are said with its place.
fn next_difference(forward: bool, follow: bool) -> bool {
	let next = store::peek(|model| {
		let live = model.session()?;
		let elsewhere = differences(model, live);
		let rows = model.rows();
		let marked: Vec<(usize, String)> = rows
			.iter()
			.enumerate()
			.filter_map(|(index, row)| elsewhere(row.node).map(|why| (index, why)))
			.collect();
		let at = model
			.selected
			.as_ref()
			.and_then(|selection| rows.iter().position(|row| row.node.id == selection.node));
		let step = if forward {
			marked
				.iter()
				.position(|(index, _)| at.is_none_or(|at| *index > at))
				.unwrap_or(0)
		} else {
			marked
				.iter()
				.rposition(|(index, _)| at.is_none_or(|at| *index < at))
				.unwrap_or(marked.len().saturating_sub(1))
		};

		let (index, why) = marked.get(step)?;
		let row = &rows[*index];
		let place = format!("{} of {}", step + 1, marked.len());
		Some((
			row.node.id.clone(),
			row.node.key.clone(),
			if follow {
				format!("{place} differences.")
			} else {
				format!("{place}: {}, {why}.", row_label(row.node, row.component))
			},
		))
	});

	let Some((node, key, words)) = next else {
		return false;
	};
	store::select(node, key);
	store::announce(words);

	if follow && let Some(row) = ROW.with(std::cell::Cell::get) {
		row.request();
	}

	true
}

/// While the hub doesn't answer: a band under the views, on the warn
/// wash, that says since when, that what shows is as it was, and offers to
/// reconnect now. Its slot is always there, hidden while the hub answers,
/// so its coming and going never rebuilds the panes after it and focus
/// stays put.
fn lost_band(model: &Model) -> Element {
	let lost = model.connection == Connection::Lost && model.desktop.is_none();
	let since = model
		.lost_at_ms
		.map(|at| format!(" at {}", clock(model, at)))
		.unwrap_or_default();
	let note = if model.retrying {
		Some("Trying…".to_owned())
	} else if let Some(refused) = &model.refused {
		Some(refused.clone())
	} else {
		model
			.retry_failed_at_ms
			.map(|at| format!("Still not answering at {}.", clock(model, at)))
	};

	let band = View().key("lost-band").id("dt-lost-band");
	// A landmark while it shows, so it is found among the regions.
	let band = if lost {
		band.role(Role::Region).aria_label("Hub connection")
	} else {
		band
	};

	band
		.class("shrink-0 flex-row flex-wrap items-center gap-x-3 gap-y-1 border-y-2 border-[var(--dt-warn)] bg-[var(--dt-warn-wash)] px-4 py-1")
		.class(if lost { "flex" } else { "hidden" })
		.child(
			View()
				.class("min-w-0 flex-1 basis-64 flex-row items-start gap-2")
				.child(
					View()
						.class("h-[22px] shrink-0 justify-center")
						.child(icon(Tone::Warn)),
				)
				.child(
					Text(if !lost {
						String::new()
					} else if since.is_empty() {
						// It never answered since the page loaded.
						"The hub isn't sending changes. What shows is from when this page loaded, and nothing reaches the app until it answers.".to_owned()
					} else {
						format!(
							"The hub stopped answering{since}. What shows is from then, and nothing reaches the app until it's back."
						)
					})
					.class(BODY)
					.class("min-w-0 flex-1"),
				),
		)
		.child(
			View()
				.class("min-w-0 ml-auto flex-row flex-wrap items-center justify-end gap-x-3 gap-y-1")
				// Always there, so the button after it keeps its place and
				// focus stays on it as the note comes and goes.
				.child(
					Text(note.clone().filter(|_| lost).unwrap_or_default())
						.class(HINT)
						.class("min-w-0 shrink")
						.class(if lost && note.is_some() { "" } else { "hidden" }),
				)
				.child(
					Button("Reconnect now")
						.class(in_strip(BUTTON))
						.class("shrink-0")
						.on_press(store::reconnect_now),
				),
		)
}

/// While picking, what to do next, under the toolbar: a band on the
/// sunken fill with the info icon, ruled off like the toolbar, so it never
/// reads as a selection.
fn picking_hint(model: &Model, live: &Live) -> Option<Element> {
	model.picking.then(|| {
		let armed = model.pick_targets().len();
		View()
			.class("shrink-0 flex-row items-start gap-2 border-b bg-[var(--dt-sunken)] px-4 py-2")
			.class(LINE)
			.child(
				View()
					.class("h-[22px] shrink-0 justify-center")
					.child(icon(Tone::Info)),
			)
			.child(
				Text(if armed > 1 {
					format!(
						"Click an element in any of {}'s {armed} sessions to select it here. Escape stops picking.",
						live.info.hello.app
					)
				} else {
					format!(
						"Click an element in {} to select it here. Escape stops picking.",
						live.label()
					)
				})
				.class(BODY)
				.class("min-w-0 flex-1"),
			)
	})
}

/// Where each element sits differently, or is missing, on the app's other
/// platforms, in words ("differs on Android · Pixel 9; not on web"), as
/// the Across platforms table says it for the selected one.
fn differences<'a>(model: &'a Model, live: &'a Live) -> impl Fn(&Node) -> Option<String> + 'a {
	// The app's other platforms, each with its tree's nodes by match key,
	// so every row can say where it differs, as the Across platforms table
	// does for the selected one.
	let others: Vec<(
		&Live,
		Option<Frame>,
		std::collections::HashMap<&MatchKey, &Node>,
	)> = model
		.sessions
		.values()
		.filter(|other| {
			other.info.id != live.info.id
				&& other.info.hello.app == live.info.hello.app
				&& !model.superseded(other)
		})
		.filter_map(|other| {
			let tree = other.view.tree.as_ref()?;
			let nodes = tree.nodes.iter().map(|node| (&node.key, node)).collect();
			Some((other, root_frame(other), nodes))
		})
		.collect();
	let here_root = root_frame(live);
	move |node: &Node| -> Option<String> {
		let here = node.frame.as_ref()?;
		let mut differs = Vec::new();
		let mut missing = Vec::new();

		for (other, root, nodes) in &others {
			match nodes.get(&node.key) {
				None => missing.push(other.label()),
				Some(there) => {
					if there
						.frame
						.as_ref()
						.is_some_and(|frame| frame_differs(here, here_root, frame, *root))
					{
						differs.push(other.label());
					}
				}
			}
		}

		let said: Vec<String> = [
			(!differs.is_empty()).then(|| format!("differs on {}", differs.join(", "))),
			(!missing.is_empty()).then(|| format!("not on {}", missing.join(", "))),
		]
		.into_iter()
		.flatten()
		.collect();
		(!said.is_empty()).then(|| said.join("; "))
	}
}

fn tree_rows(model: &Model, live: &Live, focus: Focus) -> Element {
	ROW.with(|cell| cell.set(Some(focus.tree)));

	if live.view.tree.is_none() {
		return View().class("p-4").child(empty(
			"No tree yet",
			if live.has(Capability::Tree) {
				"The app reports its tree after its first render."
			} else {
				"This session doesn't report an element tree."
			},
			None,
		));
	}

	let rows = model.rows();

	if rows.is_empty() {
		return Text("Nothing in the tree matches the search.").class(format!("p-4 {HINT}"));
	}

	let hidden = model.node_count().saturating_sub(rows.len());
	let selected = model.selected.as_ref().map(|selection| &selection.node);
	let any_selected = rows.iter().any(|row| selected == Some(&row.node.id));
	let searching = !model.search.trim().is_empty();
	let places = sibling_places(&rows);
	let elsewhere = differences(model, live);
	View()
		.child(View().role(Role::Tree).aria_label("Element tree").children(
			rows.iter().enumerate().map(|(index, row)| {
				let on = selected == Some(&row.node.id);
				let fit = RowFit::new(model, row, elsewhere(row.node));
				tree_row(
					row,
					on,
					on || (!any_selected && index == 0),
					searching.then_some(row.matched),
					places[index],
					focus,
					&fit,
				)
			}),
		))
		.children(
			(!searching && rows.len() == crate::model::MAX_ROWS).then(|| {
				Text(format!("{hidden} more nodes: search to narrow the tree."))
					.class(format!("px-3 py-2 {HINT}"))
			}),
		)
}

/// Each shown row's place among its shown siblings and how many there
/// are, so a reader says "2 of 3" and not only the level.
fn sibling_places(rows: &[Row<'_>]) -> Vec<(u32, u32)> {
	let mut places = vec![(1, 1); rows.len()];
	let mut groups: Vec<Vec<usize>> = Vec::new();
	let finish = |group: Vec<usize>, places: &mut Vec<(u32, u32)>| {
		let size = u32::try_from(group.len()).unwrap_or(u32::MAX);

		for (at, index) in group.into_iter().enumerate() {
			places[index] = (u32::try_from(at + 1).unwrap_or(u32::MAX), size);
		}
	};

	for (index, row) in rows.iter().enumerate() {
		while groups.len() > row.depth + 1 {
			if let Some(group) = groups.pop() {
				finish(group, &mut places);
			}
		}

		while groups.len() < row.depth + 1 {
			groups.push(Vec::new());
		}

		groups[row.depth].push(index);
	}

	while let Some(group) = groups.pop() {
		finish(group, &mut places);
	}

	places
}

#[allow(
	clippy::too_many_arguments,
	reason = "a tree row is drawn from all of these"
)]
fn tree_row(
	row: &Row<'_>,
	selected: bool,
	focusable: bool,
	matched: Option<bool>,
	(position, siblings): (u32, u32),
	focus: Focus,
	fit: &RowFit,
) -> Element {
	// While searching, rows around a match stay for context, dimmed.
	let dimmed = matched == Some(false);
	let classes_field = focus.classes;
	let focus = &focus.tree;
	let node = row.node;
	let disclosure =
		if row.parent {
			let id = node.id.clone();

			// The row's own aria-expanded and the arrow keys carry this for
			// assistive technology, so the tree holds only tree items, and the
			// chevron is a plain view that takes clicks but never focus.
			View()
				.class("h-6 w-6 shrink-0 items-center justify-center cursor-pointer")
				.accessibility_label(if row.collapsed {
					format!("Expand {}", node.kind)
				} else {
					format!("Collapse {}", node.kind)
				})
				.aria_hidden(true)
				.child(
					line_icon(CHEVRON, "", "h-3 w-3 text-[var(--dt-quiet)]")
						.class(if row.collapsed { "" } else { "rotate-90" }),
				)
				.on_press(move || store::toggle(&id))
		} else {
			View().class("h-6 w-6 shrink-0")
		};

	let (id, key) = (node.id.clone(), node.key.clone());
	let tone = |colour: &'static str| {
		if dimmed {
			"text-[var(--dt-quiet)]"
		} else {
			colour
		}
	};
	// Up to four classes, each whole: the third and fourth give way as the
	// tree narrows, and the count after them says how many aren't shown at
	// that width.
	let count = node.classes.len();
	let search = fit.search.as_deref();
	let classes = fit
		.order
		.iter()
		.map(|at| &node.classes[*at])
		.take(SHOWN_CLASSES)
		.enumerate()
		.map(|(index, class)| {
			marked(&format!(".{class}"), search, "text-[var(--dt-quiet)]")
				.class("shrink-0")
				.class(fit.classes[index].clone())
		});
	// One count for each number of classes showing.
	let more = fit.more.iter().map(|(rest, hidden)| {
		Text(format!("+{rest}"))
			.class("shrink-0 text-[var(--dt-quiet)]")
			.class(hidden.clone())
	});
	let text = node
		.text
		.as_deref()
		.map(str::trim)
		.filter(|text| !text.is_empty());

	let mut item = Pressable(row_label(node, row.component))
		.role(Role::TreeItem)
		.aria_level(u32::try_from(row.depth + 1).unwrap_or(u32::MAX))
		.aria_pos_in_set(position)
		.aria_set_size(siblings)
		.aria_selected(selected)
		.tab_index(if focusable { 0 } else { -1 })
		// Room inside for the inset focus ring to clear the first glyph.
		.class("h-6 min-w-0 flex-1 flex-row items-center gap-1.5 pl-2 pr-3 cursor-pointer")
		.class(MONO)
		.class("text-[13px]")
		.children(row.component.map(|component| {
			marked(
				&format!("<{component}>"),
				search,
				tone("text-[var(--dt-ink)]"),
			)
			.class("shrink-0")
		}))
		.child(marked(&node.kind, search, tone("text-[var(--dt-tok-t)]")).class("shrink-0"))
		.children((count > 0).then(|| {
			View()
				.class("shrink-0 flex-row items-center gap-1.5")
				.children(classes)
				.children(more)
		}))
		// The text gives way before the classes do, cut at a word to what
		// fits once the tree is measured. With too little room for its
		// first word it gives way whole: the row's name still says it.
		// While searching, a match past the cut shows with the words just
		// before it.
		.children(text.and_then(|text| {
			let limit = fit.text_chars.unwrap_or(48).min(48);
			let shown = search
				.and_then(|search| around_match(text, search, limit))
				.or_else(|| fit_words(text, limit))
				// A cut that would drop only a last word of a character or
				// two ("Dec 6" as "Dec…") gives way whole instead.
				.filter(|shown| {
					!shown.ends_with('…') || text.chars().count() + 1 - shown.chars().count() > 3
				})?;
			let shown = format!("“{shown}”");
			Some(
				match search.filter(|search| shown.to_lowercase().contains(search)) {
					Some(search) => marked(&shown, Some(search), tone("text-[var(--dt-tok-s)]"))
						.class("min-w-0 shrink overflow-hidden"),
					None => Text(shown)
						.class("min-w-0 shrink truncate")
						.class(tone("text-[var(--dt-tok-s)]")),
				},
			)
		}))
		.child(View().class("flex-1"))
		// Where the element differs on another platform, or is missing
		// there: the Across platforms table's mark, on every row.
		.children(
			fit.elsewhere
				.is_some()
				.then(|| icon(Tone::Warn).class("ml-2")),
		)
		.children(node.frame.as_ref().map(|frame| {
			Text(size_text(frame))
				.class(DATA_QUIET)
				.class("shrink-0 pl-2")
				.class(fit.size.clone())
		}))
		.on_press({
			let focus = *focus;
			move || {
				store::select(id.clone(), key.clone());
				focus.request();
			}
		})
		.on_hover({
			let key = node.key.clone();
			move |entered| store::hover(entered.then_some(&key))
		})
		.on_key({
			let focus = *focus;
			move |key| {
				if key.alt && key.key == "ArrowLeft" && !key.is_primary() {
					go_back();
					EventOutcome::Handled
				} else if key.alt
					&& matches!(key.key.as_str(), "ArrowDown" | "ArrowUp")
					&& !key.is_primary()
				{
					next_difference(key.key == "ArrowDown", true);
					EventOutcome::Handled
				} else if key.key == "Enter" && !key.is_primary() {
					// Enter goes to what the row is for: its classes.
					store::panel(Panel::Node);
					classes_field.request();
					EventOutcome::Handled
				} else if !key.is_primary() && store::tree_key(&key.key) {
					focus.request();
					EventOutcome::Handled
				} else {
					EventOutcome::Unhandled
				}
			}
		});

	if row.parent {
		item = item.aria_expanded(!row.collapsed);
	}

	let size = node
		.frame
		.as_ref()
		.map(|frame| format!("{} by {}", round(frame.width), round(frame.height)));

	let description = match (size, row.matched) {
		(Some(size), true) => Some(format!("{size}, matches the search")),
		(Some(size), false) => Some(size),
		(None, true) => Some("Matches the search".to_owned()),
		(None, false) => None,
	};

	let description = match (description, &fit.elsewhere) {
		(Some(description), Some(elsewhere)) => Some(format!("{description}; {elsewhere}")),
		(None, Some(elsewhere)) => Some(elsewhere.clone()),
		(description, None) => description,
	};

	if let Some(description) = description {
		item = item.aria_description(description);
	}

	// The row Tab reaches takes focus when asked: the selected one, or the
	// first while nothing is selected.
	if selected {
		item = revealed(fit.reveal, item.focus_on(focus));
	} else if focusable {
		item = item.focus_on(focus);
	}

	// Keyed by node, so a node added or removed above keeps focus and
	// state on the row it was on.
	View()
		.key(&row.node.id)
		.class("relative h-6 flex-row items-center")
		.class(format!("pl-[{}px]", 8 + row.depth * 16))
		.class(if selected {
			"bg-[var(--dt-mark)]"
		} else {
			"hover:bg-[var(--dt-hover)]"
		})
		// The edge means selected and nothing else: a match says so by
		// staying bright while the rest dims. Its slot stays, so the row
		// isn't rebuilt when it is selected.
		.child(
			View()
				.class("absolute left-0 top-0 bottom-0 w-[3px] bg-[var(--dt-ink)]")
				.class(if selected { "flex" } else { "hidden" })
				.aria_hidden(true),
		)
		// A match also carries a drawn dot before it, so it doesn't rely
		// on brightness alone, and keeps it in forced colours.
		.child(
			line_icon(
				"",
				DISC,
				&format!(
					"absolute top-[7px] left-[{}px] h-2.5 w-2.5 text-[var(--dt-ink)]",
					(row.depth * 16).saturating_sub(3).max(5)
				),
			)
			.class(if matched == Some(true) { "" } else { "hidden" }),
		)
		.child(disclosure)
		.child(item)
}

/// How many of a node's classes its tree row shows.
const SHOWN_CLASSES: usize = 4;

/// A tree row's name for assistive technology and tests: the component whose
/// output starts here, the kind, its first classes, and its text.
fn row_label(node: &Node, component: Option<&str>) -> String {
	// Read as speech, without the brackets and dots the row draws: its
	// component, its kind, every class (whatever the row has room to show),
	// then its text.
	let mut parts: Vec<String> = component.map(str::to_owned).into_iter().collect();
	parts.push(node.kind.clone());

	if !node.classes.is_empty() {
		parts.push(node.classes.join(" "));
	}

	if let Some(text) = node
		.text
		.as_deref()
		.map(str::trim)
		.filter(|text| !text.is_empty())
	{
		parts.push(format!("“{text}”"));
	}
	parts.join(", ")
}

fn inspector(model: &Model, live: &Live, moves: Focus) -> Element {
	let focus = FocusRequest::new();
	let tabs = Panel::ELEMENT
		.into_iter()
		.map(|panel| {
			tab(
				panel.label(),
				model.panel == panel,
				true,
				None,
				0,
				&focus,
				INSPECTOR_PANEL,
				move || store::panel(panel),
			)
		})
		.collect();
	let other = if model.panel == Panel::Node {
		Panel::Styles
	} else {
		Panel::Node
	};

	View()
		.role(Role::Complementary)
		.aria_label("Inspector")
		.class(style::SIDE_PANE)
		.child(
			View()
				.class("h-10 shrink-0 flex-row items-center border-b pr-4")
				.class(LINE)
				.child(
					tab_strip("Inspector", tabs, focus, move |step| {
						store::panel(match step {
							Step::First => Panel::Node,
							Step::Last => Panel::Styles,
							Step::By(_) => other,
						});
					})
					.class("h-full px-2"),
				)
				.child(View().class("flex-1"))
				.child(said(model))
				.children(back_button(model).map(|back| back.class("ml-2"))),
		)
		.child(
			ScrollView()
				.id(INSPECTOR_PANEL)
				.role(Role::TabPanel)
				.aria_label(model.panel.label())
				// Reachable by Tab, so the keyboard reads it to its end
				// past its last control.
				.tab_index(0)
				.on_layout(|rect| store::details_width(rect.width))
				.class("flex-1 p-4")
				.child(View().class("gap-6").children(match model.panel {
					Panel::Styles => styles_panel(model, live),
					_ => node_panel(model, live, moves),
				})),
		)
}

/// The way to pick an element in the app, for an inspector with nothing
/// selected: it sits inside the empty state, just under its words.
fn pick_offer(model: &Model, live: &Live) -> Option<Element> {
	(live.has(Capability::Picking) && !model.picking).then(|| {
		View()
			.class("flex-row flex-wrap items-center gap-3 pt-2")
			.child(
				Button("Pick an element")
					.class(BUTTON)
					.on_press(store::pick),
			)
			.child(Text(format!("or press {}+Shift+C", primary_key())).class(HINT))
	})
}

fn node_panel(model: &Model, live: &Live, focus: Focus) -> Vec<Element> {
	let Some(node) = model.node() else {
		return vec![
			empty(
				"Nothing selected",
				"Select an element in the tree, or pick one in the app.",
				None,
			)
			.children(pick_offer(model, live)),
		];
	};

	let mut title = View().class("gap-1").child(
		View()
			.class("flex-row flex-wrap items-center gap-x-2")
			.child(Heading(2, node.kind.clone()).class(style::PANE_TITLE))
			.children(
				node.component
					.clone()
					.map(|component| Text(format!("<{component}>")).class(CODE_QUIET)),
			),
	);

	let owners = model.owners(node);

	if !owners.is_empty() {
		title = title.child(
			View()
				.role(Role::Navigation)
				.class("flex-row flex-wrap items-center gap-x-1")
				.aria_label("Rendered by")
				.child(Text("in").class(HINT))
				.children(
					owners
						.into_iter()
						.enumerate()
						.flat_map(|(index, (owner, name))| {
							let (id, key) = (owner.id.clone(), owner.key.clone());
							let separator = (index > 0).then(|| {
								line_icon(CHEVRON, "", "h-2.5 w-2.5 text-[var(--dt-quiet)]")
							});
							separator.into_iter().chain(std::iter::once(
								Pressable(format!("Select <{name}>"))
									.class(
										"min-h-6 rounded px-0.5 cursor-pointer hover:bg-[var(--dt-hover)]",
									)
									.child(
										Text(format!("<{name}>"))
											.class(CODE_QUIET)
											.class(LINK_RULE),
									)
									.on_press(move || {
										store::select(id.clone(), key.clone());
										focus.tree.request();
									}),
							))
						}),
				),
		);
	}

	if let Some(source) = &node.source {
		let location = format!("{}:{}:{}", source.file, source.line, source.column);
		title = title.child(
			View()
				.class("flex-row flex-wrap items-center gap-2")
				.child(Text(location).class(CODE_QUIET))
				.children(model.editor_url(source).map(|url| {
					Pressable("Open in editor")
						.class(BUTTON_QUIET)
						.class("min-h-7 px-1.5")
						.child(Text("Open in editor").class("text-[13px]").class(LINK_RULE))
						.child(line_icon(OUT, "", "h-3 w-3"))
						.on_press(move || store::open_in_editor(&url))
				})),
		);
	} else {
		title = title
			.child(Text("This session doesn't report where elements were created.").class(HINT));
	}

	// The node's whole text, which the tree row can only start.
	let text = node
		.text
		.as_deref()
		.map(str::trim)
		.filter(|text| !text.is_empty())
		.map(|text| {
			section(
				"TEXT",
				vec![
					Text(format!("“{text}”"))
						.class(CODE)
						.class("text-[var(--dt-tok-s)]"),
				],
			)
		});

	vec![
		title,
		text.unwrap_or_else(|| View().class("hidden")),
		across_platforms(model, live, node),
		classes_editor(model, live, node, focus),
		section(
			"DETAILS",
			vec![facts(&[
				("Match key", node.key.as_str().to_owned()),
				("Id", node_ref_text(&node.id)),
				(
					"Frame",
					node.frame.as_ref().map_or_else(
						|| "not laid out".to_owned(),
						|frame| {
							format!(
								"{}, {} · {}",
								round(frame.x),
								round(frame.y),
								size_text(frame)
							)
						},
					),
				),
				("Children", node.children.len().to_string()),
			])],
		),
	]
}

/// The frame of a session's root: its window or screen.
fn root_frame(live: &Live) -> Option<Frame> {
	let tree = live.view.tree.as_ref()?;
	live.view.node(&tree.root)?.frame
}

/// How one axis of a counterpart's frame compares with this session's.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fit {
	/// The same value.
	Same,
	/// A different value that the window's size explains: the element keeps
	/// its inset from one edge.
	Moved,
	/// A difference the window doesn't explain.
	Differs,
}

/// Compares a position along one axis: the same inset from the start or the
/// end of the root means the element sits the same way in a bigger or
/// smaller window.
fn position_fit(
	value: f32,
	size: f32,
	root: Option<(f32, f32)>,
	here: f32,
	here_size: f32,
	here_root: Option<(f32, f32)>,
) -> Fit {
	if round(value) == round(here) {
		return Fit::Same;
	}

	let (Some((start, length)), Some((here_start, here_length))) = (root, here_root) else {
		return Fit::Differs;
	};
	let lead = round(value - start) == round(here - here_start);
	let trail =
		round(start + length - value - size) == round(here_start + here_length - here - here_size);

	if lead || trail {
		Fit::Moved
	} else {
		Fit::Differs
	}
}

/// Compares a size along one axis: an element that keeps its inset from
/// both edges of the root stretches with the window, so a different size is
/// what the window's size explains.
fn size_fit(
	value: f32,
	size: f32,
	root: Option<(f32, f32)>,
	here: f32,
	here_size: f32,
	here_root: Option<(f32, f32)>,
) -> Fit {
	if round(size) == round(here_size) {
		return Fit::Same;
	}

	let (Some((start, length)), Some((here_start, here_length))) = (root, here_root) else {
		return Fit::Differs;
	};
	let lead = round(value - start) == round(here - here_start);
	let trail =
		round(start + length - value - size) == round(here_start + here_length - here - here_size);

	if lead && trail {
		Fit::Moved
	} else {
		Fit::Differs
	}
}

/// Whether a counterpart's frame differs from this one in a way the two
/// windows' sizes don't explain, on either axis.
fn frame_differs(
	here: &Frame,
	here_root: Option<Frame>,
	frame: &Frame,
	root: Option<Frame>,
) -> bool {
	let axis = |pick: fn(&Frame) -> (f32, f32)| {
		let (value, size) = pick(frame);
		let (here_value, here_size) = pick(here);
		let span = |frame: Option<Frame>| frame.map(|root| pick(&root));
		[
			position_fit(
				value,
				size,
				span(root),
				here_value,
				here_size,
				span(here_root),
			),
			size_fit(
				value,
				size,
				span(root),
				here_value,
				here_size,
				span(here_root),
			),
		]
	};
	axis(|frame| (frame.x, frame.width))
		.into_iter()
		.chain(axis(|frame| (frame.y, frame.height)))
		.any(|fit| fit == Fit::Differs)
}

/// The selected element on every session of the app: where it is and how
/// big. A size that differs, or a position the window's size doesn't
/// explain, is washed and marked; a position that only follows the window is
/// plain.
fn across_platforms(model: &Model, live: &Live, node: &Node) -> Element {
	let counterparts = model.counterparts();
	let mut card = View().class(CARD).child(
		View()
			.class("flex-row items-center justify-between gap-2")
			.child(eyebrow("ACROSS PLATFORMS"))
			.children((!counterparts.is_empty()).then(|| {
				Text(plural(counterparts.len() + 1, "session", "sessions")).class(DATA_QUIET)
			})),
	);

	if counterparts.is_empty() {
		return card.child(
			View()
				.class("flex-row flex-wrap items-center gap-x-1")
				.child(Text("Run the app on another platform under the same").class(HINT))
				.child(
					Text("leptoskit dev")
						.class(DATA_QUIET)
						.class("rounded bg-[var(--dt-sunken)] px-1"),
				)
				.child(Text("to compare this element there.").class(HINT)),
		);
	}

	let here = node.frame;
	let here_root = root_frame(live);
	let landing = FocusRequest::new();
	let header = View()
		// On a phone each row takes two lines, the session on the first
		// and its numbers under their names on the second, so the names
		// this table compares are never cut.
		.class("flex-row max-[480px]:flex-wrap items-center gap-1 border-b px-1 pb-1")
		.class(LINE)
		// Each row's name says its numbers with their names.
		.aria_hidden(true)
		.child(
			Text("Session")
				.class(HINT)
				.class("flex-1 max-[480px]:basis-full"),
		)
		.children(["x", "y", "w", "h"].map(|axis| {
			Text(axis)
				.class(DATA_QUIET)
				.class("w-11 max-[480px]:w-10 shrink-0 px-1 text-end")
		}))
		.child(View().class("w-4 shrink-0"));
	let rows = View()
		.child(header)
		.child(frame_row(live, here.as_ref(), None, None, landing))
		.children(counterparts.iter().map(|counterpart| {
			frame_row(
				counterpart.session,
				counterpart.node.frame.as_ref(),
				here.as_ref().map(|here| (here, here_root)),
				Some(counterpart.session.info.id.clone()),
				landing,
			)
		}));
	card = card.child(rows);

	// The one mark the table uses, said once in words.
	let unexplained = here.as_ref().is_some_and(|here| {
		counterparts.iter().any(|counterpart| {
			counterpart.node.frame.as_ref().is_some_and(|frame| {
				frame_differs(here, here_root, frame, root_frame(counterpart.session))
			})
		})
	});

	if unexplained {
		card = card.child(
			View()
				.class("flex-row items-center gap-1.5")
				.child(icon(Tone::Warn).aria_hidden(true))
				.child(
					Text("marks a difference the window's size doesn't explain.")
						.class(HINT)
						.class("min-w-0 shrink"),
				),
		);
	}

	let missing: Vec<&Live> = model
		.sessions
		.values()
		.filter(|other| {
			other.info.id != live.info.id
				&& other.info.hello.app == live.info.hello.app
				&& !model.superseded(other)
				&& !counterparts
					.iter()
					.any(|counterpart| counterpart.session.info.id == other.info.id)
		})
		.collect();
	card = card.children(missing.into_iter().map(|other| {
		View()
			.class("min-h-8 flex-row items-center gap-2 px-1")
			.child(platform_dot(other))
			.child(Text(other.label()).class("flex-1 text-[15px] text-[var(--dt-quiet)]"))
			.child(Text("not in this session").class(DATA_QUIET))
	}));

	let lit = model
		.highlighted
		.as_ref()
		.filter(|(key, _)| *key == node.key)
		.map(|(_, count)| *count);
	card.child(
		View()
			.class("flex-row flex-wrap items-center gap-3")
			.child(
				Button("Highlight everywhere")
					.class(BUTTON)
					.aria_description("Outline this element in every session of the app.")
					.on_press(store::highlight_everywhere),
			)
			.children(lit.map(|count| {
				status_line(
					Tone::Good,
					// The main live region says it; this only shows it.
					Text(format!(
						"Highlighted in {}.",
						plural(count, "session", "sessions")
					))
					.class(format!("text-[13px] {}", state_text(Tone::Good))),
				)
			})),
	)
}

/// One session's frame for the selected element, a hairline row. Another
/// session's row switches to it and says so with its arrow.
fn frame_row(
	live: &Live,
	frame: Option<&Frame>,
	here: Option<(&Frame, Option<Frame>)>,
	switch: Option<SessionId>,
	landing: FocusRequest,
) -> Element {
	let shown = switch.is_none();
	let root = root_frame(live);

	let fits: [Fit; 4] = match (frame, here) {
		(Some(frame), Some((here, here_root))) => [
			position_fit(
				frame.x,
				frame.width,
				root.map(|root| (root.x, root.width)),
				here.x,
				here.width,
				here_root.map(|root| (root.x, root.width)),
			),
			position_fit(
				frame.y,
				frame.height,
				root.map(|root| (root.y, root.height)),
				here.y,
				here.height,
				here_root.map(|root| (root.y, root.height)),
			),
			size_fit(
				frame.x,
				frame.width,
				root.map(|root| (root.x, root.width)),
				here.x,
				here.width,
				here_root.map(|root| (root.x, root.width)),
			),
			size_fit(
				frame.y,
				frame.height,
				root.map(|root| (root.y, root.height)),
				here.y,
				here.height,
				here_root.map(|root| (root.y, root.height)),
			),
		],
		_ => [Fit::Same; 4],
	};

	// Whole points in the table, so a figure fits its cell; the row's name
	// and Details keep the tenths.
	let values = frame.map(|frame| {
		[frame.x, frame.y, frame.width, frame.height].map(|value| format!("{:.0}", value.round()))
	});
	let differs = fits.contains(&Fit::Differs);
	let cell = |index: usize| {
		let fit = fits[index];
		let text = values
			.as_ref()
			.map_or_else(|| "–".to_owned(), |values| values[index].clone());
		View()
			.class(
				"min-w-11 max-[480px]:min-w-10 shrink-0 flex-row items-center justify-end gap-0.5 rounded",
			)
			// A warn edge as well as the wash, so the cell shows on the
			// light card as plainly as on the dark; twice as thick, so it
			// still stands out where forced colours paint every edge alike.
			// A matching cell has no edge at all (forced colours would
			// paint a clear one) and pads by the edge it lacks.
			.class(if fit == Fit::Differs {
				"border-2 border-[var(--dt-warn)] bg-[var(--dt-warn-wash)] px-[3px]"
			} else {
				"border-0 px-[5px]"
			})
			.children((fit == Fit::Differs).then(|| icon(Tone::Warn).aria_hidden(true)))
			.child(Text(text).class(DATA).class("tabular-nums"))
	};

	let label = live.label();
	let platform = platform_name(live.info.hello.platform);
	// The device and its window under the platform, which explain why a
	// position moved.
	// The size first, so a narrow table cuts the device's name, not the
	// numbers that explain a position.
	// Each part keeps its own words together, so a narrow table breaks
	// the line between the size and the device, never inside a name.
	let device = [
		root.as_ref().map(size_text),
		live.info
			.hello
			.device
			.as_ref()
			.map(|device| device.replace(' ', "\u{a0}")),
	]
	.into_iter()
	.flatten()
	.collect::<Vec<_>>()
	// The dot leads the part after it, so a broken line never ends on it.
	.join(" ·\u{a0}");
	// Read as speech: "x 300, y 10, 96 by 36", not "300 comma 10 times".
	let screen = root
		.map(|root| {
			format!(
				", in a {} by {} window",
				round(root.width),
				round(root.height)
			)
		})
		.unwrap_or_default();
	let frame_words = frame.map_or_else(
		|| "not laid out".to_owned(),
		|frame| {
			format!(
				"x {}, y {}, {} by {}",
				round(frame.x),
				round(frame.y),
				round(frame.width),
				round(frame.height)
			)
		},
	);
	// Two lines a row at any width: the platform, its figures and the way
	// there on the first; the window and device under them, the width of
	// the row, so a narrow inspector never wraps one row to three.
	let content = |row: Element| {
		row.class("min-h-8 flex-col gap-0.5 border-b px-1 py-1")
			.class(LINE)
			.child(
				View()
					.class("min-h-6 flex-row max-[480px]:flex-wrap items-center gap-1")
					.child(
						View()
							.class(
								"flex-1 min-w-0 max-[480px]:basis-full flex-row items-center gap-2",
							)
							.child(platform_dot(live))
							// This session's row says so with a stamp beside
							// its name.
							.child(
								View()
									.class("min-w-0 shrink flex-row items-center gap-1.5")
									.child(
										Text(platform)
											.class(
												"min-w-0 shrink truncate text-[15px] leading-tight text-[var(--dt-ink)]",
											)
											.class(if shown { "" } else { LINK_RULE }),
									)
									.children(shown.then(|| {
										Text("HERE").class(style::EYEBROW).class(
											"shrink-0 rounded-[4px] border border-[var(--dt-surface-line)] px-1 leading-4",
										)
									})),
							),
					)
					.children((0..4).map(cell))
					.child(View().class("w-4 shrink-0 items-end").child(
						line_icon(ARROW, "", "h-3 w-3 text-[var(--dt-quiet)]").class(if shown {
							"hidden"
						} else {
							""
						}),
					)),
			)
			// Under the name, past the dot.
			.children((!device.is_empty()).then(|| Text(device.clone()).class(HINT).class("pl-4")))
	};

	match switch {
		// Focus lands here after switching from another row, so it reads
		// the session now shown rather than staying on a row that changed.
		None => content(View().role(Role::Group))
			.aria_label(format!("{label}, this session: {frame_words}"))
			.tab_index(-1)
			.focus_on(landing),
		Some(id) => content(Pressable(format!(
			"{label}, {frame_words}{screen}{}. Show it there",
			if differs { ", differs from here" } else { "" }
		)))
		.class("cursor-pointer hover:bg-[var(--dt-hover)]")
		.on_press(move || {
			store::compare(&id);
			landing.request();
		}),
	}
}

fn classes_editor(model: &Model, live: &Live, node: &Node, focus: Focus) -> Element {
	let field = focus.classes;
	let current = node.classes.join(" ");
	let draft = model
		.drafts
		.classes
		.clone()
		.unwrap_or_else(|| current.clone());
	let changed = draft.split_whitespace().ne(current.split_whitespace());
	let editable = live.has(Capability::Styles);
	let applied = model
		.applied
		.as_ref()
		.filter(|(key, _)| *key == node.key)
		.map(|(_, before)| before.clone());
	let mut body = vec![
		TextArea()
			.class(style::AREA_MONO)
			.class("min-h-16")
			.accessibility_label("Classes")
			.focus_on(field)
			.placeholder("No classes")
			.aria_description(format!(
				"{}+Enter applies; Escape puts the current classes back.",
				primary_key()
			))
			.value(draft)
			.enabled(editable)
			.on_change(store::edit_classes)
			.on_key(move |key| {
				if key.key == "Enter" && key.is_primary() {
					store::apply_classes();
					EventOutcome::Handled
				} else if key.key == "Escape" && store::peek(|model| model.drafts.classes.is_some())
				{
					store::reset_classes();
					EventOutcome::Handled
				} else if key.key == "Escape" {
					// With nothing to put back, Escape returns to the tree.
					focus.tree.request();
					EventOutcome::Handled
				} else {
					EventOutcome::Unhandled
				}
			}),
	];

	if editable {
		let apply = Button("Apply classes")
			.enabled(changed)
			.aria_description("Replace this element's classes in the app.")
			// The button turns off once pressed, so focus goes back to the
			// field rather than to the page.
			.on_press(move || {
				store::apply_classes();
				field.request();
			});

		let state = match (&applied, changed) {
			(Some(_), true) => Some(status_line(
				Tone::Info,
				Text("Waiting for the app…").class(HINT),
			)),
			(None, true) => Some(Text("Not applied yet").class(HINT)),

			(Some(before), false) if before.split_whitespace().ne(current.split_whitespace()) => {
				Some(status_line(
					Tone::Good,
					Text(format!(
						"Applied in {}. Your source still has the old classes.",
						live.label()
					))
					.class(format!("text-[13px] {}", state_text(Tone::Good))),
				))
			}

			_ => None,
		};

		// The draft can go to every session that can change classes at once.
		let counterparts = model.counterparts();
		let reached: Vec<String> = std::iter::once(live.label())
			.chain(
				counterparts
					.iter()
					.filter(|counterpart| counterpart.session.has(Capability::Styles))
					.map(|counterpart| counterpart.session.label()),
			)
			.collect();
		let everywhere = Some(reached.len()).filter(|count| *count > 1);
		// The sessions it leaves out, named, so "3 sessions" under a header
		// that counts 4 says why.
		let left_out: Vec<String> = counterparts
			.iter()
			.filter(|counterpart| !counterpart.session.has(Capability::Styles))
			.map(|counterpart| counterpart.session.label())
			.collect();
		// Once applied, the classes still have to reach the source.
		let copy = (hub::CAN_COPY
			&& applied.as_ref().is_some_and(|before| {
				!changed && before.split_whitespace().ne(current.split_whitespace())
			}))
		.then(|| {
			let classes = current.clone();
			Button("Copy classes")
				.class(BUTTON_QUIET)
				.aria_description("Copy the applied classes, to paste into your source.")
				.on_press(move || store::copy(&classes, "Copied the classes."))
		});

		let revert = applied
			.filter(|before| !changed && before.split_whitespace().ne(current.split_whitespace()))
			.map(|_| {
				Button("Revert")
					.class(BUTTON_QUIET)
					.aria_description("Put back the classes your source gives this element.")
					.on_press(move || {
						store::revert_classes();
						field.request();
					})
			});
		body.push(
			View()
				.class("flex-row flex-wrap items-center gap-2")
				.child(if changed {
					primary(apply)
				} else {
					apply.class(style::BUTTON_OFF)
				})
				.children(everywhere.filter(|_| changed).map(|count| {
					Button(format!("Apply in {count} sessions"))
						.class(BUTTON)
						.aria_description(format!(
							"Apply these classes to this element in {}.",
							reached.join(", ")
						))
						.on_press(move || {
							store::apply_classes_everywhere();
							field.request();
						})
				}))
				.children(changed.then(|| {
					Button("Reset")
						.class(BUTTON_QUIET)
						.aria_description("Put back the element's current classes.")
						.on_press(move || {
							store::reset_classes();
							field.request();
						})
				}))
				.children(revert)
				.children(copy),
		);

		if changed {
			let mut hint = format!("{}+Enter applies · Esc resets", primary_key());

			if everywhere.is_some() && !left_out.is_empty() {
				hint.push_str(&format!(". {} can't change classes.", left_out.join(", ")));
			}

			body.push(Text(hint).class(HINT));
		}

		body.extend(state);
	} else {
		body.push(Text("This session can't change classes.").class(HINT));
	}

	section("CLASSES", body)
}

fn styles_panel(model: &Model, live: &Live) -> Vec<Element> {
	let Some(node) = model.node() else {
		return vec![
			empty(
				"Nothing selected",
				"Select an element in the tree, or pick one in the app.",
				None,
			)
			.children(pick_offer(model, live)),
		];
	};

	if node.classes.is_empty() {
		return vec![empty(
			"No classes",
			&format!("This {} has no classes.", node.kind),
			None,
		)];
	}

	// The same title the Node tab starts with, so moving by headings lands
	// alike in both tabs.
	let heading = View()
		.class("flex-row flex-wrap items-center gap-x-2")
		.child(Heading(2, node.kind.clone()).class(style::PANE_TITLE))
		.children(
			node.component
				.clone()
				.map(|component| Text(format!("<{component}>")).class(CODE_QUIET)),
		);

	if node.styles.is_empty() {
		let reason = if live.has(Capability::Styles) {
			"None of its classes apply here."
		} else {
			"This session doesn't explain its styles; these are its classes."
		};
		return vec![
			heading,
			Text(reason).class(HINT),
			View()
				.class("flex-row flex-wrap gap-2")
				.children(node.classes.iter().map(|class| chip(class))),
		];
	}

	let inactive: Vec<&String> = node
		.classes
		.iter()
		.filter(|class| !node.styles.iter().any(|rule| &rule.class == *class))
		.collect();
	// One row per class: the class on the left, its declarations on the
	// right, so a one-declaration utility takes one line.
	// A list of rules, each a term (its class) and the list of its
	// declarations, so a screen reader walks it as structure.
	// The class column is as wide as the longest class that fits it; a
	// longer class sits above its declarations, whole, and is cut only
	// past the pane's own width.
	#[allow(
		clippy::cast_possible_truncation,
		clippy::cast_sign_loss,
		clippy::cast_precision_loss,
		reason = "a few hundred pixels"
	)]
	let (column, room) = {
		let px = |class: &String| (class.chars().count() + 1) as f32 * MONO_ADVANCE;
		let longest = node
			.styles
			.iter()
			.map(|rule| px(&rule.class))
			.filter(|px| *px <= 176.0)
			.fold(0.0_f32, f32::max);
		let column = (longest.ceil() as u32 + 2).clamp(96, 176);
		// The pane's padding, the box's border and the row's padding.
		let room = model.details_width.map(|width| {
			((width.saturating_sub(32 + 2 + 24) as f32 / MONO_ADVANCE).floor() as usize)
				.saturating_sub(1)
		});
		(column, room)
	};
	let rules = View()
		.role(Role::List)
		.aria_label("Rules")
		.class("rounded-xl border bg-[var(--dt-surface)]")
		.class(style::EDGE)
		.children(node.styles.iter().enumerate().map(|(index, rule)| {
			View()
				.role(Role::ListItem)
				// On a phone the selector sits above its declarations.
				.class("flex-row flex-wrap gap-x-3 gap-y-1 px-3 py-2")
				.class(if index > 0 { "border-t" } else { "" })
				.class(LINE)
				.child({
					let name = format!(".{}", rule.class);
					#[allow(clippy::cast_precision_loss, reason = "a few hundred pixels")]
					let long = name.chars().count() as f32 * MONO_ADVANCE > column as f32;
					let shown = match room {
						Some(room) if name.chars().count() > room => {
							let cut: String = name.chars().take(room.saturating_sub(1)).collect();
							format!("{cut}…")
						}

						_ => name.clone(),
					};

					View()
						.class(if long {
							"basis-full gap-1".to_owned()
						} else {
							format!("w-[{column}px] shrink-0 gap-1 max-[480px]:basis-full")
						})
						.child(Text(shown).role(Role::Term).aria_label(name).class(DATA))
						.children(rule.variant.clone().map(|variant| {
							Text(format!("{variant}:"))
								.class(DATA_QUIET)
								.class("self-start rounded-full bg-[var(--dt-sunken)] px-1.5")
						}))
				})
				.child(
					View()
						.role(Role::List)
						.aria_label(format!(".{} declarations", rule.class))
						.class("flex-1 min-w-0 gap-0.5")
						.children(
							rule.declarations
								.split(';')
								.map(str::trim)
								.filter(|declaration| !declaration.is_empty())
								.map(declaration),
						),
				)
		}));

	let mut sections = vec![
		heading,
		Text(if inactive.is_empty() && node.classes.len() == 1 {
			format!("Its one class applies in {}.", live.label())
		} else if inactive.is_empty() {
			format!(
				"All {} apply in {}.",
				plural(node.classes.len(), "class", "classes"),
				live.label()
			)
		} else {
			format!(
				"{} of {} apply in {}.",
				node.styles.len(),
				plural(node.classes.len(), "class", "classes"),
				live.label()
			)
		})
		.class(HINT),
		rules,
	];

	if !inactive.is_empty() {
		sections.push(section(
			"NOT ACTIVE HERE",
			vec![
				View()
					.class("flex-row flex-wrap gap-2")
					.children(inactive.iter().map(|class| chip(class))),
			],
		));
	}

	let counterparts = model.counterparts();
	// Every other platform has the same classes, and the same ones apply:
	// one line says so.
	let agrees = |there: &Node| {
		there.classes == node.classes
			&& !there.styles.is_empty()
			&& there
				.classes
				.iter()
				.filter(|class| !there.styles.iter().any(|rule| &rule.class == *class))
				.eq(inactive.iter().copied())
	};

	if !counterparts.is_empty()
		&& counterparts
			.iter()
			.all(|counterpart| agrees(counterpart.node))
	{
		let shared = if inactive.is_empty() && node.classes.len() == 1 {
			"its one class applies".to_owned()
		} else if inactive.is_empty() {
			format!(
				"all {} apply",
				plural(node.classes.len(), "class", "classes")
			)
		} else {
			format!(
				"the same {} of {} apply",
				node.styles.len(),
				node.classes.len()
			)
		};

		sections.push(same_on(
			counterparts
				.iter()
				.map(|counterpart| {
					let id = counterpart.session.info.id.clone();
					(counterpart.session, move || {
						store::compare(&id);
						if let Some(row) = ROW.with(std::cell::Cell::get) {
							row.request();
						}
					})
				})
				.collect(),
			Some((shared.clone(), Text(shared).class(HINT))),
		));
	} else if !counterparts.is_empty() {
		sections.push(section(
			"ON OTHER PLATFORMS",
			vec![View().role(Role::List).aria_label("On other platforms").children(counterparts
				.iter()
				.map(|counterpart| {
					let there = counterpart.node;
					let off: Vec<&str> = there
						.classes
						.iter()
						.filter(|class| !there.styles.iter().any(|rule| &rule.class == *class))
						.map(String::as_str)
						.collect();
					let same = there.classes == node.classes;
					let words = match (same, off.is_empty(), there.styles.is_empty()) {
						(_, _, true) => "doesn't explain its styles",
						(true, true, false) if there.classes.len() == 1 => "its class applies",
						(true, true, false) => "all classes apply",
						(false, true, false) => "other classes, all apply",
						(_, false, false) => "not active:",
					};

					let id = counterpart.session.info.id.clone();
					View().role(Role::ListItem).child(Pressable(format!(
						"{}, {words}{}. Show it there",
						counterpart.session.label(),
						if off.is_empty() {
							String::new()
						} else {
							format!(" {}", off.join(", "))
						}
					))
						.class("min-h-7 flex-row items-center gap-2 rounded px-1 -mx-1 cursor-pointer hover:bg-[var(--dt-hover)]")
						.on_press(move || {
							store::compare(&id);
							if let Some(row) = ROW.with(std::cell::Cell::get) {
								row.request();
							}
						})
						.child(platform_dot(counterpart.session))
						.child(
							Text(counterpart.session.label())
								.class("shrink-0 text-[15px]")
								.class(LINK_RULE),
						)
						.child(Text(words).class(HINT).class("shrink-0"))
						.children((!off.is_empty()).then(|| {
							Text(
								off.iter()
									.map(|class| format!(".{class}"))
									.collect::<Vec<_>>()
									.join(" "),
							)
							.class(CODE_QUIET)
							.class("min-w-0 shrink truncate")
						}))
						.child(View().class("flex-1"))
						.child(
							line_icon(ARROW, "", "h-3 w-3 text-[var(--dt-quiet)]"),
						))
				}))],
		));
	}

	sections
}

/// One CSS declaration: the property quiet, the value in ink, and a rem
/// value's pixels beside it.
fn declaration(text: &str) -> Element {
	let (property, value) = text.split_once(':').unwrap_or((text, ""));
	let value = value.trim();
	let pixels = value
		.strip_suffix("rem")
		.and_then(|rem| rem.parse::<f32>().ok())
		.map(|rem| format!("{}px", round(rem * 16.0)));

	View()
		.role(Role::ListItem)
		.aria_label(match &pixels {
			Some(pixels) => format!("{}: {value}, {pixels}", property.trim()),
			None => format!("{}: {value}", property.trim()),
		})
		.class("flex-row flex-wrap items-center gap-x-1")
		.child(Text(format!("{}:", property.trim())).class(CODE_QUIET))
		// The swatch, the value and its pixels wrap as one, so a colour
		// never sits apart from its value.
		.child(
			View()
				.class("max-w-full shrink-0 flex-row items-center gap-x-1")
				.children(swatch(value))
				.child(
					Text(format!("{value};"))
						.class(DATA)
						.class("min-w-0 shrink"),
				)
				.children(pixels.map(|pixels| Text(pixels).class(DATA_QUIET).class("shrink-0"))),
		)
}

/// A small square filled with `value` when it is a hex colour.
fn swatch(value: &str) -> Option<Element> {
	let hex = value.strip_prefix('#')?;
	let valid = matches!(hex.len(), 3 | 4 | 6 | 8) && hex.chars().all(|c| c.is_ascii_hexdigit());
	valid.then(|| {
		View()
			.class("size-3 shrink-0 rounded-sm border")
			.class(style::EDGE)
			.class(format!("bg-[{value}]"))
			.aria_hidden(true)
	})
}

// The app's views.

fn app_view(model: &Model, live: &Live) -> Element {
	match model.panel {
		Panel::Route => padded(route_view(model, live)),
		Panel::Queries => value_view(model, live, Kind::Query),
		Panel::Mutations => value_view(model, live, Kind::Mutation),
		Panel::Forms => value_view(model, live, Kind::Form),
		Panel::State => value_view(model, live, Kind::State),
		Panel::Calls => calls_view(model, live),
		Panel::Commits => commits_view(model, live),
		Panel::Node | Panel::Styles => View(),
	}
}

/// A view with no list: its sections in a scrolling column.
fn padded(body: Vec<Element>) -> Element {
	ScrollView().class("flex-1").child(
		View()
			.class("w-full max-w-[1400px] gap-4 p-4")
			.children(body),
	)
}

/// A view the shown session doesn't report: says so, and offers the
/// sessions of the same app that do.
fn unsupported(model: &Model, live: &Live, panel: Panel, what: &str) -> Element {
	let others: Vec<&Live> = model
		.sessions
		.values()
		.filter(|other| {
			other.info.id != live.info.id
				&& other.info.hello.app == live.info.hello.app
				&& other.reports(panel)
		})
		.collect();
	let mut body = vec![empty(
		&format!(
			"{} doesn't report {what}",
			platform_name(live.info.hello.platform)
		),
		&if others.is_empty() {
			format!("No session of {} reports them yet.", live.info.hello.app)
		} else {
			"Its session doesn't send them. These sessions do:".to_owned()
		},
		None,
	)];

	if !others.is_empty() {
		body.push(View().class("w-full max-w-md self-center").child(section(
			"SESSIONS THAT DO",
			vec![
					View()
						.role(Role::List)
						.aria_label("Sessions that do")
						.children(others.into_iter().map(|other| {
						let id = other.info.id.clone();
						View().role(Role::ListItem).child(
							Pressable(format!("Show {what} on {}", other.label()))
								.class(
									"-mx-2 min-h-8 flex-row items-center gap-2 px-2 cursor-pointer hover:bg-[var(--dt-hover)]",
								)
								.on_press(move || switch_to(&id))
								.child(platform_dot(other))
								.child(
									Text(other.label())
										.class(
											"min-w-0 shrink truncate text-[15px] text-[var(--dt-ink)]",
										)
										.class(LINK_RULE),
								)
								.child(View().class("flex-1"))
								.child(line_icon(ARROW, "", "h-3 w-3 text-[var(--dt-quiet)]")),
						)
					})),
				],
		)));
	}

	padded(body)
}

/// One item on a list beside a detail pane.
struct Item {
	/// What the list calls it, unique on the list.
	key: String,
	/// Its name for assistive technology: everything the row shows.
	label: String,
	/// Its state, for the row's wash.
	tone: Option<Tone>,
	/// The status word a toolbar filter matches, such as "error".
	status: Option<String>,
	/// What the row shows, in its columns.
	cells: Vec<Element>,
	/// What each column sorts it by, in the columns' order; `None` where a
	/// column doesn't sort or the item has nothing there.
	order: Vec<Option<Order>>,
	/// Where it differs on the app's other platforms, in words, when it
	/// does: the row carries the warn mark and the toolbar steps to it.
	elsewhere: Option<String>,
}

/// What a column sorts an item by.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Order {
	Number(u64),
	/// Lowercased, so case doesn't split the order.
	Text(String),
}

impl Order {
	fn text(text: &str) -> Option<Self> {
		Some(Self::Text(text.to_lowercase()))
	}
}

/// A row that isn't an item, such as a guest reload between calls.
enum Line {
	Item(Item),
	Marker(Box<Element>),
}

/// The lines a list shows under its filters: a status pill keeps the
/// items in its status, and drops the markers between them; words typed
/// in the toolbar keep the rows whose name for assistive technology, which
/// says everything the row shows, contains them.
fn narrow(model: &Model, panel: Panel, lines: Vec<Line>) -> Vec<Line> {
	let filter = model.filters.get(&panel).filter(|status| {
		lines
			.iter()
			.any(|line| matches!(line, Line::Item(item) if keeps(item, status)))
	});

	let lines: Vec<Line> = match filter {
		Some(status) => lines
			.into_iter()
			.filter(|line| matches!(line, Line::Item(item) if keeps(item, status)))
			.collect(),
		None => lines,
	};

	let words = model
		.list_search
		.get(&panel)
		.map(|words| words.trim().to_lowercase())
		.filter(|words| !words.is_empty());

	match &words {
		Some(words) => lines
			.into_iter()
			.filter(
				|line| matches!(line, Line::Item(item) if item.label.to_lowercase().contains(words.as_str())),
			)
			.collect(),
		None => lines,
	}
}

/// How many items a list's words filter keeps: the count the toolbar
/// shows beside the list's size.
fn kept_by_words(model: &Model, panel: Panel, lines: &[Line]) -> Option<usize> {
	let words = model
		.list_search
		.get(&panel)
		.map(|words| words.trim().to_lowercase())
		.filter(|words| !words.is_empty())?;
	let status = model.filters.get(&panel);
	Some(
		lines
			.iter()
			.filter(|line| match line {
				Line::Item(item) => {
					status.is_none_or(|status| keeps(item, status))
						&& item.label.to_lowercase().contains(words.as_str())
				}
				Line::Marker(_) => false,
			})
			.count(),
	)
}

/// The app's list views: a toolbar, a list of items with fixed column
/// names, and the picked item's details beside it, as the tree sits beside
/// the inspector.
fn list_detail(
	model: &Model,
	panel: Panel,
	head: Vec<Element>,
	columns: Option<Element>,
	lines: Vec<Line>,
	blank: Option<(&str, &str)>,
	detail: impl FnOnce(&str, FocusRequest) -> (Element, Vec<Element>),
) -> Element {
	let lines = narrow(model, panel, lines);
	let words = model
		.list_search
		.get(&panel)
		.map(|words| words.trim().to_lowercase())
		.filter(|words| !words.is_empty());
	// A sorted list keeps its items in the column's order, and drops the
	// markers between them, which only mean something in time order.
	let lines: Vec<Line> = match model.sorts.get(&panel) {
		Some(sort) => {
			let mut items: Vec<Item> = lines
				.into_iter()
				.filter_map(|line| match line {
					Line::Item(item) => Some(item),
					Line::Marker(_) => None,
				})
				.collect();
			let key = |item: &Item| item.order.get(sort.column).cloned().flatten();
			items.sort_by(|a, b| match (key(a), key(b)) {
				(Some(a), Some(b)) if sort.descending => b.cmp(&a),
				(Some(a), Some(b)) => a.cmp(&b),
				(Some(_), None) => std::cmp::Ordering::Less,
				(None, Some(_)) => std::cmp::Ordering::Greater,
				(None, None) => std::cmp::Ordering::Equal,
			});

			items.into_iter().map(Line::Item).collect()
		}
		None => lines,
	};

	let narrowed = words.is_some() || model.filters.contains_key(&panel);
	let nothing = narrowed && lines.iter().all(|line| matches!(line, Line::Marker(_)));
	let keys: Vec<String> = lines
		.iter()
		.filter_map(|line| match line {
			Line::Item(item) => Some(item.key.clone()),
			Line::Marker(_) => None,
		})
		.collect();
	// With nothing picked yet, the first failure, else the first slow
	// item, else the first: a red badge lands on what it counts.
	let first_in = |tone: Tone| {
		lines.iter().find_map(|line| match line {
			Line::Item(item) if item.tone == Some(tone) => Some(item.key.clone()),
			_ => None,
		})
	};

	let picked = model
		.picked
		.get(&panel)
		.filter(|key| keys.contains(key))
		.cloned()
		.or_else(|| first_in(Tone::Bad))
		.or_else(|| first_in(Tone::Warn))
		.or_else(|| keys.first().cloned());
	SHOWN.with(|cell| cell.replace(picked.clone().map(|key| (panel, key))));
	let focus = FocusRequest::new();
	ROW.with(|cell| cell.set(Some(focus)));
	// Enter on a row moves into its details; Escape there comes back.
	let details = FocusRequest::new();
	let name = panel.label();
	// Each row's spoken name, for type-ahead: a letter jumps to the next
	// row whose name starts with it.
	let names: Vec<String> = lines
		.iter()
		.filter_map(|line| match line {
			Line::Item(item) => Some(item.label.to_lowercase()),
			Line::Marker(_) => None,
		})
		.collect();

	// The rows marked as differing on another platform, in list order:
	// each one's place, key, name and why.
	let marked: Vec<Marked> = lines
		.iter()
		.filter_map(|line| match line {
			Line::Item(item) => item
				.elsewhere
				.clone()
				.map(|why| (item.key.clone(), item.label.clone(), why)),
			Line::Marker(_) => None,
		})
		.filter_map(|(key, label, why)| {
			keys.iter()
				.position(|at| *at == key)
				.map(|at| (at, key, label, why))
		})
		.collect();
	let picked_at = picked
		.as_ref()
		.and_then(|picked| keys.iter().position(|key| key == picked));
	let mut head = head;

	if !marked.is_empty() {
		let here = marked.iter().position(|(at, ..)| Some(*at) == picked_at);
		let all = marked.clone();
		head.push(differs_stepper(
			model,
			marked.len(),
			here,
			"list",
			move || {
				// Focus stays on the stepper, so the row's name and why are said
				// with its place.
				if let Some((step, (_, key, label, why))) = step_marked(&all, picked_at, true) {
					store::pick_item(panel, key);
					store::announce(format!(
						"{} of {}: {}; {why}.",
						step + 1,
						all.len(),
						first_part(label)
					));
				}
			},
		));
	}

	let rows = lines.into_iter().map(|line| match line {
		Line::Marker(marker) => *marker,
		Line::Item(item) => {
			let on = picked.as_deref() == Some(item.key.as_str());
			let key = item.key.clone();
			let order = keys.clone();
			let names = names.clone();
			let marked = marked.clone();
			// Keyed by item, so one arriving above keeps focus on the
			// row it was on.
			let mut row = Pressable(item.label)
				.key(&item.key)
				.role(Role::Option)
				.aria_selected(on)
				.tab_index(if on { 0 } else { -1 })
				.class("relative min-h-7 min-w-0 shrink-0 flex-row items-center gap-3 overflow-hidden border-b px-4 cursor-pointer")
				.class(as_card(model, PHONE_ROW))
				.class(LINE)
				// Sun and the ink edge mean selected and nothing else: a
				// failed or slow row says so with its icon, word and bar,
				// since any other wash would read as a second selection.
				.class(if on {
					"bg-[var(--dt-mark)]"
				} else {
					"hover:bg-[var(--dt-hover)]"
				})
				.child(
					View()
						.class("absolute left-0 top-0 bottom-0 w-[3px] bg-[var(--dt-ink)]")
						.class(if on { "flex" } else { "hidden" })
						.aria_hidden(true),
				)
				.children(item.cells)
				.on_press(move || store::pick_item(panel, &key))
				.on_key({
					let at = order.iter().position(|key| *key == item.key).unwrap_or(0);
					move |press| {
						if press.alt && press.key == "ArrowLeft" && !press.is_primary() {
							go_back();
							return EventOutcome::Handled;
						}

						// Alt+Down and Alt+Up step through the rows that differ
						// on another platform; the row reads its own name and
						// why, so this says only where it is among them.
						if press.alt
							&& !press.is_primary()
							&& matches!(press.key.as_str(), "ArrowDown" | "ArrowUp")
						{
							let Some((step, (_, key, ..))) =
								step_marked(&marked, Some(at), press.key == "ArrowDown")
							else {
								return EventOutcome::Unhandled;
							};
							store::pick_item(panel, key);
							store::announce(format!("{} of {} differences.", step + 1, marked.len()));
							focus.request();
							return EventOutcome::Handled;
						}
						let typed = press.key.to_lowercase();
						let next = match press.key.as_str() {
							"Enter" => {
								details.request();
								return EventOutcome::Handled;
							}
							"ArrowDown" => (at + 1).min(order.len() - 1),
							"ArrowUp" => at.saturating_sub(1),
							"PageDown" => (at + 10).min(order.len() - 1),
							"PageUp" => at.saturating_sub(10),
							"Home" => 0,
							"End" => order.len() - 1,
							_ if typed.chars().count() == 1
								&& typed.chars().all(char::is_alphanumeric) =>
							{
								let after = (1..=names.len())
									.map(|step| (at + step) % names.len())
									.find(|index| names[*index].starts_with(&typed));
								match after {
									Some(index) => index,
									None => return EventOutcome::Unhandled,
								}
							}
							_ => return EventOutcome::Unhandled,
						};

						store::pick_item(panel, &order[next]);
						focus.request();
						EventOutcome::Handled
					}
				});

			if on {
				row = revealed(model.reveal, row.focus_on(focus));
			}

			row
		}
	});

	let field = FocusRequest::new();
	LIST_FIELD.with(|cell| cell.set(Some(field)));
	let list = View()
		.class(style::LIST_PANE)
		.key(panel.label())
		.on_layout(|rect| store::list_width(rect.width))
		// The list's own heading, for those who move by headings; the tab
		// above names it on screen.
		.child(
			Heading(2, panel.label())
				.class("absolute left-0 top-0 h-px w-px overflow-hidden text-[13px]"),
		)
		.child(list_toolbar(
			model,
			panel,
			head,
			!keys.is_empty(),
			focus,
			field,
		))
		.children(columns)
		.child(
			ScrollView()
				// Stacked, the rows keep room for two at least.
				.class("flex-1 max-[800px]:min-h-[4rem] max-[480px]:min-h-[6rem]")
				// Arrowing into the list says how it is sorted, and how to
				// reach the details.
				.child({
					let keys = "Enter moves to the details; Escape there comes back.";
					View()
						.role(Role::ListBox)
						.aria_label(name)
						.aria_description(match SORTED.with(|cell| cell.borrow_mut().take()) {
							Some(sorted) => format!("{sorted} {keys}"),
							None => keys.to_owned(),
						})
						.children(rows)
				})
				// Slash reaches the filter from the list, as it reaches the
				// search from the tree.
				.on_key(move |key| {
					if key.key == "/" && !key.is_primary() {
						field.request();
						EventOutcome::Handled
					} else {
						EventOutcome::Unhandled
					}
				})
				.children(empty_list(
					model,
					panel,
					nothing,
					keys.is_empty(),
					blank,
					field,
				)),
		);

	// The details pane is there whether or not anything is picked, so the
	// list keeps its width and its place, and focus in the toolbar isn't
	// lost when a filter matches nothing.
	let (title, body) = match picked {
		Some(picked) => detail(&picked, focus),
		None => (
			Heading(2, "Nothing selected").class(style::TITLE),
			vec![Text("A row's details show here.").class(style::BODY_QUIET)],
		),
	};

	View()
		.class("flex-1 min-h-0 flex-row max-[800px]:flex-col")
		.child(list)
		.child(
			View()
				.role(Role::Complementary)
				.aria_label(format!("{name}: details"))
				.class(style::SIDE_PANE)
				.on_key(move |press| {
					if press.key == "Escape" {
						focus.request();
						EventOutcome::Handled
					} else {
						EventOutcome::Unhandled
					}
				})
				// The strip grows when the title wraps, and to the list
				// toolbar's height when that wraps, so their rules meet.
				.child(
					View()
						.class(style::STRIP.replace(
							"h-10",
							&match model.toolbar_height.filter(|height| *height > 40) {
								// Stacked under 800px, nothing sits beside it.
								// Beside a toolbar of two lines, the title
								// keeps to the first, with its controls.
								Some(height) => format!(
									"min-h-10 min-[800px]:min-h-[{height}px] py-[3px] min-[800px]:items-start"
								),
								None => "min-h-10 py-[3px]".to_owned(),
							},
						))
						.child({
							let shown = SHOWN.with(|cell| cell.borrow().clone());
							// Keyed by what it shows and whether Back sits
							// beside it, so a new selection or Back mounts it
							// afresh and it is measured again.
							let back = back_button(model).is_some();
							View()
								.key(format!(
									"title-{}-{}",
									shown.as_ref().map_or("", |(_, key)| key.as_str()),
									back
								))
								.class("min-h-8 flex-1 min-w-0 flex-row items-center gap-2")
								.on_layout(move |rect| {
									if let Some((panel, key)) = &shown {
										store::title_height(rect.height, *panel, key);
									}
								})
								.child(title)
								.child(said(model))
						})
						.children(back_button(model).map(|back| {
							// Level with the title's first line when it wraps.
							back.class("self-start mt-0.5")
						})),
				)
				// Enter on a row lands on the scroller itself, so arrows,
				// Page Down and End read the details to their last line.
				.child(
					ScrollView()
						.role(Role::Region)
						.aria_label(format!("{name} details"))
						.tab_index(-1)
						.focus_on(details)
						.on_layout(|rect| store::details_width(rect.width))
						.class("flex-1 p-4")
						.child(View().class("gap-6").children(body)),
				),
		)
}

/// A list's count, and beside it a live region that says the count only
/// when the person just narrowed the list by typing: calls and commits
/// arriving change the count without a word.
fn count_line(model: &Model, counted: String) -> [Element; 2] {
	// Words that match nothing are said as such, not as "0 of 3".
	let spoken = match model.list_search.get(&model.panel) {
		Some(words) if counted.starts_with("0 of ") => {
			format!("Nothing matches “{}”.", words.trim())
		}

		_ => counted.clone(),
	};

	[
		Text(counted).class(BODY).class("shrink-0"),
		Status(if model.count_due {
			spoken
		} else {
			String::new()
		})
		.class("absolute left-0 top-0 h-px w-px overflow-hidden text-[13px]"),
	]
}

/// What an empty list says in its own body: that the filter matched
/// nothing, with the way to clear it, or `blank`'s title and words.
fn empty_list(
	model: &Model,
	panel: Panel,
	nothing: bool,
	none: bool,
	blank: Option<(&str, &str)>,
	field: FocusRequest,
) -> Option<Element> {
	let what = panel.label().to_lowercase();

	if nothing {
		let words = model
			.list_search
			.get(&panel)
			.map(|words| words.trim().to_owned())
			.filter(|words| !words.is_empty());
		let status = model.filters.get(&panel);

		let title = match (status, words) {
			(Some(status), Some(words)) => format!("No {status} {what} match “{words}”."),
			(Some(status), None) => format!("No {status} {what}."),
			(None, Some(words)) => format!("No {what} match “{words}”."),
			(None, None) => format!("No {what} match."),
		};
		return Some(
			View()
				.class("items-start gap-2 px-4 py-4")
				.child(Text(title).class(BODY))
				.child(Button("Clear the filter").class(BUTTON).on_press(move || {
					store::search_list(panel, "");
					store::filter(panel, None);
					store::announce("Showing everything again.");
					// The button goes with the empty list, so focus goes
					// back to the filter field.
					field.request();
				})),
		);
	}

	let (title, words) = blank.filter(|_| none)?;
	Some(
		View()
			.class("gap-1 px-4 py-4")
			.child(Text(title.to_owned()).class(BODY))
			.child(Text(words.to_owned()).class(style::BODY_QUIET)),
	)
}

/// `element`, the selection, scrolled into view once each time the
/// selection moves by something other than scrolling to it.
fn revealed(serial: u64, mut element: Element) -> Element {
	if serial > 0 {
		element.props.reveal = Some(leptoskit::native::RevealRequest {
			serial,
			align: leptoskit::native::ScrollAlign::Nearest,
		});
	}

	element
}

/// A control's classes at 28px, for a 40px strip, so its focus ring clears
/// the strip's rules.
fn in_strip(class: &str) -> String {
	class.replace("min-h-8", "min-h-7")
}

/// Whether the shown item's status stamp opens its details rather than
/// sitting beside its name, because beside it the title wrapped.
fn stamp_below(model: &Model) -> bool {
	let shown = SHOWN.with(|cell| cell.borrow().clone());

	match (&model.stamp_below, shown) {
		(Some((panel, key, width)), Some((shown_panel, shown_key))) => {
			*panel == shown_panel && *key == shown_key && *width == model.details_width
		}
		_ => false,
	}
}

/// A stamp as the details' first line.
fn stamp_line(stamp: Element) -> Element {
	View().class("-mb-2 flex-row").child(stamp)
}

/// The pixels a class list's width sets: `w-36`, `w-[120px]`, `w-[4.5rem]`.
fn class_px(class: &str) -> Option<f32> {
	let width = class
		.split_whitespace()
		.find(|part| part.starts_with("w-"))?;
	let value = &width[2..];

	if let Some(inner) = value
		.strip_prefix('[')
		.and_then(|value| value.strip_suffix(']'))
	{
		if let Some(px) = inner.strip_suffix("px") {
			return px.parse().ok();
		}

		return inner
			.strip_suffix("rem")
			.and_then(|rem| rem.parse::<f32>().ok())
			.map(|rem| rem * 16.0);
	}
	value.parse::<f32>().ok().map(|steps| steps * 4.0)
}

/// How many 13px mono characters a list row's one flexible column holds
/// at the measured width: what the shown fixed columns, the row's gaps
/// and its padding leave, or on a phone the card's line. `None` before
/// the list is measured.
fn flex_chars(model: &Model, columns: &[(&str, String, u32)], flex: usize) -> Option<usize> {
	let width = model.list_width?;
	// On a phone a row is a card, and the column takes a line of its own.
	#[allow(
		clippy::cast_possible_truncation,
		clippy::cast_sign_loss,
		clippy::cast_precision_loss,
		reason = "a few hundred pixels"
	)]
	if width < 480 {
		return Some(
			((width.saturating_sub(32) as f32 / MONO_ADVANCE).floor() as usize).saturating_sub(1),
		);
	}

	let shown: Vec<(usize, &String)> = columns
		.iter()
		.enumerate()
		.filter(|(_, (_, _, need))| width >= *need)
		.map(|(index, (_, class, _))| (index, class))
		.collect();
	let fixed: f32 = shown
		.iter()
		.filter(|(index, _)| *index != flex)
		.map(|(_, class)| class_px(class).unwrap_or(0.0))
		.sum();
	#[allow(
		clippy::cast_possible_truncation,
		clippy::cast_sign_loss,
		clippy::cast_precision_loss,
		reason = "a few hundred pixels"
	)]
	let chars = {
		let gaps = 12.0 * shown.len().saturating_sub(1) as f32;
		let room = width as f32 - 32.0 - fixed - gaps;
		((room / MONO_ADVANCE).floor().max(0.0) as usize).saturating_sub(1)
	};

	Some(chars)
}

/// A list row's classes on a phone: its cells wrap, and the column that
/// says the most takes a line of its own.
const PHONE_ROW: &str = "max-[480px]:flex-wrap max-[480px]:gap-y-1 max-[480px]:py-1.5";

/// A list view's toolbar: what it holds, and its action. Its words give
/// way before its controls do, and nothing in it is cut at the strip's
/// edge.
fn toolbar(children: Vec<Element>) -> Element {
	View()
		.class(style::STRIP.replace("gap-2", "gap-3"))
		.class("min-w-0")
		.children(children)
}

/// A list's toolbar: what it holds, then a field at its end that narrows
/// the list to rows showing the words typed. On a phone the field takes a
/// line of its own rather than going away. Down arrow moves from the field
/// to the list.
fn list_toolbar(
	model: &Model,
	panel: Panel,
	head: Vec<Element>,
	any: bool,
	list: FocusRequest,
	field: FocusRequest,
) -> Element {
	let what = panel.label().to_lowercase();
	// Where the field moves to a line of its own: the commits strip also
	// holds the profiling toggle and the median.
	let wraps = if panel == Panel::Commits { 680 } else { 480 };
	let narrow = |class: &str| when_under(model, wraps, class);
	// What doesn't fit on one line wraps to the next, whole: a pill or a
	// button is never cut.
	View()
		.class(
			style::STRIP
				.replace("h-10", "min-h-10 flex-wrap py-1")
				.replace("gap-2", "gap-x-3 gap-y-1.5"),
		)
		.class("min-w-0")
		.on_layout(|rect| store::toolbar_height(rect.height))
		.children(head)
		.child(
			TextInput()
				.class(in_strip(FIELD))
				.focus_on(field)
				// It narrows before it wraps: it breaks lines at its
				// smallest width, then grows to its own. In a narrow list it
				// takes a line of its own under the pills.
				.class(match model.list_width.map(|width| width < wraps) {
					Some(true) => "basis-full grow min-w-28".to_owned(),
					Some(false) => "ml-auto basis-28 grow max-w-44 min-w-28 shrink-[4]".to_owned(),
					None => format!(
						"ml-auto basis-28 grow max-w-44 min-w-28 shrink-[4] {}",
						["ml-0", "basis-full", "max-w-none"].map(narrow).join(" ")
					),
				})
				.accessibility_label(format!("Filter {what}"))
				.aria_description(format!(
					"Down arrow moves to the list. Escape clears the filter, or goes back to the list. Shortcut: slash, or {}+F.",
					primary_key()
				))
				.placeholder(format!("Filter {what}"))
				.value(model.list_search.get(&panel).cloned().unwrap_or_default())
				.on_change(move |text| store::search_list(panel, text))
				.on_key(move |key| match key.key.as_str() {
					"Escape" if store::peek(|model| model.list_search.contains_key(&panel)) => {
						store::search_list(panel, "");
						EventOutcome::Handled
					}

					// With nothing to clear, Escape goes back to the list,
					// as it goes back to the row from the details.
					"Escape" if any => {
						list.request();
						EventOutcome::Handled
					}

					// Focus lands on the row the details show.
					"ArrowDown" if any => {
						list.request();
						EventOutcome::Handled
					}

					_ => EventOutcome::Unhandled,
				}),
		)
}

/// How a sorted column runs, in words: times newest or oldest first,
/// other numbers largest or smallest first, words A to Z or back.
pub fn sort_words(spoken: &str, numeric: bool, descending: bool) -> &'static str {
	let time = spoken.starts_with("start") || matches!(spoken, "updated" | "submitted");

	match (time, numeric, descending) {
		(true, _, true) => "newest first",
		(true, _, false) => "oldest first",
		(false, true, true) => "largest first",
		(false, true, false) => "smallest first",
		(false, false, false) => "A to Z",
		(false, false, true) => "Z to A",
	}
}

/// One column's name, read by sight only: the rows' names say everything
/// a column holds.
fn column(name: &str, width: &str) -> Element {
	Text(name.to_owned())
		.class(HINT)
		.class("truncate")
		.class(width)
		.aria_hidden(true)
}

/// A column's name that sorts the list by it, when `numeric` says how it
/// sorts: numbers largest first, words from A. Pressed again it reverses,
/// and a third time the list goes back to the order things happened. The
/// arrow says which way it is sorted.
fn head_cell(
	model: &Model,
	panel: Panel,
	index: usize,
	name: &str,
	width: &str,
	numeric: Option<bool>,
) -> Element {
	let Some(numeric) = numeric else {
		return column(name, width);
	};
	let sorted = model
		.sorts
		.get(&panel)
		.filter(|sort| sort.column == index)
		.copied();

	let spoken = match name {
		"#" => "number".to_owned(),
		"ms" => "duration".to_owned(),
		"Obs" => "observers".to_owned(),
		other => other.to_lowercase(),
	};

	let order = sorted.map(|sort| sort_words(&spoken, numeric, sort.descending));

	if let Some(order) = &order {
		SORTED.with(|cell| *cell.borrow_mut() = Some(format!("Sorted by {spoken}, {order}.")));
	}

	let end = width.contains("text-end");
	// The name holds the column's visible name, for speech input, and the
	// sort, since a description is often left unread.
	let mut label = if spoken == name.to_lowercase() {
		format!("Sort by {spoken}")
	} else {
		format!("Sort by {spoken} ({name})")
	};

	if let Some(order) = order {
		label.push_str(&format!(", sorted {order}"));
	}

	// The name says the sort, and the list's description repeats it, so
	// the button carries no description of its own.
	Pressable(label)
		.class(width.replace("text-end", ""))
		.class(
			"min-h-6 min-w-0 flex-row items-center gap-1 rounded cursor-pointer hover:bg-[var(--dt-hover)]",
		)
		.class(if end { "justify-end" } else { "" })
		.child(
			Text(name.to_owned())
				.class(if sorted.is_some() {
					"text-[13px] leading-snug text-[var(--dt-ink)]"
				} else {
					HINT
				})
				.class("truncate"),
		)
		.children(sorted.map(|sort| {
			line_icon(
				if sort.descending { DOWN } else { UP },
				"",
				"h-3 w-3 text-[var(--dt-ink)]",
			)
		}))
		.on_press({
			let spoken = spoken.clone();
			move || store::sort(panel, index, &spoken, numeric)
		})
}

/// What sits beside a list at each span of window widths on the full
/// page: from, until, and the pixels the sessions sidebar and the details
/// pane take. Below 800 the details stack under the list, which takes the
/// window's whole width. The sidebar comes in at 1440, where the list
/// still has the 680px its widest columns need, so a wider window never
/// hides a column.
const PAGE_SPANS: [(u32, u32, u32); 4] = [
	(0, 800, 0),
	(800, 1400, 416),
	(1400, 1440, 480),
	(1440, u32::MAX, 720),
];
/// [`PAGE_SPANS`] in the browser panel, which has no sessions sidebar.
const PANEL_SPANS: [(u32, u32, u32); 3] = [(0, 800, 0), (800, 1400, 416), (1400, u32::MAX, 480)];

/// `class` at every window width where the list beside the details pane is
/// narrower than `need` pixels, as media-query variants: the window's
/// width is all a breakpoint sees, and the list's width jumps where the
/// sidebar or the stacked details come and go.
fn when_under(model: &Model, need: u32, class: &str) -> String {
	when_between(model, 0, need, class)
}

/// `class` at every window width where the list is at least `low` and
/// under `high` pixels wide.
fn when_between(model: &Model, low: u32, high: u32, class: &str) -> String {
	if high <= low {
		return String::new();
	}

	// Once the list is laid out, its own width decides.
	if let Some(width) = model.list_width {
		return if (low..high).contains(&width) {
			class.to_owned()
		} else {
			String::new()
		};
	}
	let spans: &[(u32, u32, u32)] = if model.embed {
		&PANEL_SPANS
	} else {
		&PAGE_SPANS
	};

	spans
		.iter()
		.filter_map(|&(from, until, beside)| {
			let start = from.max(low.saturating_add(beside));
			let end = until.min(high.saturating_add(beside));
			(end > start).then(|| match (start, end) {
				(0, end) => format!("max-[{end}px]:{class}"),
				(start, u32::MAX) => format!("min-[{start}px]:{class}"),
				(start, end) => format!("min-[{start}px]:max-[{end}px]:{class}"),
			})
		})
		.collect::<Vec<_>>()
		.join(" ")
}

/// `class` wherever the list is narrower than `low` or at least `high`
/// pixels wide: hides what shows only between the two.
fn outside(model: &Model, low: u32, high: u32, class: &str) -> String {
	format!(
		"{} {}",
		when_under(model, low, class),
		when_between(model, high, u32::MAX, class)
	)
	.trim()
	.to_owned()
}

/// A list's column: its name, its width, and the list width it needs to
/// show, 0 for always.
type Column = (&'static str, &'static str, u32);

/// A column's classes: its width, hidden while the list is narrower than
/// it needs.
fn sized(model: &Model, column: Column) -> String {
	let (name, width, need) = column;
	sized_owned(model, name, width, need)
}

/// [`sized`] for a column whose classes were worked out at run time.
fn sized_owned(model: &Model, _name: &str, width: &str, need: u32) -> String {
	format!(
		"{} {}",
		as_card(model, width),
		when_under(model, need, "hidden")
	)
	.trim_end()
	.to_owned()
}

/// `class` with its card-row classes (`max-[480px]:…`) applied by the
/// list's own width once it is measured, so a list narrower than a phone
/// beside a details pane turns into cards as a phone's does. A card class
/// that applies replaces the base class setting the same property, since
/// two base classes would leave it to the stylesheet's order. Before the
/// list is measured, the window's width stands in.
fn as_card(model: &Model, class: &str) -> String {
	const CARD: &str = "max-[480px]:";
	let family = |token: &str| -> String {
		match token {
			"hidden" | "flex" | "block" => "display".to_owned(),
			_ => ["min-w-", "max-w-", "w-", "basis-", "gap-y-", "py-", "flex-"]
				.into_iter()
				.find(|prefix| token.starts_with(prefix))
				.map_or_else(
					|| token.to_owned(),
					|prefix| match token {
						"flex-row" | "flex-col" => "direction".to_owned(),
						"flex-wrap" => "wrap".to_owned(),
						_ => prefix.to_owned(),
					},
				),
		}
	};
	let tokens: Vec<&str> = class.split_whitespace().collect();

	match model.list_width.map(|width| width < 480) {
		None => tokens
			.iter()
			.map(|token| match token.strip_prefix(CARD) {
				Some(card) => when_under(model, 480, card),
				None => (*token).to_owned(),
			})
			.collect::<Vec<_>>()
			.join(" "),
		Some(false) => tokens
			.iter()
			.filter(|token| !token.starts_with(CARD))
			.copied()
			.collect::<Vec<_>>()
			.join(" "),
		Some(true) => {
			let cards: Vec<&str> = tokens
				.iter()
				.filter_map(|token| token.strip_prefix(CARD))
				.collect();
			let replaced: Vec<String> = cards.iter().map(|card| family(card)).collect();
			tokens
				.iter()
				.filter(|token| !token.starts_with(CARD) && !replaced.contains(&family(token)))
				.copied()
				.chain(cards)
				.collect::<Vec<_>>()
				.join(" ")
		}
	}
}

/// The row that holds a list's column names. On a phone, where rows wrap
/// into cards that say what they hold, it goes.
fn column_row(model: &Model, cells: Vec<Element>) -> Element {
	column_row_on_phone(cells).class(when_under(model, 480, "hidden"))
}

/// [`column_row`] that stays on a phone, for a list of bare numbers.
fn column_row_on_phone(cells: Vec<Element>) -> Element {
	View()
		.role(Role::Group)
		.aria_label("Sort")
		.class("min-h-7 min-w-0 shrink-0 flex-row items-center gap-3 overflow-hidden border-b bg-[var(--dt-surface)] px-4")
		.class(LINE)
		.children(cells)
}

fn route_view(model: &Model, live: &Live) -> Vec<Element> {
	let route = live.view.route.clone();
	let mut sections = vec![
		// The view's own heading, for those who move by headings; the
		// tab above names it on screen.
		Heading(2, "Route").class("absolute left-0 top-0 h-px w-px overflow-hidden text-[13px]"),
		section(
			"CURRENT ROUTE",
			vec![match &route {
				Some(route) => Text(route.clone()).class(style::DATA_TITLE),
				None => Text("This session hasn't reported a route.").class(HINT),
			}],
		),
	];

	if live.has(Capability::Navigation) {
		sections.push(section(
			"GO TO",
			vec![
				View()
					.class("flex-row flex-wrap items-center gap-2")
					.child(
						TextInput()
							.class(FIELD_MONO)
							.class("flex-1 min-w-48")
							.accessibility_label("Go to route")
							.placeholder("/settings")
							.value(
								model
									.drafts
									.route
									.clone()
									.or_else(|| route.clone())
									.unwrap_or_default(),
							)
							.on_change(store::edit_route)
							.on_submit(store::navigate),
					)
					.child(primary(
						Button("Navigate")
							.aria_description("Navigate the app to this route.")
							.on_press(store::navigate),
					)),
			],
		));
	} else {
		sections.push(Text("This session can't be navigated from here.").class(HINT));
	}

	// The route on the app's other platforms: when they disagree, one that
	// has wandered off is the first thing to rule out.
	let others: Vec<&Live> = model
		.sessions
		.values()
		.filter(|other| {
			other.info.id != live.info.id && other.info.hello.app == live.info.hello.app
		})
		.collect();

	if !others.is_empty() && route.is_some() && others.iter().all(|other| other.view.route == route)
	{
		let shared = route.clone().unwrap_or_default();
		sections.push(same_on(
			others
				.into_iter()
				.map(|other| {
					let id = other.info.id.clone();
					(other, move || switch_to(&id))
				})
				.collect(),
			Some((
				shared.clone(),
				Text(shared)
					.class(style::CODE_QUIET)
					.class("min-w-0 truncate"),
			)),
		));
	} else if !others.is_empty() {
		sections.push(section(
			"ON OTHER PLATFORMS",
			vec![
				View()
					.role(Role::List)
					.aria_label("Route on other platforms")
					.children(others.into_iter().map(|other| {
						let theirs = other.view.route.clone();
						let verdict = match &theirs {
							None => Verdict::Absent,
							Some(theirs) if Some(theirs) == route.as_ref() => Verdict::Same,
							Some(_) => Verdict::Differs,
						};
						let said = match (&theirs, verdict) {
							(None, _) => "no route yet".to_owned(),
							(Some(theirs), Verdict::Same) => format!("{theirs}, same as here"),
							(Some(theirs), _) => format!("{theirs}, differs from here"),
						};

						let id = other.info.id.clone();
						let detail = theirs
							.filter(|_| verdict == Verdict::Differs)
							.map(|theirs| {
								Text(theirs)
									.class(style::CODE_QUIET)
									.class("min-w-0 shrink")
							});
						compare_row(other, verdict, "no route yet", &said, detail, move || {
							switch_to(&id);
						})
					})),
			],
		));
	}

	// On paper, as every other view's content is: a card is for the one
	// object a view is about, and here the sections are equals.
	vec![View().class("max-w-2xl gap-6").children(sections)]
}

/// A view's items counted by status: the count, then a pill for each
/// status with its count inside, which shows only those items.
fn tally(
	model: &Model,
	panel: Panel,
	count: usize,
	kept: Option<usize>,
	words: (&str, &str),
	statuses: impl Iterator<Item = String>,
) -> Vec<Element> {
	let mut tally: Vec<(String, usize)> = Vec::new();

	for status in statuses {
		match tally.iter_mut().find(|(seen, _)| *seen == status) {
			Some((_, count)) => *count += 1,
			None => tally.push((status, 1)),
		}
	}

	// Failures first, then what is still running.
	tally.sort_by_key(|(status, _)| match tone_of(status) {
		Tone::Bad => 0,
		Tone::Warn => 1,
		Tone::Info => 2,
		Tone::Good => 3,
	});

	// Two kinds of failure or more share one pill that keeps them all, so
	// the tab's failure badge has a filter to match it; each row still says
	// which failure it had.
	let failures: Vec<usize> = tally
		.iter()
		.filter(|(status, _)| tone_of(status) == Tone::Bad)
		.map(|(_, count)| *count)
		.collect();

	if failures.len() > 1 {
		tally.retain(|(status, _)| tone_of(status) != Tone::Bad);
		tally.insert(0, (FAILED.to_owned(), failures.iter().sum()));
	}

	let filter = model.filters.get(&panel);
	let shown = filter.and_then(|filter| {
		tally
			.iter()
			.find(|(status, _)| status == filter)
			.map(|(_, count)| *count)
	});
	// Words typed narrow the count too, so it always says how many rows
	// show.
	let counted = match kept.or(shown) {
		Some(shown) => format!("{shown} of {}", plural(count, words.0, words.1)),
		None => plural(count, words.0, words.1),
	};

	// The count wraps with the pills, so a narrow toolbar never pushes the
	// page sideways. Where the toolbar is short of room, pills for rows that
	// are fine or still running give way whole, and the failures stay.
	vec![filter_pills(
		count_line(model, counted)
			.into_iter()
			.chain(tally.into_iter().map(|(status, count)| {
				let on = filter == Some(&status);
				let calm = matches!(tone_of(&status), Tone::Good | Tone::Info) && !on;
				filter_pill(panel, &status, count, words, on).class(if calm {
					when_under(model, 620, "hidden")
				} else {
					String::new()
				})
			}))
			.collect(),
	)]
}

/// The status a pill uses for every kind of failure at once.
const FAILED: &str = "failed";

/// Whether a toolbar filter on `status` keeps `item`.
fn keeps(item: &Item, status: &str) -> bool {
	item.status.as_deref() == Some(status) || (status == FAILED && item.tone == Some(Tone::Bad))
}

/// A toolbar's filter pills, in a row that scrolls sideways when the
/// toolbar is too narrow for them, so none is ever out of reach.
fn filter_pills(pills: Vec<Element>) -> Element {
	// Pills that don't fit wrap under each other, whole.
	View()
		.class("min-w-0 shrink flex-row flex-wrap items-center gap-x-2 gap-y-1.5")
		.children(pills)
}

/// A status pill that shows only the items in its status, or all of them
/// again.
fn filter_pill(panel: Panel, status: &str, count: usize, noun: (&str, &str), on: bool) -> Element {
	let tone = tone_of(status);
	let pick = status.to_owned();
	let text = format!("{count} {status}");
	// Its name starts with what it shows, then says what it counts.
	let name = format!("{text} {}", if count == 1 { noun.0 } else { noun.1 });
	let said = format!(
		"{count} {status} {}",
		if count == 1 { noun.0 } else { noun.1 }
	);
	let all = format!("Showing all {} again.", noun.1);

	Pressable(name)
		.aria_pressed(on)
		.aria_description(if on {
			"Showing only these. Press to show everything."
		} else {
			"Show only these."
		})
		.class("min-h-7 shrink-0 flex-row items-center gap-1 rounded-full cursor-pointer")
		.class(match (on, tone) {
			(true, _) => "border-[1.5px] border-[var(--dt-ink)] bg-[var(--dt-ink)] px-2",
			(false, Tone::Good) => {
				"border-[1.5px] border-[var(--dt-good)] px-2 hover:bg-[var(--dt-hover)]"
			}
			(false, Tone::Warn) => {
				"border-[1.5px] border-[var(--dt-warn)] px-2 hover:bg-[var(--dt-hover)]"
			}
			(false, Tone::Bad) => {
				"border-[1.5px] border-[var(--dt-bad)] px-2 hover:bg-[var(--dt-hover)]"
			}
			(false, Tone::Info) => {
				"border-[1.5px] border-[var(--dt-control-line)] px-2 hover:bg-[var(--dt-hover)]"
			}
		})
		.child(if on {
			icon_in(tone, "text-[var(--dt-paper)]")
		} else {
			icon(tone)
		})
		.child(
			Text(text)
				.class(MONO)
				.class("text-[12px] leading-none")
				.class(if on {
					"text-[var(--dt-paper)]"
				} else {
					state_text(tone)
				}),
		)
		// A pressed pill is inked in, like a pressed button, so its state
		// shows without its colour; one cross on it is the failure mark,
		// never a second.
		.on_press(move || {
			store::filter(panel, (!on).then_some(pick.as_str()));
			store::announce(if on {
				all.clone()
			} else {
				format!("Showing only the {said}.")
			});
		})
}

/// What a value view lists: the app's queries, mutations, forms or named
/// state. Each reports its own facts beside its value.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
	Query,
	Mutation,
	Form,
	State,
}

impl Kind {
	const fn panel(self) -> Panel {
		match self {
			Self::Query => Panel::Queries,
			Self::Mutation => Panel::Mutations,
			Self::Form => Panel::Forms,
			Self::State => Panel::State,
		}
	}

	const fn words(self) -> (&'static str, &'static str) {
		match self {
			Self::Query => ("query", "queries"),
			Self::Mutation => ("mutation", "mutations"),
			Self::Form => ("form", "forms"),
			Self::State => ("named value", "named values"),
		}
	}

	/// How each column sorts: `Some(true)` by number, `Some(false)` by
	/// words, `None` not at all.
	const fn sorts(self) -> &'static [Option<bool>] {
		match self {
			Self::Query => &[
				Some(false),
				Some(false),
				Some(false),
				None,
				Some(true),
				Some(true),
			],
			Self::Mutation => &[Some(false), Some(false), Some(false), Some(true)],
			Self::Form => &[Some(false), Some(false), Some(false), None],
			Self::State => &[Some(false), Some(false), None],
		}
	}

	/// The list's columns: their names, widths, and the list width each
	/// needs. The type gives way first, then the counts. On a phone the
	/// value takes a line of its own.
	const fn columns(self) -> &'static [Column] {
		match self {
			Self::Query => &[
				("Status", "w-36 shrink-0", 0),
				("Key", "w-32 min-w-28 shrink max-[480px]:basis-full", 0),
				("Type", "w-40 shrink-0", 1040),
				(
					"Data",
					"min-w-36 flex-1 max-[480px]:basis-full max-[480px]:min-w-0",
					0,
				),
				("Obs", "w-10 shrink-0 text-end pr-1", 640),
				("Updated", "w-20 shrink-0 text-end pr-1", 580),
			],
			Self::Mutation => &[
				("Status", "w-24 shrink-0", 0),
				("Name", "w-48 min-w-24 shrink max-[480px]:basis-full", 0),
				("Type", "min-w-0 flex-1", 560),
				("Submitted", "w-[4.5rem] shrink-0 text-end pr-1 ml-auto", 0),
			],
			Self::Form => &[
				("Status", "w-24 shrink-0", 0),
				("Name", "w-32 min-w-28 shrink max-[480px]:basis-full", 0),
				("Type", "w-40 shrink-0", 960),
				("Values", "min-w-32 flex-1 max-[480px]:basis-full", 0),
			],
			Self::State => &[
				("Name", "w-48 min-w-24 shrink max-[480px]:basis-full", 0),
				("Type", "w-40 shrink-0", 600),
				("Value", "min-w-32 flex-1 max-[480px]:basis-full", 0),
			],
		}
	}
}

impl Kind {
	/// Which column holds the value's key or name.
	const fn key_column(self) -> usize {
		match self {
			Self::State => 0,
			_ => 1,
		}
	}

	/// The list's columns with the key's as wide as the longest key it
	/// shows, within 7rem and 18rem, so a short key leaves the room to the
	/// value and a long one isn't cut first.
	fn fitted(
		self,
		values: &std::collections::BTreeMap<String, Value>,
	) -> Vec<(&'static str, String, u32)> {
		let longest = values
			.keys()
			.map(|key| key.chars().count())
			.max()
			.unwrap_or(0);
		#[allow(
			clippy::cast_possible_truncation,
			clippy::cast_sign_loss,
			clippy::cast_precision_loss,
			reason = "a few hundred pixels"
		)]
		let px = ((longest as f32 * MONO_ADVANCE) as u32 + 8).clamp(112, 288);
		self.columns()
			.iter()
			.enumerate()
			.map(|(index, (name, class, need))| {
				let class = if index == self.key_column() {
					let width = class.split_whitespace().next().unwrap_or_default();
					class.replacen(width, &format!("w-[{px}px]"), 1)
				} else {
					(*class).to_owned()
				};

				(*name, class, *need)
			})
			.collect()
	}
}

fn json_u64(value: &Value, key: &str) -> Option<u64> {
	value.json.get(key).and_then(serde_json::Value::as_u64)
}

fn json_str<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
	value.json.get(key).and_then(serde_json::Value::as_str)
}

fn json_bool(value: &Value, key: &str) -> Option<bool> {
	value.json.get(key).and_then(serde_json::Value::as_bool)
}

/// An epoch time the app reports, when it reports one.
fn epoch(value: &Value, key: &str) -> Option<u64> {
	json_u64(value, key).filter(|at| *at > 0)
}

/// When a query last changed: its data or its error, whichever came later,
/// so a query whose fetch just failed doesn't read as untouched.
fn query_updated(value: &Value) -> Option<u64> {
	epoch(value, "data_updated_at").max(epoch(value, "error_updated_at"))
}

/// The status word a value's row, pill and filter use.
fn value_status(kind: Kind, value: &Value) -> Option<String> {
	match kind {
		Kind::Query | Kind::Mutation => status_of(value).map(str::to_owned),

		Kind::Form if form_errors(value).is_empty() => Some("valid".to_owned()),
		Kind::Form => Some("invalid".to_owned()),
		Kind::State => None,
	}
}

/// A form's field errors: each field and what's wrong with it.
fn form_errors(value: &Value) -> Vec<(String, String)> {
	value
		.json
		.get("errors")
		.and_then(serde_json::Value::as_object)
		.map(|errors| {
			errors
				.iter()
				.map(|(field, why)| {
					let why = why.as_str().map_or_else(|| why.to_string(), str::to_owned);
					(field.clone(), why)
				})
				.collect()
		})
		.unwrap_or_default()
}

/// The JSON a value's well shows: a query's data, a form's values, named
/// state whole. A mutation reports only facts.
fn shown_json(kind: Kind, value: &Value) -> Option<&serde_json::Value> {
	match kind {
		Kind::Query => value.json.get("data").filter(|data| !data.is_null()),
		Kind::Form => value.json.get("values").or(Some(&value.json)),
		Kind::State => Some(&value.json),
		Kind::Mutation => None,
	}
}

/// A value's type without the wrapper its view already names:
/// `QueryState<Vec<Note>>` reads `Vec<Note>`, and
/// `MutationState<NewNote, Note>` reads `NewNote → Note`.
fn short_type(type_name: &str) -> String {
	for wrapper in ["QueryState<", "MutationState<", "FormState<", "Form<"] {
		if let Some(inner) = type_name
			.strip_prefix(wrapper)
			.and_then(|rest| rest.strip_suffix('>'))
		{
			return match top_level_comma(inner) {
				Some(at) => format!("{} → {}", inner[..at].trim(), inner[at + 1..].trim()),
				None => inner.to_owned(),
			};
		}
	}

	type_name.to_owned()
}

/// Where a list of generic arguments splits at its first top-level comma.
fn top_level_comma(text: &str) -> Option<usize> {
	let mut depth = 0_i32;

	for (at, character) in text.char_indices() {
		match character {
			'<' | '(' | '[' => depth += 1,
			'>' | ')' | ']' => depth -= 1,
			',' if depth == 0 => return Some(at),
			_ => {}
		}
	}

	None
}

/// An epoch time in milliseconds as the time of day where DevTools runs.
pub(crate) fn clock(model: &Model, epoch_ms: u64) -> String {
	let seconds =
		i64::try_from(epoch_ms / 1000).unwrap_or(0) + i64::from(model.utc_offset_minutes) * 60;
	let day = seconds.rem_euclid(86_400);
	format!("{:02}:{:02}:{:02}", day / 3600, day % 3600 / 60, day % 60)
}

/// A time in the session (milliseconds since it opened), with the time
/// of day it was, to the millisecond: one base for calls and commits, and
/// the clock the app's values use.
fn in_session(model: &Model, live: &Live, ms: u64) -> String {
	let at = live.info.connected_at_ms + ms;
	format!("{} · {}.{:03}", seconds(ms), clock(model, at), at % 1000)
}

/// A time of day an app's value reported, with how far into the session
/// it was, when it was during the session.
fn of_day(model: &Model, live: &Live, epoch_ms: u64) -> String {
	match epoch_ms.checked_sub(live.info.connected_at_ms) {
		Some(into) => format!("{} · {} in", clock(model, epoch_ms), seconds(into)),
		None => clock(model, epoch_ms),
	}
}

/// A value's JSON on one line, for its row.
fn preview(kind: Kind, value: &Value) -> String {
	if value.truncated {
		return "too large to show".to_owned();
	}

	match shown_json(kind, value) {
		Some(json) => summary(json),
		// A failed fetch says why, in the app's words, where it has them.
		None if kind == Kind::Query && status_of(value) == Some("error") => {
			// The status beside it already says it failed.
			json_str(value, "error").map_or_else(|| "no data".to_owned(), str::to_owned)
		}

		None if kind == Kind::Query => "no data yet".to_owned(),
		None => String::new(),
	}
}

/// A value's shape in a few words, as a row has room for: an array's
/// length and the keys its objects share, an object's plain values first,
/// a plain value as it is.
fn summary(json: &serde_json::Value) -> String {
	let plain = |value: &serde_json::Value| match value {
		serde_json::Value::Array(items) => format!("[{}]", items.len()),
		serde_json::Value::Object(_) => "{…}".to_owned(),
		other => other.to_string(),
	};

	match json {
		serde_json::Value::Array(items) => {
			let count = plural(items.len(), "item", "items");
			match items.first() {
				Some(serde_json::Value::Object(first)) => format!(
					"{count} · {{ {} }}",
					first.keys().cloned().collect::<Vec<_>>().join(", ")
				),
				Some(_) if items.len() <= 4 => format!(
					"[{}]",
					items.iter().map(plain).collect::<Vec<_>>().join(", ")
				),
				Some(_) => format!("{count} · [{}, …]", plain(&items[0])),
				None => "[]".to_owned(),
			}
		}
		serde_json::Value::Object(map) => {
			let mut fields: Vec<(&String, &serde_json::Value)> = map.iter().collect();
			fields.sort_by_key(|(_, value)| value.is_object() || value.is_array());
			format!(
				"{{ {} }}",
				fields
					.into_iter()
					.map(|(key, value)| format!("{key}: {}", plain(value)))
					.collect::<Vec<_>>()
					.join(", ")
			)
		}
		other => other.to_string(),
	}
}

/// One value on a list: its state, name, type, and what it holds.
fn value_item(
	model: &Model,
	kind: Kind,
	columns: &[(&'static str, String, u32)],
	name: &str,
	value: &Value,
	elsewhere: Option<String>,
) -> Item {
	let status = value_status(kind, value);
	let tone = status.as_deref().map(tone_of);
	let stale = kind == Kind::Query && json_bool(value, "stale") == Some(true);
	let fetching = json_str(value, "fetch_status").filter(|fetch| *fetch != "idle");
	let errors = form_errors(value).len();
	let short = short_type(&value.type_name);
	let width = |index: usize| {
		let (name, class, need) = &columns[index];
		sized_owned(model, name, class, *need)
	};
	let mut cells = Vec::new();

	if let Some(status) = &status {
		let tone = tone_of(status);
		let words = if kind == Kind::Form && errors > 0 {
			format!("{errors} invalid")
		} else {
			status.clone()
		};

		cells.push(
			View()
				.class(width(0))
				.class("flex-row items-center gap-2")
				.child(status_line(
					tone,
					Text(words)
						.class(MONO)
						.class(format!("text-[12px] {}", state_text(tone))),
				))
				.children(fetching.map(|fetch| Text(fetch).class(DATA_QUIET)))
				.children((stale && fetching.is_none()).then(|| Text("stale").class(DATA_QUIET))),
		);
	}

	let at = usize::from(status.is_some());
	// A card leads with the key, as every card leads with its name; the
	// status follows on the next line.
	// Where it differs on another platform, the tree's mark beside its
	// name, so the list says which values to compare.
	let key = View()
		.class(width(at))
		.class("flex-row items-center gap-1.5")
		.child(
			Text(name.to_owned())
				.class(DATA)
				.class("min-w-0 shrink truncate"),
		)
		.children(elsewhere.is_some().then(|| icon(Tone::Warn)));
	let said_elsewhere = elsewhere.clone();

	if model.list_width.is_some_and(|width| width < 480) {
		cells.insert(0, key);
	} else {
		cells.push(key);
	}

	cells.push(
		Text(short.clone())
			.class(DATA_QUIET)
			.class(width(at + 1))
			.class("truncate"),
	);

	match kind {
		Kind::Mutation => cells.push(
			Text(
				epoch(value, "submitted_at").map_or_else(|| "–".to_owned(), |at| clock(model, at)),
			)
			.class(DATA_QUIET)
			.class(width(at + 2)),
		),
		// Cut at a word to what the column holds, once measured.
		_ => cells.push(
			Text({
				let shown = preview(kind, value);
				match flex_chars(model, columns, at + 2) {
					Some(room) => shorten(&shown, room.max(8)),
					None => shown,
				}
			})
			.class(CODE_QUIET)
			.class(width(at + 2))
			.class("truncate"),
		),
	}

	if kind == Kind::Query {
		cells.push(
			Text(
				json_u64(value, "observers")
					.map_or_else(|| "–".to_owned(), |count| count.to_string()),
			)
			.class(DATA_QUIET)
			.class(width(4)),
		);
		cells.push(
			Text(query_updated(value).map_or_else(|| "–".to_owned(), |at| clock(model, at)))
				.class(DATA_QUIET)
				.class(width(5)),
		);
	}

	// Everything the row shows, so arrowing through the list says it.
	let shows = (kind != Kind::Mutation)
		.then(|| shorten(&preview(kind, value), 60))
		.filter(|shows| !shows.is_empty());
	let observers = (kind == Kind::Query)
		.then(|| json_u64(value, "observers"))
		.flatten()
		.map(|count| {
			plural(
				usize::try_from(count).unwrap_or(usize::MAX),
				"observer",
				"observers",
			)
		});

	let updated = match kind {
		Kind::Query => query_updated(value).map(|at| format!("updated {}", clock(model, at))),
		Kind::Mutation => {
			epoch(value, "submitted_at").map(|at| format!("submitted {}", clock(model, at)))
		}
		Kind::Form | Kind::State => None,
	};
	let said = if kind == Kind::Form && errors > 0 {
		Some(plural(errors, "invalid field", "invalid fields"))
	} else {
		status.clone()
	};

	let label = [
		Some(name.to_owned()),
		said,
		stale.then(|| "stale".to_owned()),
		fetching.map(str::to_owned),
		Some(short),
		shows,
		observers,
		updated,
		elsewhere.clone(),
	]
	.into_iter()
	.flatten()
	.collect::<Vec<_>>()
	.join(", ");

	let number = |key: &str| json_u64(value, key).map(Order::Number);

	let order = match kind {
		Kind::Query => vec![
			status.as_deref().and_then(Order::text),
			Order::text(name),
			Order::text(&value.type_name),
			None,
			number("observers"),
			query_updated(value).map(Order::Number),
		],
		Kind::Mutation => vec![
			status.as_deref().and_then(Order::text),
			Order::text(name),
			Order::text(&value.type_name),
			epoch(value, "submitted_at").map(Order::Number),
		],
		Kind::Form => vec![
			status.as_deref().and_then(Order::text),
			Order::text(name),
			Order::text(&value.type_name),
			None,
		],
		Kind::State => vec![Order::text(name), Order::text(&value.type_name), None],
	};

	Item {
		key: name.to_owned(),
		label,
		tone,
		status,
		cells,
		order,
		elsewhere: said_elsewhere,
	}
}

/// What a value reports about itself, as rows of facts.
fn value_facts(
	model: &Model,
	live: &Live,
	kind: Kind,
	value: &Value,
) -> Vec<(&'static str, String)> {
	let mut rows = vec![("Type", value.type_name.clone())];
	let failures = json_u64(value, "failure_count").filter(|count| *count > 0);

	match kind {
		Kind::Query => {
			let fresh = match json_bool(value, "stale") {
				Some(true) => "stale",
				Some(false) => "fresh",
				None => "–",
			};

			let invalidated = json_bool(value, "invalidated") == Some(true);
			rows.push((
				"Freshness",
				if invalidated {
					format!("{fresh}, invalidated")
				} else {
					fresh.to_owned()
				},
			));
			if let Some(fetch) = json_str(value, "fetch_status") {
				rows.push((
					"Fetching",
					match fetch {
						"idle" => "no".to_owned(),
						"fetching" => "now".to_owned(),
						"paused" => "paused: waiting for the network".to_owned(),
						other => other.to_owned(),
					},
				));
			}
			if let Some(observers) = json_u64(value, "observers") {
				rows.push(("Observers", observers.to_string()));
			}

			// A failure's callout already gives the count and when; the
			// facts then say how old the data it kept is.
			if status_of(value) == Some("error") {
				// Kept data says how old it is; with none, the DATA section
				// says so once.
				if let Some(at) = epoch(value, "data_updated_at") {
					rows.push(("Data from", of_day(model, live, at)));
				}
			} else {
				if let Some(at) = query_updated(value) {
					rows.push(("Updated", of_day(model, live, at)));
				}

				if let Some(failures) = failures {
					rows.push(("Failures", failures.to_string()));
				}
			}
		}
		Kind::Mutation => {
			if let Some(at) = epoch(value, "submitted_at") {
				rows.push(("Submitted", of_day(model, live, at)));
			}
			if json_bool(value, "paused") == Some(true) {
				rows.push(("Paused", "waiting for the network".to_owned()));
			}
			if let Some(failures) = failures {
				rows.push(("Failures", failures.to_string()));
			}
		}
		Kind::Form => {
			if let Some(touched) = value
				.json
				.get("touched")
				.and_then(serde_json::Value::as_array)
			{
				let fields: Vec<&str> = touched
					.iter()
					.filter_map(serde_json::Value::as_str)
					.collect();
				rows.push((
					"Touched",
					if fields.is_empty() {
						"nothing yet".to_owned()
					} else {
						fields.join(", ")
					},
				));
			}
			if let Some(submitted) = json_bool(value, "submitted") {
				rows.push((
					"Submitted",
					if submitted { "yes" } else { "not yet" }.to_owned(),
				));
			}
		}
		Kind::State => {}
	}

	if let Some(scope) = json_str(value, "scope") {
		rows.push(("Scope", scope.to_owned()));
	}

	rows
}

/// The same value in the app's other sessions: each one's state, as a
/// button that shows it there, so "does this fail everywhere?" takes one
/// look.
fn on_other_platforms(model: &Model, live: &Live, kind: Kind, name: &str) -> Option<Element> {
	let values_of = value_of;
	let here = values_of(live, kind, name).and_then(|value| compared(kind, value));
	let others: Vec<(&Live, Option<&Value>)> = model
		.sessions
		.values()
		.filter(|other| {
			other.info.id != live.info.id && other.info.hello.app == live.info.hello.app
		})
		.map(|other| (other, values_of(other, kind, name)))
		.filter(|(other, value)| value.is_some() || supports(other, kind.panel()))
		.collect();

	if others.is_empty() {
		return None;
	}

	// Where every other platform holds the same, one line says so, each
	// name still a way there.
	let all_same = others
		.iter()
		.all(|(_, value)| value.is_some_and(|value| compared(kind, value) == here));

	if all_same {
		return Some(same_on(
			others
				.into_iter()
				.map(|(other, _)| {
					let id = other.info.id.clone();
					(other, move || switch_to(&id))
				})
				.collect(),
			None,
		));
	}

	Some(section(
		"ON OTHER PLATFORMS",
		vec![
			View()
				.role(Role::List)
				.aria_label("On other platforms")
				.children(others.into_iter().map(|(other, value)| {
					// A status only where the value has one; a state value is
					// shown as it is, never in a state colour.
					let status = value.and_then(|value| value_status(kind, value));
					let verdict = match value {
						None => Verdict::Absent,
						Some(value) if compared(kind, value) == here => Verdict::Same,
						Some(_) => Verdict::Differs,
					};

					let tone = status.as_deref().map(tone_of);
					// A failed query says how, so two failures that differ
					// read differently.
					let words = match (value, &status) {
						(None, _) => String::new(),
						(Some(value), Some(status)) => (kind == Kind::Query
							&& tone == Some(Tone::Bad))
						.then(|| json_str(value, "error"))
						.flatten()
						.map_or_else(|| status.clone(), |error| format!("failed, {error}")),
						(Some(value), None) => preview(kind, value),
					};
					let said = match verdict {
						Verdict::Absent => "not there".to_owned(),
						Verdict::Same => "same as here".to_owned(),
						Verdict::Differs if words.is_empty() => "differs from here".to_owned(),
						Verdict::Differs => format!("{words}, differs from here"),
					};

					// Only a difference spends a second line: a value the
					// same as here is already shown above.
					let detail = (verdict == Verdict::Differs).then(|| match (tone, value) {
						(Some(tone), Some(value)) => status_words(
							tone,
							(kind == Kind::Query && tone == Tone::Bad)
								.then(|| json_str(value, "error"))
								.flatten()
								.map_or_else(|| status.clone().unwrap_or_default(), str::to_owned),
						),
						_ => Text(words.clone())
							.class(style::CODE_QUIET)
							.class("min-w-0 shrink"),
					});

					let id = other.info.id.clone();
					compare_row(other, verdict, "not there", &said, detail, move || {
						switch_to(&id);
					})
				})),
		],
	))
}

/// The value a session holds under `name`, on the list of `kind`.
fn value_of<'a>(other: &'a Live, kind: Kind, name: &str) -> Option<&'a Value> {
	match kind {
		Kind::Query => other.view.queries.get(name),
		Kind::Mutation => other.view.mutations.get(name),
		Kind::Form => other.view.forms.get(name),
		Kind::State => other.view.state.get(name),
	}
}

/// Where each value differs on the app's other platforms, in words
/// ("differs on Android · Pixel 9"), as ON OTHER PLATFORMS says it for the
/// shown one. A value missing there isn't marked, since a screen that
/// isn't open holds none, and neither is a mutation, whose runs differ by
/// nature.
fn value_differences<'a>(
	model: &'a Model,
	live: &'a Live,
	kind: Kind,
) -> impl Fn(&str, &Value) -> Option<String> + 'a {
	let others: Vec<&Live> = model
		.sessions
		.values()
		.filter(|other| {
			kind != Kind::Mutation
				&& other.info.id != live.info.id
				&& other.info.hello.app == live.info.hello.app
				&& !model.superseded(other)
		})
		.collect();
	move |name: &str, value: &Value| {
		let here = compared(kind, value);
		let differs: Vec<String> = others
			.iter()
			.filter(|other| {
				value_of(other, kind, name).is_some_and(|there| compared(kind, there) != here)
			})
			.map(|other| other.label())
			.collect();
		(!differs.is_empty()).then(|| format!("differs on {}", differs.join(", ")))
	}
}

/// How a value on another platform compares with the one here.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Verdict {
	Same,
	Differs,
	Absent,
}

/// One other platform's row under ON OTHER PLATFORMS: its name whole,
/// then how it compares and the way there, in a fixed cell so every
/// row's verdict lines up; under the name, what it holds where that
/// differs, wrapping rather than cut. `said` is what the row says, read
/// after the name, as the row shows it.
fn compare_row<F: Fn() + Send + Sync + 'static>(
	other: &Live,
	verdict: Verdict,
	absent: &str,
	said: &str,
	detail: Option<Element>,
	go: F,
) -> Element {
	let label = other.label();
	View().role(Role::ListItem).child(
		Pressable(format!("{label}, {said}. Show it there"))
			.class("-mx-2 gap-0.5 px-2 py-0.5 cursor-pointer hover:bg-[var(--dt-hover)]")
			.on_press(go)
			.child(
				View()
					.class("min-h-7 flex-row items-center gap-2")
					.child(platform_dot(other))
					.child(
						Text(label)
							.class("min-w-0 shrink truncate text-[15px] text-[var(--dt-ink)]")
							.class(LINK_RULE),
					)
					.child(View().class("flex-1"))
					.child(
						View()
							.class("shrink-0 flex-row items-center justify-end")
							.child(match verdict {
								Verdict::Same => Text("same").class(DATA_QUIET),
								Verdict::Differs => status_line(
									Tone::Warn,
									Text("differs")
										.class(MONO)
										.class(format!("text-[12px] {}", state_text(Tone::Warn))),
								),
								Verdict::Absent => Text(absent.to_owned()).class(DATA_QUIET),
							}),
					)
					.child(line_icon(
						ARROW,
						"",
						"h-3 w-3 shrink-0 text-[var(--dt-quiet)]",
					)),
			)
			.children(detail.map(|detail| {
				View()
					.class("min-w-0 flex-row flex-wrap items-center gap-x-2 pl-4")
					.child(detail)
			})),
	)
}

/// A status in its tone, its words whole: they wrap rather than cut.
fn status_words(tone: Tone, words: String) -> Element {
	View()
		.class("min-w-0 flex-row items-start gap-1.5")
		.child(
			View()
				.class("h-[18px] shrink-0 justify-center")
				.child(icon(tone)),
		)
		.child(Text(words).class(MONO).class(format!(
			"min-w-0 shrink text-[12px] leading-[18px] {}",
			state_text(tone)
		)))
}

/// ON OTHER PLATFORMS where every other platform agrees with this one:
/// one line names them, each name a way there, and the figure they share
/// sits under it (its words for the reader, then its look). A row per
/// platform is kept for when one differs, so a difference stands out.
fn same_on<F: Fn() + Send + Sync + 'static>(
	others: Vec<(&Live, F)>,
	shared: Option<(String, Element)>,
) -> Element {
	let count = others.len();

	let (words, figure) = match shared {
		Some((words, figure)) => (format!(", {words}"), Some(figure)),
		None => (String::new(), None),
	};

	section(
		"ON OTHER PLATFORMS",
		vec![
			View()
				.class("gap-1")
				.child(
					View()
						.role(Role::List)
						.aria_label("Same on other platforms")
						.class("flex-row flex-wrap items-center gap-x-1 gap-y-1")
						.child(Text("Same on").class(BODY).aria_hidden(true))
						.children(others.into_iter().enumerate().map(|(index, (other, go))| {
							View()
								.role(Role::ListItem)
								.class("flex-row items-center")
								.child(
									Pressable(format!(
										"{}, same as here{words}. Show it there",
										other.label()
									))
									.class(
										"min-h-7 flex-row items-center gap-1.5 rounded px-1 cursor-pointer hover:bg-[var(--dt-hover)]",
									)
									.on_press(go)
									.child(platform_dot(other))
									.child(
										Text(other.label())
											.class("text-[15px] text-[var(--dt-ink)]")
											.class(LINK_RULE),
									),
								)
								// The comma meets the name's rule; the link's
								// own padding would hold it off.
								.children((index + 1 < count).then(|| {
									Text(",").class(BODY).class("-ml-1").aria_hidden(true)
								}))
						})),
				)
				.children(figure.map(|figure| figure.aria_hidden(true))),
		],
	)
}

/// What two platforms' values are compared on: what they hold, not when
/// they got it. A query's data and whether and how it failed, a form's
/// values, a mutation's status, a state value whole.
fn compared(kind: Kind, value: &Value) -> Option<serde_json::Value> {
	match kind {
		Kind::Mutation => {
			status_of(value).map(|status| serde_json::Value::String(status.to_owned()))
		}
		Kind::Query => {
			let failed = status_of(value) == Some("error");
			Some(serde_json::json!({
				"failed": failed,
				"error": json_str(value, "error").filter(|_| failed),
				"data": shown_json(kind, value),
			}))
		}
		_ => shown_json(kind, value).cloned(),
	}
}

/// A value's details: its failure, its facts, its actions, then what it
/// holds.
#[allow(
	clippy::too_many_arguments,
	reason = "the details are drawn from all of these"
)]
fn value_detail(
	model: &Model,
	live: &Live,
	kind: Kind,
	name: &str,
	value: &Value,
	actions: Option<Element>,
	body: Option<Element>,
	list: FocusRequest,
) -> (Element, Vec<Element>) {
	let status = value_status(kind, value);
	let title = View()
		.class("flex-1 min-w-0 flex-row flex-wrap items-center gap-x-2 gap-y-1")
		.child(
			// The whole name, on one line beside its stamp, which gives
			// way first; only a name wider than the strip wraps, at its
			// seams. The list may cut it, its details never do.
			Heading(2, breakable(name))
				.class(style::PANE_TITLE)
				.class("min-w-0 max-w-full shrink-0")
				.accessibility_label(name.to_owned()),
		)
		.children(
			status
				.as_deref()
				.filter(|_| !stamp_below(model))
				.map(status_tag),
		);
	let mut sections: Vec<Element> = status
		.as_deref()
		.filter(|_| stamp_below(model))
		.map(|status| stamp_line(status_tag(status)))
		.into_iter()
		.collect();

	if status.as_deref() == Some("error") {
		let failures = json_u64(value, "failure_count").unwrap_or(1).max(1);
		let when = epoch(value, "error_updated_at").map(|at| clock(model, at));

		let detail = match &when {
			Some(when) if failures == 1 => format!("at {when}"),
			Some(when) => format!("{failures} failures, the last at {when}"),

			None if failures == 1 => String::new(),
			None => format!("{failures} failures"),
		};
		sections.push(match json_str(value, "error") {
			Some(error) => failure(
				error,
				(!detail.is_empty()).then(|| Text(detail).class(DATA_QUIET)),
			),
			None => callout(
				Tone::Bad,
				&match when {
					Some(when) if failures == 1 => format!("It failed at {when}."),
					Some(when) => format!("It failed {failures} times, the last at {when}."),
					None if failures == 1 => "It failed.".to_owned(),
					None => format!("It failed {failures} times."),
				},
			),
		});
	}

	sections.push(facts(&value_facts(model, live, kind, value)));
	sections.extend(actions);
	// What the pane is opened for comes next: the errors, then the value
	// itself; the comparisons and links follow it.
	let mut after = Vec::new();
	after.extend(on_other_platforms(model, live, kind, name));

	// The calls of the same name, which are most often what fetched it.
	if kind == Kind::Query {
		let calls: Vec<CallFacts<'_>> = live
			.view
			.calls
			.iter()
			.map(Moment::Call)
			.chain(live.view.rpc.iter().map(Moment::Rpc))
			.filter_map(|moment| call_facts(&moment))
			.filter(|call| call.name == name || call.name.ends_with(&format!(".{name}")))
			.collect();

		if !calls.is_empty() {
			after.push(section(
				"CALLS OF THE SAME NAME",
				calls
					.iter()
					.rev()
					.map(|call| call_link(call, &format!("at {}", seconds(call.started)), list))
					.collect(),
			));
		}
	}

	let errors = form_errors(value);

	if !errors.is_empty() {
		sections.push(section(
			"ERRORS",
			vec![
				View()
					.role(Role::List)
					.aria_label("Errors")
					.children(errors.into_iter().map(|(field, why)| {
						// The same warning the list's "invalid" carries; the
						// field's name in the quiet mono of a key, the message
						// in words, as the app wrote it. Read as one item.
						View()
							.role(Role::ListItem)
							.aria_label(format!("{field}: {why}"))
							.class("flex-row items-start gap-2")
							.child(
								View()
									.class("h-[22px] shrink-0 justify-center")
									.child(icon(Tone::Warn)),
							)
							.child(
								Text(field)
									.class(style::CODE_QUIET)
									.class("w-20 max-w-[45%] shrink-0 truncate leading-[22px]"),
							)
							.child(Text(why).class(BODY).class("min-w-0 flex-1 leading-[22px]"))
					})),
			],
		));
	}

	sections.extend(body);
	sections.extend(after);
	(title, sections)
}

/// The app's queries, mutations, forms or named state: a list beside the
/// picked one's details.
fn value_view(model: &Model, live: &Live, kind: Kind) -> Element {
	let (values, empty_title, hint) = match kind {
		Kind::Query => (
			&live.view.queries,
			"No queries yet",
			"Queries appear here as the app runs them.",
		),
		Kind::Mutation => (
			&live.view.mutations,
			"No mutations yet",
			"Mutations appear here when the app runs one.",
		),
		Kind::Form => (
			&live.view.forms,
			"No forms yet",
			"Track a form with devtools::track_form to see its values here.",
		),
		Kind::State => (
			&live.view.state,
			"No named state yet",
			"Name a signal with devtools::expose to see it here.",
		),
	};

	if !live.reports(kind.panel()) {
		return unsupported(
			model,
			live,
			kind.panel(),
			if kind == Kind::State {
				"named state"
			} else {
				kind.words().1
			},
		);
	}

	if values.is_empty() {
		return padded(vec![empty(empty_title, hint, None)]);
	}

	let editable = live.has(Capability::Editing);
	let panel = kind.panel();
	let fitted = kind.fitted(values);
	let elsewhere = value_differences(model, live, kind);
	let lines: Vec<Line> = values
		.iter()
		.map(|(name, value)| {
			Line::Item(value_item(
				model,
				kind,
				&fitted,
				name,
				value,
				elsewhere(name, value),
			))
		})
		.collect();
	let kept = kept_by_words(model, panel, &lines);

	let head = match kind {
		Kind::State => count_line(
			model,
			match kept {
				Some(kept) => format!(
					"{kept} of {}",
					plural(values.len(), "named value", "named values")
				),
				None => plural(values.len(), "named value", "named values"),
			},
		)
		.to_vec(),
		_ => tally(
			model,
			panel,
			values.len(),
			kept,
			kind.words(),
			values
				.values()
				.filter_map(|value| value_status(kind, value)),
		),
	};

	list_detail(
		model,
		panel,
		head,
		Some(column_row(
			model,
			fitted
				.iter()
				.enumerate()
				.map(|(index, (name, class, need))| {
					head_cell(
						model,
						panel,
						index,
						name,
						&sized_owned(model, name, class, *need),
						kind.sorts().get(index).copied().flatten(),
					)
				})
				.collect(),
		)),
		lines,
		None,
		|name, list| {
			let Some(value) = values.get(name) else {
				return (View(), Vec::new());
			};
			let focus = FocusRequest::new();
			let draft = match kind {
				Kind::Query => model.drafts.queries.get(name),
				Kind::State => model.drafts.state.get(name),
				Kind::Mutation | Kind::Form => None,
			};

			// A query whose scope has no codec says so in its value; its
			// data can't be decoded, so it isn't offered for editing.
			let read_only = json_str(value, "read_only");
			let can_edit = matches!(kind, Kind::Query | Kind::State)
				&& draft.is_none()
				&& editable && !value.truncated
				&& read_only.is_none();
			let edit = can_edit.then(|| {
				let json = serde_json::to_string_pretty(
					shown_json(kind, value).unwrap_or(&serde_json::Value::Null),
				)
				.unwrap_or_default();
				let key = name.to_owned();
				Button(if kind == Kind::Query {
					"Edit data"
				} else {
					"Edit"
				})
				.class(BUTTON)
				// The visible words come first in the name.
				.accessibility_label(if kind == Kind::Query {
					format!("Edit data of {name}")
				} else {
					format!("Edit {name}")
				})
				.focus_on(focus)
				.on_press(move || {
					match kind {
						Kind::Query => store::edit_query(&key, &json),
						_ => store::edit_state(&key, &json),
					}

					focus.request();
				})
			});
			let actions = match kind {
				Kind::Query => {
					let (refetch, invalidate) = (name.to_owned(), name.to_owned());
					Some(
						View()
							.class("flex-row flex-wrap gap-2")
							.child(
								Button("Refetch")
									.class(BUTTON)
									.accessibility_label(format!("Refetch {name}"))
									.on_press(move || store::refetch(&refetch)),
							)
							.child(
								Button("Invalidate")
									.class(BUTTON)
									.accessibility_label(format!("Invalidate {name}"))
									.on_press(move || store::invalidate(&invalidate)),
							)
							.children(edit),
					)
				}
				_ => edit.map(|edit| View().class("flex-row").child(edit)),
			};
			let title = match kind {
				Kind::Query => "DATA",
				Kind::Form => "VALUES",
				Kind::State | Kind::Mutation => "VALUE",
			};
			let body = match (kind, draft) {
				(Kind::Mutation, _) => None,
				(Kind::Query, Some(draft)) => Some(section(
					title,
					vec![json_editor(
						model,
						name,
						draft,
						focus,
						store::edit_query,
						store::save_query,
						store::cancel_query,
					)],
				)),
				(_, Some(draft)) => Some(section(
					title,
					vec![json_editor(
						model,
						name,
						draft,
						focus,
						store::edit_state,
						store::save_state,
						store::cancel_state,
					)],
				)),
				_ if value.truncated => {
					let bytes = value
						.json
						.get("bytes")
						.or_else(|| value.json.get("data").and_then(|data| data.get("bytes")))
						.and_then(serde_json::Value::as_u64);
					Some(section(
						title,
						vec![
							Text(match bytes {
								Some(bytes) => format!(
									"Too large to show ({}), so it can't be edited here.",
									self::bytes(bytes)
								),
								None => "Too large to show, so it can't be edited here.".to_owned(),
							})
							.class(HINT),
						],
					))
				}
				_ => Some(match shown_json(kind, value) {
					Some(json) => json_section(model, title, name, json),
					None => section(
						title,
						vec![
							Text(read_only.map_or_else(
								|| {
									if status_of(value) != Some("error") {
										return "No data yet.".to_owned();
									}
									match json_u64(value, "failure_count")
										.filter(|count| *count > 1)
									{
										Some(count) => {
											format!("No data yet: all {count} fetches failed.")
										}
										None => "No data yet: the fetch failed.".to_owned(),
									}
								},
								str::to_owned,
							))
							.class(HINT),
						],
					),
				}),
			};

			value_detail(model, live, kind, name, value, actions, body, list)
		},
	)
}

fn status_of(value: &Value) -> Option<&str> {
	value.json.get("status").and_then(serde_json::Value::as_str)
}

/// What the last action did, shown at the end of the pane's strip. The
/// main area's one live region ([`announcer`]) says it.
fn said(model: &Model) -> Element {
	Text(
		model
			.said
			.clone()
			.filter(|_| !model.quiet)
			.unwrap_or_default(),
	)
	.class(HINT)
	.class("min-w-0 shrink truncate text-end")
}

/// Back to where the person was before the last link they followed, at
/// the end of a details strip, while there is somewhere to go back to.
fn back_button(model: &Model) -> Option<Element> {
	let place = model.back.last()?;
	// It names what would change: the view or element, the session (by its
	// platform's dot and name), or both.
	let here = model.place();
	let other = here
		.as_ref()
		.is_some_and(|here| here.session != place.session)
		.then(|| model.sessions.get(&place.session))
		.flatten();
	let same_view = here.as_ref().is_some_and(|here| here.short == place.short);

	let words = match other {
		Some(other) if same_view => platform_name(other.info.hello.platform).to_owned(),
		Some(other) => format!(
			"{} · {}",
			shorten(&place.short, 12),
			platform_name(other.info.hello.platform)
		),
		None => shorten(&place.short, 16),
	};

	Some(
		Pressable(format!("Back to {}", place.name))
			.class(in_strip(BUTTON_QUIET))
			.class("min-w-7 shrink-0 gap-1.5 px-1.5 max-[480px]:px-0")
			.aria_description(format!(
				"Shortcut: {}+Left arrow.",
				if on_a_mac() { "Option" } else { "Alt" }
			))
			.child(line_icon(LEFT, "", "h-4 w-4"))
			// Another session's dot, on a phone too.
			.children(other.map(platform_dot))
			// Where it goes, in words, where there is room; on a phone the
			// arrow (and dot) alone, with the same name.
			.child(Text(words).class("text-[13px] text-[var(--dt-ink)] max-[480px]:hidden"))
			.on_press(|| {
				go_back();
			}),
	)
}

/// Whether focus is in a text field or a picker, where arrow keys with
/// Alt move the caret. Outside the browser, rows answer the key instead.
fn in_a_field() -> bool {
	#[cfg(feature = "web")]
	{
		web_sys::window()
			.and_then(|window| window.document())
			.and_then(|document| document.active_element())
			.is_none_or(|element| {
				matches!(element.tag_name().as_str(), "INPUT" | "TEXTAREA" | "SELECT")
					|| element.has_attribute("contenteditable")
			})
	}
	#[cfg(not(feature = "web"))]
	{
		true
	}
}

/// Puts focus on the shown list's or tree's selected row.
pub fn focus_shown_row() {
	if let Some(row) = ROW.with(std::cell::Cell::get) {
		row.request();
	}
}

/// Goes back to where the last link was followed from, and puts focus on
/// its selected row. Returns whether there was somewhere to go.
fn go_back() -> bool {
	let went = store::back();

	if went && let Some(row) = ROW.with(std::cell::Cell::get) {
		row.request();
	}

	went
}

/// The one live region that says what each action did, always in the main
/// area so every announcement is heard, and out of sight: the panes show
/// the same words where they happened.
fn announcer(model: &Model) -> Element {
	Status(model.said.clone().unwrap_or_default())
		.class("absolute left-0 top-0 h-px w-px overflow-hidden text-[13px]")
}

/// A callout: an opaque square fill inside four hairline edges, an icon
/// and the words.
fn callout(tone: Tone, words: &str) -> Element {
	callout_frame(tone).child(Text(words.to_owned()).class(BODY).class("min-w-0 flex-1"))
}

/// A failure the app reported: the state word, then its own message in
/// the mono face.
fn failure(message: &str, detail: Option<Element>) -> Element {
	callout_frame(Tone::Bad)
		.child(
			Text("Failed")
				.class(CODE)
				.class("shrink-0 leading-[22px]")
				.class(state_text(Tone::Bad)),
		)
		.child(
			View()
				.class("min-w-0 flex-1")
				.child(Text(message.to_owned()).class(DATA).class("leading-[22px]"))
				.children(detail),
		)
}

/// A callout's square fill, its four hairline edges in the tone's colour,
/// and its icon, centred on the first line of what follows.
fn callout_frame(tone: Tone) -> Element {
	View()
		.class("flex-row items-start gap-2 border px-3 py-2")
		.class(match tone {
			Tone::Bad => "border-[var(--dt-bad)] bg-[var(--dt-bad-wash)]",
			Tone::Warn => "border-[var(--dt-warn)] bg-[var(--dt-warn-wash)]",
			Tone::Good => "border-[var(--dt-good)] bg-[var(--dt-good-wash)]",
			Tone::Info => "border-[var(--dt-surface-line)] bg-[var(--dt-surface)]",
		})
		.child(
			View()
				.class("h-[22px] shrink-0 justify-center")
				.child(icon(tone)),
		)
}

// Calls and commits.

/// What the calls list knows about one call or rpc attempt.
struct CallFacts<'a> {
	key: String,
	name: String,
	kind: &'static str,
	status: String,
	started: u64,
	running: Option<u64>,
	finished: Option<u64>,
	taken: Option<u64>,
	late: Option<u64>,
	sent: Option<u64>,
	back: Option<u64>,
	attempt: Option<(&'a str, u32)>,
	error: Option<&'a str>,
}

impl CallFacts<'_> {
	/// The call's status in words: a failure's own words where it has
	/// them, which say more than "error". Every place a call appears
	/// names it with these.
	fn said(&self) -> String {
		match self.error.filter(|_| tone_of(&self.status) == Tone::Bad) {
			Some(error) => error.to_owned(),
			None => self.status.clone(),
		}
	}
}

fn call_facts<'a>(moment: &Moment<'a>) -> Option<CallFacts<'a>> {
	match moment {
		Moment::Call(call) => Some(CallFacts {
			key: format!("call-{}", call.id),
			name: format!("{}.{}", call.plugin, call.method),
			kind: "plugin call",
			status: match call.status {
				CallStatus::Pending => "pending",
				CallStatus::Ok => "ok",
				CallStatus::Error => "error",
				CallStatus::Cancelled => "cancelled",
			}
			.to_owned(),
			started: call.started_ms,
			running: call.running_ms,
			finished: call.finished_ms,
			taken: call.taken_ms,
			late: call.completed_late_ms,
			sent: call.request_bytes,
			back: call.response_bytes,
			attempt: None,
			error: call.error.as_deref(),
		}),

		Moment::Rpc(attempt) => Some(CallFacts {
			key: format!("rpc-{}", attempt.id),
			name: attempt.function.clone(),
			kind: "server function",
			// A failed attempt says how it failed: the error class is the
			// status word.
			status: match (&attempt.error, attempt.finished_ms) {
				(Some(error), _) => error.clone(),
				(None, Some(_)) => "ok".to_owned(),
				(None, None) => "pending".to_owned(),
			},

			started: attempt.started_ms,
			running: None,
			finished: attempt.finished_ms,
			taken: None,
			late: None,
			sent: None,
			back: None,
			attempt: Some((attempt.error.as_deref().unwrap_or(""), attempt.attempt)),
			error: None,
		}),
		Moment::Commit(_) | Moment::Reload(_) => None,
	}
}

fn calls_view(model: &Model, live: &Live) -> Element {
	if !live.reports(Panel::Calls) {
		return unsupported(model, live, Panel::Calls, "plugin or server calls");
	}

	let moments = model.calls();
	let calls: Vec<CallFacts<'_>> = moments.iter().filter_map(call_facts).collect();
	// Clear's button and the empty list's way back hand focus to each other,
	// since each goes when it is pressed.
	let (clear_focus, restore_focus) = (FocusRequest::new(), FocusRequest::new());
	let hidden = (live.view.calls.len() + live.view.rpc.len()).saturating_sub(calls.len());

	let cleared = model.cleared(Panel::Calls).is_some() && hidden > 0;

	if moments.is_empty() && !cleared {
		return padded(vec![empty(
			"No calls yet",
			"Plugin calls and server functions appear here as the app makes them.",
			None,
		)]);
	}

	// One time axis for every bar, from the first start to the last time
	// anything in the session is known to have happened, so a call still
	// running reaches it.
	let start = calls.iter().map(|call| call.started).min().unwrap_or(0);
	let end = calls
		.iter()
		.flat_map(|call| [Some(call.started), call.running, call.finished, call.taken])
		.flatten()
		.chain(live.view.commits.iter().map(|commit| commit.at_ms))
		.chain(live.reloads.iter().copied())
		.max()
		.unwrap_or(start)
		.max(start + 1);
	let span = end - start;
	let percent = |ms: u64| (ms.saturating_sub(start) * 100 / span).min(100);
	// No rows, no axis: a cleared list draws no ticks over nothing.
	let marks = if calls.is_empty() {
		Vec::new()
	} else {
		ticks(start, end)
	};

	let sizes = sized(model, CALL_COLUMNS[5]);
	let mut started_column = sized(model, CALL_COLUMNS[0]);
	// The name column is as wide as the longest name it shows, within its
	// bounds, so the room a short name doesn't need goes to the bars.
	let longest = calls
		.iter()
		.map(|call| {
			call.name.chars().count()
				+ match call.attempt {
					Some((_, attempt)) if attempt > 1 => 11,
					_ => 0,
				}
		})
		.max()
		.unwrap_or(0);
	// A failed call's status cell gives its own words, as a server
	// function's gives its error class, so the column is as wide as the
	// longest word it shows: 12px mono after a 12px icon.
	let widest = calls
		.iter()
		.map(|call| call.said().chars().count())
		.max()
		.unwrap_or(0);
	#[allow(
		clippy::cast_possible_truncation,
		clippy::cast_sign_loss,
		clippy::cast_precision_loss,
		reason = "a few hundred pixels"
	)]
	let status_px = ((widest as f32 * 7.2) as u32 + 18 + 4).clamp(96, 192);
	// The status is never cut: in a narrow list the waterfall gives way
	// first, below.
	let status_column = as_card(
		model,
		&CALL_COLUMNS[2]
			.1
			.replace("w-24", &format!("w-[{status_px}px]")),
	);
	#[allow(
		clippy::cast_possible_truncation,
		clippy::cast_sign_loss,
		clippy::cast_precision_loss,
		reason = "a few hundred pixels"
	)]
	let name_px = ((longest as f32 * MONO_ADVANCE) as u32 + 8).clamp(176, 288);
	let mut call_column =
		sized(model, CALL_COLUMNS[1]).replace("max-w-[18rem]", &format!("max-w-[{name_px}px]"));
	// The timeline's width, from the list's: what the other columns, their
	// gaps and the row's padding leave.
	let timeline_px = model.list_width.map(|width| {
		let mut used = 32 + name_px + status_px + 56 + 3 * 12;
		if width >= CALL_COLUMNS[0].2 {
			used += 80 + 12;
		}
		if width >= CALL_COLUMNS[5].2 {
			used += 2 * (64 + 12);
		}

		width.saturating_sub(used)
	});
	// The axis's labels; where none fits, no tick lines either, since a
	// line nobody can read the time of is only noise.
	let labels = if calls.is_empty() {
		Vec::new()
	} else {
		axis_labels(start, &marks, timeline_px)
	};

	// Only a labelled time gets a line: one nobody can read the time of
	// would read as the column's edge. A label only a wide list shows
	// takes its line with it.
	let marks: Vec<Tick> = marks
		.into_iter()
		.filter_map(|tick| {
			labels
				.iter()
				.find(|(at, _, _)| *at == tick.at)
				.map(|(_, _, wide)| Tick {
					wide: *wide,
					..tick
				})
		})
		.collect();
	let wide_only = when_under(model, 800, "hidden");
	// The timeline shows where it has room to read: 112px, beside names
	// and statuses as wide as these. Without it, the name takes the room,
	// so every row still ends at the list's edge.
	let timeline_column = match timeline_px {
		Some(px) if px < 112 + 12 => {
			call_column = call_column.replace(&format!("max-w-[{name_px}px]"), "max-w-none");
			// The room it frees goes to the start first, so a list too
			// narrow for the bars still says when each call ran.
			if px >= 80 + 12
				&& model
					.list_width
					.is_some_and(|width| width >= 480 && width < CALL_COLUMNS[0].2)
			{
				started_column = CALL_COLUMNS[0].1.to_owned();
			}
			"hidden".to_owned()
		}

		_ => sized(model, CALL_COLUMNS[4]),
	};

	let lines: Vec<Line> = moments
		.iter()
		.rev()
		.filter_map(|moment| match moment {
			Moment::Reload(at) => Some(Line::Marker(Box::new(reload_row(*at)))),
			_ => call_facts(moment).map(|call| {
				let tone = tone_of(&call.status);
				let took = call.finished.map(|end| end.saturating_sub(call.started));
				let ran_from = call.running.unwrap_or(call.started);
				let until = call.finished.unwrap_or(end);
				let name = match call.attempt {
					Some((_, attempt)) if attempt > 1 => {
						format!("{} (attempt {attempt})", call.name)
					}

					_ => call.name.clone(),
				};

				// A failure says so, in its own words, as the cross does.
				let said = if tone == Tone::Bad {
					format!("failed: {}", call.said())
				} else {
					call.said()
				};

				let label = format!(
					"{name}, {}, {said}, started at {}{}",
					call.kind,
					seconds(call.started),
					took.map_or_else(
						|| format!(
							", running for at least {}\u{a0}ms",
							end.saturating_sub(call.started)
						),
						|took| format!(", took {took}\u{a0}ms")
					)
				);
				Line::Item(Item {
					key: call.key.clone(),
					elsewhere: None,
					label,
					tone: Some(tone),
					status: Some(call.status.clone()),
					order: vec![
						Some(Order::Number(call.started)),
						Order::text(&call.name),
						Order::text(&call.status),
						Some(Order::Number(
							took.unwrap_or_else(|| end.saturating_sub(call.started)),
						)),
						None,
						call.sent.map(Order::Number),
						call.back.map(Order::Number),
					],
					cells: vec![
						Text(secs(call.started))
							.class(CODE_QUIET)
							.class(started_column.clone())
							.class("tabular-nums"),
						// The name gives way before its attempt number.
						View()
							.class(call_column.clone())
							.class("flex-row items-center gap-1.5")
							.child(
								Text(call.name.clone())
									.class(DATA)
									.class("min-w-0 shrink truncate"),
							)
							.children(call.attempt.filter(|(_, attempt)| *attempt > 1).map(
								|(_, attempt)| {
									Text(format!("attempt {attempt}"))
										.class(DATA_QUIET)
										.class("shrink-0")
								},
							)),
						View()
							.class(status_column.clone())
							.class("flex-row items-center")
							.child(
								status_line(
									tone,
									Text(call.said()).class(MONO).class(format!(
										"min-w-0 shrink truncate text-[12px] {}",
										state_text(tone)
									)),
								)
								.class("min-w-0 shrink"),
							),
						// On a phone, where the column names are hidden, the
						// number carries its unit.
						View()
							.class(as_card(
								model,
								"w-14 shrink-0 flex-row justify-end pr-1 max-[480px]:w-auto max-[480px]:pr-0",
							))
							.child(
								Text(took.map_or_else(
									|| format!("≥{}", end.saturating_sub(call.started)),
									|took| took.to_string(),
								))
								.class(if took.is_some() { DATA } else { CODE_QUIET })
								.class("tabular-nums"),
							)
							.child(
								Text("\u{a0}ms")
									.class(DATA_QUIET)
									.class(as_card(model, "hidden max-[480px]:flex")),
							),
						timeline(
							percent(call.started),
							percent(ran_from),
							percent(until),
							tone,
							call.finished.is_none(),
							&marks,
							&wide_only,
						)
						.class(timeline_column.clone()),
						Text(call.sent.map_or_else(|| "–".to_owned(), bytes))
							.class(DATA_QUIET)
							.class(sizes.clone()),
						Text(call.back.map_or_else(|| "–".to_owned(), bytes))
							.class(DATA_QUIET)
							.class(sizes.clone()),
					],
				})
			}),
		})
		.collect();

	let mut head = tally(
		model,
		Panel::Calls,
		calls.len(),
		kept_by_words(model, Panel::Calls, &lines),
		("call", "calls"),
		calls
			.iter()
			.map(|call| call.status.clone())
			.filter(|status| tone_of(status) != Tone::Good),
	);
	head.extend(clear_buttons(
		Panel::Calls,
		calls.len(),
		hidden,
		end + 1,
		("call", "calls"),
		(clear_focus, restore_focus),
	));

	list_detail(
		model,
		Panel::Calls,
		head,
		Some(column_row(
			model,
			vec![
				head_cell(
					model,
					Panel::Calls,
					0,
					"Start (s)",
					&started_column,
					Some(true),
				),
				head_cell(model, Panel::Calls, 1, "Call", &call_column, Some(false)),
				head_cell(
					model,
					Panel::Calls,
					2,
					"Status",
					&status_column,
					Some(false),
				),
				head_cell(
					model,
					Panel::Calls,
					3,
					"ms",
					"w-14 shrink-0 text-end pr-1",
					Some(true),
				),
				// The axis the bars share, marked at round times.
				View()
					.class(timeline_column.clone())
					.class("relative self-stretch border-l border-[var(--dt-line)]")
					.aria_hidden(true)
					// The ticks run up through the header too, so each label
					// sits against its own line.
					.children(marks.iter().map(|tick| axis_tick(tick, &wide_only)))
					.children(labels.into_iter().map(|(at, label, wide)| {
						let place = if at == 0 {
							"left-0 pl-1".to_owned()
						} else {
							format!("right-[{}%] pr-1 text-end", 100 - at)
						};

						Text(label)
							.class(MONO)
							.class(format!(
								"absolute top-0 bottom-0 {place} text-[12px] leading-7 text-[var(--dt-quiet)] tabular-nums"
							))
							.class(if wide {
								when_under(model, 800, "hidden")
							} else {
								String::new()
							})
					})),
				head_cell(model, Panel::Calls, 5, "Sent", &sizes, Some(true)),
				head_cell(model, Panel::Calls, 6, "Back", &sizes, Some(true)),
			],
		)),
		lines,
		(cleared && calls.is_empty()).then_some((
			"No calls since you cleared",
			"Calls the app makes from now on appear here.",
		)),
		|key, list| {
			let Some(call) = calls.iter().find(|call| call.key == key) else {
				return (View(), Vec::new());
			};
			call_detail(model, live, call, &calls, list)
		},
	)
}

/// A time list's Clear, which hides everything so far, and the way back
/// to what it hid, side by side in the strip. Both stay mounted, hidden
/// when they have nothing to do, so new rows arriving never take focus
/// from them; each hands focus to the other when it hides itself.
fn clear_buttons(
	panel: Panel,
	shown: usize,
	hidden: usize,
	until: u64,
	(one, many): (&str, &str),
	(clear, show): (FocusRequest, FocusRequest),
) -> [Element; 2] {
	let what = panel.label().to_lowercase();
	let cleared = format!(
		"Cleared {}. New ones appear here.",
		plural(shown, one, many)
	);
	[
		Button("Clear")
			.class(in_strip(BUTTON))
			.class(if shown > 0 { "shrink-0" } else { "hidden" })
			.aria_label(format!("Clear {what}"))
			.aria_description(format!("Hides the {what} so far. New ones still show."))
			.focus_on(clear)
			.on_press(move || {
				store::clear(panel, until, cleared.clone());
				show.request();
			}),
		// Framed like Clear, whose place it takes: one action, either way.
		Button(format!("Show {hidden} cleared"))
			.class(in_strip(BUTTON))
			.class(if hidden > 0 { "shrink-0" } else { "hidden" })
			.aria_label(format!(
				"Show {hidden} cleared {}",
				if hidden == 1 { one } else { many }
			))
			.focus_on(show)
			.on_press(move || {
				store::restore(panel, format!("Showing all the {what} again."));
				clear.request();
			}),
	]
}

/// The calls list's columns. The name keeps its share before the timeline
/// does, since a name tells calls apart and a bar doesn't, up to a width
/// past which more name only pushes the bars away. The sizes give way
/// first, then the start, then the timeline; on a phone the name takes a
/// line of its own.
const CALL_COLUMNS: [Column; 6] = [
	("Start (s)", "w-20 shrink-0 text-end pr-1", 704),
	(
		"Call",
		"min-w-44 flex-3 max-w-[18rem] max-[480px]:basis-full max-[480px]:max-w-none",
		0,
	),
	// A card gives the status the room its word takes, and space before
	// the time beside it.
	(
		"Status",
		"w-24 shrink-0 max-[480px]:w-auto max-[480px]:pr-3",
		0,
	),
	("ms", "w-14 shrink-0 text-end pr-1", 0),
	// The narrowest name, the status and the duration with their gaps and
	// the row's padding take 396px; the timeline needs 128 more to read.
	("", "min-w-32 flex-2", 536),
	("Sent", "w-16 shrink-0 text-end pr-1", 1000),
];

/// A bar on the calls' shared time axis: blank until the call started, a
/// quiet stretch while it waited for the host, then its run in its tone. A
/// call still running runs to the axis's end with an open end, and is
/// never thinner than 3%.
fn timeline(
	start: u64,
	ran: u64,
	end: u64,
	tone: Tone,
	open: bool,
	ticks: &[Tick],
	wide_only: &str,
) -> Element {
	let waited = ran.saturating_sub(start);

	let run = end.saturating_sub(ran).max(if open { 3 } else { 1 });
	let start = start.min(100 - run.min(100));
	View()
		// The column's own edge marks the axis's start, so every bar
		// starts inside it.
		.class("relative self-stretch flex-row items-center border-l border-[var(--dt-line)]")
		.aria_hidden(true)
		// The axis's ticks run through every row, so bars line up by eye.
		.children(ticks.iter().map(|tick| axis_tick(tick, wide_only)))
		.child(View().class(format!("h-0 shrink-0 w-[{start}%]")))
		.children((waited > 0).then(|| bar(waited, "border-[var(--dt-bar-wait)]")))
		.child(
			bar(
				run,
				match tone {
					Tone::Bad => "border-[var(--dt-bad)]",
					Tone::Warn => "border-[var(--dt-warn)]",
					Tone::Info => "border-[var(--dt-bar-wait)]",
					Tone::Good => "border-[var(--dt-bar-good)]",
				},
			)
			.class(if open {
				"rounded-l-full"
			} else {
				"rounded-full"
			}),
		)
}

/// A bar `width` percent of its track wide, 6px tall. It is drawn as a
/// border rather than a fill, so forced colours repaint it in the system's
/// text colour instead of dropping it.
fn bar(width: u64, colour: &str) -> Element {
	View()
		.class(format!("relative h-0 shrink-0 w-[{width}%] border-y-[3px]"))
		.class(colour)
}

/// One mark on a time axis: where it sits, in percent, its time, and
/// whether only a wide list labels it.
struct Tick {
	at: u64,
	label: String,
	wide: bool,
}

/// A tick's line through a row or the axis: a hairline border, so forced
/// colours keep it. `wide_only` hides one only a wide list labels.
fn axis_tick(tick: &Tick, wide_only: &str) -> Element {
	View()
		.class(format!(
			"absolute top-0 bottom-0 left-[{}%] w-0 border-l border-[var(--dt-line)]",
			tick.at
		))
		.class(if tick.wide { wide_only } else { "" })
}

/// Round times between `start` and `end` to mark an axis with: at most
/// four, a step of 1, 2 or 5 times a power of ten milliseconds apart.
fn ticks(start: u64, end: u64) -> Vec<Tick> {
	let span = end.saturating_sub(start).max(1);
	let step = [1, 2, 5]
		.into_iter()
		.flat_map(|base| (0..7).map(move |power| base * 10_u64.pow(power)))
		.filter(|step| span / step <= 4)
		.min()
		.unwrap_or(span);
	let first = start.div_ceil(step) * step;

	(0..)
		.map(|index| first + index * step)
		.take_while(|at| *at < end)
		.filter(|at| *at > start)
		.map(|at| Tick {
			at: (at - start) * 100 / span,
			label: tick_label(at),
			wide: false,
		})
		.collect()
}

/// The time axis's labels, each with whether it needs a wide list. Each
/// one ends at its tick, the way every label on the axis reads, so none is
/// cut at the column's edge or reads as the next tick's. With the
/// column's `width` known, a tick is labelled where its label fits before
/// it and clear of the last, and the axis's start where it has room.
/// Before the list is measured, labels about 40px wide need two fifths of
/// the narrowest column between them, and a list 800px wide gives the
/// column room for one every 28%; with no tick labelled, the start is.
fn axis_labels(start: u64, ticks: &[Tick], width: Option<u32>) -> Vec<(u64, String, bool)> {
	let Some(width) = width else {
		let spaced = |labels: &[(u64, String, bool)], at: u64, gap: u64| {
			labels.iter().all(|(other, _, _)| other.abs_diff(at) >= gap)
		};
		let mut labels: Vec<(u64, String, bool)> = Vec::new();

		for tick in ticks {
			if tick.at >= 32 && spaced(&labels, tick.at, 40) {
				labels.push((tick.at, tick.label.clone(), false));
			}
		}

		for tick in ticks {
			if tick.at >= 32 && spaced(&labels, tick.at, 28) {
				labels.push((tick.at, tick.label.clone(), true));
			}
		}

		labels.sort_by_key(|(at, _, _)| *at);

		if labels.is_empty() {
			labels.push((0, tick_label(start), false));
		}

		return labels;
	};

	// With the column's width known, in pixels: a label ends at its tick,
	// so it needs its own width before the tick, and a gap after the label
	// before it. 12px mono is about 7.2px a character.
	#[allow(clippy::cast_precision_loss, reason = "a label of a few characters")]
	let wide = |label: &str| label.chars().count() as f32 * 7.2 + 4.0;
	#[allow(
		clippy::cast_precision_loss,
		reason = "a percentage and a column width"
	)]
	let x = |at: u64| at as f32 * width as f32 / 100.0;
	// A label never crosses another tick's line, labelled or not.
	let crosses = |from: f32, to: f32, own: u64| {
		ticks
			.iter()
			.any(|tick| tick.at != own && (from - 4.0..to).contains(&x(tick.at)))
	};
	let mut labels: Vec<(u64, String, bool)> = Vec::new();
	let mut last_end = 0.0_f32;

	for tick in ticks {
		let starts = x(tick.at) - wide(&tick.label);

		if starts >= 4.0 && starts - last_end >= 12.0 && !crosses(starts, x(tick.at), tick.at) {
			labels.push((tick.at, tick.label.clone(), false));
			last_end = x(tick.at);
		}
	}

	// The axis's start, at its left edge, only where it clears both the
	// first tick's line and the first label, which reaches left of its own
	// tick, by 12px, so the two never run together.
	let first = tick_label(start);
	let line = ticks.first().map_or(f32::MAX, |tick| x(tick.at));
	let label = labels
		.first()
		.map_or(f32::MAX, |(at, text, _)| x(*at) - wide(text));
	let room = line.min(label);

	if room - wide(&first) >= 12.0 {
		labels.insert(0, (0, first, false));
	}

	labels
}

/// A tick's time in seconds, without trailing zeros: 1.5 s, 2 s.
fn tick_label(ms: u64) -> String {
	let text = format!("{}.{:03}", ms / 1000, ms % 1000);
	let text = text.trim_end_matches('0').trim_end_matches('.');
	format!("{text}\u{a0}s")
}

/// A call's name as its row shows it, with its attempt past the first.
fn call_name(call: &CallFacts<'_>) -> (String, Option<String>) {
	match call.attempt {
		Some((_, attempt)) if attempt > 1 => {
			(call.name.clone(), Some(format!("attempt {attempt}")))
		}

		_ => (call.name.clone(), None),
	}
}

/// A row that opens another view's item there, selected and focused as if
/// picked by hand: its mark, its name (underlined, as every jump is) and
/// a quiet note after it, what it says, when, and an arrow. In a narrow
/// pane what it says and when go under the name.
#[allow(
	clippy::too_many_arguments,
	reason = "a link row is drawn from all of these"
)]
fn jump(
	panel: Panel,
	key: String,
	at: u64,
	(tone, (name, note), said): (Tone, (String, Option<String>), String),
	when: &str,
	list: FocusRequest,
) -> Element {
	let place = panel.label();
	let words = format!("Showing {name} in {place}.");
	let mut label = name.clone();

	if let Some(note) = &note {
		label.push_str(&format!(" {note}"));
	}

	label.push_str(&format!(", {said}"));

	if !when.is_empty() {
		label.push_str(&format!(", {when}"));
	}

	// The name stays whole. A short status sits beside it; a longer one
	// takes the line under the name, whole, so nothing it says is cut.
	let inline = said.chars().count() <= 16;
	// "Commit #6" sets its word in the text face and its number in mono,
	// as the commit's own title does.
	let shown_name = match name.strip_prefix("Commit ") {
		Some(number) => View()
			.class("shrink-0 flex-row items-center gap-1")
			.class(LINK_RULE)
			.child(Text("Commit").class("text-[15px] text-[var(--dt-ink)]"))
			.child(Text(number.to_owned()).class(DATA)),
		None => View().class("min-w-0 max-w-full shrink-0 flex-row").child(
			Text(name)
				.class(DATA)
				.class(LINK_RULE)
				.class("min-w-0 shrink truncate"),
		),
	};

	let status = |class: &str| {
		Text(said.clone())
			.class(MONO)
			.class(format!("text-[12px] {class} {}", state_text(tone)))
	};
	Pressable(format!("{label}. Show it in {place}"))
		.class("-mx-2 gap-0.5 px-2 py-0.5 hover:bg-[var(--dt-hover)] cursor-pointer")
		.on_press(move || {
			store::follow(|| store::go_to(panel, &key, at, words.clone()));
			list.request();
		})
		.child(
			View()
				.class("min-h-7 flex-row flex-wrap items-center gap-x-2")
				.child(icon(tone))
				.child(shown_name)
				.children(note.map(|note| Text(note).class(DATA_QUIET).class("shrink-0")))
				// Whole or on the next line, never cut; on a phone always
				// on the next.
				.children(inline.then(|| status("shrink-0 max-[480px]:hidden")))
				.child(View().class("flex-1"))
				.child(
					View()
						.class("shrink-0 flex-row items-center gap-2")
						.children(
							(!when.is_empty()).then(|| Text(when.to_owned()).class(DATA_QUIET)),
						)
						.child(line_icon(ARROW, "", "h-3 w-3 text-[var(--dt-quiet)]")),
				),
		)
		.child(
			View()
				.class("pl-[18px]")
				.class(if inline {
					"hidden max-[480px]:flex"
				} else {
					""
				})
				.child(status("min-w-0 shrink leading-[18px]")),
		)
}

/// The latest call of the same name on each other session of the app:
/// its status and time, and whether its status is the one here. Following
/// a row shows that session's calls with it selected.
fn call_on_other_platforms(
	model: &Model,
	live: &Live,
	call: &CallFacts<'_>,
	list: FocusRequest,
) -> Option<Element> {
	// A session's calls of this name, oldest first.
	fn named<'a>(session: &'a Live, name: &str) -> Vec<CallFacts<'a>> {
		let mut calls: Vec<CallFacts<'a>> = session
			.view
			.calls
			.iter()
			.map(Moment::Call)
			.chain(session.view.rpc.iter().map(Moment::Rpc))
			.filter_map(|moment| call_facts(&moment))
			.filter(|facts| facts.name == name)
			.collect();
		calls.sort_by_key(|facts| facts.started);
		calls
	}
	// The same occurrence is compared on each platform: the second
	// http.fetch here with the second there, since an app makes the same
	// calls in the same order; past the end of theirs, the nearest in time.
	let here = named(live, &call.name);
	let nth = here
		.iter()
		.position(|facts| facts.key == call.key)
		.unwrap_or(0);
	let others: Vec<(&Live, Option<CallFacts<'_>>)> = model
		.sessions
		.values()
		.filter(|other| {
			other.info.id != live.info.id
				&& other.info.hello.app == live.info.hello.app
				&& other.reports(Panel::Calls)
		})
		.map(|other| {
			let mut theirs = named(other, &call.name);
			let matched = if nth < theirs.len() {
				Some(theirs.swap_remove(nth))
			} else {
				theirs
					.into_iter()
					.min_by_key(|facts| facts.started.abs_diff(call.started))
			};

			(other, matched)
		})
		.collect();

	if others.is_empty() {
		return None;
	}

	let took_here = call.finished.map(|end| end.saturating_sub(call.started));
	// A status of its own differs, and so does a time twice as long and
	// 50 ms more either way.
	let slower = |one: u64, other: u64| one >= 2 * other && one >= other + 50;

	let verdict_of = |latest: &Option<CallFacts<'_>>| match latest {
		None => Verdict::Absent,

		Some(facts) if facts.said() != call.said() => Verdict::Differs,
		Some(facts) => {
			let theirs = facts.finished.map(|end| end.saturating_sub(facts.started));
			match (theirs, took_here) {
				(Some(theirs), Some(here)) if slower(theirs, here) || slower(here, theirs) => {
					Verdict::Differs
				}

				_ => Verdict::Same,
			}
		}
	};

	let occurrence = (here.len() > 1).then(|| {
		format!(
			"Each session's {} of its {} {} calls.",
			ordinal(nth + 1),
			here.len(),
			call.name
		)
	});
	// Where every platform agrees, one line names them and the status and
	// time they share.
	if others
		.iter()
		.all(|(_, latest)| verdict_of(latest) == Verdict::Same)
	{
		let tone = tone_of(&call.status);
		let took = took_here.map(|ms| format!("{ms}\u{a0}ms"));
		let words = format!(
			"{}{}{}",
			call.said(),
			took.as_ref()
				.map_or_else(String::new, |took| format!(", {took}")),
			occurrence
				.as_ref()
				.map_or_else(String::new, |occurrence| format!(". {occurrence}"))
		);
		let figure = View()
			.class("gap-1")
			.child(
				View()
					.class("min-h-6 flex-row flex-wrap items-center gap-x-2")
					.child(status_line(
						tone,
						Text(call.said())
							.class(MONO)
							.class(format!("text-[12px] {}", state_text(tone))),
					))
					.children(took.map(|took| Text(took).class(DATA_QUIET))),
			)
			.children(occurrence.map(|occurrence| Text(occurrence).class(HINT)));

		let name = call.name.clone();
		return Some(same_on(
			others
				.into_iter()
				.map(|(other, latest)| {
					let id = other.info.id.clone();
					let target = latest.map(|facts| (facts.key.clone(), facts.started));
					let words = format!("Showing {name} on {}.", other.label());
					(other, move || {
						store::follow(|| {
							store::switch(&id);
							if let Some((key, at)) = &target {
								store::go_to(Panel::Calls, key, *at, words.clone());
							}
						});
						list.request();
					})
				})
				.collect(),
			Some((words, figure)),
		));
	}
	let note = occurrence.map(|occurrence| Text(occurrence).class(HINT));
	Some(section(
		"ON OTHER PLATFORMS",
		vec![
			View().class("gap-1").children(note).child(
				View()
					.role(Role::List)
					.aria_label("On other platforms")
					.children(others.into_iter().map(|(other, latest)| {
						let id = other.info.id.clone();
						let label = other.label();
						let took = latest.as_ref().and_then(|facts| {
							facts
								.finished
								.map(|end| format!("{}\u{a0}ms", end.saturating_sub(facts.started)))
						});
						let verdict = verdict_of(&latest);
						let said = match (&latest, &took, verdict) {
							(None, _, _) => "not called".to_owned(),
							(Some(facts), Some(took), Verdict::Same) => {
								format!("{}, {took}, same as here", facts.said())
							}
							(Some(facts), Some(took), _) => {
								format!("{}, {took}, differs from here", facts.said())
							}
							(Some(facts), None, Verdict::Same) => {
								format!("{}, same as here", facts.said())
							}
							(Some(facts), None, _) => {
								format!("{}, differs from here", facts.said())
							}
						};

						let target = latest
							.as_ref()
							.map(|facts| (facts.key.clone(), facts.started));
						let words = format!("Showing {} on {label}.", call.name);
						// A difference shows what differs, its status and its
						// time, under the name; a call the same as here is
						// already described above.
						let detail =
							latest
								.as_ref()
								.filter(|_| verdict == Verdict::Differs)
								.map(|facts| {
									View()
										.class("min-w-0 flex-row flex-wrap items-start gap-x-2")
										.child(status_words(tone_of(&facts.status), facts.said()))
										.children(took.clone().map(|took| {
											Text(took)
												.class(DATA_QUIET)
												.class("shrink-0 leading-[18px]")
										}))
								});
						compare_row(other, verdict, "not called", &said, detail, move || {
							store::follow(|| {
								store::switch(&id);
								if let Some((key, at)) = &target {
									store::go_to(Panel::Calls, key, *at, words.clone());
								}
							});
							list.request();
						})
					})),
			),
		],
	))
}

/// A row that opens `call` on the calls list.
fn call_link(call: &CallFacts<'_>, when: &str, list: FocusRequest) -> Element {
	jump(
		Panel::Calls,
		call.key.clone(),
		call.started,
		(tone_of(&call.status), call_name(call), call.said()),
		when,
		list,
	)
}

/// A call's details: what it is, its phases, its sizes, and for a server
/// function, its other attempts.
fn call_detail(
	model: &Model,
	live: &Live,
	call: &CallFacts<'_>,
	calls: &[CallFacts<'_>],
	list: FocusRequest,
) -> (Element, Vec<Element>) {
	let tone = tone_of(&call.status);
	let attempt = call.attempt.map(|(_, number)| number);
	let title = View()
		.class("flex-1 min-w-0 flex-row flex-wrap items-center gap-x-2 gap-y-1")
		.child(
			Heading(2, breakable(&call.name))
				.class(style::PANE_TITLE)
				.class("min-w-0 max-w-full shrink-0")
				.accessibility_label(call.name.clone()),
		)
		.children(attempt.filter(|number| *number > 1).map(|number| {
			Text(format!("attempt {number}"))
				.class(DATA_QUIET)
				.class("shrink-0")
		}))
		.children((!stamp_below(model)).then(|| tag(&call.status, call.said())));
	let stamp = stamp_below(model).then(|| stamp_line(tag(&call.status, call.said())));
	let ran_from = call.running.unwrap_or(call.started);
	let waited = call
		.running
		.map(|running| running.saturating_sub(call.started));
	let ran = call
		.finished
		.map(|finished| finished.saturating_sub(ran_from));
	let read = call
		.finished
		.zip(call.taken)
		.map(|(finished, taken)| taken.saturating_sub(finished));

	// The same total the list shows: from start to the host's answer. The
	// app's read of the answer comes after, on its own line.
	let total = call.finished.map(|end| end.saturating_sub(call.started));
	let mut what = vec![("Kind", call.kind.to_owned())];

	if let Some(number) = attempt {
		what.push(("Attempt", number.to_string()));
	}

	let mut phases = vec![("Started", in_session(model, live, call.started))];

	// Ran is only worth a line when something else shares the time.
	let split = waited.is_some_and(|ms| ms > 0) || read.is_some_and(|ms| ms > 0);

	if let Some(waited) = waited.filter(|ms| *ms > 0) {
		phases.push(("Queued", format!("{waited}\u{a0}ms waiting for the host")));
	}

	if split || ran.is_none() {
		phases.push((
			"Ran",
			ran.map_or_else(
				|| "still running".to_owned(),
				|ran| format!("{ran}\u{a0}ms"),
			),
		));
	}

	if let Some(total) = total {
		phases.push(("Total", format!("{total}\u{a0}ms")));
	}

	if let Some(read) = read.filter(|ms| *ms > 0) {
		phases.push(("Read", format!("{read}\u{a0}ms after the answer")));
	}

	if call.sent.is_some() || call.back.is_some() {
		phases.push(("Sent", call.sent.map_or_else(|| "–".to_owned(), bytes)));
		phases.push(("Received", call.back.map_or_else(|| "–".to_owned(), bytes)));
	}

	let mut body = Vec::new();
	// The app's own message, unless it only repeats the status word the
	// title's tag already shows.
	let message = call
		.attempt
		.map(|(error, _)| error)
		.filter(|error| !error.is_empty())
		.or(call.error)
		// Not when it only repeats the stamp; a long one, which the stamp
		// may cut, is given whole.
		.filter(|error| {
			*error != call.status && (*error != call.said() || error.chars().count() > 24)
		});

	if let Some(error) = message {
		body.push(failure(error, None));
	} else if tone == Tone::Bad && call.attempt.is_some() {
		body.push(failure(
			&call.status,
			// DevTools' own words, in its own face, under the app's.
			Some(
				Text("The server function's error class. Its message stays on the server.")
					.class(HINT),
			),
		));
	} else if tone == Tone::Bad && call.error.is_none() {
		body.push(callout(Tone::Bad, "The call answered with an error."));
	}

	body.push(facts(&what));

	if let Some(late) = call.late {
		body.push(callout(
			Tone::Warn,
			&format!(
				"The host answered {} after the call was cancelled; the answer was dropped.",
				seconds(late.saturating_sub(call.finished.unwrap_or(late)))
			),
		));
	}

	// Its phases as one bar, in proportion: queued in a light ink,
	// the run in ink, the app's read in quiet, with a legend. A call that
	// spent nearly all its time running gets no bar: it would be one ink
	// stroke saying what Total already says.
	let span = total.unwrap_or(0) + read.unwrap_or(0);
	let phase_bar =
		(split && span > 0 && ran.is_some_and(|ran| ran * 100 / span < 97)).then(|| {
			let share = |ms: u64| ms * 100 / span;
			let parts = [
				(waited, "border-[var(--dt-bar-wait)]", "queued"),
				(ran, "border-[var(--dt-ink)]", "ran"),
				(read, "border-[var(--dt-quiet)]", "read"),
			];
			View()
				.class("gap-2")
				.child(
					View()
						.class(
							"h-1.5 flex-row items-center gap-px overflow-hidden rounded-full bg-[var(--dt-track)]",
						)
						.aria_hidden(true)
						.children(parts.iter().filter_map(|(ms, colour, _)| {
							ms.filter(|ms| share(*ms) > 0)
								.map(|ms| bar(share(ms), colour))
						})),
				)
				.child(
					View()
						.class("flex-row flex-wrap items-center gap-x-3 gap-y-1")
						.aria_hidden(true)
						.children(parts.iter().filter_map(|(ms, colour, word)| {
							ms.filter(|ms| share(*ms) > 0).map(|_| legend(colour, word))
						})),
				)
		});

	body.push(section(
		"TIMING",
		phase_bar
			.into_iter()
			.chain(std::iter::once(facts(&phases)))
			.collect(),
	));

	// The same call on the app's other platforms: plugin calls differ by
	// platform more than anything else the app does.
	body.extend(call_on_other_platforms(model, live, call, list));

	// A query of the same name is most often what the call was for.
	if let Some(query) = live.view.queries.get(&call.name) {
		let status = status_of(query).unwrap_or("idle").to_owned();
		let when =
			query_updated(query).map_or_else(|| "no data yet".to_owned(), |at| clock(model, at));
		body.push(section(
			"QUERY OF THE SAME NAME",
			vec![jump(
				Panel::Queries,
				call.name.clone(),
				0,
				(tone_of(&status), (call.name.clone(), None), status),
				&when,
				list,
			)],
		));
	}

	// The renders that followed its answer: what the answer most often
	// started.
	if let Some(answered) = call.finished {
		let after: Vec<Element> = live
			.view
			.commits
			.iter()
			.filter(|commit| commit.at_ms >= answered && commit.at_ms - answered <= 100)
			.map(|commit| {
				jump(
					Panel::Commits,
					format!("commit-{}", commit.seq),
					commit.at_ms,
					(
						Tone::Info,
						(format!("Commit #{}", commit.seq), None),
						plural(commit.mutations, "mutation", "mutations"),
					),
					&format!("{}\u{a0}ms after", commit.at_ms - answered),
					list,
				)
			})
			.collect();

		if !after.is_empty() {
			body.push(section("RENDERS AFTER IT", after));
		}
	}

	if call.attempt.is_some() {
		let attempts: Vec<&CallFacts<'_>> = calls
			.iter()
			.filter(|other| other.attempt.is_some() && other.name == call.name)
			.collect();

		if attempts.len() > 1 {
			body.push(section(
				"ATTEMPTS",
				attempts
					.into_iter()
					.map(|attempt| {
						let number = attempt.attempt.map_or(1, |(_, number)| number);
						let tone = tone_of(&attempt.status);
						let words = match attempt.attempt {
							Some((error, _)) if !error.is_empty() => error.to_owned(),
							_ => attempt.status.clone(),
						};

						View()
							.class("min-h-7 flex-row items-center gap-3")
							.child(Text(format!("#{number}")).class(DATA).class("w-8"))
							.child(
								Text(seconds(attempt.started))
									.class(DATA_QUIET)
									.class("w-20 text-end"),
							)
							.child(status_line(
								tone,
								Text(words)
									.class(MONO)
									.class(format!("text-[12px] {}", state_text(tone))),
							))
					})
					.collect(),
			));
		}
	}

	if let Some(stamp) = stamp {
		body.insert(0, stamp);
	}

	(title, body)
}

fn commits_view(model: &Model, live: &Live) -> Element {
	if !live.reports(Panel::Commits) {
		return unsupported(model, live, Panel::Commits, "commits");
	}

	let mut head = Vec::new();

	if live.has(Capability::Profiling) {
		let on = live.profiling;
		let label = live.label();
		let toggle = Button(if on {
			"Stop profiling"
		} else {
			"Start profiling"
		})
		// Its words say whether it is on, so it isn't also a pressed
		// toggle: a screen reader would hear "Stop profiling, pressed".
		.on_press(move || {
			if !store::profile(!on) {
				return;
			}
			store::announce(if on {
				"Stopped profiling.".to_owned()
			} else {
				format!("Profiling {label}: each commit's layout and apply are timed.")
			});
		});

		// On or off, the button keeps its frame, so pressing it doesn't
		// rebuild it and focus stays on it.
		head.push(
			View()
				.class(style::PRIMARY_FRAME_STRIP)
				.child(
					View()
						.class(style::PRIMARY_BLOCK)
						.class(if on { "hidden" } else { "flex" })
						.aria_hidden(true),
				)
				.child(toggle.class(if on {
					PROFILING_ON
				} else {
					style::PRIMARY_STRIP
				})),
		);

		if on {
			head.push(
				View()
					.class("min-w-0 shrink flex-row items-center gap-2")
					.class(when_under(model, 800, "hidden"))
					.child(icon(Tone::Info))
					.child(
						Text(format!("Recording on {}", live.label()))
							.class("text-[13px] text-[var(--dt-ink)] truncate"),
					),
			);
		}
	}

	let moments = model.commits();
	let commits: Vec<_> = moments
		.iter()
		.filter_map(|moment| match moment {
			Moment::Commit(commit) => Some(*commit),
			_ => None,
		})
		.collect();
	// Every call, cleared or not, for what happened just before a commit.
	let calls: Vec<CallFacts<'_>> = live
		.view
		.calls
		.iter()
		.map(Moment::Call)
		.chain(live.view.rpc.iter().map(Moment::Rpc))
		.filter_map(|moment| call_facts(&moment))
		.collect();
	let (clear_focus, restore_focus) = (FocusRequest::new(), FocusRequest::new());
	let hidden = live.view.commits.len().saturating_sub(commits.len());

	let cleared = model.cleared(Panel::Commits).is_some() && hidden > 0;

	if commits.is_empty() && moments.is_empty() && !cleared {
		return View()
			.class("flex-1 min-h-0")
			.child(toolbar(head))
			.child(padded(vec![empty(
				"No commits yet",
				"Each render the app applies appears here.",
				None,
			)]));
	}

	let cost = |commit: &leptoskit_devtools_protocol::Commit| {
		commit.layout_us.unwrap_or(0) + commit.apply_us.unwrap_or(0)
	};
	// Only commits made while profiling have times: the median and the
	// ranks are theirs alone, so stopping keeps what was recorded.
	let was_timed = |commit: &leptoskit_devtools_protocol::Commit| {
		commit.layout_us.is_some() || commit.apply_us.is_some()
	};
	let mut costs: Vec<u64> = commits
		.iter()
		.filter(|commit| was_timed(commit))
		.map(|commit| cost(commit))
		.collect();
	costs.sort_unstable();
	let median = costs.get(costs.len() / 2).copied().unwrap_or(0);
	let slowest = costs.last().copied().unwrap_or(0).max(1);
	let is_slow = |total: u64| median > 0 && total >= median * 2 && total >= 500;
	let slow_count = costs.iter().filter(|total| is_slow(**total)).count();

	let timed = median > 0;
	// The bar column's width, once the list is measured.
	#[allow(clippy::cast_precision_loss, reason = "a few hundred pixels")]
	let legend_room = {
		let columns: Vec<(&str, String, u32)> = COMMIT_COLUMNS
			.iter()
			.map(|(name, class, need)| (*name, (*class).to_owned(), *need))
			.collect();
		flex_chars(model, &columns, 6).map_or(0.0, |chars| (chars + 1) as f32 * MONO_ADVANCE)
	};
	let lines: Vec<Line> = moments
		.iter()
		.rev()
		.filter_map(|moment| match moment {
			Moment::Commit(commit) => {
				let total = cost(commit);
				let this_timed = timed && was_timed(commit);
				let slow = this_timed && is_slow(total);
				let layout = commit.layout_us.unwrap_or(0);
				let apply = commit.apply_us.unwrap_or(0);
				let layout_share = layout * 100 / slowest;
				let apply_share = apply * 100 / slowest;
				let median_at = median * 100 / slowest;
				let ms = |us: Option<u64>| us.map_or_else(|| "–".to_owned(), ms2);
				let mut label = format!(
					"Commit #{}, at {}, {}",
					commit.seq,
					seconds(commit.at_ms),
					plural(commit.mutations, "mutation", "mutations"),
				);
				if this_timed {
					// Its multiple of the median, as the tick through its bar
					// shows it.
					#[allow(clippy::cast_precision_loss, reason = "hundredths of a millisecond")]
					let times = hundredths(total) as f64 / hundredths(median).max(1) as f64;
					label.push_str(&format!(
						", layout {}\u{a0}ms, apply {}\u{a0}ms, total {}\u{a0}ms, {times:.1}× the median",
						ms(commit.layout_us),
						ms(commit.apply_us),
						ms2(total)
					));
				} else if timed {
					label.push_str(", not timed");
				}
				if slow {
					label.push_str(", slow");
				}

				Some(Line::Item(Item {
					key: format!("commit-{}", commit.seq),
					elsewhere: None,
					label,
					tone: slow.then_some(Tone::Warn),
					status: slow.then(|| "slow".to_owned()),
					order: vec![
						Some(Order::Number(commit.seq)),
						Some(Order::Number(commit.at_ms)),
						Some(Order::Number(commit.mutations as u64)),
						commit.layout_us.map(Order::Number),
						commit.apply_us.map(Order::Number),
						this_timed.then_some(Order::Number(total)),
						None,
					],
					cells: vec![
						Text(format!("#{}", commit.seq))
							.class(DATA)
							.class(sized(model, COMMIT_COLUMNS[0])),
						Text(secs(commit.at_ms))
							.class(CODE_QUIET)
							.class(sized(model, COMMIT_COLUMNS[1]))
							.class("tabular-nums"),
						Text(commit.mutations.to_string())
							.class(DATA)
							.class(sized(model, COMMIT_COLUMNS[2]))
							.class("tabular-nums"),
						Text(ms(commit.layout_us))
							.class(DATA)
							.class(sized(model, COMMIT_COLUMNS[3]))
							.class("tabular-nums"),
						Text(ms(commit.apply_us))
							.class(DATA)
							.class(sized(model, COMMIT_COLUMNS[4]))
							.class("tabular-nums"),
						// A slow total says so with the warn mark beside it.
						View()
							.class(sized(model, COMMIT_COLUMNS[5]))
							.class("flex-row items-center justify-end gap-1")
							.children(slow.then(|| icon(Tone::Warn)))
							.child(
								Text(if this_timed { ms2(total) } else { "–".to_owned() })
									.class(CODE)
									.class(if slow {
										state_text(Tone::Warn)
									} else {
										"text-[var(--dt-ink)]"
									})
									.class("tabular-nums"),
							),
						// Phases, not states: layout in mint, apply in ink,
						// a hair of track between them. A tick through every
						// track marks the median, so a bar past it reads as
						// slower at a glance.
						View()
							.class(sized(model, COMMIT_COLUMNS[6]))
							.class("relative h-4 justify-center")
							.aria_hidden(true)
							.child(
								View()
									.class(
										"h-1.5 w-full flex-row items-center gap-px overflow-hidden rounded-full bg-[var(--dt-track)]",
									)
									.children(
										(layout_share > 0)
											.then(|| bar(layout_share, "border-[var(--dt-bar-good)]")),
									)
									.children(
										(apply_share > 0)
											.then(|| bar(apply_share, "border-[var(--dt-ink)]")),
									),
							)
							.children(this_timed.then(|| median_tick(median_at))),
					],
				}))
			}
			Moment::Reload(at) => Some(Line::Marker(Box::new(reload_row(*at)))),
			Moment::Call(_) | Moment::Rpc(_) => None,
		})
		.collect();

	if !commits.is_empty() || cleared {
		// The count, the median and the slow filter wrap together, whole,
		// when the toolbar is too narrow for them.
		let kept = kept_by_words(model, Panel::Commits, &lines).or_else(|| {
			model
				.filters
				.get(&Panel::Commits)
				.filter(|status| *status == "slow")
				.map(|_| slow_count)
		});
		let mut facts = count_line(
			model,
			match kept {
				Some(kept) => format!("{kept} of {}", plural(commits.len(), "commit", "commits")),
				None => plural(commits.len(), "commit", "commits"),
			},
		)
		.to_vec();

		if timed {
			facts.push(
				// The Total column is read against it, so it stays at
				// every width, wrapping whole with the count. Its tick is
				// the key to the tick through every bar.
				View()
					.class("shrink-0 flex-row items-center gap-1.5")
					.child(median_key())
					.child(Text(format!("median {}\u{a0}ms", ms2(median))).class(DATA_QUIET)),
			);

			if slow_count > 0 {
				let on = model
					.filters
					.get(&Panel::Commits)
					.is_some_and(|status| status == "slow");
				facts.push(filter_pill(
					Panel::Commits,
					"slow",
					slow_count,
					("commit", "commits"),
					on,
				));
			}
		}

		// Clear sits by the profiling toggle, so on a phone the two share
		// the first line and the count and its filter the second.
		let pills = filter_pills(facts);
		let until = moments.last().map_or(0, |moment| match moment {
			Moment::Commit(commit) => commit.at_ms,
			Moment::Reload(at) => *at,
			_ => 0,
		});

		head.extend(clear_buttons(
			Panel::Commits,
			commits.len(),
			hidden,
			until + 1,
			("commit", "commits"),
			(clear_focus, restore_focus),
		));
		head.push(pills);

		if !timed {
			head.push(
				Text("Profiling times each one's layout and apply.")
					.class(HINT)
					.class("min-w-0 shrink truncate")
					.class(when_under(model, 560, "hidden")),
			);
		}
	}

	let by_key: Vec<(String, &leptoskit_devtools_protocol::Commit)> = commits
		.iter()
		.map(|commit| (format!("commit-{}", commit.seq), *commit))
		.collect();
	list_detail(
		model,
		Panel::Commits,
		head,
		Some(column_row_on_phone(
			COMMIT_COLUMNS[..6]
				.iter()
				.enumerate()
				.map(|(index, spec)| {
					head_cell(
						model,
						Panel::Commits,
						index,
						spec.0,
						&sized(model, *spec),
						Some(true),
					)
				})
				.chain(std::iter::once(
					// The bar's legend; on a phone the details say the split.
					View()
						.class(sized(model, COMMIT_COLUMNS[6]))
						.class(as_card(
							model,
							"flex-row items-center gap-3 max-[480px]:hidden",
						))
						// The rows' names say each phase, so the key is for
						// the eye only, and not read among the sort buttons.
						.aria_hidden(true)
						.child(legend("border-[var(--dt-bar-good)]", "layout"))
						.child(legend("border-[var(--dt-ink)]", "apply"))
						// The tick's key too, where the column has room.
						.children((timed && legend_room >= 210.0).then(|| {
							View()
								.class("flex-row items-center gap-1.5")
								.child(median_key())
								.child(Text("median").class(HINT))
						})),
				))
				.collect(),
		)),
		lines,
		(cleared && commits.is_empty()).then_some((
			"No commits since you cleared",
			"Each render the app applies from now on appears here.",
		)),
		|key, list| {
			let Some((_, commit)) = by_key.iter().find(|(id, _)| id == key) else {
				return (View(), Vec::new());
			};
			let total = cost(commit);
			let this_timed = timed && was_timed(commit);
			let slow = this_timed && is_slow(total);
			let title = View()
				.class("flex-1 min-w-0 flex-row flex-wrap items-center gap-x-2 gap-y-1")
				.child(
					Heading(2, "Commit")
						.class(style::TITLE)
						.accessibility_label(format!("Commit #{}", commit.seq)),
				)
				.child(
					Text(format!("#{}", commit.seq))
						.class(style::PANE_TITLE)
						.aria_hidden(true),
				)
				.children((slow && !stamp_below(model)).then(|| status_tag("slow")));
			let stamp = (slow && stamp_below(model)).then(|| stamp_line(status_tag("slow")));
			let mut rows = vec![
				("Started", in_session(model, live, commit.at_ms)),
				("Mutations", commit.mutations.to_string()),
			];
			if this_timed {
				rows.push((
					"Layout",
					format!(
						"{}\u{a0}ms",
						commit.layout_us.map_or_else(|| "–".to_owned(), ms2)
					),
				));
				rows.push((
					"Apply",
					format!(
						"{}\u{a0}ms",
						commit.apply_us.map_or_else(|| "–".to_owned(), ms2)
					),
				));
				rows.push((
					"Total",
					format!(
						"{}\u{a0}ms (median\u{a0}{}\u{a0}ms)",
						ms2(total),
						ms2(median)
					),
				));
			}

			let mut body = Vec::new();
			// Where it ranks, and its split, before the figures.
			if this_timed && total > 0 {
				let rank = costs
					.iter()
					.rev()
					.position(|cost| *cost <= total)
					.unwrap_or(0) + 1;
				body.push(
					Text(format!(
						"{} of {} · {:.1}× the median",
						match rank {
							1 => "Slowest".to_owned(),
							rank => format!("{} slowest", ordinal(rank)),
						},
						commits.len(),
						hundredths(total) as f64 / hundredths(median).max(1) as f64
					))
					.class(BODY),
				);
				let layout = commit.layout_us.unwrap_or(0);
				let apply = commit.apply_us.unwrap_or(0);
				let layout_share = (layout * 100 + total / 2) / total;
				body.push(
					View()
						.class("gap-1.5")
						.child(
							View()
								.class(
									"h-1.5 flex-row items-center gap-px overflow-hidden rounded-full bg-[var(--dt-track)]",
								)
								.aria_hidden(true)
								.children((layout > 0).then(|| {
									bar(layout_share.max(1), "border-[var(--dt-bar-good)]")
								}))
								.children((apply > 0).then(|| {
									bar((100 - layout_share).max(1), "border-[var(--dt-ink)]")
								})),
						)
						// The caption is the bar's key: each share beside
						// its own colour, so the split reads where the
						// list's legend is hidden.
						.child(
							View()
								.class("flex-row flex-wrap items-center gap-x-3 gap-y-1")
								.child(legend(
									"border-[var(--dt-bar-good)]",
									&format!("{layout_share}% layout"),
								))
								.child(legend(
									"border-[var(--dt-ink)]",
									&format!("{}% apply", 100 - layout_share),
								)),
						),
				);
			}

			body.push(facts(&rows));

			// What happened just before it: the calls that answered in the
			// 100ms before it, which are what most often start a render,
			// whether or not the calls list was cleared since. With none, the
			// last call that answered before it, if any.
			let answered = |call: &&CallFacts<'_>| {
				call.finished
					.filter(|at| *at <= commit.at_ms)
					.map(|at| commit.at_ms - at)
			};
			let mut before: Vec<&CallFacts<'_>> = calls
				.iter()
				.filter(|call| answered(call).is_some_and(|ms| ms <= 100))
				.collect();
			let close = !before.is_empty();
			if !close {
				before.extend(
					calls
						.iter()
						.filter(|call| answered(call).is_some())
						.min_by_key(|call| answered(call)),
				);
			}

			// The last answer before it only counts within a second; past
			// that, nothing it shows started this render.
			before.retain(|call| close || answered(call).is_some_and(|ms| ms <= 1000));
			let mut rows: Vec<Element> = before
				.into_iter()
				.map(|call| {
					let ms = answered(&call).unwrap_or(0);
					call_link(call, &format!("{ms}\u{a0}ms before"), list)
				})
				.collect();
			if rows.is_empty() {
				rows.push(
					Text("No call answered in the second before it.").class(style::BODY_QUIET),
				);
			}

			body.push(section(
				if close {
					"JUST BEFORE IT"
				} else {
					"LAST ANSWER BEFORE IT"
				},
				rows,
			));

			body.extend(commits_on_other_platforms(model, live, median, list));

			body.push(
				Text(if this_timed {
					"A commit is slow when it takes at least twice the median and at least 0.50 ms."
				} else if timed {
					"This commit came while profiling was off, so it wasn't timed."
				} else {
					"Start profiling to time each commit's layout and apply."
				})
				.class(HINT),
			);
			if let Some(stamp) = stamp {
				body.insert(0, stamp);
			}

			(title, body)
		},
	)
}

/// How the app's other platforms render: each one's median and slowest
/// commit, and how its median compares with this one's. A row opens that
/// platform's slowest commit.
fn commits_on_other_platforms(
	model: &Model,
	live: &Live,
	median_here: u64,
	list: FocusRequest,
) -> Option<Element> {
	let cost = |commit: &leptoskit_devtools_protocol::Commit| {
		commit.layout_us.unwrap_or(0) + commit.apply_us.unwrap_or(0)
	};
	// A session's median, its slow count and its slowest timed commit.
	let figures = |session: &'_ Live| {
		let mut costs: Vec<u64> = session
			.view
			.commits
			.iter()
			.filter(|commit| commit.layout_us.is_some() || commit.apply_us.is_some())
			.map(cost)
			.collect();
		costs.sort_unstable();
		let median = costs.get(costs.len() / 2).copied().unwrap_or(0);
		let slow = costs
			.iter()
			.filter(|total| median > 0 && **total >= median * 2 && **total >= 500)
			.count();
		let slowest = session
			.view
			.commits
			.iter()
			.filter(|commit| cost(commit) > 0)
			.max_by_key(|commit| cost(commit))
			.map(|commit| (commit.seq, commit.at_ms, cost(commit)));
		(median, slow, slowest)
	};
	let (_, slow_here, _) = figures(live);
	let others: Vec<&Live> = model
		.sessions
		.values()
		.filter(|other| {
			other.info.id != live.info.id
				&& other.info.hello.app == live.info.hello.app
				&& !model.superseded(other)
				&& other.reports(Panel::Commits)
		})
		.collect();

	if others.is_empty() {
		return None;
	}

	// Each fact keeps its own line-break-free piece, its dot attached, so
	// a narrow pane breaks the line only between facts.
	let facts_line = |pieces: Vec<String>| {
		View()
			.class("flex-row flex-wrap gap-x-1")
			.children(pieces.into_iter().enumerate().map(|(index, piece)| {
				// The dot leads the fact after it, so a wrap never leaves
				// one hanging at a line's end.
				Text(if index > 0 {
					format!("· {piece}")
				} else {
					piece
				})
				.class(DATA_QUIET)
				.class("shrink-0")
			}))
	};
	let pieces = |median: u64, slow: usize, slowest: Option<(u64, u64, u64)>| {
		let mut pieces = vec![
			format!("median {}\u{a0}ms", ms2(median)),
			plural(slow, "slow", "slow"),
		];

		if let Some((seq, _, total)) = slowest {
			pieces.push(format!("slowest {}\u{a0}ms (#{seq})", ms2(total)));
		}

		pieces
	};
	// How a session's median compares with this one's: within a tenth is
	// the same, as long as as many commits are slow.
	#[allow(clippy::cast_precision_loss, reason = "a ratio of microseconds")]
	let compare = |median: u64, slow: usize| -> (Verdict, Option<String>) {
		if median == 0 || median_here == 0 {
			return (Verdict::Absent, None);
		}

		let ratio = median as f64 / median_here as f64;
		let words = if ratio >= 1.1 {
			Some(format!("{ratio:.1}× slower"))
		} else if ratio <= 0.9 {
			Some(format!("{:.1}× faster", 1.0 / ratio))
		} else if slow != slow_here {
			Some(format!("{} here", plural(slow_here, "slow", "slow")))
		} else {
			None
		};

		match words {
			Some(words) => (Verdict::Differs, Some(words)),
			None => (Verdict::Same, None),
		}
	};
	let go = |other: &Live| {
		let (_, _, slowest) = figures(other);
		let target = slowest.map(|(seq, at, _)| (format!("commit-{seq}"), at));
		let id = other.info.id.clone();
		let words = format!("Showing the slowest commit on {}.", other.label());
		move || {
			store::follow(|| {
				store::switch(&id);
				if let Some((key, at)) = &target {
					store::go_to(Panel::Commits, key, *at, words.clone());
				}
			});
			list.request();
		}
	};
	if others.iter().all(|other| {
		let (median, slow, _) = figures(other);
		compare(median, slow).0 == Verdict::Same
	}) {
		let (median, slow, _) = figures(others[0]);
		let shared = vec![
			format!("median {}\u{a0}ms", ms2(median)),
			plural(slow, "slow commit", "slow commits"),
		];
		return Some(same_on(
			others.into_iter().map(|other| (other, go(other))).collect(),
			Some((shared.join(", "), facts_line(shared))),
		));
	}

	let rows = others.into_iter().map(|other| {
		let (median, slow, slowest) = figures(other);
		let label = other.label();
		let said = if slowest.is_some() {
			pieces(median, slow, slowest).join(", ")
		} else {
			"no timed commits".to_owned()
		};

		let (verdict, words) = compare(median, slow);
		let differs = verdict == Verdict::Differs;
		let mut row = Pressable(format!(
			"{label}, {said}, {}. Show it there",
			words.clone().unwrap_or_else(|| "same as here".to_owned())
		))
		// Two lines: the session and how it compares, then its figures
		// under its name.
		.class("-mx-2 gap-0.5 px-2 py-1 cursor-pointer hover:bg-[var(--dt-hover)]")
		.on_press(go(other));
		let line = View()
			.class("min-h-6 flex-row items-center gap-2")
			.child(platform_dot(other))
			.child(
				Text(label.clone())
					.class("min-w-0 shrink truncate text-[15px] text-[var(--dt-ink)]")
					.class(LINK_RULE),
			)
			.child(View().class("flex-1"))
			.child(match (verdict, words) {
				(Verdict::Differs, Some(words)) => status_line(
					Tone::Warn,
					Text(words)
						.class(MONO)
						.class(format!("shrink-0 text-[12px] {}", state_text(Tone::Warn))),
				),
				_ => Text("same").class(DATA_QUIET).class("shrink-0"),
			});

		row = row
			.child(line.child(line_icon(ARROW, "", "h-3 w-3 text-[var(--dt-quiet)]")))
			// Only a difference spends a second line, as in the other
			// views' comparisons: a session the same as here is one line.
			.children(differs.then(|| {
				if slowest.is_some() {
					facts_line(pieces(median, slow, slowest)).class("pl-4")
				} else {
					Text("no timed commits").class(DATA_QUIET).class("pl-4")
				}
			}));
		View().role(Role::ListItem).child(row)
	});
	Some(section(
		"ON OTHER PLATFORMS",
		vec![
			View()
				.role(Role::List)
				.aria_label("On other platforms")
				.children(rows),
		],
	))
}

/// The profiling toggle while it records: ink fill, sized for a strip.
const PROFILING_ON: &str = "min-h-7 flex-row items-center justify-center gap-2 rounded-lg \
                            border-[1.5px] border-[var(--dt-ink)] bg-[var(--dt-ink)] px-3 \
                            text-[15px] text-[var(--dt-paper)] cursor-pointer";

/// The commits list's columns: their names, widths, and the list width
/// each needs. Apply gives way first, since the bar shows the split, then
/// the start; on a phone the bar takes a line of its own.
const COMMIT_COLUMNS: [Column; 7] = [
	("#", "w-12 shrink-0 text-end pr-1", 0),
	("Start (s)", "w-20 shrink-0 text-end pr-1", 580),
	("Mutations", "w-20 shrink-0 text-end pr-1", 480),
	("Layout ms", "w-20 shrink-0 text-end pr-1", 0),
	("Apply ms", "w-20 shrink-0 text-end pr-1", 680),
	("Total ms", "w-20 shrink-0 text-end pr-1", 0),
	("", "min-w-24 flex-1 max-[480px]:basis-full", 0),
];

/// 2nd, 3rd, 4th: a rank in words.
fn ordinal(rank: usize) -> String {
	let suffix = match (rank % 10, rank % 100) {
		(_, 11..=13) => "th",
		(1, _) => "st",
		(2, _) => "nd",
		(3, _) => "rd",
		_ => "th",
	};

	format!("{rank}{suffix}")
}

/// A bar's colour and what it stands for.
/// The median's tick through a bar's track, `at` percent along it: a
/// hairline border, so forced colours keep it.
fn median_tick(at: u64) -> Element {
	// Ink between two paper edges, so it reads across the track and the
	// bars alike.
	View()
		.class(format!(
			"absolute top-0 bottom-0 left-[{at}%] -ml-px w-[3px] border-x border-[var(--dt-paper)]"
		))
		.child(View().class("h-full w-0 border-l border-[var(--dt-ink)]"))
}

/// The median tick's key: a stub of track with the tick through it.
fn median_key() -> Element {
	View()
		.class("relative h-3 w-4 shrink-0 justify-center")
		.aria_hidden(true)
		.child(View().class("h-1.5 w-full rounded-full bg-[var(--dt-track)]"))
		.child(median_tick(50))
}

fn legend(fill: &str, words: &str) -> Element {
	View()
		.class("flex-row items-center gap-1.5")
		.child(
			// A border, not a fill, so forced colours keep it.
			View()
				.class("size-2 border-4 rounded-sm")
				.class(fill)
				.aria_hidden(true),
		)
		.child(Text(words.to_owned()).class(HINT))
}

fn reload_row(at_ms: u64) -> Element {
	View()
		.key(("reload", at_ms))
		.class("min-h-8 shrink-0 flex-row items-center gap-2 border-b bg-[var(--dt-sunken)] px-4")
		.class(LINE)
		.child(icon(Tone::Info))
		.child(Text("Guest reloaded at").class(BODY))
		.child(Text(seconds(at_ms)).class(DATA))
}

/// Microseconds as milliseconds with two decimals, for a column of them.
fn ms2(us: u64) -> String {
	let hundredths = hundredths(us);
	format!("{}.{:02}", hundredths / 100, hundredths % 100)
}

/// Microseconds in hundredths of a millisecond, to the nearest: what
/// `ms2` shows, so figures worked out from it agree with it.
const fn hundredths(us: u64) -> u64 {
	(us + 5) / 10
}

fn bytes(count: u64) -> String {
	if count < 1024 {
		format!("{count}\u{a0}B")
	} else {
		format!("{:.1}\u{a0}KiB", count as f64 / 1024.0)
	}
}

fn seconds(ms: u64) -> String {
	format!("{}\u{a0}s", secs(ms))
}

/// Milliseconds as seconds with three decimals, for a column whose name
/// carries the unit.
fn secs(ms: u64) -> String {
	format!("{}.{:03}", ms / 1000, ms % 1000)
}

fn size_text(frame: &Frame) -> String {
	format!("{}×{}", round(frame.width), round(frame.height))
}

fn round(value: f32) -> String {
	let rounded = (value * 10.0).round() / 10.0;

	if rounded.fract() == 0.0 {
		format!("{rounded:.0}")
	} else {
		format!("{rounded:.1}")
	}
}

// Values.

/// What part of JSON a piece of a line is, for its colour.
#[derive(Clone, Copy)]
enum Part {
	Key,
	Text,
	Number,
	Empty,
	Mark,
}

/// A value's JSON under its section name, with its size and a Copy
/// button in the section's title strip, which never sits over the value.
fn json_section(model: &Model, title: &str, name: &str, json: &serde_json::Value) -> Element {
	let text = serde_json::to_string_pretty(json).unwrap_or_default();

	let size = match json {
		serde_json::Value::Array(items) => format!("{} · ", plural(items.len(), "item", "items")),
		serde_json::Value::Object(map) => format!("{} · ", plural(map.len(), "key", "keys")),
		_ => String::new(),
	};

	let size = format!(
		"{size}{}",
		bytes(serde_json::to_string(json).map_or(0, |json| json.len() as u64))
	);
	let copied = format!("Copied {name}");

	// Framed like the terminal block: a title strip, then the value.
	View()
		.class(
			"overflow-hidden rounded-xl border border-[var(--dt-surface-line)] bg-[var(--dt-surface)]",
		)
		.child(
			View()
				// Copy is a little shorter than the strip, so its focus ring
				// clears the frame's clipped edge.
				.class("min-h-10 flex-row items-center gap-3 border-b pl-3 pr-1.5")
				.class(LINE)
				.child(eyebrow(title))
				.child(
					Text(size)
						.class(DATA_QUIET)
						.class("min-w-0 shrink truncate"),
				)
				.children(hub::CAN_COPY.then(|| {
					Button("Copy")
						.class(BUTTON_QUIET.replace("min-h-8", "min-h-7"))
						.class("ml-auto")
						.accessibility_label(format!("Copy {name} as JSON"))
						.on_press(move || store::copy(&text, &copied))
				})),
		)
		.child(json_view(model, name, json))
}

/// A value as indented, coloured JSON: names and punctuation quiet, values
/// in ink, text in the docs' string green, as the tree colours it. Objects
/// and arrays over a line fold; those two levels down start folded.
fn json_view(model: &Model, name: &str, json: &serde_json::Value) -> Element {
	let mut lines = Vec::new();
	let open = |path: &str, depth: usize| (depth < 2) != model.json_toggled.contains(path);
	json_lines(json, Label::Top, name, 0, true, &open, &mut lines);
	let all = model.json_all.contains(name);
	let more = if all {
		0
	} else {
		lines.len().saturating_sub(MAX_JSON_LINES)
	};

	let shown = lines.len() - more;
	let whole = name.to_owned();

	View()
		.role(Role::Region)
		.aria_label(format!("{name} value"))
		.class("px-3 py-2")
		.children(lines.into_iter().take(shown).map(|line| {
			let folded = line.fold.as_ref().is_some_and(|(_, open, _)| !*open);
			// A folded line ends in how much it holds, so its preview,
			// however far it is cut, never reads as the whole value.
			let holds = line
				.fold
				.as_ref()
				.filter(|_| folded)
				.map(|(_, _, words)| words.clone());
			// Every line keeps a 24px gutter for its fold, so a chevron sits
			// inside the well at any depth, and a line with a fold is 24px
			// tall, so neighbouring folds are targets of their own.
			View()
				.class("flex-row items-center")
				.class(if line.fold.is_some() { "min-h-6" } else { "min-h-5" })
				.class(format!("pl-[{}px]", line.indent * 16 + 24))
				.child(match line.fold {
					// One name, open or folded: its expanded state says
					// which, so the name doesn't change under the reader.
					Some((path, open, words)) => Pressable(format!("{}, {words}", shown_path(&path)))
					.aria_expanded(open)
					.class("-ml-6 h-6 w-6 shrink-0 items-center justify-center rounded cursor-pointer hover:bg-[var(--dt-hover)]")
					.child(
						line_icon(CHEVRON, "", "h-3 w-3 text-[var(--dt-quiet)]")
							.class(if open { "rotate-90" } else { "" }),
					)
					.on_press(move || store::toggle_json(&path)),
					None => View(),
				})
				.child(if folded {
					// A folded line previews what it holds, quietly, on one
					// line that ends in an ellipsis before its count: its
					// key keeps its own colour.
					let mut parts = line.parts;
					let key = matches!(parts.first(), Some((Part::Key, _)))
						.then(|| parts.remove(0).1);
					let rest: String = parts.into_iter().map(|(_, text)| text).collect();
					// Cut at a word to what the pane leaves beside the
					// gutter, the key and the count, once measured.
					#[allow(
						clippy::cast_possible_truncation,
						clippy::cast_sign_loss,
						clippy::cast_precision_loss,
						reason = "a few hundred pixels"
					)]
					let rest = match model.details_width {
						Some(width) => {
							let key_px = key.as_ref().map_or(0.0, |key| key.chars().count() as f32 * MONO_ADVANCE);
							let holds_px = holds
								.as_ref()
								.map_or(0.0, |words| words.chars().count() as f32 * MONO_ADVANCE + 12.0);
							let room = width as f32
								- 62.0 - line.indent as f32 * 16.0
								- 24.0 - key_px - holds_px;
							shorten(&rest, ((room / MONO_ADVANCE).floor().max(4.0) as usize).saturating_sub(1))
						}
						None => rest,
					};

					View()
						.class("min-w-0 shrink flex-row")
						.children(key.map(|key| {
							Text(key).class(CODE).class("shrink-0 text-[var(--dt-quiet)]")
						}))
						.child(Text(rest).class(style::CODE_QUIET).class("min-w-0 shrink truncate"))
				} else {
					// The key holds its place and the value wraps in a
					// column of its own, so a continued line hangs under
					// the value rather than reading as a sibling key.
					let mut parts = line.parts;
					let key = matches!(parts.first(), Some((Part::Key | Part::Empty, _)))
						.then(|| parts.remove(0).1);
					View()
						.class("min-w-0 flex-1 flex-row")
						.children(key.map(|key| {
							Text(key).class(CODE).class("shrink-0 text-[var(--dt-quiet)]")
						}))
						.child(
							View()
								.class("min-w-0 flex-1 flex-row flex-wrap")
								// Each part may shrink, so a long string wraps in
								// its column instead of running past the frame.
								.children(parts.into_iter().map(move |(part, text)| {
									Text(text).class(CODE).class("min-w-0 shrink").class(match part {
										Part::Key | Part::Mark | Part::Empty => {
											"text-[var(--dt-quiet)]"
										}
										Part::Text => "text-[var(--dt-tok-s)]",
										Part::Number => "text-[var(--dt-ink)]",
									})
								})),
						)
				})
				.children(holds.map(|words| {
					Text(words)
						.class(style::CODE_QUIET)
						.class("shrink-0 pl-3")
						.aria_hidden(true)
				}))
		}))
		.children((more > 0).then(|| {
			Button(format!("Show all {} lines", shown + more))
				.class(BUTTON_QUIET)
				.class("self-start")
				.on_press(move || store::show_all_json(&whole))
		}))
}

/// One line of laid-out JSON: its depth, its coloured parts, and for an
/// object or array over several lines, its path, whether it is open, and
/// how much it holds.
struct JsonLine {
	indent: usize,
	parts: Vec<(Part, String)>,
	fold: Option<(String, bool, String)>,
}

/// What a line of JSON is called inside its parent: an object's key, an
/// array's index, or nothing at the top.
#[derive(Clone, Copy)]
enum Label<'a> {
	Top,
	Key(&'a str),
	Index(usize),
}

/// A JSON path as a person reads it: `notes/1/body` is `notes[1].body`.
fn shown_path(path: &str) -> String {
	let mut segments = path.split('/');
	let mut shown = segments.next().unwrap_or_default().to_owned();

	for segment in segments {
		if segment.bytes().all(|byte| byte.is_ascii_digit()) && !segment.is_empty() {
			shown.push_str(&format!("[{segment}]"));
		} else {
			shown.push('.');
			shown.push_str(segment);
		}
	}

	shown
}

/// The longest preview a folded line carries, in characters.
const FOLDED_PREVIEW: usize = 160;

/// `parts` cut to about `limit` characters, ending in an ellipsis when cut.
fn capped(parts: Vec<(Part, String)>, limit: usize) -> Vec<(Part, String)> {
	let mut kept = Vec::new();
	let mut used = 0;

	for (part, text) in parts {
		let length = text.chars().count();

		if used + length > limit {
			let room = limit.saturating_sub(used);
			kept.push((
				part,
				format!("{}…", text.chars().take(room).collect::<String>()),
			));

			return kept;
		}

		used += length;
		kept.push((part, text));
	}

	kept
}

/// Lays out `value` as lines of coloured parts. Arrays and objects that fit
/// on one line stay on one; longer ones fold, and a folded one is one line
/// that says how much it holds.
#[allow(
	clippy::too_many_arguments,
	reason = "the walk carries its place in the value"
)]
fn json_lines(
	value: &serde_json::Value,
	label: Label<'_>,
	path: &str,
	indent: usize,
	last: bool,
	open: &dyn Fn(&str, usize) -> bool,
	lines: &mut Vec<JsonLine>,
) {
	let mut parts = Vec::new();

	let key = match label {
		Label::Key(key) => Some(key),
		Label::Top | Label::Index(_) => None,
	};

	match label {
		Label::Key(key) => parts.push((Part::Key, format!("{}: ", serde_json::Value::from(key)))),
		Label::Index(index) => parts.push((Part::Empty, format!("{index}: "))),
		Label::Top => {}
	}

	let comma = if last { "" } else { "," };
	let inline = serde_json::to_string(value).unwrap_or_default();
	let mut spaced = Vec::new();
	inline_parts(value, &mut spaced);
	let width: usize = spaced.iter().map(|(_, text)| text.chars().count()).sum();
	let fits = width + indent * 2 + key.map_or(0, str::len) <= INLINE_JSON;
	let line = |parts| JsonLine {
		indent,
		parts,
		fold: None,
	};

	match value {
		serde_json::Value::Array(items) if !items.is_empty() && !fits => {
			let is_open = open(path, indent);
			if is_open {
				parts.push((Part::Mark, "[".to_owned()));
				lines.push(JsonLine {
					indent,
					parts,
					fold: Some((path.to_owned(), true, plural(items.len(), "item", "items"))),
				});

				for (index, item) in items.iter().enumerate() {
					json_lines(
						item,
						Label::Index(index),
						&format!("{path}/{index}"),
						indent + 1,
						index + 1 == items.len(),
						open,
						lines,
					);
				}

				lines.push(line(vec![(Part::Mark, format!("]{comma}"))]));
			} else {
				parts.extend(capped(spaced, FOLDED_PREVIEW));
				parts.push((Part::Mark, comma.to_owned()));
				lines.push(JsonLine {
					indent,
					parts,
					fold: Some((path.to_owned(), false, plural(items.len(), "item", "items"))),
				});
			}
		}

		serde_json::Value::Object(map) if !map.is_empty() && !fits => {
			let is_open = open(path, indent);
			if is_open {
				parts.push((Part::Mark, "{".to_owned()));
				lines.push(JsonLine {
					indent,
					parts,
					fold: Some((path.to_owned(), true, plural(map.len(), "key", "keys"))),
				});

				for (index, (name, item)) in map.iter().enumerate() {
					json_lines(
						item,
						Label::Key(name),
						&format!("{path}/{name}"),
						indent + 1,
						index + 1 == map.len(),
						open,
						lines,
					);
				}

				lines.push(line(vec![(Part::Mark, format!("}}{comma}"))]));
			} else {
				parts.extend(capped(spaced, FOLDED_PREVIEW));
				parts.push((Part::Mark, comma.to_owned()));
				lines.push(JsonLine {
					indent,
					parts,
					fold: Some((path.to_owned(), false, plural(map.len(), "key", "keys"))),
				});
			}
		}

		serde_json::Value::Array(items) if !items.is_empty() => {
			parts.extend(spaced);
			parts.push((Part::Mark, comma.to_owned()));
			lines.push(line(parts));
		}

		serde_json::Value::Object(map) if !map.is_empty() => {
			parts.extend(spaced);
			parts.push((Part::Mark, comma.to_owned()));
			lines.push(line(parts));
		}

		serde_json::Value::String(_) => {
			parts.push((Part::Text, format!("{inline}{comma}")));
			lines.push(line(parts));
		}
		serde_json::Value::Number(_) | serde_json::Value::Bool(_) => {
			parts.push((Part::Number, format!("{inline}{comma}")));
			lines.push(line(parts));
		}
		serde_json::Value::Null => {
			parts.push((Part::Empty, format!("null{comma}")));
			lines.push(line(parts));
		}
		_ => {
			parts.push((Part::Mark, format!("{inline}{comma}")));
			lines.push(line(parts));
		}
	}
}

/// Lays out `value` on one line as coloured parts, with a space after each
/// colon and comma.
fn inline_parts(value: &serde_json::Value, parts: &mut Vec<(Part, String)>) {
	match value {
		serde_json::Value::Array(items) if !items.is_empty() => {
			parts.push((Part::Mark, "[".to_owned()));
			for (index, item) in items.iter().enumerate() {
				if index > 0 {
					parts.push((Part::Mark, ", ".to_owned()));
				}

				inline_parts(item, parts);
			}

			parts.push((Part::Mark, "]".to_owned()));
		}

		serde_json::Value::Object(map) if !map.is_empty() => {
			parts.push((Part::Mark, "{ ".to_owned()));
			for (index, (name, item)) in map.iter().enumerate() {
				if index > 0 {
					parts.push((Part::Mark, ", ".to_owned()));
				}

				parts.push((
					Part::Key,
					format!("{}: ", serde_json::Value::from(name.as_str())),
				));
				inline_parts(item, parts);
			}

			parts.push((Part::Mark, " }".to_owned()));
		}

		serde_json::Value::String(_) => {
			parts.push((Part::Text, value.to_string()));
		}
		serde_json::Value::Number(_) | serde_json::Value::Bool(_) => {
			parts.push((Part::Number, value.to_string()));
		}
		serde_json::Value::Null => parts.push((Part::Empty, "null".to_owned())),
		_ => parts.push((Part::Mark, value.to_string())),
	}
}

/// The id of the message under a JSON editor that says what's wrong.
const JSON_ERROR: &str = "devtools-json-error";

/// Edits a value as JSON. `focus` moves to the editor when it opens and
/// back to the Edit button when it closes, so the keyboard never drops to
/// the page.
fn json_editor(
	model: &Model,
	name: &str,
	draft: &str,
	focus: FocusRequest,
	edit: fn(&str, &str),
	save: fn(&str),
	cancel: fn(&str),
) -> Element {
	let (on_edit, on_save, on_cancel) = (name.to_owned(), name.to_owned(), name.to_owned());
	let invalid = model
		.drafts
		.invalid
		.as_ref()
		.filter(|(key, _)| key == name)
		.map(|(_, why)| why.clone());
	// Tall enough for the value, up to a screenful.
	let height = (draft.lines().count() * 20 + 20).clamp(128, 480);
	let (key_save, key_cancel) = (name.to_owned(), name.to_owned());
	let mut field = TextArea()
		.class(style::AREA_MONO)
		.class(format!("h-[{height}px]"))
		.accessibility_label(format!("{name} as JSON"))
		.aria_description(format!("{}+Enter saves; Escape cancels.", primary_key()))
		.aria_invalid(invalid.is_some())
		.value(draft.to_owned())
		.focus_on(focus)
		.on_change(move |text| edit(&on_edit, text))
		.on_key(move |key| {
			if key.key == "Enter" && key.is_primary() {
				save(&key_save);
				focus.request();
				EventOutcome::Handled
			} else if key.key == "Escape" {
				cancel(&key_cancel);
				focus.request();
				EventOutcome::Handled
			} else {
				EventOutcome::Unhandled
			}
		});

	if invalid.is_some() {
		field = field.aria_described_by([JSON_ERROR.to_owned()]);
	}

	View()
		.class("gap-2")
		.child(field)
		.children(invalid.map(|why| {
			status_line(
				Tone::Bad,
				Alert(why).id(JSON_ERROR).class(format!(
					"min-w-0 flex-1 text-[13px] {}",
					state_text(Tone::Bad)
				)),
			)
		}))
		.child(
			View()
				.class("flex-row items-center gap-2")
				.child(primary(
					Button("Save")
						.aria_description("Send this value to the app.")
						.on_press(move || {
							save(&on_save);
							focus.request();
						}),
				))
				.child(Button("Cancel").class(BUTTON_QUIET).on_press(move || {
					cancel(&on_cancel);
					focus.request();
				}))
				.child(
					Text(format!("{}+Enter saves · Esc cancels", primary_key()))
						.class(HINT)
						.class("min-w-0 shrink max-[480px]:hidden"),
				),
		)
}

// Small pieces.

/// The state a status word reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tone {
	Good,
	Warn,
	Bad,
	Info,
}

/// The tone of a status word the app reports.
fn tone_of(status: &str) -> Tone {
	match status {
		"ok" | "success" | "fresh" | "valid" => Tone::Good,
		"pending" | "loading" | "fetching" | "running" | "idle" => Tone::Info,
		"cancelled" | "stale" | "slow" | "paused" | "invalid" => Tone::Warn,
		_ => Tone::Bad,
	}
}

fn state_text(tone: Tone) -> &'static str {
	match tone {
		Tone::Good => "text-[var(--dt-good)]",
		Tone::Warn => "text-[var(--dt-warn)]",
		Tone::Bad => "text-[var(--dt-bad)]",
		Tone::Info => "text-[var(--dt-quiet)]",
	}
}

/// A line icon in a 24-unit box, drawn with round 2-unit strokes in the
/// current text colour, so forced colours repaint it; `|` separates
/// strokes. `fill` paths are filled instead. `class` sizes and colours it.
pub(crate) fn line_icon(strokes: &str, fill: &str, class: &str) -> Element {
	drawn(strokes, fill, 2.0, class)
}

/// A line icon with strokes `width` units wide in its 24-unit box.
fn drawn(strokes: &str, fill: &str, width: f32, class: &str) -> Element {
	let Ok(view_box) = ViewBox::new(0.0, 0.0, 24.0, 24.0) else {
		return View().class(class);
	};
	let mut vector = Vector(view_box)
		.class("shrink-0")
		.class(class)
		.aria_hidden(true);

	for part in strokes.split('|').filter(|part| !part.is_empty()) {
		if let (Ok(data), Ok(stroke)) = (
			PathData::parse(part),
			Stroke::new(Paint::CurrentColor, width),
		) {
			vector = vector.path(VectorPath::new(data).stroke(stroke.round()));
		}
	}

	for part in fill.split('|').filter(|part| !part.is_empty()) {
		if let Ok(data) = PathData::parse(part) {
			vector = vector.path(VectorPath::new(data).fill(Paint::CurrentColor));
		}
	}

	vector
}

/// A cross: clears what it sits in.
pub(crate) const CROSS: &str = "M6 6l12 12|M18 6L6 18";
/// A chevron pointing right: a fold or a step along a path.
const CHEVRON: &str = "M9 5l7 7-7 7";
/// An arrow to the right: goes to another view.
pub(crate) const ARROW: &str = "M4 12h16|M14 6l6 6-6 6";
/// An arrow pointing left.
pub(crate) const LEFT: &str = "M20 12H4|M10 6l-6 6 6 6";
/// An arrow up and out: opens outside DevTools.
const OUT: &str = "M7 17L17 7|M9 7h8v8";
/// Arrows down and up: a sorted column's order.
const DOWN: &str = "M12 4v16|M6 14l6 6 6-6";
const UP: &str = "M12 20V4|M6 10l6-6 6 6";
/// The sun, the moon (Cloud's own), and a disc half light, half dark.
const SUN: &str = "M12 7.7c2.5-.1 4.4 1.9 4.3 4.4-.1 2.4-2 4.3-4.4 4.2-2.4 \
                   0-4.3-2-4.2-4.4.1-2.3 1.9-4.1 4.6-4.3|M12 2.6v2.2|M12.1 19.3v2.1|M2.7 \
                   12.1h2.1|M19.2 11.9h2.2|M5.3 5.4l1.5 1.5|M17.2 17.1l1.6 1.6|M5.4 \
                   18.7l1.5-1.5|M17.3 6.8l1.5-1.6";
const MOON: &str = "M9.4 3.3C5.8 4.5 3.2 7.9 3.2 12c0 5 4 8.9 8.9 8.9 3.8 0 7-2.3 \
                    8.3-5.6c-1 .4-2.1.6-3.2.6-4.6 0-8.3-3.7-8.3-8.3 0-1.6.2-3.1 \
                    1.1-4.4|M17.2 3.6v2.6|M15.9 4.9h2.6";
const DISC: &str = "M3.5 12a8.5 8.5 0 1 0 17 0a8.5 8.5 0 1 0-17 0";
const HALF_DISC: &str = "M12 3.5a8.5 8.5 0 0 0 0 17z";

/// A state's icon, drawn like every other icon (round strokes in the
/// current text colour, so forced colours repaint it), in a 12px box with
/// strokes under 2px: a tick, an exclamation mark, a cross, and a dot.
fn icon(tone: Tone) -> Element {
	icon_in(tone, state_text(tone))
}

/// A state's icon in another colour: paper, on a pressed pill's ink.
pub(crate) fn icon_in(tone: Tone, colour: &str) -> Element {
	let class = format!("h-3 w-3 {colour}");

	match tone {
		Tone::Good => drawn("M4.5 12.5l5 5L19.5 7", "", 3.5, &class),
		Tone::Warn => drawn("M12 4v8.5|M12 19.75v.01", "", 3.5, &class),
		Tone::Bad => drawn("M6 6l12 12|M18 6L6 18", "", 3.5, &class),
		Tone::Info => drawn("", "M6 12a6 6 0 1 0 12 0a6 6 0 1 0-12 0", 3.5, &class),
	}
}

/// An icon beside a status's words.
fn status_line(tone: Tone, words: Element) -> Element {
	View()
		.class("flex-row items-center gap-1.5")
		.child(icon(tone))
		.child(words)
}

/// A status the app reports: icon, word, and state colour, in a pill.
fn status_tag(status: &str) -> Element {
	tag(status, status.to_owned())
}

/// A stamp in the tone of `status` that reads `text`.
fn tag(status: &str, text: String) -> Element {
	let tone = tone_of(status);
	View()
		// A stamp, square-cornered like HERE: round is for filters you press.
		// Whole or not at all on its line: a stamp too wide for what the
		// name leaves moves under it, and only one wider than the strip
		// wraps its words.
		.class(
			"min-h-6 max-w-full shrink-0 flex-row items-center gap-1 rounded-[4px] border px-2 py-0.5",
		)
		.class(match tone {
			Tone::Good => "border-[var(--dt-good)]",
			Tone::Warn => "border-[var(--dt-warn)]",
			Tone::Bad => "border-[var(--dt-bad)]",
			Tone::Info => "border-[var(--dt-surface-line)]",
		})
		.child(icon(tone))
		.child(
			Text(text)
				.class(MONO)
				.class("min-w-0 shrink text-[12px] leading-4")
				.class(state_text(tone)),
		)
}

/// A section's name: mono capitals on screen, a heading read in sentence
/// case.
fn eyebrow(text: &str) -> Element {
	let mut spoken = text.to_lowercase();

	if let Some(first) = spoken.get(..1) {
		spoken.replace_range(..1, &first.to_uppercase());
	}

	Heading(3, text.to_owned())
		.class(EYEBROW)
		.accessibility_label(spoken)
}

fn section(title: &str, body: Vec<Element>) -> Element {
	View().class("gap-2").child(eyebrow(title)).children(body)
}

fn facts(rows: &[(&str, String)]) -> Element {
	View()
		.class("gap-1.5")
		.children(rows.iter().map(|(name, value)| {
			View()
				.class("flex-row items-start gap-3")
				.child(
					Text(*name)
						.role(Role::Term)
						.class(HINT.replace("leading-snug", "leading-[19.5px]"))
						.class("w-24 shrink-0"),
				)
				.child(
					Text(breakable(value))
						.role(Role::Definition)
						.class(DATA)
						.class("flex-1 min-w-0"),
				)
		}))
}

/// `text` with a zero-width space after each `::`, `/`, and a `.` before
/// a letter, so a long path or type wraps at its seams in a narrow pane
/// instead of running past its edge. Numbers keep their points whole.
fn breakable(text: &str) -> String {
	let mut out = String::with_capacity(text.len() + 8);
	let mut chars = text.chars().peekable();

	while let Some(char) = chars.next() {
		out.push(char);

		let seam = match char {
			'/' => true,
			':' => chars.peek() != Some(&':') && out.ends_with("::"),
			'.' => chars.peek().is_some_and(|next| next.is_alphabetic()),
			_ => false,
		};

		if seam {
			out.push('\u{200B}');
		}
	}

	out
}

fn chip(text: &str) -> Element {
	Text(text.to_owned())
		.class(DATA)
		.class("rounded-full border px-2")
		.class(style::EDGE)
}

/// A shell command, in the mono face, in a well.
fn command(text: &str) -> Element {
	View()
		.class("flex-row items-center gap-2 rounded-lg bg-[var(--dt-sunken)] px-3 py-2")
		.child(
			Text("$")
				.class(MONO)
				.class("text-[13px] text-[var(--dt-quiet)]")
				.aria_hidden(true),
		)
		.child(Text(text.to_owned()).class(DATA))
}

/// Commands to run, as the language's code block: a title strip, then each
/// command on its own line with its own Copy where the host can copy. The
/// Copy just pressed says Copied, `said` being what the copy announced.
fn terminal(said: Option<&str>, lines: &[&str]) -> Element {
	View()
		.class(
			"overflow-hidden rounded-xl border border-[var(--dt-surface-line)] bg-[var(--dt-paper)]",
		)
		.child(
			View()
				.class("h-8 flex-row items-center border-b px-3")
				.class(LINE)
				.child(Text("TERMINAL").class(EYEBROW).aria_hidden(true)),
		)
		.children(lines.iter().map(|line| {
			let text = (*line).to_owned();
			View()
				// A command that wraps keeps its $ and Copy on its first line.
				.class("min-h-9 flex-row items-start gap-2 py-1 pl-3 pr-1")
				// The first line sits level with Copy's word.
				.child(
					Text("$")
						.class(MONO)
						.class("pt-1.5 text-[13px] text-[var(--dt-quiet)]")
						.aria_hidden(true),
				)
				.child(
					Text(text.clone())
						.class(DATA)
						.class("min-w-0 flex-1 pt-1.5"),
				)
				.children(hub::CAN_COPY.then(|| {
					let done = format!("Copied {text}.");
					let copied = said == Some(done.as_str());
					Button(if copied { "Copied" } else { "Copy" })
						.class(BUTTON_QUIET)
						.class("min-w-16")
						.aria_label(format!("Copy {text}"))
						.on_press(move || store::copy(&text, &done))
				}))
		}))
}

/// An empty state: what's missing, what to do, and the command that does it.
fn empty(title: &str, body: &str, run: Option<&str>) -> Element {
	View()
		.class("w-full max-w-md gap-2 self-center py-8")
		.child(Heading(2, title.to_owned()).class(TITLE))
		.child(Text(body.to_owned()).class(style::BODY_QUIET))
		.children(run.map(command))
}

/// A link's underline: the language's coral line under the words, since
/// the class subset draws no text decoration; never a faint line. The
/// same 3px above as the rule and its gap take below, so a centred link
/// keeps its words on the line of the words beside it.
const LINK_RULE: &str = "border-b border-[var(--dt-coral-text)] pt-[3px] pb-0.5";

/// The view's one primary action: sun, on its ink offset block.
fn primary(button: Element) -> Element {
	View()
		.class(style::PRIMARY_FRAME)
		.child(View().class(style::PRIMARY_BLOCK).aria_hidden(true))
		.child(button.class(style::PRIMARY))
}

/// The leptoskit mark: the tall coral box, the small one, and the mint
/// piece that arrives over the air, tilted −12°.
fn mark(size: f32) -> Element {
	let unit = size / 28.0;
	let px = |value: f32| format!("{:.1}px", value * unit);
	View()
		.class("relative shrink-0")
		.class(format!("h-[{}] w-[{}]", px(28.0), px(28.0)))
		.aria_hidden(true)
		.child(
			View()
				.class("absolute rounded-[3px] bg-[var(--dt-coral)]")
				.class(format!(
					"left-0 top-[{}] h-[{}] w-[{}]",
					px(4.0),
					px(24.0),
					px(11.0)
				)),
		)
		.child(
			View()
				.class("absolute rounded-[3px] bg-[var(--dt-coral)]")
				.class(format!(
					"left-[{}] top-[{}] h-[{}] w-[{}]",
					px(14.0),
					px(17.0),
					px(11.0),
					px(11.0)
				)),
		)
		.child(
			View()
				.class("absolute rounded-[3px] bg-[var(--dt-mint)] -rotate-12")
				.class(format!(
					"left-[{}] top-0 h-[{}] w-[{}]",
					px(15.0),
					px(11.0),
					px(11.0)
				)),
		)
}

/// `count` with the word for one or for many.
fn plural(count: usize, one: &str, many: &str) -> String {
	if count == 1 {
		format!("1 {one}")
	} else {
		format!("{count} {many}")
	}
}

/// `text` in at most `limit` characters and an ellipsis, cut at a word;
/// `None` when even its first word doesn't fit. The ellipsis takes the
/// room of the character it replaces, so text one over the limit stays
/// whole.
fn fit_words(text: &str, limit: usize) -> Option<String> {
	if text.chars().count() <= limit + 1 {
		return Some(text.to_owned());
	}

	let short: String = text.chars().take(limit).collect();
	// A word that ends right at the limit is kept whole.
	let ends_word = text
		.chars()
		.nth(limit)
		.is_some_and(|next| next.is_whitespace() || matches!(next, ',' | '.' | ';' | ':'));
	let cut = if ends_word {
		short.len()
	} else {
		short.rfind(' ')?
	};

	let kept = short[..cut]
		.trim_end_matches(|character: char| {
			character.is_whitespace() || matches!(character, ',' | '.' | ';' | ':' | '·' | '-')
		})
		.to_owned();
	(!kept.is_empty()).then(|| format!("{kept}…"))
}

/// The words of `text` up to and including the first match of `search`,
/// when the match lies past what `limit` characters show from the start:
/// "…light on the tiles". `None` when the start already shows it.
fn around_match(text: &str, search: &str, limit: usize) -> Option<String> {
	let lower = text.to_lowercase();

	if lower.len() != text.len() || search.is_empty() {
		return None;
	}

	let at = lower.find(search)?;
	let end = text[..at + search.len()].chars().count();

	if end <= limit || limit < search.chars().count() + 2 {
		return None;
	}

	// Start on a word, leaving room for the leading ellipsis.
	let from_char = end + 1 - limit;

	let from = text
		.char_indices()
		.nth(from_char)
		.map_or(at, |(byte, _)| byte);
	let start = text[from..at]
		.find(' ')
		.map_or(at, |space| from + space + 1);
	let rest = &text[start..];
	Some(format!(
		"…{}",
		fit_words(rest, limit.saturating_sub(1)).unwrap_or_else(|| rest.to_owned())
	))
}

fn shorten(text: &str, limit: usize) -> String {
	if text.chars().count() <= limit {
		return text.to_owned();
	}

	// At a word where one ends past halfway; otherwise at the limit, never
	// leaving a space or a stop before the ellipsis.
	if let Some(words) = fit_words(text, limit).filter(|words| words.chars().count() * 2 > limit) {
		return words;
	}

	let short: String = text.chars().take(limit).collect();
	let kept = short.trim_end_matches(|character: char| {
		character.is_whitespace() || matches!(character, ',' | '.' | ';' | ':' | '·' | '-')
	});
	format!("{kept}…")
}

#[cfg(test)]
mod tests {
	use super::around_match;
	use super::class_px;
	use super::fit_words;
	use super::shorten;

	#[test]
	fn fitted_words_keep_whole_words_or_give_way() {
		assert_eq!(fit_words("Library", 6).as_deref(), Some("Library"));
		assert_eq!(fit_words("Dec 6", 3).as_deref(), Some("Dec…"));
		assert_eq!(fit_words("Groceries", 4), None);
		assert_eq!(
			fit_words("Oat milk, lemons, sourdough", 16).as_deref(),
			Some("Oat milk, lemons…")
		);
	}

	#[test]
	fn a_match_past_the_cut_shows_with_the_words_before_it() {
		assert_eq!(
			around_match("Tram 28 at dawn, the light on the tiles", "tiles", 20).as_deref(),
			Some("…light on the tiles")
		);
		assert_eq!(around_match("Tram 28 at dawn", "tram", 10), None);
	}

	#[test]
	fn shortened_text_ends_at_a_word_without_a_stop() {
		assert_eq!(shorten("short", 10), "short");
		assert_eq!(
			shorten("Tram 28 at dawn, the light on the tiles", 18),
			"Tram 28 at dawn…"
		);
		assert_eq!(shorten("abcdefghijklmnop", 6), "abcdef…");
	}

	#[test]
	fn a_class_list_gives_its_width_in_pixels() {
		assert_eq!(class_px("w-36 shrink-0"), Some(144.0));
		assert_eq!(class_px("min-w-28 w-[120px] shrink"), Some(120.0));
		assert_eq!(class_px("w-[4.5rem] text-end"), Some(72.0));
		assert_eq!(class_px("min-w-32 flex-1"), None);
	}
}
