//! The interface's screens on the headless backend: every panel renders with
//! the classes the toolkit supports, and its controls send the commands the
//! hub expects.

use leptoskit::native::KeyPress;
use leptoskit_devtools_protocol::CallRecord;
use leptoskit_devtools_protocol::CallStatus;
use leptoskit_devtools_protocol::Capability;
use leptoskit_devtools_protocol::Change;
use leptoskit_devtools_protocol::Command;
use leptoskit_devtools_protocol::Commit;
use leptoskit_devtools_protocol::Event;
use leptoskit_devtools_protocol::Frame;
use leptoskit_devtools_protocol::Hello;
use leptoskit_devtools_protocol::MatchKey;
use leptoskit_devtools_protocol::NamedValue;
use leptoskit_devtools_protocol::Node;
use leptoskit_devtools_protocol::NodeRef;
use leptoskit_devtools_protocol::Platform;
use leptoskit_devtools_protocol::RpcAttempt;
use leptoskit_devtools_protocol::SessionId;
use leptoskit_devtools_protocol::SessionInfo;
use leptoskit_devtools_protocol::SessionState;
use leptoskit_devtools_protocol::SessionView;
use leptoskit_devtools_protocol::Snapshot;
use leptoskit_devtools_protocol::SourceLocation;
use leptoskit_devtools_protocol::StyleRule;
use leptoskit_devtools_protocol::Tree;
use leptoskit_devtools_protocol::Value;
use leptoskit_devtools_ui::hub;
use leptoskit_devtools_ui::model::HubInfo;
use leptoskit_devtools_ui::model::Model;
use leptoskit_devtools_ui::model::Panel;
use leptoskit_devtools_ui::store;
use leptoskit_devtools_ui::view;
use leptoskit_testing::Finder;
use leptoskit_testing::WidgetTester;

fn node(id: u64, parent: Option<u64>, kind: &str, children: &[u64], text: Option<&str>) -> Node {
	Node {
		id: NodeRef::Native(id),
		key: MatchKey::new(format!("src/screen.rs:{id}:5#0")),
		parent: parent.map(NodeRef::Native),
		kind: kind.into(),
		source: Some(SourceLocation {
			file: "src/screen.rs".into(),
			line: u32::try_from(id).unwrap(),
			column: 5,
		}),
		frame: Some(Frame {
			x: 0.0,
			y: 40.0 * id as f32,
			width: 390.0,
			height: 40.0,
		}),
		classes: vec!["p-4".into(), "dark:bg-black".into()],
		text: text.map(str::to_owned),
		children: children.iter().copied().map(NodeRef::Native).collect(),
		component: None,
		styles: vec![StyleRule {
			class: "p-4".into(),
			declarations: "padding-top:1rem;padding-bottom:1rem;".into(),
			variant: None,
		}],
	}
}

fn tree() -> Tree {
	let in_component = |mut node: Node, component: &str| {
		node.component = Some(component.into());
		node
	};
	Tree {
		root: NodeRef::Native(1),
		nodes: vec![
			in_component(node(1, None, "View", &[2, 3], None), "Library"),
			in_component(node(2, Some(1), "Text", &[], Some("Library")), "Library"),
			in_component(
				node(3, Some(1), "Button", &[], Some("New project")),
				"NewProjectButton",
			),
		],
	}
}

fn value(type_name: &str, json: serde_json::Value) -> Value {
	Value::from_json(type_name, json)
}

