//! The screens, built from leptoskit components.
//!
//! [`screen`] draws the whole interface from a [`Model`]: a header with the
//! connection and the sessions, then either the Elements view (the element
//! tree, and an inspector for the selected element) or one of the app's
//! views (route, queries, mutations, forms, state, calls, commits), which
//! take the full width. Controls run the actions in [`crate::store`].
//!
//! Everything is drawn in the shared design language's working register
//! ([`crate::style`]): the sketch hand for what a person reads, the mono for
//! what the app reports, hairlines between rows, and state shown with an
//! icon, a word and a state colour, never colour alone.

use leptoskit::native::Current;
use leptoskit::native::EventOutcome;
use leptoskit::native::FocusRequest;
use leptoskit::native::Role;
use leptoskit::native::shortcut::Shortcut;
use leptoskit::native::shortcut::use_shortcut;
use leptoskit::prelude::*;
use leptoskit_devtools_protocol::CallStatus;
use leptoskit_devtools_protocol::Capability;
use leptoskit_devtools_protocol::Frame;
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
use crate::model::frame_text;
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
use crate::style::LINE;
use crate::style::MONO;
use crate::style::TITLE;
use crate::style::WELL;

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
		.children(model.notice.as_deref().map(notice))
		.child(body)
}

/// The keys that work wherever focus is: Escape stops picking, ⌘⇧C or
/// Ctrl+Shift+C picks, and / or ⌘F / Ctrl+F searches the tree.
fn shortcuts(search: FocusRequest) {
	let find = move || {
		if !store::peek(|model| model.panel.is_element()) {
			store::panel(Panel::Node);
		}
		search.request();
	};
	use_shortcut(Shortcut::key("Escape"), || {
		store::cancel_pick();
	});
	use_shortcut(Shortcut::primary("c").shift(), || {
		let can = store::peek(|model| {
			model
				.session()
				.is_some_and(|live| live.has(Capability::Picking))
		});
		if can {
			store::pick();
		}
	});
	use_shortcut(Shortcut::key("/").unless_typing(), find);
	use_shortcut(Shortcut::primary("f"), find);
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
					.class("max-[699px]:hidden"),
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
		.then(|| session_strip(model).class("min-w-0 shrink max-[699px]:hidden"));
	let picker = showing_sessions.then(|| {
		session_picker(model).class(if model.embed {
			"hidden max-[699px]:flex max-w-64 max-[479px]:flex-1 max-[479px]:max-w-none"
		} else {
			"hidden max-[1099px]:flex w-72 max-[479px]:w-auto max-[479px]:flex-1"
		})
	});

	View()
		.role(Role::Banner)
		.class("shrink-0 flex-row items-center gap-3 border-b bg-[var(--dt-surface)] px-4")
		.class(if model.embed { "h-10" } else { "h-12" })
		.class(LINE)
		.children((!model.embed).then(|| mark(24.0).aria_hidden(true)))
		// Under 480px the title gives its room to the session picker but
		// stays the page's heading.
		.children((!model.embed).then(|| {
			Heading(1, title)
				.class("shrink-0 text-lg leading-none text-[var(--dt-ink)] max-[479px]:w-0 max-[479px]:overflow-hidden max-[479px]:text-[0px]")
		}))
		.children(
			model
				.hub
				.as_ref()
				.filter(|_| !model.embed)
				.map(|hub| {
					Text(hub.version.clone())
						.class(DATA_QUIET)
						.class("shrink-0 max-[699px]:hidden")
				}),
		)
		.child(connection(model))
		.children(chips)
		.children(picker)
		.child(View().class("flex-1 max-[479px]:hidden"))
		.children(desktop_bar)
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
		.child(Status(word).class(format!("text-[13px] {}", state_text(tone))))
}

fn appearance_toggle() -> Element {
	use leptoskit::appearance::Appearance;

	let current = match leptoskit::appearance::get() {
		Appearance::System => "Device",
		Appearance::Light => "Light",
		Appearance::Dark => "Dark",
	};

	Pressable(format!("Theme: {current}"))
		.aria_description("Switches between the device's appearance, light, and dark.")
		.class(BUTTON_QUIET)
		.class("shrink-0 gap-1")
		.child(Text("Theme:").class("text-[13px] text-[var(--dt-quiet)] max-[479px]:hidden"))
		.child(Text(current).class("text-[13px] text-[var(--dt-ink)]"))
		.on_press(store::cycle_appearance)
}

/// The sessions as a row of chips, for the panel and narrow windows.
fn session_strip(model: &Model) -> Element {
	let shown = model.session().map(|live| live.info.hello.app.clone());
	ScrollView()
		.class("flex-row items-center gap-2")
		.role(Role::Group)
		.aria_label("Sessions")
		.children(model.apps().into_iter().flat_map(|(app, sessions)| {
			let named = shown.as_deref() != Some(app);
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
	let failed = failures(live);
	Pressable(health_label(&label, failed))
		.class(
			"min-h-7 shrink-0 flex-row items-center gap-2 rounded-full border px-3 cursor-pointer",
		)
		.class(if shown {
			"border-[var(--dt-ink)] bg-[var(--dt-mark)]"
		} else {
			"border-[var(--dt-line)] hover:bg-[var(--dt-paper)]"
		})
		.aria_current(if shown { Current::True } else { Current::False })
		.child(platform_dot(live))
		.child(Text(label).class("text-[13px] text-[var(--dt-ink)]"))
		.children((failed > 0).then(|| failure_badge(failed)))
		.on_press(move || store::show(&id))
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
	let shown_failed = model.session().map_or(0, failures);
	let shown = current.clone();
	let options = apps.into_iter().flat_map(move |(app, sessions)| {
		let current = shown.clone();
		sessions.into_iter().map(move |live| {
			let name = if several {
				format!("{app} · {}", live.label())
			} else {
				live.label()
			};
			let label = match failures(live) {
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
		.class("min-w-0 flex-1 py-0 truncate")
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
		.child(picker.on_change(|id| store::show(&SessionId::new(id))))
		.children((shown_failed > 0).then(|| failure_badge(shown_failed).aria_hidden(true)))
}

/// How many of a session's queries, values and calls failed.
fn failures(live: &Live) -> usize {
	Panel::APP
		.into_iter()
		.filter(|panel| supports(live, *panel))
		.map(|panel| counts(live, panel).1)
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
		.class("shrink-0 flex-row items-center gap-2 border-b bg-[var(--dt-warn-wash)] px-3 py-1.5")
		.class(LINE)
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
	let body = model.apps().into_iter().map(|(app, sessions)| {
		let count = sessions.len();
		View()
			.class("gap-1")
			.child(
				// The app's name sits on the line of the view tabs beside it.
				View()
					.class("h-10 flex-row items-center gap-2 px-3")
					.child(
						Heading(2, app.to_uppercase())
							.class(EYEBROW)
							.accessibility_label(app),
					)
					.child(Text(plural(count, "session", "sessions")).class(DATA_QUIET)),
			)
			.children(sessions.into_iter().map(|live| session_row(model, live)))
	});

	View()
		.role(Role::Navigation)
		.aria_label("Sessions")
		.class("w-60 shrink-0 border-r bg-[var(--dt-surface)] max-[1099px]:hidden")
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
	let failed = failures(live);

	Pressable(health_label(
		&if earlier {
			format!("{label}, an earlier load")
		} else {
			label.clone()
		},
		failed,
	))
	.class("relative min-h-8 flex-row items-center gap-2 rounded-r-lg pl-3 pr-2 cursor-pointer")
	.class(if shown {
		"bg-[var(--dt-mark)]"
	} else {
		"hover:bg-[var(--dt-paper)]"
	})
	.aria_current(if shown { Current::True } else { Current::False })
	.children(shown.then(|| {
		View()
			.class("absolute left-0 top-0 bottom-0 w-1 bg-[var(--dt-ink)]")
			.aria_hidden(true)
	}))
	.child(platform_dot(live))
	.child(
		Text(label)
			.class("flex-1 min-w-0 truncate text-[15px]")
			.class(if earlier {
				"text-[var(--dt-quiet)]"
			} else {
				"text-[var(--dt-ink)]"
			}),
	)
	.children(earlier.then(|| Text("earlier").class(DATA_QUIET)))
	.children((failed > 0).then(|| failure_badge(failed)))
	.on_press(move || store::show(&id))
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
		return View()
			.role(Role::Main)
			.class("flex-1 min-w-0 items-center justify-center p-6")
			.child(waiting(model));
	};

	let body = if model.panel.is_element() {
		elements_view(model, live, search)
	} else {
		app_view(model, live)
	};

	View()
		.role(Role::Main)
		.class("flex-1 min-w-0 min-h-0")
		// Picking says Escape stops it, wherever focus is; native hosts
		// don't deliver shortcuts yet, so the key is heard here too.
		.on_key(|key| {
			if key.key == "Escape" && store::cancel_pick() {
				EventOutcome::Handled
			} else {
				EventOutcome::Unhandled
			}
		})
		.child(view_tabs(model, live))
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
			"Waiting for the DevTools panel to name this tab's session…",
			None,
		);
	}

	if model.sessions.is_empty() {
		return first_run();
	}

	empty(
		"Choose a session",
		"Pick one of the app's sessions to inspect it.",
		None,
	)
}

/// The hub with no apps yet: the one place the working register shows the
/// mark and a display heading.
fn first_run() -> Element {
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
		.child(
			View()
				.class("gap-2")
				.child(command("leptoskit dev --platform ios"))
				.child(command("leptoskit dev --platform android"))
				.child(command("leptoskit dev --platform macos")),
		)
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
		let (count, failed) = counts(live, panel);
		tab(
			panel.label(),
			model.panel == panel,
			supports(live, panel),
			count,
			failed,
			&focus,
			VIEW_PANEL,
			move || store::panel(panel),
		)
	}));

	// The arrow keys skip views the session doesn't report.
	let order: Vec<Panel> = std::iter::once(Panel::Node)
		.chain(
			Panel::APP
				.into_iter()
				.filter(|panel| supports(live, *panel)),
		)
		.collect();
	let current = if elements_on {
		0
	} else {
		order
			.iter()
			.position(|panel| *panel == model.panel)
			.unwrap_or(0)
	};

	// Under 480px no row of tabs fits: a picker names the views instead.
	let mut views = Select()
		.class(FIELD)
		.class("hidden max-[479px]:flex min-w-0 py-0")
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
		let (_, failed) = counts(live, *panel);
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
		store::panel(order[next]);
	});

	if !model.embed {
		return View()
			.class("h-10 shrink-0 flex-row items-center border-b")
			.class(LINE)
			.child(strip.class("h-full min-w-0 flex-1 px-2 max-[479px]:hidden"))
			.child(views.class("mx-4 flex-1"));
	}

	// The panel has no header of its own: the session and the connection
	// sit at the end of this row, or above it where the row is too short
	// for both.
	View()
		.class("shrink-0 flex-row items-center border-b max-[999px]:flex-col-reverse max-[999px]:items-stretch")
		.class(LINE)
		.child(
			View()
				.class("h-10 min-w-0 flex-1 flex-row items-center")
				.child(strip.class("h-full min-w-0 flex-1 px-2 max-[479px]:hidden"))
				.child(views.class("mx-4 flex-1")),
		)
		.child(
			View()
				.class("h-10 shrink-0 flex-row items-center gap-3 pl-2 pr-4 max-[999px]:h-9 max-[999px]:border-b max-[999px]:pl-4")
				.class(LINE)
				.child(connection(model))
				.child(
					session_picker(model)
						.class("w-56 max-[999px]:w-auto max-[999px]:flex-1 max-[999px]:max-w-96"),
				),
		)
}

