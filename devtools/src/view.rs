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
use leptoskit::prelude::*;
use leptoskit_devtools_protocol::CallStatus;
use leptoskit_devtools_protocol::Capability;
use leptoskit_devtools_protocol::Frame;
use leptoskit_devtools_protocol::Node;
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
use crate::store;
use crate::style;
use crate::style::BODY;
use crate::style::BUTTON;
use crate::style::BUTTON_ON;
use crate::style::BUTTON_QUIET;
use crate::style::CARD;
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
const INLINE_JSON: usize = 56;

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
	let body = match &model.desktop {
		Some(desktop) if desktop.editing || model.hub.is_none() => connect_screen(model, desktop),
		_ => View()
			.class("flex-1 min-h-0 flex-row")
			.children((!model.embed).then(|| sidebar(model)))
			.child(main(model)),
	};

	View()
		.class(PAGE)
		.class("flex-col")
		.child(header(model))
		.children(model.notice.as_deref().map(notice))
		.child(body)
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
						.child(eyebrow("HUB ADDRESS"))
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
							Text("Run leptoskit dev in your app's folder to start the DevTools hub:")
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
							Button("Retry now")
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

	let showing_sessions = model.desktop.as_ref().is_none_or(|desktop| !desktop.editing)
		&& !model.sessions.is_empty();
	// The sessions sit in the header in the panel, which has no sidebar, and
	// in a window too narrow for one.
	let chips = showing_sessions.then(|| {
		session_strip(model).class(if model.embed {
			"flex-1"
		} else {
			"hidden max-[1099px]:flex flex-1"
		})
	});

	View()
		.role(Role::Banner)
		.class("h-12 shrink-0 flex-row items-center gap-3 border-b bg-[var(--dt-surface)] px-3")
		.class(LINE)
		.children((!model.embed).then(|| mark(20.0)))
		.children((!model.embed).then(|| {
			Heading(1, title).class("shrink-0 text-lg leading-none text-[var(--dt-ink)]")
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
						.accessibility_label(format!("leptoskit {}", hub.version))
				}),
		)
		.child(connection(model))
		.children(chips)
		.child(View().class("flex-1"))
		.children(desktop_bar)
		.child(appearance_toggle())
}