fn snapshot() -> Snapshot {
	Snapshot {
		tree: tree(),
		route: Some("/projects".into()),
		queries: vec![
			NamedValue {
				name: "projects".into(),
				value: value(
					"QueryState<Vec<Project>>",
					serde_json::json!({"status": "success", "data": [{"id": 1, "title": "Field notes"}]}),
				),
			},
			NamedValue {
				name: "tags".into(),
				value: value(
					"QueryState<Vec<Tag>>",
					serde_json::json!({
						"status": "pending",
						"data": null,
						"read_only": "This query's scope has no codec, so its data can't be shown or edited here.",
					}),
				),
			},
		],
		mutations: vec![NamedValue {
			name: "create_project".into(),
			value: value("MutationState", serde_json::json!({"status": "idle"})),
		}],
		forms: vec![NamedValue {
			name: "new_project".into(),
			value: value("Form", serde_json::json!({"title": "", "touched": false})),
		}],
		state: vec![
			NamedValue {
				name: "cart.count".into(),
				value: value("usize", serde_json::json!(2)),
			},
			NamedValue {
				name: "big".into(),
				value: value("String", serde_json::json!("x".repeat(70 * 1024))),
			},
		],
		calls: vec![CallRecord {
			id: 1,
			plugin: "http".into(),
			method: "fetch".into(),
			started_ms: 120,
			running_ms: Some(121),
			finished_ms: Some(180),
			taken_ms: Some(181),
			completed_late_ms: None,
			status: CallStatus::Ok,
			request_bytes: Some(96),
			response_bytes: Some(4300),
			error: None,
		}],
		rpc: vec![RpcAttempt {
			id: 1,
			function: "list_projects".into(),
			attempt: 2,
			started_ms: 100,
			finished_ms: Some(160),
			error: Some("timeout".into()),
		}],
		reactive_graph: None,
	}
}

fn info(id: &str, platform: Platform, capabilities: &[Capability], at: u64) -> SessionInfo {
	SessionInfo {
		id: SessionId::new(id),
		hello: Hello::new(
			"commonplace",
			platform,
			(platform == Platform::Ios).then(|| "iPhone 17".to_owned()),
			capabilities.iter().copied(),
		),
		connected_at_ms: at,
		last_seen_ms: at,
	}
}

const NATIVE: &[Capability] = &[
	Capability::Tree,
	Capability::Styles,
	Capability::Commits,
	Capability::Queries,
	Capability::Mutations,
	Capability::Forms,
	Capability::State,
	Capability::Calls,
	Capability::Rpc,
	Capability::Profiling,
	Capability::Picking,
	Capability::Navigation,
	Capability::Editing,
];

const WEB: &[Capability] = &[Capability::Tree, Capability::Picking];

fn state(info: SessionInfo) -> SessionState {
	let mut view = SessionView::default();
	view.apply(&Event::Snapshot {
		snapshot: snapshot(),
	});
	view.apply(&Event::Commit {
		commit: Commit {
			seq: 1,
			at_ms: 200,
			mutations: 4,
			layout_us: Some(310),
			apply_us: Some(95),
		},
	});
	SessionState { info, view }
}

/// Loads an iOS session with every capability and a web session with few.
fn load(embed: bool) {
	store::update(|model| {
		*model = Model {
			embed,
			..Model::default()
		};
		model.hub = Some(HubInfo {
			version: "0.1.0".into(),
			root: "/work/commonplace".into(),
		});
		model.load(vec![
			state(info("ios", Platform::Ios, NATIVE, 1)),
			state(info("web", Platform::Web, WEB, 2)),
		]);
	});
	let _ = hub::take_sent();
}

fn tester() -> WidgetTester {
	WidgetTester::new(view::page, 1440.0, 900.0).unwrap()
}

fn ios() -> SessionId {
	SessionId::new("ios")
}

#[test]
fn every_panel_renders_for_every_session_in_both_layouts() {
	for embed in [false, true] {
		load(embed);
		store::update(|model| model.waited = true);

		for session in ["ios", "web"] {
			store::show(&SessionId::new(session));
			store::update(|model| {
				model.select(NodeRef::Native(3), MatchKey::new("src/screen.rs:3:5#0"));
			});

			for panel in Panel::ALL {
				store::panel(panel);
				let tester = tester();
				// The tab names it, and a list view's heading too.
				assert!(
					!tester.find_all(&Finder::text(panel.label())).is_empty(),
					"{session} {panel:?}:\n{}",
					tester.tree()
				);
			}
		}
	}
}

#[test]
fn an_empty_hub_says_how_to_connect_an_app() {
	store::update(|model| *model = Model::default());
	let tester = tester();
	tester.find(&Finder::text("Waiting for your app")).unwrap();
	tester
		.find(&Finder::text(
			"Open the app on the web, or start it on a simulator or device. Each platform appears \
			 here as it connects, and stays here while you inspect another.",
		))
		.unwrap();
	// With no apps there is no sessions list to show.
	assert!(tester.find(&Finder::label("Sessions")).is_err());
}