/// How many of a view's items the session holds, and how many failed.
fn counts(live: &Live, panel: Panel) -> (Option<usize>, usize) {
	let failed = |values: &std::collections::BTreeMap<String, Value>| {
		values
			.values()
			.filter(|value| status_of(value).is_some_and(|status| status == "error"))
			.count()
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
			Some(live.view.calls.len() + live.view.rpc.len()),
			live.view
				.calls
				.iter()
				.filter(|call| call.status == CallStatus::Error)
				.count() + live
				.view
				.rpc
				.iter()
				.filter(|attempt| attempt.error.is_some())
				.count(),
		),
		Panel::Commits => (Some(live.view.commits.len()), 0),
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

	if failed > 0 {
		name.push_str(&format!(", {failed} failed"));
	}

	let failed = if enabled { failed } else { 0 };
	let mut tab = Pressable(name)
		.role(Role::Tab)
		.aria_selected(on)
		.aria_controls([controls.to_owned()])
		.tab_index(if on { 0 } else { -1 })
		.enabled(enabled)
		.class("relative h-full shrink-0 flex-row items-center gap-1.5 px-2 max-[699px]:px-1")
		.class(if enabled {
			"cursor-pointer"
		} else {
			"cursor-default"
		})
		.child(
			Text(label.to_owned())
				.class("text-[15px] max-[699px]:text-[14px]")
				.class(if on {
					"text-[var(--dt-ink)]"
				} else if enabled {
					"text-[var(--dt-quiet)]"
				} else {
					"text-[var(--dt-quiet)] opacity-60"
				}),
		)
		// Counts give way before any tab does; failure counts never do.
		.children(count.filter(|_| enabled).map(|count| {
			Text(count.to_string())
				.class(DATA_QUIET)
				.class("max-[1099px]:hidden")
		}))
		.children((failed > 0).then(|| failure_badge(failed)))
		.children(on.then(|| {
			View()
				.class("absolute bottom-0 left-2 right-2 h-0.5 rounded-full bg-[var(--dt-ink)]")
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
	View()
		.class("flex-1 min-h-0 flex-row max-[899px]:flex-col")
		.child(tree_column(model, live, search))
		.child(inspector(model, live))
}

fn tree_column(model: &Model, live: &Live, search: FocusRequest) -> Element {
	View()
		.class(style::LIST_PANE)
		.child(tree_toolbar(model, live, search))
		.children(picking_hint(model, live))
		.child(
			ScrollView()
				.class("flex-1 py-1")
				.child(tree_rows(model, live)),
		)
}

fn tree_toolbar(model: &Model, live: &Live, field: FocusRequest) -> Element {
	let can_pick = live.has(Capability::Picking);
	let searching = !model.search.trim().is_empty();
	let place = searching.then(|| model.match_position());

	let pick = Button(if model.picking { "Picking…" } else { "Pick" })
		.class(if !can_pick {
			style::BUTTON_OFF
		} else if model.picking {
			BUTTON_ON
		} else {
			BUTTON
		})
		.enabled(can_pick)
		.aria_pressed(model.picking)
		.aria_description(if can_pick {
			"Choose an element in the app to select it here. Escape stops. Shortcut: Ctrl+Shift+C, or ⌘⇧C on a Mac."
		} else {
			"This session can't pick elements."
		})
		.on_press(store::pick);

	View()
		.class(style::STRIP)
		.child(pick)
		.child(
			View()
				.class("relative flex-1 min-w-24 max-w-[36rem]")
				.child(
					TextInput()
						.class(FIELD)
						.class("w-full pr-8")
						.accessibility_label("Search the tree")
						.aria_description(
							"Enter moves to the next match, Shift+Enter to the one before. Shortcut: slash, or Ctrl+F.",
						)
						.placeholder("Search components, kinds, classes, text")
						.value(model.search.clone())
						.focus_on(&field)
						.on_change(store::search)
						.on_key(|key| match key.key.as_str() {
							"Enter" if store::search_step(!key.shift) => EventOutcome::Handled,
							"Escape" if store::cancel_pick() => EventOutcome::Handled,
							"Escape" if store::peek(|model| !model.search.is_empty()) => {
								store::search("");
								EventOutcome::Handled
							}
							_ => EventOutcome::Unhandled,
						}),
				)
				.children((!searching).then(|| {
					// The key that reaches this field from anywhere.
					View()
						.class("absolute right-2 top-0 bottom-0 justify-center")
						.aria_hidden(true)
						.child(Text("/").class(MONO).class(
							"rounded border border-[var(--dt-line)] px-1.5 text-[11px] leading-4 text-[var(--dt-quiet)]",
						))
				})),
		)
		.children(place.map(|(at, count)| {
			Status(match (at, count) {
				(_, 0) => "No matches".to_owned(),
				(Some(at), count) => format!("{at} of {count}"),
				(None, count) => plural(count, "match", "matches"),
			})
			.class(DATA_QUIET)
			.class("shrink-0")
		}))
		.children(searching.then(|| {
			Button("Clear")
				.class(BUTTON_QUIET)
				.aria_label("Clear the search")
				.on_press(move || {
					store::search("");
					field.request();
				})
		}))
		.child(
			Button("Refresh")
				.class(BUTTON)
				.class("ml-auto")
				.aria_description("Ask the app for a fresh snapshot.")
				.on_press(store::refresh),
		)
}

/// While picking, what to do next, under the toolbar.
fn picking_hint(model: &Model, live: &Live) -> Option<Element> {
	model.picking.then(|| {
		let armed = model.pick_targets().len();
		View()
			.class("shrink-0 flex-row items-center gap-2 border-b bg-[var(--dt-mark)] px-4 py-2")
			.class(LINE)
			.child(icon(Tone::Info))
			.child(
				Status(if armed > 1 {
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
				.class(BODY),
			)
	})
}

fn tree_rows(model: &Model, live: &Live) -> Element {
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

	let focus = FocusRequest::new();
	let hidden = model.node_count().saturating_sub(rows.len());
	let selected = model.selected.as_ref().map(|selection| &selection.node);
	let any_selected = rows.iter().any(|row| selected == Some(&row.node.id));
	let searching = !model.search.trim().is_empty();
	View()
		.child(View().role(Role::Tree).aria_label("Element tree").children(
			rows.iter().enumerate().map(|(index, row)| {
				let on = selected == Some(&row.node.id);
				tree_row(
					row,
					on,
					on || (!any_selected && index == 0),
					searching && !row.matched,
					&focus,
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

fn tree_row(
	row: &Row<'_>,
	selected: bool,
	focusable: bool,
	dimmed: bool,
	focus: &FocusRequest,
) -> Element {
	let node = row.node;
	let disclosure = if row.parent {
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
				Text("›")
					.class(MONO)
					.class("text-[13px] text-[var(--dt-quiet)]")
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
	// Up to four classes on one line that ends in an ellipsis when the row
	// is narrow, so a cut class never reads as another class. The count of
	// the rest stays visible.
	let shown_classes = node
		.classes
		.iter()
		.take(SHOWN_CLASSES)
		.map(|class| format!(".{class}"))
		.collect::<Vec<_>>()
		.join(" ");
	let more = node.classes.len().saturating_sub(SHOWN_CLASSES);
	let text = node
		.text
		.as_deref()
		.map(str::trim)
		.filter(|text| !text.is_empty());

	let mut item = Pressable(row_label(node, row.component))
		.role(Role::TreeItem)
		.aria_level(u32::try_from(row.depth + 1).unwrap_or(u32::MAX))
		.aria_selected(selected)
		.tab_index(if focusable { 0 } else { -1 })
		.class("h-6 min-w-0 flex-1 flex-row items-center gap-1.5 pl-1 pr-3 cursor-pointer")
		.class(MONO)
		.class("text-[13px]")
		.children(row.component.map(|component| {
			Text(format!("<{component}>"))
				.class("shrink-0")
				.class(tone("text-[var(--dt-ink)]"))
		}))
		.child(
			Text(node.kind.clone())
				.class("shrink-0")
				.class(tone("text-[var(--dt-mint-text)]")),
		)
		.children(
			(!node.classes.is_empty()).then(|| {
				Text(shown_classes).class("min-w-0 shrink truncate text-[var(--dt-quiet)]")
			}),
		)
		.children(
			(more > 0).then(|| Text(format!("+{more}")).class("shrink-0 text-[var(--dt-quiet)]")),
		)
		.children(text.map(|text| {
			Text(format!("“{}”", shorten(text, 48)))
				.class("min-w-16 shrink truncate")
				.class(tone("text-[var(--dt-coral-text)]"))
		}))
		.child(View().class("flex-1"))
		.children(node.frame.as_ref().map(|frame| {
			Text(size_text(frame))
				.class(DATA_QUIET)
				.class("shrink-0 pl-2 max-[899px]:hidden")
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
				if store::tree_key(&key.key) {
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

	let size = node.frame.as_ref().map(size_text);
	let description = match (size, row.matched) {
		(Some(size), true) => Some(format!("{size}, matches the search")),
		(Some(size), false) => Some(size),
		(None, true) => Some("Matches the search".to_owned()),
		(None, false) => None,
	};
	if let Some(description) = description {
		item = item.aria_description(description);
	}

	if selected {
		item = item.focus_on(focus);
	}

	View()
		.class("relative h-6 flex-row items-center")
		.class(format!("pl-[{}px]", 8 + row.depth * 16))
		.class(if selected {
			"bg-[var(--dt-mark)]"
		} else {
			"hover:bg-[var(--dt-surface)]"
		})
		// The edge means selected and nothing else: a match says so by
		// staying bright while the rest dims.
		.children(selected.then(|| {
			View()
				.class("absolute left-0 top-0 bottom-0 w-1 bg-[var(--dt-ink)]")
				.aria_hidden(true)
		}))
		.child(disclosure)
		.child(item)
}

/// How many of a node's classes its tree row shows.
const SHOWN_CLASSES: usize = 4;

/// A tree row's name for assistive technology and tests: the component whose
/// output starts here, the kind, its first classes, and its text.
fn row_label(node: &Node, component: Option<&str>) -> String {
	let mut label = component.map_or_else(String::new, |component| format!("<{component}> "));
	label.push_str(&node.kind);

	for class in node.classes.iter().take(SHOWN_CLASSES) {
		label.push_str(" .");
		label.push_str(class);
	}

	if node.classes.len() > SHOWN_CLASSES {
		label.push_str(&format!(" +{}", node.classes.len() - SHOWN_CLASSES));
	}

	if let Some(text) = node
		.text
		.as_deref()
		.map(str::trim)
		.filter(|text| !text.is_empty())
	{
		label.push_str(" “");
		label.push_str(&shorten(text, 40));
		label.push('”');
	}

	label
}

fn inspector(model: &Model, live: &Live) -> Element {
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
				.child(said(model)),
		)
		.child(
			ScrollView()
				.id(INSPECTOR_PANEL)
				.role(Role::TabPanel)
				.aria_label(model.panel.label())
				.class("flex-1 p-4")
				.child(View().class("gap-6").children(match model.panel {
					Panel::Styles => styles_panel(model, live),
					_ => node_panel(model, live),
				})),
		)
}

fn node_panel(model: &Model, live: &Live) -> Vec<Element> {
	let Some(node) = model.node() else {
		return vec![empty(
			"Nothing selected",
			"Select an element in the tree, or pick one in the app.",
			None,
		)];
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
								Text("›")
									.class(MONO)
									.class("text-[13px] text-[var(--dt-quiet)]")
									.aria_hidden(true)
							});
							separator.into_iter().chain(std::iter::once(
								Pressable(format!("Select <{name}>"))
									.class(
										"min-h-6 rounded px-0.5 cursor-pointer hover:bg-[var(--dt-sunken)]",
									)
									.child(
										Text(format!("<{name}>"))
											.class(CODE_QUIET)
											.class(LINK_RULE),
									)
									.on_press(move || store::select(id.clone(), key.clone())),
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
						.child(Text("↗").class(MONO).class("text-[13px]").aria_hidden(true))
						.on_press(move || store::open_in_editor(&url))
				})),
		);
	} else {
		title = title
			.child(Text("This session doesn't report where elements were created.").class(HINT));
	}

	vec![
		title,
		across_platforms(model, live, node),
		classes_editor(model, live, node),
		section(
			"DETAILS",
			vec![facts(&[
				("Match key", node.key.as_str().to_owned()),
				("Id", node_ref_text(&node.id)),
				(
					"Frame",
					node.frame
						.as_ref()
						.map_or_else(|| "not laid out".to_owned(), frame_text),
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
	let header = View()
		.class("flex-row items-center gap-1 border-b px-1 pb-1")
		.class(LINE)
		.child(Text("Session").class(HINT).class("flex-1"))
		.children(["x", "y", "w", "h"].map(|axis| {
			Text(axis)
				.class(DATA_QUIET)
				.class("w-11 shrink-0 px-1 text-end")
		}))
		.child(View().class("w-4 shrink-0"));
	let rows = View()
		.child(header)
		.child(frame_row(live, here.as_ref(), None, None))
		.children(counterparts.iter().map(|counterpart| {
			frame_row(
				counterpart.session,
				counterpart.node.frame.as_ref(),
				here.as_ref().map(|here| (here, here_root)),
				Some(counterpart.session.info.id.clone()),
			)
		}));
	card = card.child(rows);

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
					Status(format!(
						"Highlighted in {}",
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
			if round(frame.width) == round(here.width) {
				Fit::Same
			} else {
				Fit::Differs
			},
			if round(frame.height) == round(here.height) {
				Fit::Same
			} else {
				Fit::Differs
			},
		],
		_ => [Fit::Same; 4],
	};
	let values = frame.map(|frame| [frame.x, frame.y, frame.width, frame.height].map(round));
	let differs = fits.contains(&Fit::Differs);
	let cell = |index: usize| {
		let fit = fits[index];
		let text = values
			.as_ref()
			.map_or_else(|| "–".to_owned(), |values| values[index].clone());
		View()
			.class("w-11 shrink-0 flex-row items-center justify-end gap-0.5 rounded px-1")
			.class(if fit == Fit::Differs {
				"bg-[var(--dt-warn-wash)]"
			} else {
				""
			})
			.children((fit == Fit::Differs).then(|| {
				Text("!")
					.class(MONO)
					.class("text-[12px] text-[var(--dt-warn)]")
					.aria_hidden(true)
			}))
			.child(Text(text).class(DATA).class("tabular-nums"))
	};
	let label = live.label();
	let platform = platform_name(live.info.hello.platform);
	// The device and its window under the platform, which explain why a
	// position moved.
	let device = [live.info.hello.device.clone(), root.as_ref().map(size_text)]
		.into_iter()
		.flatten()
		.collect::<Vec<_>>()
		.join(" · ");
	let screen = root
		.map(|root| format!(", in a {} window", size_text(&root)))
		.unwrap_or_default();
	let frame_words = frame.map_or_else(|| "not laid out".to_owned(), frame_text);
	let content = |row: Element| {
		row.class("min-h-8 flex-row items-center gap-1 border-b px-1")
			.class(LINE)
			.class(if shown { "bg-[var(--dt-mark)]" } else { "" })
			.child(
				View()
					.class("flex-1 min-w-0 flex-row items-center gap-2")
					.child(platform_dot(live))
					.child(
						// The platform on top and the device under it, so
						// a narrow inspector never cuts either.
						View()
							.class("min-w-[5.5rem] shrink py-1")
							.child(
								Text(platform)
									.class(
										"self-start text-[15px] leading-tight text-[var(--dt-ink)]",
									)
									.class(if shown { "" } else { LINK_RULE }),
							)
							.children(
								(!device.is_empty())
									.then(|| Text(device.clone()).class(HINT).class("truncate")),
							),
					)
					.children(shown.then(|| Text("here").class(DATA_QUIET).class("shrink-0"))),
			)
			.children((0..4).map(cell))
			.child(
				Text(if shown { "" } else { "→" })
					.class(MONO)
					.class("w-4 shrink-0 text-end text-[13px] text-[var(--dt-quiet)]")
					.aria_hidden(true),
			)
	};

	match switch {
		None => content(View().role(Role::Group))
			.aria_label(format!("{label}, this session: {frame_words}")),
		Some(id) => content(Pressable(format!(
			"Show on {label}: {frame_words}{screen}{}",
			if differs { ", differs from here" } else { "" }
		)))
		.class("cursor-pointer hover:bg-[var(--dt-paper)]")
		.on_press(move || store::compare(&id)),
	}
}

fn classes_editor(model: &Model, live: &Live, node: &Node) -> Element {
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
			.class(FIELD_MONO)
			.class("min-h-16")
			.accessibility_label("Classes")
			.placeholder("No classes")
			.aria_description("Ctrl+Enter or ⌘Enter applies; Escape puts the current classes back.")
			.value(draft)
			.enabled(editable)
			.on_change(store::edit_classes)
			.on_key(|key| {
				if key.key == "Enter" && key.is_primary() {
					store::apply_classes();
					EventOutcome::Handled
				} else if key.key == "Escape" && store::peek(|model| model.drafts.classes.is_some())
				{
					store::reset_classes();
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
			.on_press(store::apply_classes);
		let state = match (&applied, changed) {
			(Some(_), true) => Some(status_line(
				Tone::Info,
				Status("Waiting for the app…").class(HINT),
			)),
			(None, true) => Some(Text("Not applied yet").class(HINT)),
			(Some(before), false) if before.split_whitespace().ne(current.split_whitespace()) => {
				Some(status_line(
					Tone::Good,
					Status(format!(
						"Applied in {}. Your source still has the old classes.",
						live.label()
					))
					.class(format!("text-[13px] {}", state_text(Tone::Good))),
				))
			}
			_ => None,
		};
		let revert = applied
			.filter(|before| !changed && before.split_whitespace().ne(current.split_whitespace()))
			.map(|_| {
				Button("Revert")
					.class(BUTTON_QUIET)
					.aria_description("Put back the classes your source gives this element.")
					.on_press(store::revert_classes)
			});
		body.push(
			View()
				.class("flex-row flex-wrap items-center gap-2")
				.child(if changed {
					primary(apply)
				} else {
					apply.class(style::BUTTON_OFF)
				})
				.children(changed.then(|| {
					let id = node.id.clone();
					let key = node.key.clone();
					let _ = (id, key);
					Button("Reset")
						.class(BUTTON_QUIET)
						.aria_description("Put back the element's current classes.")
						.on_press(store::reset_classes)
				}))
				.children(revert),
		);
		body.extend(state);
	} else {
		body.push(Text("This session can't change classes.").class(HINT));
	}

	section("CLASSES", body)
}

fn styles_panel(model: &Model, live: &Live) -> Vec<Element> {
	let Some(node) = model.node() else {
		return vec![empty(
			"Nothing selected",
			"Select an element to see its styles.",
			None,
		)];
	};

	if node.classes.is_empty() {
		return vec![empty(
			"No classes",
			&format!("This {} has no classes.", node.kind),
			None,
		)];
	}

	if node.styles.is_empty() {
		let reason = if live.has(Capability::Styles) {
			"None of its classes apply here."
		} else {
			"This session doesn't explain its styles; these are its classes."
		};
		return vec![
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
	let rules = View()
		.class("rounded-xl border bg-[var(--dt-surface)]")
		.class(LINE)
		.children(node.styles.iter().enumerate().map(|(index, rule)| {
			View()
				.class("flex-row gap-3 px-3 py-2")
				.class(if index > 0 { "border-t" } else { "" })
				.class(LINE)
				.child(
					View()
						.class("w-32 shrink-0 gap-1")
						.child(
							Text(format!(".{}", rule.class))
								.class(DATA)
								.class("truncate"),
						)
						.children(rule.variant.clone().map(|variant| {
							Text(format!("{variant}:"))
								.class(DATA_QUIET)
								.class("self-start rounded-full bg-[var(--dt-sunken)] px-1.5")
						})),
				)
				.child(
					View().class("flex-1 min-w-0 gap-0.5").children(
						rule.declarations
							.split(';')
							.map(str::trim)
							.filter(|declaration| !declaration.is_empty())
							.map(declaration),
					),
				)
		}));

	let mut sections = vec![
		Text(if inactive.is_empty() {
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
					.children(inactive.into_iter().map(|class| chip(class))),
			],
		));
	}

	let counterparts = model.counterparts();
	if !counterparts.is_empty() {
		sections.push(section(
			"ON OTHER PLATFORMS",
			counterparts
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
						(true, true, false) => "all classes apply",
						(false, true, false) => "other classes, all apply",
						(_, false, false) => "not active:",
					};
					View()
						.class("min-h-7 flex-row items-center gap-2")
						.child(platform_dot(counterpart.session))
						.child(Text(counterpart.session.label()).class("shrink-0 text-[15px]"))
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
				})
				.collect(),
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
		.class("flex-row flex-wrap items-center gap-x-1 pl-3")
		.aria_label(format!("{property}: {value};"))
		.child(Text(format!("{}:", property.trim())).class(CODE_QUIET))
		.children(swatch(value))
		.child(Text(format!("{value};")).class(DATA))
		.children(pixels.map(|pixels| Text(pixels).class(DATA_QUIET)))
}

/// A small square filled with `value` when it is a hex colour.
fn swatch(value: &str) -> Option<Element> {
	let hex = value.strip_prefix('#')?;
	let valid = matches!(hex.len(), 3 | 4 | 6 | 8) && hex.chars().all(|c| c.is_ascii_hexdigit());
	valid.then(|| {
		View()
			.class("size-3 shrink-0 rounded-sm border")
			.class(LINE)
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

fn unsupported(what: &str) -> Element {
	padded(vec![empty(
		"Not reported",
		&format!("This session doesn't report {what}."),
		None,
	)])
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
}

/// A row that isn't an item, such as a guest reload between calls.
enum Line {
	Item(Item),
	Marker(Element),
}

/// The app's list views: a toolbar, a list of items with fixed column
/// names, and the picked item's details beside it, as the tree sits beside
/// the inspector.
fn list_detail(
	model: &Model,
	panel: Panel,
	toolbar: Element,
	columns: Option<Element>,
	lines: Vec<Line>,
	detail: impl FnOnce(&str) -> (Element, Vec<Element>),
) -> Element {
	// A toolbar filter keeps the items in its status, and drops the
	// markers between them.
	let filter = model.filters.get(&panel).filter(|status| {
		lines
			.iter()
			.any(|line| matches!(line, Line::Item(item) if item.status.as_ref() == Some(*status)))
	});
	let lines: Vec<Line> = match filter {
		Some(status) => lines
			.into_iter()
			.filter(|line| matches!(line, Line::Item(item) if item.status.as_ref() == Some(status)))
			.collect(),
		None => lines,
	};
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
	let focus = FocusRequest::new();
	let name = panel.label();

	let rows = lines.into_iter().map(|line| match line {
		Line::Marker(marker) => marker,
		Line::Item(item) => {
			let on = picked.as_deref() == Some(item.key.as_str());
			let key = item.key.clone();
			let order = keys.clone();
			let mut row = Pressable(item.label)
				.role(Role::Option)
				.aria_selected(on)
				.tab_index(if on { 0 } else { -1 })
				.class("relative min-h-8 min-w-0 shrink-0 flex-row items-center gap-3 overflow-hidden border-b px-4 cursor-pointer")
				.class(LINE)
				// The ink edge means selected and nothing else; a failed or
				// slow row says so with its wash and its icon and word.
				.class(match (on, item.tone) {
					(true, _) => "bg-[var(--dt-mark)]",
					(false, Some(Tone::Bad)) => "bg-[var(--dt-bad-wash)]",
					(false, Some(Tone::Warn)) => "bg-[var(--dt-warn-wash)]",
					(false, _) => "hover:bg-[var(--dt-surface)]",
				})
				.children(on.then(|| {
					View()
						.class("absolute left-0 top-0 bottom-0 w-1 bg-[var(--dt-ink)]")
						.aria_hidden(true)
				}))
				.children(item.cells)
				.on_press(move || store::pick_item(panel, &key))
				.on_key({
					let focus = focus;
					let at = order.iter().position(|key| *key == item.key).unwrap_or(0);
					move |press| {
						let next = match press.key.as_str() {
							"ArrowDown" => (at + 1).min(order.len() - 1),
							"ArrowUp" => at.saturating_sub(1),
							"Home" => 0,
							"End" => order.len() - 1,
							_ => return EventOutcome::Unhandled,
						};
						store::pick_item(panel, &order[next]);
						focus.request();
						EventOutcome::Handled
					}
				});

			if on {
				row = row.focus_on(&focus);
			}

			row
		}
	});

	let list = View()
		.class(style::LIST_PANE)
		.child(toolbar)
		.children(columns)
		.child(
			ScrollView()
				.class("flex-1")
				.child(View().role(Role::ListBox).aria_label(name).children(rows)),
		);

	let Some(picked) = picked else {
		return list;
	};
	let (title, body) = detail(&picked);

	View()
		.class("flex-1 min-h-0 flex-row max-[899px]:flex-col")
		.child(list)
		.child(
			View()
				.role(Role::Complementary)
				.aria_label(format!("{name}: details"))
				.class(style::SIDE_PANE)
				.child(View().class(style::STRIP).child(title).child(said(model)))
				.child(
					ScrollView()
						.class("flex-1 p-4")
						.child(View().class("gap-6").children(body)),
				),
		)
}

/// A list view's toolbar: what it holds, and its action. Its words give
/// way before its controls do, and nothing in it is cut at the strip's
/// edge.
fn toolbar(children: Vec<Element>) -> Element {
	View()
		.class(style::STRIP)
		.class("min-w-0 gap-3")
		.children(children)
}

/// The fixed row of column names above a list. Like the rows, it never
/// scrolls sideways: columns that don't fit are hidden at narrower widths.
fn columns(names: &[(&str, &str)]) -> Element {
	column_row(
		names
			.iter()
			.map(|(name, width)| column(name, width))
			.collect(),
	)
}

/// One column's name.
fn column(name: &str, width: &str) -> Element {
	Text(name.to_owned())
		.class(HINT)
		.class("truncate")
		.class(width.to_owned())
}

/// The row that holds a list's column names.
fn column_row(cells: Vec<Element>) -> Element {
	View()
		.class("min-h-7 min-w-0 shrink-0 flex-row items-center gap-3 overflow-hidden border-b bg-[var(--dt-surface)] px-4")
		.class(LINE)
		.aria_hidden(true)
		.children(cells)
}

fn route_view(model: &Model, live: &Live) -> Vec<Element> {
	let route = live.view.route.clone();
	let mut sections = vec![section(
		"CURRENT ROUTE",
		vec![match &route {
			Some(route) => Text(route.clone()).class(style::DATA_TITLE),
			None => Text("This session hasn't reported a route.").class(HINT),
		}],
	)];

	if live.has(Capability::Navigation) {
		sections.push(section(
			"GO TO",
			vec![
				View()
					.class("flex-row flex-wrap items-center gap-2 max-w-xl")
					.child(
						TextInput()
							.class(FIELD_MONO)
							.class("flex-1 min-w-48")
							.accessibility_label("Go to route")
							.placeholder("/settings")
							.value(model.drafts.route.clone().or(route).unwrap_or_default())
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

	vec![
		View()
			.class(CARD)
			.class("max-w-2xl gap-6 p-4")
			.children(sections),
	]
}

/// A view's items counted by status: the count, then a pill for each
/// status with its count inside, which shows only those items.
fn tally(
	model: &Model,
	panel: Panel,
	count: usize,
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

	let filter = model.filters.get(&panel);
	std::iter::once(
		Text(plural(count, words.0, words.1))
			.class(BODY)
			.class("shrink-0"),
	)
	.chain(tally.into_iter().map(|(status, count)| {
		let on = filter == Some(&status);
		filter_pill(panel, &status, format!("{count} {status}"), on)
	}))
	.collect()
}

/// A status pill that shows only the items in its status, or all of them
/// again.
fn filter_pill(panel: Panel, status: &str, text: String, on: bool) -> Element {
	let tone = tone_of(status);
	let pick = status.to_owned();
	Pressable(text.clone())
		.aria_pressed(on)
		.aria_description(if on {
			"Showing only these. Press to show everything."
		} else {
			"Show only these."
		})
		.class(
			"min-h-7 shrink-0 flex-row items-center gap-1 rounded-full border px-2 cursor-pointer",
		)
		.class(match (on, tone) {
			(true, _) => "border-[var(--dt-ink)] bg-[var(--dt-mark)]",
			(false, Tone::Good) => "border-[var(--dt-good)] hover:bg-[var(--dt-surface)]",
			(false, Tone::Warn) => "border-[var(--dt-warn)] hover:bg-[var(--dt-surface)]",
			(false, Tone::Bad) => "border-[var(--dt-bad)] hover:bg-[var(--dt-surface)]",
			(false, Tone::Info) => "border-[var(--dt-control-line)] hover:bg-[var(--dt-surface)]",
		})
		.child(icon(tone))
		.child(
			Text(text)
				.class(MONO)
				.class("text-[12px] leading-none")
				.class(state_text(tone)),
		)
		.on_press(move || store::filter(panel, (!on).then_some(pick.as_str())))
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

	/// The list's columns: their names and widths. The type gives way
	/// first, then the counts.
	const fn columns(self) -> &'static [(&'static str, &'static str)] {
		match self {
			Self::Query => &[
				("Status", "w-40 shrink-0"),
				("Key", "w-36 shrink-0"),
				("Type", "w-40 shrink-0 max-[1599px]:hidden"),
				("Data", "min-w-0 flex-1"),
				("Obs", "w-10 shrink-0 text-end max-[1099px]:hidden"),
				("Updated", "w-20 shrink-0 text-end max-[1279px]:hidden"),
			],
			Self::Mutation => &[
				("Status", "w-24 shrink-0"),
				("Name", "w-48 shrink-0"),
				("Type", "min-w-0 flex-1"),
				("Submitted", "w-20 shrink-0 text-end"),
			],
			Self::Form => &[
				("Status", "w-32 shrink-0"),
				("Name", "w-40 shrink-0"),
				("Type", "w-40 shrink-0 max-[1279px]:hidden"),
				("Values", "min-w-0 flex-1"),
			],
			Self::State => &[
				("Name", "w-48 shrink-0"),
				("Type", "w-40 shrink-0 max-[1279px]:hidden"),
				("Value", "min-w-0 flex-1"),
			],
		}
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
fn clock(model: &Model, epoch_ms: u64) -> String {
	let seconds =
		i64::try_from(epoch_ms / 1000).unwrap_or(0) + i64::from(model.utc_offset_minutes) * 60;
	let day = seconds.rem_euclid(86_400);
	format!("{:02}:{:02}:{:02}", day / 3600, day % 3600 / 60, day % 60)
}

/// A value's JSON on one line, for its row.
fn preview(kind: Kind, value: &Value) -> String {
	if value.truncated {
		return "too large to show".to_owned();
	}

	match shown_json(kind, value) {
		Some(json) => {
			let mut parts = Vec::new();
			inline_parts(json, &mut parts);
			parts.into_iter().map(|(_, text)| text).collect()
		}
		None if kind == Kind::Query => "no data yet".to_owned(),
		None => String::new(),
	}
}

/// One value on a list: its state, name, type, and what it holds.
fn value_item(model: &Model, kind: Kind, name: &str, value: &Value) -> Item {
	let status = value_status(kind, value);
	let tone = status.as_deref().map(tone_of);
	let stale = kind == Kind::Query && json_bool(value, "stale") == Some(true);
	let fetching = json_str(value, "fetch_status").filter(|fetch| *fetch != "idle");
	let errors = form_errors(value).len();
	let short = short_type(&value.type_name);
	let width = |index: usize| kind.columns()[index].1;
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
	cells.push(
		Text(name.to_owned())
			.class(DATA)
			.class(width(at))
			.class("truncate"),
	);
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
		_ => cells.push(
			Text(preview(kind, value))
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
			Text(
				epoch(value, "data_updated_at")
					.map_or_else(|| "–".to_owned(), |at| clock(model, at)),
			)
			.class(DATA_QUIET)
			.class(width(5)),
		);
	}

	let label = [
		Some(name.to_owned()),
		status.clone(),
		stale.then(|| "stale".to_owned()),
		fetching.map(str::to_owned),
		Some(short),
	]
	.into_iter()
	.flatten()
	.collect::<Vec<_>>()
	.join(", ");

	Item {
		key: name.to_owned(),
		label,
		tone,
		status,
		cells,
	}
}

/// What a value reports about itself, as rows of facts.
fn value_facts(model: &Model, kind: Kind, value: &Value) -> Vec<(&'static str, String)> {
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
				rows.push(("Fetching", fetch.to_owned()));
			}
			if let Some(observers) = json_u64(value, "observers") {
				rows.push(("Observers", observers.to_string()));
			}
			if let Some(at) = epoch(value, "data_updated_at") {
				rows.push(("Updated", clock(model, at)));
			}
			if let Some(failures) = failures {
				rows.push(("Failures", failures.to_string()));
			}
		}
		Kind::Mutation => {
			if let Some(at) = epoch(value, "submitted_at") {
				rows.push(("Submitted", clock(model, at)));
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

/// A value's details: its failure, its facts, its actions, then what it
/// holds.
fn value_detail(
	model: &Model,
	kind: Kind,
	name: &str,
	value: &Value,
	actions: Option<Element>,
	body: Option<Element>,
) -> (Element, Vec<Element>) {
	let status = value_status(kind, value);
	let title = View()
		.class("flex-1 min-w-0 flex-row items-center gap-2")
		.child(
			Heading(2, name.to_owned())
				.class(style::PANE_TITLE)
				.class("min-w-0 shrink truncate"),
		)
		.children(status.as_deref().map(status_tag));
	let mut sections = Vec::new();

	if status.as_deref() == Some("error") {
		let failures = json_u64(value, "failure_count").unwrap_or(1).max(1);
		let when = epoch(value, "error_updated_at").map(|at| clock(model, at));
		sections.push(match json_str(value, "error") {
			Some(error) => failure(error),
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

	sections.push(facts(&value_facts(model, kind, value)));
	sections.extend(actions);

	let errors = form_errors(value);
	if !errors.is_empty() {
		sections.push(section(
			"ERRORS",
			errors
				.into_iter()
				.map(|(field, why)| {
					View()
						.class("flex-row items-start gap-2")
						.child(
							View()
								.class("h-[22px] justify-center")
								.child(icon(Tone::Warn)),
						)
						.child(Text(field).class(DATA).class("shrink-0 leading-[22px]"))
						.child(Text(why).class(BODY).class("min-w-0 flex-1"))
				})
				.collect(),
		));
	}

	sections.extend(body);
	(title, sections)
}

/// The app's queries, mutations, forms or named state: a list beside the
/// picked one's details.
fn value_view(model: &Model, live: &Live, kind: Kind) -> Element {
	let (values, capability, empty_title, hint) = match kind {
		Kind::Query => (
			&live.view.queries,
			Capability::Queries,
			"No queries yet",
			"Queries appear here as the app runs them.",
		),
		Kind::Mutation => (
			&live.view.mutations,
			Capability::Mutations,
			"No mutations yet",
			"Mutations appear here when the app runs one.",
		),
		Kind::Form => (
			&live.view.forms,
			Capability::Forms,
			"No forms yet",
			"Track a form with devtools::track_form to see its values here.",
		),
		Kind::State => (
			&live.view.state,
			Capability::State,
			"No named state yet",
			"Name a signal with devtools::expose to see it here.",
		),
	};

	if !live.has(capability) {
		return unsupported(if kind == Kind::State {
			"named state"
		} else {
			kind.words().1
		});
	}

	if values.is_empty() {
		return padded(vec![empty(empty_title, hint, None)]);
	}

	let editable = live.has(Capability::Editing);
	let panel = kind.panel();
	let head = match kind {
		Kind::State => vec![Text(plural(values.len(), "named value", "named values")).class(BODY)],
		_ => tally(
			model,
			panel,
			values.len(),
			kind.words(),
			values
				.values()
				.filter_map(|value| value_status(kind, value)),
		),
	};

	list_detail(
		model,
		panel,
		toolbar(head),
		Some(columns(kind.columns())),
		values
			.iter()
			.map(|(name, value)| Line::Item(value_item(model, kind, name, value)))
			.collect(),
		|name| {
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
				.accessibility_label(format!("Edit {name}"))
				.focus_on(&focus)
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
						vec![Text(read_only.unwrap_or("No data yet.").to_owned()).class(HINT)],
					),
				}),
			};

			value_detail(model, kind, name, value, actions, body)
		},
	)
}

fn status_of(value: &Value) -> Option<&str> {
	value.json.get("status").and_then(serde_json::Value::as_str)
}

/// What the last action did, said politely and shown at the end of the
/// pane's strip.
fn said(model: &Model) -> Element {
	// The live region is always there, so what it says is announced.
	Status(model.said.clone().unwrap_or_default())
		.class(DATA_QUIET)
		.class("min-w-0 shrink truncate text-end")
}

/// A callout: an opaque fill, a coloured edge rule, an icon and the words.
fn callout(tone: Tone, words: &str) -> Element {
	callout_frame(tone).child(Text(words.to_owned()).class(BODY).class("min-w-0 flex-1"))
}

/// A failure the app reported: the state word, then its own message in
/// the mono face.
fn failure(message: &str) -> Element {
	callout_frame(Tone::Bad)
		.child(
			Text("Failed")
				.class("shrink-0 text-[15px] leading-normal")
				.class(state_text(Tone::Bad)),
		)
		.child(
			Text(message.to_owned())
				.class(DATA)
				.class("min-w-0 flex-1 leading-[22px]"),
		)
}

/// A callout's fill, edge rule and icon, centred on the first line of
/// what follows.
fn callout_frame(tone: Tone) -> Element {
	View()
		.class("relative flex-row items-start gap-2 overflow-hidden rounded-lg py-2 pl-3 pr-3")
		.class(match tone {
			Tone::Bad => "bg-[var(--dt-bad-wash)]",
			Tone::Warn => "bg-[var(--dt-warn-wash)]",
			Tone::Good => "bg-[var(--dt-good-wash)]",
			Tone::Info => "bg-[var(--dt-sunken)]",
		})
		.child(
			View()
				.class("absolute left-0 top-0 bottom-0 w-1")
				.class(match tone {
					Tone::Bad => "bg-[var(--dt-bad)]",
					Tone::Warn => "bg-[var(--dt-warn)]",
					Tone::Good => "bg-[var(--dt-good)]",
					Tone::Info => "bg-[var(--dt-control-line)]",
				})
				.aria_hidden(true),
		)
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
	if !live.has(Capability::Calls) && !live.has(Capability::Rpc) {
		return unsupported("plugin or server calls");
	}

	let moments = model.calls();

	if moments.is_empty() {
		return padded(vec![empty(
			"No calls yet",
			"Plugin calls and server functions appear here as the app makes them.",
			None,
		)]);
	}

	let calls: Vec<CallFacts<'_>> = moments.iter().filter_map(call_facts).collect();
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

	let lines = moments
		.iter()
		.rev()
		.filter_map(|moment| match moment {
			Moment::Reload(at) => Some(Line::Marker(reload_row(*at))),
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
				let label = format!(
					"{name}, {}, {}, started at {}{}",
					call.kind,
					call.status,
					seconds(call.started),
					took.map_or_else(
						|| format!(
							", running for at least {} ms",
							end.saturating_sub(call.started)
						),
						|took| format!(", took {took} ms")
					)
				);
				Line::Item(Item {
					key: call.key.clone(),
					label,
					tone: Some(tone),
					status: Some(call.status.clone()),
					cells: vec![
						Text(secs(call.started))
							.class(CODE_QUIET)
							.class("w-20 shrink-0 text-end tabular-nums"),
						Text(name).class(DATA).class(CALL_COLUMN).class("truncate"),
						View()
							.class("w-24 shrink-0 flex-row items-center")
							.child(status_line(
								tone,
								Text(call.status.clone())
									.class(MONO)
									.class(format!("text-[12px] {}", state_text(tone))),
							)),
						Text(took.map_or_else(
							|| format!("≥{}", end.saturating_sub(call.started)),
							|took| took.to_string(),
						))
						.class(if took.is_some() { DATA } else { CODE_QUIET })
						.class("w-14 shrink-0 text-end tabular-nums"),
						timeline(
							percent(call.started),
							percent(ran_from),
							percent(until),
							tone,
							call.finished.is_none(),
						)
						.class(TIMELINE_COLUMN),
						Text(call.sent.map_or_else(|| "–".to_owned(), bytes))
							.class(DATA_QUIET)
							.class("w-16 shrink-0 text-end max-[1599px]:hidden"),
						Text(call.back.map_or_else(|| "–".to_owned(), bytes))
							.class(DATA_QUIET)
							.class("w-16 shrink-0 text-end max-[1599px]:hidden"),
					],
				})
			}),
		})
		.collect();

	let head = tally(
		model,
		Panel::Calls,
		calls.len(),
		("call", "calls"),
		calls
			.iter()
			.map(|call| call.status.clone())
			.filter(|status| tone_of(status) != Tone::Good),
	);

	list_detail(
		model,
		Panel::Calls,
		toolbar(head),
		Some(column_row(vec![
			column("Start (s)", "w-20 shrink-0 text-end"),
			column("Call", CALL_COLUMN),
			column("Status", "w-24 shrink-0"),
			column("ms", "w-14 shrink-0 text-end"),
			// The axis the bars share: where it starts and where it ends.
			View()
				.class(TIMELINE_COLUMN)
				.class("flex-row items-center justify-between gap-2")
				.child(Text(secs(start)).class(HINT).class("tabular-nums"))
				.child(
					Text(format!("{} s", secs(end)))
						.class(HINT)
						.class("tabular-nums"),
				),
			column("Sent", "w-16 shrink-0 text-end max-[1599px]:hidden"),
			column("Back", "w-16 shrink-0 text-end max-[1599px]:hidden"),
		])),
		lines,
		|key| {
			let Some(call) = calls.iter().find(|call| call.key == key) else {
				return (View(), Vec::new());
			};
			call_detail(call, &calls)
		},
	)
}

/// The calls list's name column: room for a name, and all the room there
/// is once the timeline gives way.
const CALL_COLUMN: &str = "w-56 min-w-0 shrink max-[999px]:flex-1";
/// The calls list's timeline column: the widest, as in a network panel.
const TIMELINE_COLUMN: &str = "min-w-32 flex-1 max-[999px]:hidden";

/// A bar on the calls' shared time axis: blank until the call started, a
/// quiet stretch while it waited for the host, then its run in its tone. A
/// call still running runs to the axis's end with an open end, and is
/// never thinner than 3%.
fn timeline(start: u64, ran: u64, end: u64, tone: Tone, open: bool) -> Element {
	let waited = ran.saturating_sub(start);
	let run = end.saturating_sub(ran).max(if open { 3 } else { 1 });
	let start = start.min(100 - run.min(100));
	View()
		.class("h-1.5 flex-row overflow-hidden rounded-full bg-[var(--dt-sunken)]")
		.data("track", "")
		.aria_hidden(true)
		.child(View().class(format!("h-full shrink-0 w-[{start}%]")))
		.children((waited > 0).then(|| {
			View().class(format!(
				"h-full shrink-0 w-[{waited}%] bg-[var(--dt-control-line)]"
			))
		}))
		.child(
			View()
				.class(format!("h-full shrink-0 w-[{run}%]"))
				.data("bar", "")
				.class(if open {
					"rounded-l-full"
				} else {
					"rounded-full"
				})
				.class(match tone {
					Tone::Bad => "bg-[var(--dt-bad)]",
					Tone::Warn => "bg-[var(--dt-warn)]",
					Tone::Info => "bg-[var(--dt-control-line)]",
					Tone::Good => "bg-[var(--dt-mint)]",
				}),
		)
}

/// A call's details: what it is, its phases, its sizes, and for a server
/// function, its other attempts.
fn call_detail(call: &CallFacts<'_>, calls: &[CallFacts<'_>]) -> (Element, Vec<Element>) {
	let tone = tone_of(&call.status);
	let title = View()
		.class("flex-1 min-w-0 flex-row items-center gap-2")
		.child(
			Heading(2, call.name.clone())
				.class(style::PANE_TITLE)
				.class("min-w-0 shrink truncate"),
		)
		.child(status_tag(&call.status));
	let ms = |from: u64, to: Option<u64>| to.map(|to| format!("{} ms", to.saturating_sub(from)));
	let mut phases = vec![("Started", seconds(call.started))];

	if let Some(waited) = ms(call.started, call.running) {
		phases.push(("Waited", format!("{waited} for the host")));
	}
	match call.finished {
		Some(finished) => phases.push((
			if call.running.is_some() {
				"Ran"
			} else {
				"Took"
			},
			format!(
				"{} ms",
				finished.saturating_sub(call.running.unwrap_or(call.started))
			),
		)),
		None => phases.push(("Ran", "still running".to_owned())),
	}
	if let (Some(finished), Some(taken)) = (call.finished, call.taken) {
		phases.push((
			"Read",
			format!("{} ms after it answered", taken.saturating_sub(finished)),
		));
	}
	if call.sent.is_some() || call.back.is_some() {
		phases.push((
			"Sizes",
			format!(
				"{} sent, {} back",
				call.sent.map_or_else(|| "–".to_owned(), bytes),
				call.back.map_or_else(|| "–".to_owned(), bytes)
			),
		));
	}

	let mut body = vec![Text(call.kind).class(HINT)];

	if let Some((error, _)) = call.attempt.filter(|(error, _)| !error.is_empty()) {
		body.push(failure(error));
	} else if let Some(error) = call.error {
		body.push(failure(error));
	} else if tone == Tone::Bad {
		body.push(callout(Tone::Bad, "The call answered with an error."));
	}

	if let Some(late) = call.late {
		body.push(callout(
			Tone::Warn,
			&format!(
				"The host answered {} after the call was cancelled; the answer was dropped.",
				seconds(late.saturating_sub(call.finished.unwrap_or(late)))
			),
		));
	}

	body.push(section(
		"TIMING",
		vec![facts(
			&phases
				.iter()
				.map(|(name, value)| (*name, value.clone()))
				.collect::<Vec<_>>(),
		)],
	));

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

	(title, body)
}

fn commits_view(model: &Model, live: &Live) -> Element {
	if !live.has(Capability::Commits) {
		return unsupported("commits");
	}

	let mut head = Vec::new();

	if live.has(Capability::Profiling) {
		let on = live.profiling;
		let toggle = Button(if on {
			"Stop profiling"
		} else {
			"Start profiling"
		})
		.aria_pressed(on)
		.on_press(move || store::profile(!on));
		head.push(if on {
			toggle.class(BUTTON_ON).class("min-h-7")
		} else {
			primary_strip(toggle)
		});
		if on {
			head.push(status_line(
				Tone::Info,
				Status("Recording").class("text-[13px] text-[var(--dt-ink)]"),
			));
		}
	}

	let moments = model.commits();
	let commits: Vec<_> = live.view.commits.iter().collect();

	if commits.is_empty() && moments.is_empty() {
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
	let mut costs: Vec<u64> = commits.iter().map(|commit| cost(commit)).collect();
	costs.sort_unstable();
	let median = costs.get(costs.len() / 2).copied().unwrap_or(0);
	let slowest = costs.last().copied().unwrap_or(0).max(1);
	let is_slow = |total: u64| median > 0 && total >= median * 2 && total >= 500;
	let slow_count = costs.iter().filter(|total| is_slow(**total)).count();
	let timed = median > 0;

	let lines: Vec<Line> = moments
		.iter()
		.rev()
		.filter_map(|moment| match moment {
			Moment::Commit(commit) => {
				let total = cost(commit);
				let slow = is_slow(total);
				let layout = commit.layout_us.unwrap_or(0);
				let apply = commit.apply_us.unwrap_or(0);
				let layout_share = layout * 100 / slowest;
				let apply_share = apply * 100 / slowest;
				let ms = |us: Option<u64>| us.map_or_else(|| "–".to_owned(), ms2);
				let mut label = format!(
					"Commit #{}, at {}, {}",
					commit.seq,
					seconds(commit.at_ms),
					plural(commit.mutations, "mutation", "mutations"),
				);
				if timed {
					label.push_str(&format!(
						", layout {} ms, apply {} ms, total {} ms",
						ms(commit.layout_us),
						ms(commit.apply_us),
						ms2(total)
					));
				}
				if slow {
					label.push_str(", slow");
				}
				Some(Line::Item(Item {
					key: format!("commit-{}", commit.seq),
					label,
					tone: slow.then_some(Tone::Warn),
					status: slow.then(|| "slow".to_owned()),
					cells: vec![
						Text(format!("#{}", commit.seq))
							.class(DATA)
							.class(COMMIT_COLUMNS[0].1),
						Text(secs(commit.at_ms))
							.class(CODE_QUIET)
							.class(COMMIT_COLUMNS[1].1)
							.class("tabular-nums"),
						Text(commit.mutations.to_string())
							.class(DATA)
							.class(COMMIT_COLUMNS[2].1)
							.class("tabular-nums"),
						Text(ms(commit.layout_us))
							.class(DATA)
							.class(COMMIT_COLUMNS[3].1)
							.class("tabular-nums"),
						Text(ms(commit.apply_us))
							.class(DATA)
							.class(COMMIT_COLUMNS[4].1)
							.class("tabular-nums"),
						// A slow total says so with the warn mark beside it.
						View()
							.class(COMMIT_COLUMNS[5].1)
							.class("flex-row items-center justify-end gap-1")
							.children(slow.then(|| icon(Tone::Warn)))
							.child(
								Text(if timed { ms2(total) } else { "–".to_owned() })
									.class(DATA)
									.class("tabular-nums"),
							),
						// Phases, not states: layout in mint, apply in ink,
						// a hair of track between them.
						View()
							.class(COMMIT_COLUMNS[6].1)
							.class(
								"h-1.5 flex-row gap-px overflow-hidden rounded-full bg-[var(--dt-sunken)]",
							)
							.data("track", "")
							.aria_hidden(true)
							.children((layout_share > 0).then(|| {
								View()
									.class(format!(
										"h-full shrink-0 w-[{layout_share}%] bg-[var(--dt-mint)]"
									))
									.data("bar", "")
							}))
							.children((apply_share > 0).then(|| {
								View()
									.class(format!(
										"h-full shrink-0 w-[{apply_share}%] bg-[var(--dt-ink)]"
									))
									.data("bar", "")
							})),
					],
				}))
			}
			Moment::Reload(at) => Some(Line::Marker(reload_row(*at))),
			Moment::Call(_) | Moment::Rpc(_) => None,
		})
		.collect();

	if !commits.is_empty() {
		head.push(
			Text(plural(commits.len(), "commit", "commits"))
				.class(BODY)
				.class("shrink-0"),
		);
		if timed {
			head.push(
				Text(format!("median {} ms", ms2(median)))
					.class(DATA_QUIET)
					.class("shrink-0"),
			);
			if slow_count > 0 {
				let on = model
					.filters
					.get(&Panel::Commits)
					.is_some_and(|status| status == "slow");
				head.push(filter_pill(
					Panel::Commits,
					"slow",
					format!("{slow_count} slow"),
					on,
				));
			}
		} else {
			head.push(
				Text("Profiling times each one's layout and apply.")
					.class(HINT)
					.class("min-w-0 shrink truncate"),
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
		toolbar(head),
		Some(column_row(
			COMMIT_COLUMNS[..6]
				.iter()
				.map(|(name, width)| column(name, width))
				.chain(std::iter::once(
					// The bar's legend.
					View()
						.class(COMMIT_COLUMNS[6].1)
						.class("flex-row items-center gap-3")
						.child(legend("bg-[var(--dt-mint)]", "layout"))
						.child(legend("bg-[var(--dt-ink)]", "apply")),
				))
				.collect(),
		)),
		lines,
		|key| {
			let Some((_, commit)) = by_key.iter().find(|(id, _)| id == key) else {
				return (View(), Vec::new());
			};
			let total = cost(commit);
			let slow = is_slow(total);
			let title = View()
				.class("flex-1 min-w-0 flex-row items-center gap-2")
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
				.children(slow.then(|| status_tag("slow")));
			let mut rows = vec![
				("At", seconds(commit.at_ms)),
				("Mutations", commit.mutations.to_string()),
			];
			if timed {
				rows.push((
					"Layout",
					format!(
						"{} ms",
						commit.layout_us.map_or_else(|| "–".to_owned(), ms2)
					),
				));
				rows.push((
					"Apply",
					format!("{} ms", commit.apply_us.map_or_else(|| "–".to_owned(), ms2)),
				));
				rows.push((
					"Total",
					format!(
						"{} ms, {:.1}× the median of {} ms",
						ms2(total),
						total as f64 / median.max(1) as f64,
						ms2(median)
					),
				));
			}
			let mut body = vec![facts(&rows)];
			body.push(
				Text(if timed {
					"A commit is slow when it takes at least twice the median and at least 0.50 ms."
				} else {
					"Start profiling to time each commit's layout and apply."
				})
				.class(HINT),
			);
			(title, body)
		},
	)
}

/// The commits list's columns: their names and widths. Start and apply
/// give way first; the bar shows the split.
const COMMIT_COLUMNS: [(&str, &str); 7] = [
	("#", "w-12 shrink-0 text-end"),
	("Start (s)", "w-20 shrink-0 text-end max-[1399px]:hidden"),
	("Mutations", "w-20 shrink-0 text-end"),
	("Layout ms", "w-20 shrink-0 text-end"),
	("Apply ms", "w-20 shrink-0 text-end max-[1399px]:hidden"),
	("Total ms", "w-20 shrink-0 text-end"),
	("", "min-w-24 flex-1"),
];

/// A bar's colour and what it stands for.
fn legend(fill: &str, words: &str) -> Element {
	View()
		.class("flex-row items-center gap-1.5")
		.child(
			View()
				.class("size-2 rounded-sm")
				.class(fill.to_owned())
				.data("bar", "")
				.aria_hidden(true),
		)
		.child(Text(words.to_owned()).class(HINT))
}

fn reload_row(at_ms: u64) -> Element {
	View()
		.class("min-h-8 shrink-0 flex-row items-center gap-2 border-b bg-[var(--dt-sunken)] px-4")
		.class(LINE)
		.child(icon(Tone::Info))
		.child(Text("Guest reloaded at").class(BODY))
		.child(Text(seconds(at_ms)).class(DATA))
}

/// Microseconds as milliseconds with two decimals, for a column of them.
fn ms2(us: u64) -> String {
	format!("{}.{:02}", us / 1000, (us % 1000) / 10)
}

fn bytes(count: u64) -> String {
	if count < 1024 {
		format!("{count} B")
	} else {
		format!("{:.1} KiB", count as f64 / 1024.0)
	}
}

fn seconds(ms: u64) -> String {
	format!("{} s", secs(ms))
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

	View()
		.class("gap-2")
		.child(
			View()
				.class("min-h-8 flex-row items-center gap-3")
				.child(eyebrow(title))
				.child(Text(size).class(DATA_QUIET))
				.child(View().class("flex-1"))
				.children(hub::CAN_COPY.then(|| {
					Button("Copy")
						.class(BUTTON_QUIET)
						.accessibility_label(format!("Copy {name} as JSON"))
						.on_press(move || store::copy(&text, &copied))
				})),
		)
		.child(json_view(model, name, json))
}

/// A value as indented, coloured JSON: names and punctuation quiet, values
/// in ink, text in coral, as the tree and the styles colour them. Objects
/// and arrays over a line fold; those two levels down start folded.
fn json_view(model: &Model, name: &str, json: &serde_json::Value) -> Element {
	let mut lines = Vec::new();
	let open = |path: &str, depth: usize| (depth < 2) != model.json_toggled.contains(path);
	json_lines(json, None, name, 0, true, &open, &mut lines);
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
		.class(WELL)
		.children(lines.into_iter().take(shown).map(|line| {
			View()
				.class("min-h-5 flex-row items-start")
				.class(format!("pl-[{}px]", line.indent * 16))
				.child(match line.fold {
					Some((path, open, key)) => Pressable(if open {
						format!("Fold {key}")
					} else {
						format!("Unfold {key}")
					})
					.aria_expanded(open)
					.class("-ml-4 h-5 w-4 shrink-0 items-center justify-center rounded cursor-pointer hover:bg-[var(--dt-sunken)]")
					.child(
						Text("›")
							.class(MONO)
							.class("text-[13px] leading-none text-[var(--dt-quiet)]")
							.class(if open { "rotate-90" } else { "" }),
					)
					.on_press(move || store::toggle_json(&path)),
					None => View(),
				})
				.child(
					View().class("min-w-0 flex-1 flex-row flex-wrap").children(
						line.parts.into_iter().map(|(part, text)| {
							Text(text).class(CODE).class(match part {
								Part::Key | Part::Mark | Part::Empty => "text-[var(--dt-quiet)]",
								Part::Text => "text-[var(--dt-coral-text)]",
								Part::Number => "text-[var(--dt-ink)]",
							})
						}),
					),
				)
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
/// its key to name the fold by.
struct JsonLine {
	indent: usize,
	parts: Vec<(Part, String)>,
	fold: Option<(String, bool, String)>,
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
	key: Option<&str>,
	path: &str,
	indent: usize,
	last: bool,
	open: &dyn Fn(&str, usize) -> bool,
	lines: &mut Vec<JsonLine>,
) {
	let mut parts = Vec::new();

	if let Some(key) = key {
		parts.push((Part::Key, format!("{}: ", serde_json::Value::from(key))));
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
	let fold_name = key.map_or_else(|| "value".to_owned(), str::to_owned);

	match value {
		serde_json::Value::Array(items) if !items.is_empty() && !fits => {
			let is_open = open(path, indent);
			if is_open {
				parts.push((Part::Mark, "[".to_owned()));
				lines.push(JsonLine {
					indent,
					parts,
					fold: Some((path.to_owned(), true, fold_name)),
				});

				for (index, item) in items.iter().enumerate() {
					json_lines(
						item,
						None,
						&format!("{path}/{index}"),
						indent + 1,
						index + 1 == items.len(),
						open,
						lines,
					);
				}

				lines.push(line(vec![(Part::Mark, format!("]{comma}"))]));
			} else {
				parts.push((Part::Mark, "[…]".to_owned()));
				parts.push((
					Part::Empty,
					format!(" {}{comma}", plural(items.len(), "item", "items")),
				));
				lines.push(JsonLine {
					indent,
					parts,
					fold: Some((path.to_owned(), false, fold_name)),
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
					fold: Some((path.to_owned(), true, fold_name)),
				});

				for (index, (name, item)) in map.iter().enumerate() {
					json_lines(
						item,
						Some(name),
						&format!("{path}/{name}"),
						indent + 1,
						index + 1 == map.len(),
						open,
						lines,
					);
				}

				lines.push(line(vec![(Part::Mark, format!("}}{comma}"))]));
			} else {
				parts.push((Part::Mark, "{…}".to_owned()));
				parts.push((
					Part::Empty,
					format!(" {}{comma}", plural(map.len(), "key", "keys")),
				));
				lines.push(JsonLine {
					indent,
					parts,
					fold: Some((path.to_owned(), false, fold_name)),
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
		.class(FIELD_MONO)
		.class(format!("h-[{height}px]"))
		.accessibility_label(format!("{name} as JSON"))
		.aria_description("Ctrl+Enter or ⌘Enter saves; Escape cancels.")
		.aria_invalid(invalid.is_some())
		.value(draft.to_owned())
		.focus_on(&focus)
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
				Alert(why)
					.id(JSON_ERROR)
					.class(format!("text-[13px] {}", state_text(Tone::Bad))),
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
				})),
		)
}

// Small pieces.

/// The state a status word reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tone {
	Good,
	Warn,
	Bad,
	Info,
}

/// The tone of a status word the app reports.
fn tone_of(status: &str) -> Tone {
	match status {
		"ok" | "success" | "fresh" => Tone::Good,
		"pending" | "loading" | "fetching" | "running" | "idle" => Tone::Info,
		"cancelled" | "stale" | "slow" | "paused" => Tone::Warn,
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

/// A state's icon, in the mono face so it never falls back to another font.
fn icon(tone: Tone) -> Element {
	Text(match tone {
		Tone::Good => "✓",
		Tone::Warn => "!",
		Tone::Bad => "×",
		Tone::Info => "•",
	})
	.class(MONO)
	// The cross and the dot draw lighter than the tick, so they are set a
	// size up to weigh the same.
	.class(match tone {
		Tone::Good | Tone::Warn => "w-3 shrink-0 text-center text-[13px] leading-none",
		Tone::Bad | Tone::Info => "w-3 shrink-0 text-center text-[15px] leading-none",
	})
	.class(state_text(tone))
	.aria_hidden(true)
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

/// A pill in the tone of `status` that reads `text`.
fn tag(status: &str, text: String) -> Element {
	let tone = tone_of(status);
	View()
		.class("min-h-6 shrink-0 flex-row items-center gap-1 rounded-full border px-2")
		.class(match tone {
			Tone::Good => "border-[var(--dt-good)]",
			Tone::Warn => "border-[var(--dt-warn)]",
			Tone::Bad => "border-[var(--dt-bad)]",
			Tone::Info => "border-[var(--dt-control-line)]",
		})
		.child(icon(tone))
		.child(
			Text(text)
				.class(MONO)
				.class("text-[12px] leading-none")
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
						.class(HINT)
						.class("w-24 shrink-0"),
				)
				.child(
					Text(value.clone())
						.role(Role::Definition)
						.class(DATA)
						.class("flex-1 min-w-0"),
				)
		}))
}

fn chip(text: &str) -> Element {
	Text(text.to_owned())
		.class(DATA)
		.class("rounded-full border px-2")
		.class(LINE)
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

/// An empty state: what's missing, what to do, and the command that does it.
fn empty(title: &str, body: &str, run: Option<&str>) -> Element {
	View()
		.class("w-full max-w-md gap-2 self-center py-8")
		.child(Heading(2, title.to_owned()).class(TITLE))
		.child(Text(body.to_owned()).class(style::BODY_QUIET))
		.children(run.map(command))
}

/// A link's underline: a hairline under the words, in their colour's
/// quieter cousin, since the class subset draws no text decoration.
const LINK_RULE: &str = "border-b border-[var(--dt-control-line)]";

/// The view's one primary action: sun, on its ink offset block.
fn primary(button: Element) -> Element {
	View()
		.class(style::PRIMARY_FRAME)
		.child(View().class(style::PRIMARY_BLOCK).aria_hidden(true))
		.child(button.class(style::PRIMARY).data("primary", ""))
}

/// [`primary`] in a 40px strip.
fn primary_strip(button: Element) -> Element {
	View()
		.class(style::PRIMARY_FRAME)
		.child(View().class(style::PRIMARY_BLOCK).aria_hidden(true))
		.child(button.class(style::PRIMARY_STRIP).data("primary", ""))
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

fn shorten(text: &str, limit: usize) -> String {
	if text.chars().count() <= limit {
		return text.to_owned();
	}

	let mut short: String = text.chars().take(limit).collect();
	short.push('…');
	short
}