/// The change stream's state: an icon, a word, and its colour.
fn connection(model: &Model) -> Element {
	let (tone, word) = match model.connection {
		Connection::Connecting => (Tone::Info, "Connecting…"),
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

	Pressable(format!("Appearance: {current}"))
		.aria_description("Switches between the device's appearance, light, and dark.")
		.class(BUTTON_QUIET)
		.class("shrink-0")
		.child(Text("Theme").class("text-[13px] text-[var(--dt-quiet)]"))
		.child(Text(current).class("text-[13px] text-[var(--dt-ink)]"))
		.on_press(store::cycle_appearance)
}

/// The sessions as a row of chips, for the panel and narrow windows.
fn session_strip(model: &Model) -> Element {
	let shown = model.session().map(|live| live.info.hello.app.clone());
	ScrollView()
		.class("min-w-0 flex-row items-center gap-1.5")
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
	Pressable(label.clone())
		.class(
			"min-h-7 shrink-0 flex-row items-center gap-1.5 rounded-full border px-2.5 \
			 cursor-pointer",
		)
		.class(if shown {
			"border-[var(--dt-ink)] bg-[var(--dt-mark)]"
		} else {
			"border-[var(--dt-line)] hover:bg-[var(--dt-paper)]"
		})
		.aria_pressed(shown)
		.child(platform_dot(live))
		.child(Text(label).class("text-[13px] text-[var(--dt-ink)]"))
		.on_press(move || store::show(&id))
}

fn notice(message: &str) -> Element {
	View()
		.class(
			"shrink-0 flex-row items-center gap-2 border-b bg-[var(--dt-warn-wash)] px-3 py-1.5",
		)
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
	let apps = model.apps();
	let body = if apps.is_empty() {
		vec![Text("No apps are connected yet.").class(HINT)]
	} else {
		apps.into_iter()
			.map(|(app, sessions)| {
				View()
					.class("gap-1")
					.child(
						Heading(2, app)
							.class("px-2 pb-1 text-[15px] leading-snug text-[var(--dt-ink)]"),
					)
					.children(sessions.into_iter().map(|live| session_row(model, live)))
			})
			.collect()
	};

	View()
		.role(Role::Navigation)
		.aria_label("Sessions")
		.class("w-60 shrink-0 border-r bg-[var(--dt-surface)] max-[1099px]:hidden")
		.class(LINE)
		.child(
			ScrollView().class("flex-1 p-3").child(
				View()
					.class("gap-4")
					.child(eyebrow("SESSIONS").class("px-2"))
					.children(body),
			),
		)
}

fn session_row(model: &Model, live: &Live) -> Element {
	let id = live.info.id.clone();
	let shown = model.current.as_ref() == Some(&id);
	let earlier = model.superseded(live);
	let label = live.label();

	Pressable(if earlier {
		format!("{label}, an earlier load")
	} else {
		label.clone()
	})
	.class("min-h-8 flex-row items-center gap-2 rounded-lg border px-2 cursor-pointer")
	.class(if shown {
		"border-[var(--dt-ink)] bg-[var(--dt-mark)]"
	} else {
		"border-transparent hover:bg-[var(--dt-paper)]"
	})
	.aria_current(if shown { Current::True } else { Current::False })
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
	.on_press(move || store::show(&id))
}

fn platform_dot(live: &Live) -> Element {
	View()
		.class("h-2 w-2 shrink-0 rounded-full")
		.class(style::platform_tint(live.info.hello.platform))
		.aria_hidden(true)
}

// The main area: view tabs, then the view.

fn main(model: &Model) -> Element {
	let Some(live) = model.session() else {
		return View()
			.role(Role::Main)
			.class("flex-1 min-w-0 items-center justify-center p-6")
			.child(waiting(model));
	};

	let body = if model.panel.is_element() {
		elements_view(model, live)
	} else {
		app_view(model, live)
	};

	View()
		.role(Role::Main)
		.class("flex-1 min-w-0 min-h-0")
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
		return empty(
			"No apps are connected",
			"Run your app with leptoskit dev: each platform it runs on appears here.",
			Some("leptoskit dev"),
		);
	}

	empty(
		"Choose a session",
		"Pick one of the app's sessions to inspect it.",
		None,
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

	let order: Vec<Panel> = std::iter::once(Panel::Node).chain(Panel::APP).collect();
	let current = if elements_on {
		0
	} else {
		order.iter().position(|panel| *panel == model.panel).unwrap_or(0)
	};

	tab_strip("Views", tabs, focus, move |step| {
		let next = (current as isize + step).rem_euclid(order.len() as isize) as usize;
		store::panel(order[next]);
	})
	.class("h-11 border-b px-2")
	.class(LINE)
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
	match panel {
		Panel::Node | Panel::Styles | Panel::Route => true,
		Panel::Queries => live.has(Capability::Queries),
		Panel::Mutations => live.has(Capability::Mutations),
		Panel::Forms => live.has(Capability::Forms),
		Panel::State => live.has(Capability::State),
		Panel::Calls => live.has(Capability::Calls) || live.has(Capability::Rpc),
		Panel::Commits => live.has(Capability::Commits),
	}
}

/// One tab: its word, its count, and how many of those failed.
#[allow(clippy::too_many_arguments, reason = "a tab is drawn from all of these")]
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
	let mut name = label.to_owned();

	if let Some(count) = count.filter(|_| enabled) {
		name.push_str(&format!(", {count}"));
	}

	if failed > 0 {
		name.push_str(&format!(", {failed} failed"));
	}

	let mut tab = Pressable(name)
		.role(Role::Tab)
		.aria_selected(on)
		.aria_controls([controls.to_owned()])
		.tab_index(if on { 0 } else { -1 })
		.enabled(enabled)
		.class("relative h-full shrink-0 flex-row items-center gap-1.5 px-2.5")
		.class(if enabled { "cursor-pointer" } else { "" })
		.child(
			Text(label.to_owned())
				.class("text-[15px]")
				.class(if on {
					"text-[var(--dt-ink)]"
				} else {
					"text-[var(--dt-quiet)]"
				}),
		)
		.children(
			count
				.filter(|_| enabled)
				.map(|count| Text(count.to_string()).class(DATA_QUIET)),
		)
		.children((failed > 0).then(|| {
			Text(format!("×{failed}"))
				.class(MONO)
				.class("text-[12px] text-[var(--dt-bad)]")
		}))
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

/// A row of tabs that the arrow keys move along.
fn tab_strip(
	label: &str,
	tabs: Vec<Element>,
	focus: FocusRequest,
	step: impl Fn(isize) + Send + Sync + 'static,
) -> Element {
	ScrollView()
		.role(Role::TabList)
		.aria_label(label)
		.class("shrink-0 flex-row items-stretch")
		.children(tabs)
		.on_key(move |key| {
			let by = match key.key.as_str() {
				"ArrowRight" => 1,
				"ArrowLeft" => -1,
				_ => return EventOutcome::Unhandled,
			};
			step(by);
			focus.request();
			EventOutcome::Handled
		})
}

// Elements: the tree and the inspector.

fn elements_view(model: &Model, live: &Live) -> Element {
	View()
		.class("flex-1 min-h-0 flex-row max-[899px]:flex-col")
		.child(tree_column(model, live))
		.child(inspector(model, live))
}

fn tree_column(model: &Model, live: &Live) -> Element {
	View()
		.class("flex-1 min-w-0 min-h-0 max-[899px]:basis-1/2")
		.child(tree_toolbar(model, live))
		.child(ScrollView().class("flex-1 py-1").child(tree_rows(model, live)))
}

fn tree_toolbar(model: &Model, live: &Live) -> Element {
	let can_pick = live.has(Capability::Picking);
	let searching = !model.search.trim().is_empty();
	let matches = searching.then(|| model.rows().iter().filter(|row| row.matched).count());

	View()
		.class("h-12 shrink-0 flex-row items-center gap-2 border-b px-3")
		.class(LINE)
		.child(
			Button(if model.picking { "Picking…" } else { "Pick" })
				.class(if model.picking { BUTTON_ON } else { BUTTON })
				.enabled(can_pick)
				.aria_pressed(model.picking)
				.aria_description(if can_pick {
					"Choose an element in the app to select it here."
				} else {
					"This session can't pick elements."
				})
				.on_press(store::pick),
		)
		.child(
			TextInput()
				.class(FIELD)
				.class("flex-1 min-w-24")
				.accessibility_label("Search the tree")
				.placeholder("Search components, kinds, classes, text")
				.value(model.search.clone())
				.on_change(store::search),
		)
		.children(matches.map(|count| {
			Status(match count {
				1 => "1 match".to_owned(),
				count => format!("{count} matches"),
			})
			.class(DATA_QUIET)
			.class("shrink-0")
		}))
		.children(searching.then(|| {
			Button("Clear")
				.class(BUTTON_QUIET)
				.aria_label("Clear the search")
				.on_press(|| store::search(""))
		}))
		.child(
			Button("Refresh")
				.class(BUTTON)
				.aria_description("Ask the app for a fresh snapshot.")
				.on_press(store::refresh),
		)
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
		.role(Role::Tree)
		.aria_label("Element tree")
		.children(rows.iter().enumerate().map(|(index, row)| {
			let on = selected == Some(&row.node.id);
			tree_row(
				row,
				on,
				on || (!any_selected && index == 0),
				searching && !row.matched,
				&focus,
			)
		}))
		.children(
			(!searching && rows.len() == crate::model::MAX_ROWS).then(|| {
				Text(format!("{hidden} more nodes: search to narrow the tree."))
					.class(format!("px-3 py-2 {HINT}"))
			}),
		)
}

fn tree_row(row: &Row<'_>, selected: bool, focusable: bool, dimmed: bool, focus: &FocusRequest) -> Element {
	let node = row.node;
	let disclosure = if row.parent {
		let id = node.id.clone();

		Button("›")
			.class("h-6 w-5 shrink-0 items-center justify-center text-[13px] text-[var(--dt-quiet)] cursor-pointer")
			.class(MONO)
			.class(if row.collapsed { "" } else { "rotate-90" })
			.accessibility_label(if row.collapsed {
				format!("Expand {}", node.kind)
			} else {
				format!("Collapse {}", node.kind)
			})
			.aria_expanded(!row.collapsed)
			.tab_index(-1)
			.on_press(move || store::toggle(&id))
	} else {
		View().class("h-6 w-5 shrink-0")
	};

	let (id, key) = (node.id.clone(), node.key.clone());
	let tone = |colour: &'static str| if dimmed { "text-[var(--dt-quiet)]" } else { colour };
	let classes = node
		.classes
		.iter()
		.take(4)
		.map(|class| format!(".{class}"))
		.collect::<Vec<_>>()
		.join(" ");
	let more = node.classes.len().saturating_sub(4);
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
		.class("h-6 min-w-0 flex-1 flex-row items-center gap-1.5 pr-3 cursor-pointer")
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
		.children((!classes.is_empty()).then(|| {
			Text(if more > 0 {
				format!("{classes} +{more}")
			} else {
				classes
			})
			.class("min-w-0 shrink truncate text-[var(--dt-quiet)]")
		}))
		.children(text.map(|text| {
			Text(format!("“{}”", shorten(text, 48)))
				.class("min-w-0 shrink truncate")
				.class(tone("text-[var(--dt-coral-text)]"))
		}))
		.child(View().class("flex-1"))
		.children(node.frame.as_ref().map(|frame| {
			Text(size_text(frame))
				.class(DATA_QUIET)
				.class("shrink-0 max-[1279px]:hidden")
		}))
		.on_press(move || store::select(id.clone(), key.clone()))
		.on_key({
			let focus = *focus;
			move |key| {
			if store::tree_key(&key.key) {
				focus.request();
				EventOutcome::Handled
			} else {
				EventOutcome::Unhandled
			}
		}});

	if row.parent {
		item = item.aria_expanded(!row.collapsed);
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
		.children((selected || row.matched).then(|| {
			View()
				.class("absolute left-0 top-0 bottom-0 w-0.5")
				.class(if selected {
					"bg-[var(--dt-ink)]"
				} else {
					"bg-[var(--dt-mint-text)]"
				})
				.aria_hidden(true)
		}))
		.child(disclosure)
		.child(item)
}

/// A tree row's name for assistive technology and tests: the component whose
/// output starts here, the kind, its first classes, and its text.
fn row_label(node: &Node, component: Option<&str>) -> String {
	let mut label = component.map_or_else(String::new, |component| format!("<{component}> "));
	label.push_str(&node.kind);

	for class in node.classes.iter().take(3) {
		label.push_str(" .");
		label.push_str(class);
	}

	if node.classes.len() > 3 {
		label.push_str(" …");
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
		.class(
			"w-[26rem] min-[1400px]:w-[30rem] shrink-0 min-h-0 border-l \
			 max-[899px]:w-full max-[899px]:flex-1 max-[899px]:border-l-0 max-[899px]:border-t",
		)
		.class(LINE)
		.child(
			tab_strip("Inspector", tabs, focus, move |_| store::panel(other))
				.class("h-12 border-b px-2")
				.class(LINE),
		)
		.child(
			ScrollView()
				.id(INSPECTOR_PANEL)
				.role(Role::TabPanel)
				.aria_label(model.panel.label())
				.class("flex-1 p-4")
				.child(View().class("gap-5").children(match model.panel {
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

	let mut title = View()
		.class("gap-1")
		.child(
			View()
				.class("flex-row flex-wrap items-center gap-x-2")
				.child(Heading(2, node.kind.clone()).class("text-xl leading-tight"))
				.children(
					node.component
						.clone()
						.map(|component| Text(format!("<{component}>")).class(DATA)),
				),
		);

	if let Some(source) = &node.source {
		let location = format!("{}:{}:{}", source.file, source.line, source.column);
		title = title.child(
			View()
				.class("flex-row flex-wrap items-center gap-2")
				.child(Text(location).class(DATA_QUIET).class("text-[13px]"))
				.children(model.editor_url(source).map(|url| {
					Pressable("Open in editor")
						.class(BUTTON_QUIET)
						.class("min-h-7 px-1.5")
						.child(Text("Open in editor").class("text-[13px]"))
						.child(Text("↗").class(MONO).class("text-[13px]").aria_hidden(true))
						.on_press(move || store::open_in_editor(&url))
				})),
		);
	} else {
		title = title.child(
			Text("This session doesn't report where elements were created.").class(HINT),
		);
	}

	vec![
		title,
		across_platforms(model, live, node),
		classes_editor(model, live, node),
		section(
			"DETAILS",
			vec![facts(&[
				(
					"Component",
					node.component
						.clone()
						.unwrap_or_else(|| "none: built outside a #[component]".to_owned()),
				),
				("Key", node.key.as_str().to_owned()),
				("Id", node_ref_text(&node.id)),
				(
					"Frame",
					node.frame
						.as_ref()
						.map_or_else(|| "not laid out".to_owned(), frame_text),
				),
				(
					"Text",
					node.text
						.clone()
						.unwrap_or_else(|| "none".to_owned()),
				),
			])],
		),
	]
}

/// The selected element on every session of the app: where it is and how
/// big, with what differs from this session marked.
fn across_platforms(model: &Model, live: &Live, node: &Node) -> Element {
	let counterparts = model.counterparts();
	let mut card = View()
		.class(CARD)
		.child(
			View()
				.class("flex-row items-center justify-between gap-2")
				.child(eyebrow("ACROSS PLATFORMS"))
				.children((!counterparts.is_empty()).then(|| {
					Text(format!("{} sessions", counterparts.len() + 1)).class(DATA_QUIET)
				})),
		);

	if counterparts.is_empty() {
		return card.child(
			Text(
				"Run the app on another platform under the same leptoskit dev to compare this \
				 element's frame there.",
			)
			.class(HINT),
		);
	}

	let here = node.frame;
	card = card
		.child(
			View()
				.class("flex-row items-center gap-2 border-b pb-1")
				.class(LINE)
				.child(Text("Session").class(HINT).class("flex-1"))
				.child(Text("x, y").class(HINT).class("w-24 text-end"))
				.child(Text("w × h").class(HINT).class("w-24 text-end")),
		)
		.child(frame_row(live, here.as_ref(), here.as_ref(), None))
		.children(counterparts.iter().map(|counterpart| {
			let id = counterpart.session.info.id.clone();
			frame_row(
				counterpart.session,
				counterpart.node.frame.as_ref(),
				here.as_ref(),
				Some(id),
			)
		}));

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
			.class("min-h-8 flex-row items-center gap-2")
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
			.class("flex-row flex-wrap items-center gap-3 pt-1")
			.child(
				Button("Highlight everywhere")
					.class(BUTTON)
					.aria_description("Outline this element in every session of the app.")
					.on_press(store::highlight_everywhere),
			)
			.children(lit.map(|count| {
				status_line(
					Tone::Good,
					Status(if count == 1 {
						"Highlighted in 1 session".to_owned()
					} else {
						format!("Highlighted in {count} sessions")
					})
					.class(format!("text-[13px] {}", state_text(Tone::Good))),
				)
			})),
	)
}

/// One session's frame for the selected element. Another session's row
/// switches to it; a value that differs from this session's is washed and
/// marked.
fn frame_row(
	live: &Live,
	frame: Option<&Frame>,
	here: Option<&Frame>,
	switch: Option<leptoskit_devtools_protocol::SessionId>,
) -> Element {
	let shown = switch.is_none();
	let position = frame.map(|frame| (round(frame.x), round(frame.y)));
	let size = frame.map(|frame| (round(frame.width), round(frame.height)));
	let here_position = here.map(|frame| (round(frame.x), round(frame.y)));
	let here_size = here.map(|frame| (round(frame.width), round(frame.height)));
	let cell = |value: Option<(String, String)>, base: Option<(String, String)>, join: &str| {
		let differs = !shown && value != base;
		let text = value.map_or_else(
			|| "not laid out".to_owned(),
			|(a, b)| format!("{a}{join}{b}"),
		);
		View()
			.class("w-24 flex-row items-center justify-end gap-1 rounded px-1")
			.class(if differs { "bg-[var(--dt-warn-wash)]" } else { "" })
			.children(differs.then(|| {
				Text("!")
					.class(MONO)
					.class("text-[12px] text-[var(--dt-warn)]")
					.aria_hidden(true)
			}))
			.child(Text(text).class(DATA).class("tabular-nums"))
	};
	let differs = !shown && (position != here_position || size != here_size);
	let label = live.label();
	let content = |row: Element| {
		row.class("min-h-8 flex-row items-center gap-2 rounded-lg px-1")
			.child(platform_dot(live))
			.child(
				View()
					.class("flex-1 min-w-0 flex-row items-center gap-2")
					.child(Text(label.clone()).class("min-w-0 truncate text-[15px]"))
					.children(shown.then(|| {
						Text("here")
							.class(DATA_QUIET)
							.class("rounded-full bg-[var(--dt-sunken)] px-1.5")
					})),
			)
			.child(cell(position.clone(), here_position.clone(), ", "))
			.child(cell(size.clone(), here_size.clone(), " × "))
	};

	match switch {
		None => content(View()).aria_label(format!(
			"{label}, this session: {}",
			frame.map_or_else(|| "not laid out".to_owned(), frame_text)
		)),
		Some(id) => content(Pressable(format!(
			"Show on {label}: {}{}",
			frame.map_or_else(|| "not laid out".to_owned(), frame_text),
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
	let mut body = vec![
		TextArea()
			.class(FIELD_MONO)
			.class("min-h-16")
			.accessibility_label("Classes")
			.placeholder("No classes")
			.value(draft)
			.enabled(editable)
			.on_change(store::edit_classes),
	];

	if editable {
		let apply = Button("Apply classes")
			.enabled(changed)
			.aria_description("Replace this element's classes in the app.")
			.on_press(store::apply_classes);
		body.push(
			View()
				.class("flex-row items-center gap-2")
				.child(if changed {
					primary(apply)
				} else {
					apply.class(BUTTON)
				})
				.children(changed.then(|| {
					let id = node.id.clone();
					let key = node.key.clone();
					Button("Reset")
						.class(BUTTON_QUIET)
						.aria_description("Put back the element's current classes.")
						.on_press(move || store::select(id.clone(), key.clone()))
				}))
				.children(changed.then(|| Text("Not applied yet").class(HINT))),
		);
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
				.class("flex-row flex-wrap gap-1.5")
				.children(node.classes.iter().map(|class| chip(class))),
		];
	}

	let inactive: Vec<&String> = node
		.classes
		.iter()
		.filter(|class| !node.styles.iter().any(|rule| &rule.class == *class))
		.collect();
	let rules = View()
		.class("rounded-xl border bg-[var(--dt-surface)]")
		.class(LINE)
		.children(node.styles.iter().enumerate().map(|(index, rule)| {
			View()
				.class("gap-1 px-3 py-2.5")
				.class(if index > 0 { "border-t" } else { "" })
				.class(LINE)
				.child(
					View()
						.class("flex-row items-center justify-between gap-2")
						.child(Text(format!(".{}", rule.class)).class(DATA))
						.children(rule.variant.clone().map(|variant| {
							Text(format!("{variant}:"))
								.class(DATA_QUIET)
								.class("rounded-full bg-[var(--dt-sunken)] px-1.5")
						})),
				)
				.children(
					rule.declarations
						.split(';')
						.map(str::trim)
						.filter(|declaration| !declaration.is_empty())
						.map(declaration),
				)
		}));

	let mut sections = vec![
		Text(format!(
			"{} of {} classes apply here.",
			node.styles.len(),
			node.classes.len()
		))
		.class(HINT),
		rules,
	];

	if !inactive.is_empty() {
		sections.push(section(
			"NOT ACTIVE HERE",
			vec![
				View()
					.class("flex-row flex-wrap gap-1.5")
					.children(inactive.into_iter().map(|class| chip(class))),
			],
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
		.child(Text(format!("{}:", property.trim())).class(DATA_QUIET).class("text-[13px]"))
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
	let body = match model.panel {
		Panel::Route => route_view(model, live),
		Panel::Queries => queries_view(model, live),
		Panel::Mutations => values_view(
			live,
			Capability::Mutations,
			"mutations",
			"Mutations appear here when the app runs one.",
			&live.view.mutations,
		),
		Panel::Forms => values_view(
			live,
			Capability::Forms,
			"forms",
			"Track a form with devtools::track_form to see its values here.",
			&live.view.forms,
		),
		Panel::State => state_view(model, live),
		Panel::Calls => calls_view(model, live),
		Panel::Commits => commits_view(model, live),
		Panel::Node | Panel::Styles => Vec::new(),
	};

	ScrollView()
		.class("flex-1")
		.child(View().class("gap-4 p-4 max-w-[1400px] w-full").children(body))
}

/// The app's cards, two to a row where there is room.
fn cards(cards: Vec<Element>) -> Element {
	View()
		.class("grid grid-cols-1 min-[1180px]:grid-cols-2 gap-4 items-start")
		.children(cards)
}

fn unsupported(what: &str) -> Vec<Element> {
	vec![empty(
		"Not reported",
		&format!("This session doesn't report {what}."),
		None,
	)]
}

fn route_view(model: &Model, live: &Live) -> Vec<Element> {
	let route = live.view.route.clone();
	let mut sections = vec![section(
		"CURRENT ROUTE",
		vec![match &route {
			Some(route) => Text(route.clone()).class(DATA).class("text-[15px]"),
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

	vec![View().class(CARD).class("max-w-2xl gap-5 p-4").children(sections)]
}

fn queries_view(model: &Model, live: &Live) -> Vec<Element> {
	if !live.has(Capability::Queries) {
		return unsupported("queries");
	}

	if live.view.queries.is_empty() {
		return vec![empty(
			"No queries yet",
			"Queries appear here as the app runs them.",
			None,
		)];
	}

	let editable = live.has(Capability::Editing);
	vec![
		summary(&live.view.queries, "queries"),
		cards(
			live.view
				.queries
				.iter()
				.map(|(key, value)| {
					let (refetch, invalidate, edit) = (key.clone(), key.clone(), key.clone());
					let actions = View()
						.class("flex-row flex-wrap gap-1.5")
						.child(
							Button("Refetch")
								.class(BUTTON)
								.accessibility_label(format!("Refetch {key}"))
								.on_press(move || store::refetch(&refetch)),
						)
						.child(
							Button("Invalidate")
								.class(BUTTON)
								.accessibility_label(format!("Invalidate {key}"))
								.on_press(move || store::invalidate(&invalidate)),
						);
					let draft = model.drafts.queries.get(key);
					// A query whose scope has no codec says so in its value; its data
					// can't be decoded, so it isn't offered for editing.
					let read_only = value.json.get("read_only").is_some();
					let actions = if draft.is_none() && editable && !value.truncated && !read_only {
						let json = value.json.to_string();
						actions.child(
							Button("Edit data")
								.class(BUTTON)
								.accessibility_label(format!("Edit {key}"))
								.on_press(move || store::edit_query(&edit, &json)),
						)
					} else {
						actions
					};

					value_card(
						key,
						value,
						match draft {
							Some(draft) => json_editor(
								key,
								draft,
								store::edit_query,
								store::save_query,
								store::cancel_query,
							),
							None => json_view(value),
						},
						Some(actions),
					)
				})
				.collect(),
		),
	]
}

/// A line counting a view's values by status.
fn summary(values: &std::collections::BTreeMap<String, Value>, what: &str) -> Element {
	let mut tally: Vec<(String, usize)> = Vec::new();

	for status in values.values().filter_map(status_of) {
		match tally.iter_mut().find(|(seen, _)| seen == status) {
			Some((_, count)) => *count += 1,
			None => tally.push((status.to_owned(), 1)),
		}
	}

	View()
		.class("flex-row flex-wrap items-center gap-3")
		.child(Text(format!("{} {what}", values.len())).class(BODY))
		.children(
			tally
				.into_iter()
				.map(|(status, count)| tag(&status, format!("{count} {status}"))),
		)
}

fn values_view(
	live: &Live,
	capability: Capability,
	what: &str,
	hint: &str,
	values: &std::collections::BTreeMap<String, Value>,
) -> Vec<Element> {
	if !live.has(capability) {
		return unsupported(what);
	}

	if values.is_empty() {
		return vec![empty(
			&format!("No {what} yet"),
			hint,
			None,
		)];
	}

	vec![
		summary(values, what),
		cards(
			values
				.iter()
				.map(|(name, value)| value_card(name, value, json_view(value), None))
				.collect(),
		),
	]
}

fn state_view(model: &Model, live: &Live) -> Vec<Element> {
	if !live.has(Capability::State) {
		return unsupported("named state");
	}

	if live.view.state.is_empty() {
		return vec![empty(
			"No named state yet",
			"Name a signal with devtools::expose to see it here.",
			None,
		)];
	}

	let editable = live.has(Capability::Editing);
	vec![
		Text(format!("{} named values", live.view.state.len())).class(BODY),
		cards(
			live.view
				.state
				.iter()
				.map(|(name, value)| {
					let draft = model.drafts.state.get(name);
					let body = match draft {
						Some(draft) => json_editor(
							name,
							draft,
							store::edit_state,
							store::save_state,
							store::cancel_state,
						),
						None => json_view(value),
					};

					let edit = (draft.is_none() && editable && !value.truncated).then(|| {
						let (name, json) = (name.clone(), value.json.to_string());
						View().class("flex-row").child(
							Button("Edit")
								.class(BUTTON)
								.accessibility_label(format!("Edit {name}"))
								.on_press(move || store::edit_state(&name, &json)),
						)
					});

					value_card(name, value, body, edit)
				})
				.collect(),
		),
	]
}

/// A named value: its status, name, type and facts, the value, and its
/// actions. A failed value carries a bad rule down its edge.
fn value_card(name: &str, value: &Value, body: Element, actions: Option<Element>) -> Element {
	let status = status_of(value);
	let failed = status == Some("error");
	let facts: Vec<String> = [
		value
			.json
			.get("observers")
			.and_then(serde_json::Value::as_u64)
			.map(|count| {
				if count == 1 {
					"1 observer".to_owned()
				} else {
					format!("{count} observers")
				}
			}),
		value
			.json
			.get("stale")
			.and_then(serde_json::Value::as_bool)
			.map(|stale| if stale { "stale" } else { "fresh" }.to_owned()),
		value
			.json
			.get("updated_at")
			.and_then(serde_json::Value::as_str)
			.map(|at| format!("updated {at}")),
	]
	.into_iter()
	.flatten()
	.collect();
	let error = value
		.json
		.get("error")
		.and_then(serde_json::Value::as_str)
		.map(str::to_owned);

	View()
		.class(CARD)
		.class("relative overflow-hidden")
		.children(failed.then(|| {
			View()
				.class("absolute left-0 top-0 bottom-0 w-1 bg-[var(--dt-bad)]")
				.aria_hidden(true)
		}))
		.child(
			View()
				.class("gap-1")
				.child(
					View()
						.class("flex-row flex-wrap items-center gap-2")
						.child(Heading(3, name.to_owned()).class(DATA).class("text-[15px]"))
						.children(status.map(status_tag)),
				)
				.child(
					View()
						.class("flex-row flex-wrap items-center gap-x-3")
						.child(Text(value.type_name.clone()).class(DATA_QUIET))
						.children(facts.into_iter().map(|fact| Text(fact).class(DATA_QUIET))),
				),
		)
		.children(error.map(|error| {
			status_line(Tone::Bad, Text(error).class(format!("text-[13px] {}", state_text(Tone::Bad))))
		}))
		.child(body)
		.children(actions)
}

fn status_of(value: &Value) -> Option<&str> {
	value.json.get("status").and_then(serde_json::Value::as_str)
}

// Calls and commits.

fn calls_view(model: &Model, live: &Live) -> Vec<Element> {
	if !live.has(Capability::Calls) && !live.has(Capability::Rpc) {
		return unsupported("plugin or server calls");
	}

	let moments = model.calls();

	if moments.is_empty() {
		return vec![empty(
			"No calls yet",
			"Plugin calls and server functions appear here as the app makes them.",
			None,
		)];
	}

	let longest = moments
		.iter()
		.filter_map(|moment| match moment {
			Moment::Call(call) => call.finished_ms.map(|end| end.saturating_sub(call.started_ms)),
			Moment::Rpc(attempt) => attempt
				.finished_ms
				.map(|end| end.saturating_sub(attempt.started_ms)),
			_ => None,
		})
		.max()
		.unwrap_or(1)
		.max(1);
	let (_, failed) = counts(live, Panel::Calls);
	let pending = moments
		.iter()
		.filter(|moment| match moment {
			Moment::Call(call) => call.finished_ms.is_none(),
			Moment::Rpc(attempt) => attempt.finished_ms.is_none(),
			_ => false,
		})
		.count();

	let rows = moments.iter().rev().map(|moment| match moment {
		Moment::Call(call) => {
			let status = match call.status {
				CallStatus::Pending => "pending",
				CallStatus::Ok => "ok",
				CallStatus::Error => "error",
				CallStatus::Cancelled => "cancelled",
			};
			let mut note = Vec::new();

			if let Some(late) = call.completed_late_ms {
				note.push(format!(
					"answered {} after it was cancelled",
					seconds(late.saturating_sub(call.finished_ms.unwrap_or(late)))
				));
			}

			call_row(CallRow {
				at_ms: call.started_ms,
				name: format!("{}.{}", call.plugin, call.method),
				detail: note.join(" · "),
				status: status.to_owned(),
				took: call.finished_ms.map(|end| end.saturating_sub(call.started_ms)),
				longest,
				sent: call.request_bytes,
				back: call.response_bytes,
			})
		}
		Moment::Rpc(attempt) => {
			let status = match (&attempt.error, attempt.finished_ms) {
				(Some(error), _) => error.clone(),
				(None, Some(_)) => "ok".to_owned(),
				(None, None) => "pending".to_owned(),
			};

			call_row(CallRow {
				at_ms: attempt.started_ms,
				name: format!("{} (attempt {})", attempt.function, attempt.attempt),
				detail: "server function".to_owned(),
				status,
				took: attempt
					.finished_ms
					.map(|end| end.saturating_sub(attempt.started_ms)),
				longest,
				sent: None,
				back: None,
			})
		}
		Moment::Commit(_) => View(),
		Moment::Reload(at) => reload_row(*at),
	});

	vec![
		View()
			.class("flex-row flex-wrap items-center gap-3")
			.child(Text(format!("{} calls", moments.len())).class(BODY))
			.children((failed > 0).then(|| {
				View()
					.class("flex-row items-center gap-1")
					.child(status_tag("error"))
					.child(Text(failed.to_string()).class(DATA_QUIET))
			}))
			.children((pending > 0).then(|| {
				View()
					.class("flex-row items-center gap-1")
					.child(status_tag("pending"))
					.child(Text(pending.to_string()).class(DATA_QUIET))
			}))
			.child(Text("Newest first").class(HINT)),
		table(
			"Calls",
			&[
				("At", "w-20 text-end"),
				("Call", "flex-1"),
				("Status", "w-32"),
				("Took", "w-40"),
				("Sent", "w-20 text-end max-[999px]:hidden"),
				("Back", "w-20 text-end max-[999px]:hidden"),
			],
			rows.collect(),
		),
	]
}

/// One call on the calls table.
struct CallRow {
	at_ms: u64,
	name: String,
	detail: String,
	status: String,
	took: Option<u64>,
	longest: u64,
	sent: Option<u64>,
	back: Option<u64>,
}

fn call_row(row: CallRow) -> Element {
	let tone = tone_of(&row.status);
	let took = row
		.took
		.map_or_else(|| "running".to_owned(), |took| format!("{took} ms"));
	let share = row.took.map_or(0, |took| (took * 100 / row.longest).clamp(2, 100));

	View()
		.role(Role::Row)
		.class("relative min-h-9 flex-row items-center gap-3 border-b px-3")
		.class(LINE)
		.class(match tone {
			Tone::Bad => "bg-[var(--dt-bad-wash)]",
			_ => "",
		})
		.children((tone == Tone::Bad).then(|| {
			View()
				.class("absolute left-0 top-0 bottom-0 w-1 bg-[var(--dt-bad)]")
				.aria_hidden(true)
		}))
		.child(
			Text(seconds(row.at_ms))
				.role(Role::Cell)
				.class(DATA_QUIET)
				.class("w-20 text-end"),
		)
		.child(
			View()
				.role(Role::Cell)
				.class("flex-1 min-w-0 flex-row items-center gap-2")
				.child(Text(row.name).class(DATA).class("min-w-0 truncate"))
				.children(
					(!row.detail.is_empty())
						.then(|| Text(row.detail).class(HINT).class("min-w-0 truncate")),
				),
		)
		.child(
			View()
				.role(Role::Cell)
				.class("w-32 flex-row")
				.child(status_tag(&row.status)),
		)
		.child(
			View()
				.role(Role::Cell)
				.class("w-40 flex-row items-center gap-2")
				.child(
					Text(took)
						.class(DATA)
						.class("w-16 shrink-0 text-end tabular-nums"),
				)
				.child(bar(share, tone)),
		)
		.child(
			Text(row.sent.map_or_else(|| "–".to_owned(), bytes))
				.role(Role::Cell)
				.class(DATA_QUIET)
				.class("w-20 text-end max-[999px]:hidden"),
		)
		.child(
			Text(row.back.map_or_else(|| "–".to_owned(), bytes))
				.role(Role::Cell)
				.class(DATA_QUIET)
				.class("w-20 text-end max-[999px]:hidden"),
		)
}

fn commits_view(model: &Model, live: &Live) -> Vec<Element> {
	if !live.has(Capability::Commits) {
		return unsupported("commits");
	}

	let mut sections = Vec::new();

	if live.has(Capability::Profiling) {
		let on = live.profiling;
		let toggle = Button(if on {
			"Stop profiling"
		} else {
			"Start profiling"
		})
		.aria_pressed(on)
		.on_press(move || store::profile(!on));
		sections.push(
			View()
				.class("flex-row flex-wrap items-center gap-3")
				.child(if on {
					toggle.class(BUTTON_ON)
				} else {
					primary(toggle)
				})
				.child(if on {
					status_line(
						Tone::Good,
						Status("Profiling: timing every commit.")
							.class(format!("text-[13px] {}", state_text(Tone::Good))),
					)
				} else {
					Text("Profile to time layout and apply.").class(HINT)
				}),
		);
	}

	let moments = model.commits();
	let commits: Vec<_> = live.view.commits.iter().collect();

	if commits.is_empty() && moments.is_empty() {
		sections.push(empty(
			"No commits yet",
			"Each render the app applies appears here.",
			None,
		));

		return sections;
	}

	let cost = |commit: &leptoskit_devtools_protocol::Commit| {
		commit.layout_us.unwrap_or(0) + commit.apply_us.unwrap_or(0)
	};
	let mut costs: Vec<u64> = commits.iter().map(|commit| cost(commit)).collect();
	costs.sort_unstable();
	let median = costs.get(costs.len() / 2).copied().unwrap_or(0);
	let slowest = costs.last().copied().unwrap_or(0).max(1);

	if !commits.is_empty() {
		let mutations: usize = commits.iter().map(|commit| commit.mutations).sum();
		sections.push(
			View()
				.class("flex-row flex-wrap items-center gap-x-4 gap-y-1")
				.child(
					Text(format!(
						"{} commits, {} mutations on average",
						commits.len(),
						mutations / commits.len()
					))
					.class(BODY),
				)
				.children((slowest > 1).then(|| {
					Text(format!("slowest {}", micros(slowest))).class(DATA_QUIET)
				}))
				.children((median > 0).then(|| {
					Text(format!("median {}", micros(median))).class(DATA_QUIET)
				}))
				.child(Text("Newest first").class(HINT)),
		);
	}

	let rows = moments
		.iter()
		.rev()
		.map(|moment| match moment {
			Moment::Commit(commit) => {
				let total = cost(commit);
				let slow = median > 0 && total >= median * 2 && total >= 500;
				let share = if total == 0 {
					0
				} else {
					(total * 100 / slowest).clamp(2, 100)
				};

				View()
					.role(Role::Row)
					.class("relative min-h-9 flex-row items-center gap-3 border-b px-3")
					.class(LINE)
					.class(if slow { "bg-[var(--dt-warn-wash)]" } else { "" })
					.aria_label(format!(
						"Commit {}{}",
						commit.seq,
						if slow { ", slow" } else { "" }
					))
					.child(
						Text(format!("Commit {}", commit.seq))
							.role(Role::Cell)
							.class(DATA)
							.class("w-24"),
					)
					.child(
						Text(seconds(commit.at_ms))
							.role(Role::Cell)
							.class(DATA_QUIET)
							.class("w-20 text-end"),
					)
					.child(
						Text(format!("{} mutations", commit.mutations))
							.role(Role::Cell)
							.class(DATA)
							.class("w-32 text-end tabular-nums"),
					)
					.child(
						Text(commit.layout_us.map_or_else(|| "–".to_owned(), micros))
							.role(Role::Cell)
							.class(DATA)
							.class("w-24 text-end tabular-nums"),
					)
					.child(
						Text(commit.apply_us.map_or_else(|| "–".to_owned(), micros))
							.role(Role::Cell)
							.class(DATA)
							.class("w-24 text-end tabular-nums"),
					)
					.child(
						View()
							.role(Role::Cell)
							.class("flex-1 min-w-24 flex-row items-center gap-2")
							.child(bar(share, if slow { Tone::Warn } else { Tone::Info }))
							.children(slow.then(|| status_tag("slow"))),
					)
			}
			Moment::Reload(at) => reload_row(*at),
			Moment::Call(_) | Moment::Rpc(_) => View(),
		})
		.collect();

	sections.push(table(
		"Commits",
		&[
			("Commit", "w-24"),
			("At", "w-20 text-end"),
			("Changed", "w-32 text-end"),
			("Layout", "w-24 text-end"),
			("Apply", "w-24 text-end"),
			("Cost", "flex-1 min-w-24"),
		],
		rows,
	));
	sections
}

/// A table: a header row of column names, then `rows`, in a hairline frame.
fn table(label: &str, columns: &[(&str, &str)], rows: Vec<Element>) -> Element {
	View()
		.role(Role::Table)
		.aria_label(label)
		.class("rounded-xl border bg-[var(--dt-surface)] overflow-hidden")
		.class(LINE)
		.child(
			View()
				.role(Role::Row)
				.class("min-h-8 flex-row items-center gap-3 border-b bg-[var(--dt-paper)] px-3")
				.class(LINE)
				.children(columns.iter().map(|(name, width)| {
					Text((*name).to_owned())
						.role(Role::ColumnHeader)
						.class(HINT)
						.class(*width)
				})),
		)
		.children(rows)
}

/// A bar `share` percent of its track long.
fn bar(share: u64, tone: Tone) -> Element {
	View()
		.class("h-1.5 flex-1 min-w-10 rounded-full bg-[var(--dt-sunken)] overflow-hidden")
		.aria_hidden(true)
		.child(
			View()
				.class(format!("h-full rounded-full w-[{share}%]"))
				.class(match tone {
					Tone::Bad => "bg-[var(--dt-bad)]",
					Tone::Warn => "bg-[var(--dt-warn)]",
					Tone::Good | Tone::Info => "bg-[var(--dt-mint)]",
				}),
		)
}

fn reload_row(at_ms: u64) -> Element {
	View()
		.class("min-h-8 flex-row items-center gap-2 border-b bg-[var(--dt-sunken)] px-3")
		.class(LINE)
		.child(Text(format!("Guest reloaded at {}", seconds(at_ms))).class(DATA))
}

fn micros(us: u64) -> String {
	if us >= 1000 {
		format!("{}.{:02} ms", us / 1000, (us % 1000) / 10)
	} else {
		format!("{us} µs")
	}
}

fn bytes(count: u64) -> String {
	if count < 1024 {
		format!("{count} B")
	} else {
		format!("{:.1} KiB", count as f64 / 1024.0)
	}
}

fn seconds(ms: u64) -> String {
	format!("{}.{:03} s", ms / 1000, ms % 1000)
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

fn json_view(value: &Value) -> Element {
	if value.truncated {
		let bytes = value.json.get("bytes").and_then(serde_json::Value::as_u64);
		return Text(match bytes {
			Some(bytes) => {
				format!("Too large to show ({bytes} bytes), so it can't be edited here.")
			}
			None => "Too large to show, so it can't be edited here.".to_owned(),
		})
		.class(HINT);
	}

	let mut lines = Vec::new();
	json_lines(&value.json, None, 0, true, &mut lines);
	let more = lines.len().saturating_sub(MAX_JSON_LINES);

	ScrollView()
		.class(WELL)
		.class("max-h-80")
		.child(
			View()
				.children(lines.into_iter().take(MAX_JSON_LINES).map(|(indent, parts)| {
					View()
						.class("flex-row flex-wrap")
						.class(format!("pl-[{}px]", indent * 16))
						.children(parts.into_iter().map(|(part, text)| {
							Text(text).class(DATA).class(match part {
								Part::Key | Part::Mark => "text-[var(--dt-ink)]",
								Part::Text => "text-[var(--dt-mint-text)]",
								Part::Number => "text-[var(--dt-coral-text)]",
								Part::Empty => "text-[var(--dt-quiet)]",
							})
						}))
				}))
				.children((more > 0).then(|| Text(format!("… {more} more lines")).class(HINT))),
		)
}

type JsonLine = (usize, Vec<(Part, String)>);

/// Lays out `value` as lines of coloured parts. Arrays and objects that fit
/// on one line stay on one.
fn json_lines(
	value: &serde_json::Value,
	key: Option<&str>,
	indent: usize,
	last: bool,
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

	match value {
		serde_json::Value::Array(items) if !items.is_empty() && !fits => {
			parts.push((Part::Mark, "[".to_owned()));
			lines.push((indent, parts));

			for (index, item) in items.iter().enumerate() {
				json_lines(item, None, indent + 1, index + 1 == items.len(), lines);
			}

			lines.push((indent, vec![(Part::Mark, format!("]{comma}"))]));
		}
		serde_json::Value::Object(map) if !map.is_empty() && !fits => {
			parts.push((Part::Mark, "{".to_owned()));
			lines.push((indent, parts));

			for (index, (name, item)) in map.iter().enumerate() {
				json_lines(item, Some(name), indent + 1, index + 1 == map.len(), lines);
			}

			lines.push((indent, vec![(Part::Mark, format!("}}{comma}"))]));
		}
		serde_json::Value::Array(items) if !items.is_empty() => {
			parts.extend(spaced);
			parts.push((Part::Mark, comma.to_owned()));
			lines.push((indent, parts));
		}
		serde_json::Value::Object(map) if !map.is_empty() => {
			parts.extend(spaced);
			parts.push((Part::Mark, comma.to_owned()));
			lines.push((indent, parts));
		}
		serde_json::Value::String(_) => {
			parts.push((Part::Text, format!("{inline}{comma}")));
			lines.push((indent, parts));
		}
		serde_json::Value::Number(_) | serde_json::Value::Bool(_) => {
			parts.push((Part::Number, format!("{inline}{comma}")));
			lines.push((indent, parts));
		}
		serde_json::Value::Null => {
			parts.push((Part::Empty, format!("null{comma}")));
			lines.push((indent, parts));
		}
		_ => {
			parts.push((Part::Mark, format!("{inline}{comma}")));
			lines.push((indent, parts));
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
				parts.push((Part::Key, format!("{}: ", serde_json::Value::from(name.as_str()))));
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

fn json_editor(
	name: &str,
	draft: &str,
	edit: fn(&str, &str),
	save: fn(&str),
	cancel: fn(&str),
) -> Element {
	let (on_edit, on_save, on_cancel) = (name.to_owned(), name.to_owned(), name.to_owned());
	View()
		.class("gap-2")
		.child(
			TextArea()
				.class(FIELD_MONO)
				.class("min-h-32")
				.accessibility_label(format!("{name} as JSON"))
				.value(draft.to_owned())
				.on_change(move |text| edit(&on_edit, text)),
		)
		.child(
			View()
				.class("flex-row items-center gap-2")
				.child(primary(
					Button("Save")
						.aria_description("Send this value to the app.")
						.on_press(move || save(&on_save)),
				))
				.child(
					Button("Cancel")
						.class(BUTTON_QUIET)
						.on_press(move || cancel(&on_cancel)),
				),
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
		"ok" | "success" | "idle" | "fresh" => Tone::Good,
		"pending" | "loading" | "fetching" | "running" => Tone::Info,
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
	.class("w-3 shrink-0 text-center text-[13px] leading-none")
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

fn eyebrow(text: &str) -> Element {
	Text(text.to_owned()).class(EYEBROW)
}

fn section(title: &str, body: Vec<Element>) -> Element {
	View().class("gap-2").child(eyebrow(title)).children(body)
}

fn facts(rows: &[(&str, String)]) -> Element {
	View()
		.class("gap-1.5")
		.children(rows.iter().map(|(name, value)| {
			View()
				.class("flex-row items-center gap-3")
				.child(Text(*name).class(HINT).class("w-24 shrink-0"))
				.child(Text(value.clone()).class(DATA).class("flex-1 min-w-0"))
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
		.class(WELL)
		.class("flex-row items-center gap-2 bg-[var(--dt-sunken)]")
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
		.child(Text(body.to_owned()).class(BODY).class("text-[var(--dt-quiet)]"))
		.children(run.map(command))
}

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

fn shorten(text: &str, limit: usize) -> String {
	if text.chars().count() <= limit {
		return text.to_owned();
	}

	let mut short: String = text.chars().take(limit).collect();
	short.push('…');
	short
}