#[test]
fn the_web_session_is_shown_first_and_sessions_switch() {
	load(false);
	let mut tester = tester();
	assert_eq!(
		store::peek(|model| model.current.clone()),
		Some(SessionId::new("web"))
	);
	tester.tap(&Finder::text("iOS · iPhone 17")).unwrap();
	assert_eq!(store::peek(|model| model.current.clone()), Some(ios()));
}

#[test]
fn selecting_a_row_selects_and_highlights_it_in_the_app() {
	load(false);
	store::show(&ios());
	let mut tester = tester();
	tester
		.tap(&Finder::label(
			"NewProjectButton, Button, p-4 dark:bg-black, “New project”",
		))
		.unwrap();
	let key = MatchKey::new("src/screen.rs:3:5#0");
	assert_eq!(
		hub::take_sent(),
		[
			(
				ios(),
				Command::Select {
					node: NodeRef::Native(3),
					key: key.clone(),
				}
			),
			(ios(), Command::Highlight { key }),
		]
	);
	tester.find(&Finder::text("src/screen.rs:3:5")).unwrap();
	// The node's frame in its details, and each value beside the web
	// session's in the comparison.
	tester.find(&Finder::text("0, 120 · 390×40")).unwrap();

	assert_eq!(tester.find_all(&Finder::text("120")).len(), 2);
	assert_eq!(tester.find_all(&Finder::text("390")).len(), 2);

	tester.tap(&Finder::text("Open in editor")).unwrap();
	assert_eq!(
		hub::take_opened(),
		["vscode://file/work/commonplace/src/screen.rs:3:5"]
	);
}

#[test]
fn the_tree_collapses_and_searches() {
	load(false);
	store::show(&ios());
	let mut tester = tester();
	tester.tap(&Finder::label("Collapse View")).unwrap();
	assert!(tester.find(&Finder::label("Expand View")).is_ok());
	assert!(
		tester
			.find(&Finder::label("Text, p-4 dark:bg-black, “Library”"))
			.is_err()
	);

	tester
		.enter_text(&Finder::label("Search the tree"), "library")
		.unwrap();
	let rows = store::peek(|model| model.rows().len());
	assert_eq!(rows, 2);
	tester
		.enter_text(&Finder::label("Search the tree"), "nothing like this")
		.unwrap();
	tester
		.find(&Finder::text("Nothing in the tree matches the search."))
		.unwrap();
}

#[test]
fn picking_toggles_in_the_app() {
	load(false);
	store::show(&ios());
	let mut tester = tester();
	// Pick arms every session of the app, so the element can be picked on
	// whichever is at hand.
	tester.tap(&Finder::text("Pick")).unwrap();
	assert_eq!(
		hub::take_sent(),
		[
			(ios(), Command::Pick { on: true }),
			(SessionId::new("web"), Command::Pick { on: true }),
		]
	);
	tester.tap(&Finder::text("Pick")).unwrap();
	assert_eq!(
		hub::take_sent(),
		[
			(ios(), Command::Pick { on: false }),
			(SessionId::new("web"), Command::Pick { on: false }),
		]
	);
}

#[test]
fn switching_sessions_while_picking_disarms_every_session() {
	load(false);
	store::show(&ios());
	let mut tester = tester();
	tester.tap(&Finder::text("Pick")).unwrap();
	let _ = hub::take_sent();

	store::switch(&SessionId::new("web"));
	tester.pump();
	assert_eq!(
		hub::take_sent(),
		[
			(ios(), Command::Pick { on: false }),
			(SessionId::new("web"), Command::Pick { on: false }),
		]
	);
	assert!(!store::peek(|model| model.picking));
	assert_eq!(
		store::peek(|model| model.said.clone()).as_deref(),
		Some("Showing web.")
	);
}

#[test]
fn a_pick_on_another_session_shows_it_and_stops_the_rest() {
	load(false);
	store::show(&ios());
	store::pick();
	let _ = hub::take_sent();
	store::receive(
		Change::Event {
			session: SessionId::new("web"),
			event: Event::Picked {
				node: NodeRef::Native(3),
				key: MatchKey::new("src/screen.rs:3:5#0"),
			},
		},
		0,
	);
	assert_eq!(
		store::peek(|model| model.current.clone()),
		Some(SessionId::new("web"))
	);
	assert!(!store::peek(|model| model.picking));
	assert_eq!(
		store::peek(|model| model.node().map(|node| node.kind.clone())),
		Some("Button".to_owned())
	);

	assert_eq!(hub::take_sent(), [(ios(), Command::Pick { on: false })]);
}

#[test]
fn classes_are_edited_and_applied() {
	load(false);
	store::show(&ios());
	store::update(|model| model.select(NodeRef::Native(2), MatchKey::new("src/screen.rs:2:5#0")));
	let mut tester = tester();
	tester
		.enter_text(
			&Finder::role(leptoskit::native::NativeKind::TextArea, "Classes"),
			"p-8 text-lg",
		)
		.unwrap();
	tester.tap(&Finder::text("Apply classes")).unwrap();
	assert_eq!(
		hub::take_sent(),
		[(
			ios(),
			Command::SetClasses {
				node: NodeRef::Native(2),
				classes: vec!["p-8".into(), "text-lg".into()],
			}
		)]
	);
}

#[test]
fn styles_list_declarations_and_inactive_classes() {
	load(false);
	store::show(&ios());
	store::update(|model| model.select(NodeRef::Native(2), MatchKey::new("src/screen.rs:2:5#0")));
	store::panel(Panel::Styles);
	let tester = tester();
	tester
		.find(&Finder::label("padding-top: 1rem, 16px"))
		.unwrap();
	// Both edges' 1rem, in pixels.
	assert_eq!(tester.find_all(&Finder::text("16px")).len(), 2);
	tester.find(&Finder::text("NOT ACTIVE HERE")).unwrap();

	tester.find(&Finder::text("dark:bg-black")).unwrap();
}

#[test]
fn the_route_panel_navigates() {
	load(false);
	store::update(|model| {
		let web = model.sessions.get_mut(&SessionId::new("web")).unwrap();
		web.view.route = Some("/settings/profile".into());
	});
	store::show(&ios());
	store::panel(Panel::Route);
	let mut tester = tester();
	tester.find(&Finder::text("/projects")).unwrap();
	// The web session is somewhere else, and says so.
	tester
		.find(&Finder::label(
			"web, /settings/profile, differs from here. Show it there",
		))
		.unwrap();
	tester
		.enter_text(&Finder::label("Go to route"), "/settings")
		.unwrap();

	tester.tap(&Finder::text("Navigate")).unwrap();
	assert_eq!(
		hub::take_sent(),
		[(
			ios(),
			Command::Navigate {
				href: "/settings".into()
			}
		)]
	);
}

#[test]
fn queries_refetch_invalidate_and_take_new_data() {
	load(false);
	store::show(&ios());
	store::panel(Panel::Queries);
	let mut tester = tester();
	// The toolbar counts the status; the row and the details name it. The
	// web session holds the same value, so "On other platforms" says so in
	// one line instead of repeating the status.
	assert_eq!(tester.find_all(&Finder::text("1 success")).len(), 1);
	assert_eq!(tester.find_all(&Finder::text("success")).len(), 2);
	tester.find(&Finder::text("Same on")).unwrap();
	tester
		.find(&Finder::label("web, same as here. Show it there"))
		.unwrap();

	tester.tap(&Finder::label("Refetch projects")).unwrap();
	tester.tap(&Finder::label("Invalidate projects")).unwrap();
	assert_eq!(
		hub::take_sent(),
		[
			(
				ios(),
				Command::RefetchQuery {
					key: "projects".into()
				}
			),
			(
				ios(),
				Command::InvalidateQuery {
					key: "projects".into()
				}
			),
		]
	);

	tester.tap(&Finder::label("Edit data of projects")).unwrap();
	tester
		.enter_text(&Finder::label("projects as JSON"), "{\"status\": oops")
		.unwrap();
	tester.tap(&Finder::text("Save")).unwrap();
	assert!(hub::take_sent().is_empty());
	// The problem shows under the editor, not as a page-wide notice.
	assert!(store::peek(|model| model.drafts.invalid.is_some()));
	assert!(store::peek(|model| model.notice.is_none()));

	// The editor holds the data alone; the app gets its whole value back
	// with the data replaced.
	tester
		.enter_text(&Finder::label("projects as JSON"), "[]")
		.unwrap();
	tester.tap(&Finder::text("Save")).unwrap();
	let sent = hub::take_sent();
	assert_eq!(sent.len(), 1);
	let Command::SetQueryData { key, value } = &sent[0].1 else {
		panic!("saving sends the data: {sent:?}");
	};
	assert_eq!(key, "projects");
	assert_eq!(value.type_name, "QueryState<Vec<Project>>");

	assert_eq!(value.json["data"], serde_json::json!([]));
	assert_eq!(value.json["status"], "success");
	// Saving closes the editor and clears its problem.
	assert!(store::peek(|model| model.drafts.invalid.is_none()));
}

#[test]
fn a_query_without_a_codec_is_refetched_but_not_edited() {
	load(false);
	store::show(&ios());
	store::panel(Panel::Queries);
	let mut tester = tester();
	tester
		.tap(&Finder::label("tags, pending, Vec<Tag>, no data yet"))
		.unwrap();
	assert!(tester.find(&Finder::label("Edit tags")).is_err());
	tester.tap(&Finder::label("Refetch tags")).unwrap();
	assert_eq!(
		hub::take_sent(),
		[(ios(), Command::RefetchQuery { key: "tags".into() })]
	);
}

#[test]
fn named_state_is_edited_unless_truncated() {
	load(false);
	store::show(&ios());
	store::panel(Panel::State);
	store::pick_item(Panel::State, "big");
	let mut tester = tester();
	assert!(tester.find(&Finder::label("Edit big")).is_err());
	tester
		.find(&Finder::text(
			"Too large to show (70.0\u{a0}KiB), so it can't be edited here.",
		))
		.unwrap();
	tester.tap(&Finder::label("cart.count, usize, 2")).unwrap();

	tester.tap(&Finder::label("Edit cart.count")).unwrap();
	tester
		.enter_text(&Finder::label("cart.count as JSON"), "5")
		.unwrap();

	tester.tap(&Finder::text("Save")).unwrap();
	let sent = hub::take_sent();
	assert_eq!(
		sent,
		[(
			ios(),
			Command::SetState {
				name: "cart.count".into(),
				value: Value {
					type_name: "usize".into(),
					json: serde_json::json!(5),
					truncated: false,
				},
			}
		)]
	);
}

#[test]
fn ctrl_brackets_step_through_the_views_from_a_row() {
	load(false);
	store::show(&ios());
	store::panel(Panel::Queries);
	let mut tester = tester();
	let row = Finder::label("projects, success, Vec<Project>, 1 item · { id, title }");
	tester.press_key(&row, KeyPress::new("]").ctrl()).unwrap();
	assert_eq!(store::peek(|model| model.panel), Panel::Mutations);
	let mut tester = self::tester();

	tester
		.press_key(&Finder::label("Mutations 1"), KeyPress::new("[").ctrl())
		.unwrap();
	tester
		.press_key(&Finder::label("Queries 2"), KeyPress::new("[").ctrl())
		.unwrap();
	assert_eq!(store::peek(|model| model.panel), Panel::Route);
	// Stepping back from the first view wraps round to the last.
	store::panel(Panel::Styles);
	let mut tester = self::tester();
	tester
		.press_key(&Finder::label("Search the tree"), KeyPress::new("[").ctrl())
		.unwrap();
	assert_eq!(store::peek(|model| model.panel), Panel::Commits);
}

#[test]
fn the_keys_sheet_lists_every_key() {
	load(false);
	store::show(&ios());
	let mut tester = tester();
	tester.tap(&Finder::label("Keys, question mark")).unwrap();
	assert!(store::peek(|model| model.keys_open));
	let mut tester = self::tester();
	// Each key is read as words, then what it does.
	let shortcut = if cfg!(target_vendor = "apple") {
		"Command plus right bracket: "
	} else {
		"Control plus right bracket: "
	};

	tester.find(&Finder::text(shortcut)).unwrap();
	tester.find(&Finder::text("The view after")).unwrap();

	tester.tap(&Finder::text("Close")).unwrap();
	assert!(!store::peek(|model| model.keys_open));
}

#[test]
fn a_session_without_data_panels_says_so() {
	load(false);
	// The web session's hello names none of these, and it holds none of
	// their values.
	store::update(|model| {
		let web = model.sessions.get_mut(&SessionId::new("web")).unwrap();
		web.view = SessionView {
			tree: web.view.tree.take(),
			route: web.view.route.take(),
			..SessionView::default()
		};
	});
	store::show(&SessionId::new("web"));

	// Each says so, and offers the iOS session, which does report it.
	for (panel, what) in [
		(Panel::Queries, "queries"),
		(Panel::Forms, "forms"),
		(Panel::State, "named state"),
		(Panel::Calls, "plugin or server calls"),
		(Panel::Commits, "commits"),
	] {
		store::panel(panel);
		let tester = tester();
		tester
			.find(&Finder::text(format!("web doesn't report {what}")))
			.unwrap();
		tester
			.find(&Finder::text(
				"Its session doesn't send them. These sessions do:",
			))
			.unwrap();
		tester
			.find(&Finder::label(format!("Show {what} on iOS · iPhone 17")))
			.unwrap();
	}
}

#[test]
fn calls_and_commits_show_guest_reloads() {
	load(false);
	store::show(&ios());
	store::update(|model| {
		model.apply(
			Change::Event {
				session: ios(),
				event: Event::Snapshot {
					snapshot: snapshot(),
				},
			},
			2_501,
		);
	});
	store::panel(Panel::Calls);
	let tester_calls = tester();
	tester_calls
		.find(&Finder::text("Guest reloaded at"))
		.unwrap();
	assert!(
		!tester_calls
			.find_all(&Finder::text("2.500\u{a0}s"))
			.is_empty()
	);
	assert!(
		!tester_calls
			.find_all(&Finder::text("http.fetch"))
			.is_empty()
	);

	assert!(!tester_calls.find_all(&Finder::text("0.120")).is_empty());
	// A picked call's details time each phase and give its sizes.
	store::pick_item(Panel::Calls, "call-1");
	let tester_calls = tester();
	tester_calls.find(&Finder::text("Received")).unwrap();
	assert!(
		!tester_calls
			.find_all(&Finder::text("4.2\u{a0}KiB"))
			.is_empty()
	);
	tester_calls
		.find(&Finder::text("1\u{a0}ms waiting for the host"))
		.unwrap();
	// The details' total is the list's: start to the host's answer. The
	// app's read of it comes after, on its own line.
	// The web session made the same call, which took as long; it is listed
	// under "On other platforms".
	assert_eq!(tester_calls.find_all(&Finder::text("60\u{a0}ms")).len(), 2);
	tester_calls
		.find(&Finder::label(
			"web, same as here, ok, 60\u{a0}ms. Show it there",
		))
		.unwrap();

	tester_calls
		.find(&Finder::text("1\u{a0}ms after the answer"))
		.unwrap();
	// The plugin call and the server attempt both took 60 ms.
	assert_eq!(tester_calls.find_all(&Finder::text("60")).len(), 2);

	// The row names the attempt beside the call, quietly.
	assert!(
		!tester_calls
			.find_all(&Finder::text("list_projects"))
			.is_empty()
	);
	assert!(!tester_calls.find_all(&Finder::text("attempt 2")).is_empty());
	assert!(!tester_calls.find_all(&Finder::text("timeout")).is_empty());

	store::panel(Panel::Commits);
	let mut tester = tester();
	tester.find(&Finder::text("Guest reloaded at")).unwrap();
	tester.tap(&Finder::text("Start profiling")).unwrap();
	assert_eq!(hub::take_sent(), [(ios(), Command::StartProfiling)]);
}

#[test]
fn a_node_on_several_platforms_is_compared_and_highlighted_everywhere() {
	load(false);
	store::show(&SessionId::new("web"));
	store::update(|model| model.select(NodeRef::Native(3), MatchKey::new("src/screen.rs:3:5#0")));
	let mut tester = tester();
	tester
		.find(&Finder::label("web, this session: x 0, y 120, 390 by 40"))
		.unwrap();
	// The frame beside the web one names the platform, with the device
	// under it.
	tester
		.find(&Finder::label(
			"iOS · iPhone 17, x 0, y 120, 390 by 40, in a 390 by 40 window. Show it there",
		))
		.unwrap();
	tester
		.find(&Finder::text("390×40 ·\u{a0}iPhone\u{a0}17"))
		.unwrap();
	tester.tap(&Finder::text("Highlight everywhere")).unwrap();

	let key = MatchKey::new("src/screen.rs:3:5#0");

	assert_eq!(
		hub::take_sent(),
		[
			(
				SessionId::new("web"),
				Command::Highlight { key: key.clone() }
			),
			(ios(), Command::Highlight { key }),
		]
	);
}

#[test]
fn the_panel_layout_lists_sessions_as_chips() {
	load(true);
	assert_eq!(store::peek(|model| model.current.clone()), None);
	let mut tester = tester();
	tester
		.find(&Finder::text(
			"Waiting for the DevTools panel to name this tab's app.",
		))
		.unwrap();
	assert!(tester.find(&Finder::text("SESSIONS")).is_err());
	// One app's sessions: the chips name the platform alone.
	tester.tap(&Finder::text("web")).unwrap();
	assert_eq!(
		store::peek(|model| model.current.clone()),
		Some(SessionId::new("web"))
	);
}

#[test]
fn components_name_where_their_output_starts_and_are_searchable() {
	load(false);
	store::show(&ios());
	let mut tester = tester();
	// The root starts `Library`; its text belongs to the same component, so
	// only the button, another component, is named again.
	tester
		.find(&Finder::label("Library, View, p-4 dark:bg-black"))
		.unwrap();
	tester
		.find(&Finder::label("Text, p-4 dark:bg-black, “Library”"))
		.unwrap();
	tester
		.tap(&Finder::label(
			"NewProjectButton, Button, p-4 dark:bg-black, “New project”",
		))
		.unwrap();
	// The tree row and the inspector's title both name the component.
	assert_eq!(
		tester.find_all(&Finder::text("<NewProjectButton>")).len(),
		2
	);

	tester
		.enter_text(&Finder::label("Search the tree"), "newproject")
		.unwrap();
	// The match and its ancestor.
	assert_eq!(store::peek(|model| model.rows().len()), 2);
}

#[test]
fn a_list_narrows_to_the_rows_that_show_the_words_typed() {
	load(false);
	store::show(&ios());
	store::panel(Panel::Queries);
	let mut tester = tester();
	tester
		.enter_text(&Finder::label("Filter queries"), "tag")
		.unwrap();
	tester.pump();
	tester
		.find(&Finder::label("tags, pending, Vec<Tag>, no data yet"))
		.unwrap();
	assert!(tester.find_all(&Finder::text("projects")).is_empty());

	// The count says how many rows show, and, typed, says it aloud once.
	assert_eq!(tester.find_all(&Finder::text("1 of 2 queries")).len(), 2);
	// Words that match nothing keep the details pane; the list says so
	// and offers to clear the filter.
	store::search_list(Panel::Queries, "zzz");
	let tester = self::tester();
	tester
		.find(&Finder::text("No queries match “zzz”."))
		.unwrap();
	tester.find(&Finder::text("Clear the filter")).unwrap();
	store::search_list(Panel::Queries, "");
}

#[test]
fn a_list_sorts_by_a_column_and_back() {
	load(false);
	store::show(&ios());
	store::panel(Panel::Calls);
	let fetch = "http.fetch, plugin call, ok, started at 0.120\u{a0}s, took 60\u{a0}ms";
	let projects = "list_projects (attempt 2), server function, failed: timeout, started at 0.100\u{a0}s, took 60\u{a0}ms";
	let fetch_first = || {
		let tester = tester();
		tester.find(&Finder::label(fetch)).unwrap().frame.y
			< tester.find(&Finder::label(projects)).unwrap().frame.y
	};
	// Newest first, as they happened.
	assert!(fetch_first());
	tester().find(&Finder::label("Sort by start (s)")).unwrap();

	// By start: latest first, then earliest first, then back in time order.
	store::sort(Panel::Calls, 0, "start (s)", true);
	assert!(fetch_first());
	store::sort(Panel::Calls, 0, "start (s)", true);
	assert!(!fetch_first());
	store::sort(Panel::Calls, 0, "start (s)", true);
	assert!(fetch_first());
	assert!(store::peek(|model| model.sorts.is_empty()));
}

#[test]
fn a_commit_opens_the_calls_just_before_it_and_time_lists_clear() {
	load(false);
	store::show(&ios());
	store::panel(Panel::Commits);
	// The calls that answered just before a commit open on the calls list.
	tester()
		.tap(&Finder::label(
			"http.fetch, ok, 20\u{a0}ms before. Show it in Calls",
		))
		.unwrap();
	assert!(store::peek(|model| model.panel == Panel::Calls
		&& model.picked.get(&Panel::Calls).map(String::as_str)
			== Some("call-1")));

	// Back returns to the commit the link was followed from, and goes
	// once there is nowhere left to go back to.
	let picked = store::peek(|model| model.picked.get(&Panel::Commits).cloned());
	tester()
		.tap(&Finder::label("Back to Commits on iOS · iPhone 17"))
		.unwrap();
	assert!(store::peek(|model| model.panel == Panel::Commits
		&& model.picked.get(&Panel::Commits).cloned() == picked));
	assert!(
		tester()
			.find_all(&Finder::label("Back to Commits on iOS · iPhone 17"))
			.is_empty()
	);
	store::panel(Panel::Calls);

	// Clearing hides what's there, and nothing is lost: the strip stays,
	// with the way back where Clear was.
	tester().tap(&Finder::label("Clear calls")).unwrap();
	let mut cleared = tester();
	cleared
		.find(&Finder::text("No calls since you cleared"))
		.unwrap();
	assert!(cleared.find_all(&Finder::text("http.fetch")).is_empty());
	cleared.tap(&Finder::label("Show 2 cleared calls")).unwrap();
	assert!(!tester().find_all(&Finder::text("http.fetch")).is_empty());

	store::panel(Panel::Commits);
	tester().tap(&Finder::label("Clear commits")).unwrap();
	tester()
		.find(&Finder::text("No commits since you cleared"))
		.unwrap();
	tester()
		.find(&Finder::label("Show 1 cleared commit"))
		.unwrap();
}

#[test]
fn the_theme_cycles_through_the_device_light_and_dark() {
	load(false);

	for name in ["Theme: System", "Theme: Light", "Theme: Dark"] {
		tester().find(&Finder::label(name)).unwrap();
		store::cycle_appearance();
	}

	tester().find(&Finder::label("Theme: System")).unwrap();
}

#[test]
fn commits_after_profiling_stops_keep_the_times_recorded() {
	load(false);
	store::show(&ios());
	// A commit made with profiling off arrives after the profiled one.
	store::update(|model| {
		let session = model.sessions.get_mut(&ios()).unwrap();
		session.view.apply(&Event::Commit {
			commit: Commit {
				seq: 2,
				at_ms: 900,
				mutations: 1,
				layout_us: None,
				apply_us: None,
			},
		});
	});
	store::panel(Panel::Commits);
	let tester = tester();
	// The profiled commit keeps its total, and the median is its own.
	assert!(
		!tester
			.find_all(&Finder::text("median 0.41\u{a0}ms"))
			.is_empty()
	);
	assert!(
		!tester
			.find_all(&Finder::label(
				"Commit #1, at 0.200\u{a0}s, 4 mutations, layout 0.31\u{a0}ms, apply 0.10\u{a0}ms, total 0.41\u{a0}ms, 1.0× the median"
			))
			.is_empty(),
		"{}",
		tester.tree()
	);
	// The one made without profiling says so.
	assert!(
		!tester
			.find_all(&Finder::label(
				"Commit #2, at 0.900\u{a0}s, 1 mutation, not timed"
			))
			.is_empty()
	);
}
