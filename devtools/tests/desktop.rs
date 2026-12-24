//! Host-side tests for the standalone desktop debugger:
//! - native hub transport request construction, response decoding, and polling
//!   application against the shared `Model`;
//! - desktop connect screen states and transitions on the headless backend.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::future::Future;
use std::pin::Pin;
use std::task::Context;
use std::task::Poll;
use std::task::Waker;

use leptoskit_devtools_protocol::Capability;
use leptoskit_devtools_protocol::Command;
use leptoskit_devtools_protocol::Event;
use leptoskit_devtools_protocol::Hello;
use leptoskit_devtools_protocol::MatchKey;
use leptoskit_devtools_protocol::Node;
use leptoskit_devtools_protocol::NodeRef;
use leptoskit_devtools_protocol::Platform;
use leptoskit_devtools_protocol::SessionId;
use leptoskit_devtools_protocol::SessionInfo;
use leptoskit_devtools_protocol::SessionState;
use leptoskit_devtools_protocol::SessionView;
use leptoskit_devtools_protocol::Snapshot;
use leptoskit_devtools_protocol::Tree;
use leptoskit_devtools_ui::hub;
use leptoskit_devtools_ui::hub::native;
use leptoskit_devtools_ui::hub::native::HttpMethod;
use leptoskit_devtools_ui::hub::native::HttpRequest;
use leptoskit_devtools_ui::hub::native::HttpResponse;
use leptoskit_devtools_ui::model::Connection;
use leptoskit_devtools_ui::model::Desktop;
use leptoskit_devtools_ui::model::HubInfo;
use leptoskit_devtools_ui::model::Model;
use leptoskit_devtools_ui::store;
use leptoskit_devtools_ui::view;
use leptoskit_testing::Finder;
use leptoskit_testing::WidgetTester;

/// Polls an immediately-ready future to completion on the host without adding
/// an async runtime dependency to `devtools/`.
fn block_ready<F: Future>(future: F) -> F::Output {
	let mut future = Box::pin(future);
	let waker = Waker::noop();
	let mut context = Context::from_waker(waker);

	match Pin::as_mut(&mut future).poll(&mut context) {
		Poll::Ready(output) => output,
		Poll::Pending => panic!("test future must complete immediately"),
	}
}

fn tester() -> WidgetTester {
	WidgetTester::new(view::page, 1440.0, 800.0).unwrap()
}

fn sample_info(id: &str, platform: Platform, at: u64) -> SessionInfo {
	SessionInfo {
		id: SessionId::new(id),
		hello: Hello::new(
			"commonplace",
			platform,
			(platform == Platform::Linux).then(|| "desktop".to_owned()),
			[Capability::Tree, Capability::Styles, Capability::Navigation],
		),
		connected_at_ms: at,
		last_seen_ms: at,
	}
}

fn sample_state(info: SessionInfo, node_id: u64, label: &str) -> SessionState {
	let mut view = SessionView::default();
	view.apply(&Event::Snapshot {
		snapshot: Snapshot {
			tree: Tree {
				root: NodeRef::Native(node_id),
				nodes: vec![Node {
					id: NodeRef::Native(node_id),
					key: MatchKey::new("src/app.rs:10:5#0"),
					parent: None,
					kind: "Text".into(),
					source: None,
					frame: None,
					classes: vec!["p-4".into()],
					text: Some(label.into()),
					children: Vec::new(),
					component: Some("App".into()),
					styles: Vec::new(),
				}],
			},
			route: Some("/library".into()),
			queries: Vec::new(),
			mutations: Vec::new(),
			forms: Vec::new(),
			state: Vec::new(),
			calls: Vec::new(),
			rpc: Vec::new(),
			reactive_graph: None,
		},
	});
	SessionState { info, view }
}

fn json_response(status: u16, value: &impl serde::Serialize) -> HttpResponse {
	HttpResponse {
		status,
		body: serde_json::to_vec(value).unwrap(),
	}
}

#[test]
fn hub_addresses_are_validated_and_normalized() {
	assert_eq!(
		native::parse_hub_address("http://127.0.0.1:7340"),
		Ok("http://127.0.0.1:7340".to_owned())
	);
	assert_eq!(
		native::parse_hub_address("  HTTP://LOCALHOST:7341/  "),
		Ok("http://localhost:7341".to_owned())
	);
	assert_eq!(
		native::parse_hub_address("127.0.0.1:7342"),
		Ok("http://127.0.0.1:7342".to_owned())
	);
	assert_eq!(
		native::parse_hub_address("http://[::1]:7340/"),
		Ok("http://[::1]:7340".to_owned())
	);

	for bad in [
		"",
		"   ",
		"ftp://127.0.0.1:7340",
		"http://127.0.0.1",
		"http://127.0.0.1:0",
		"http://127.0.0.1:70000",
		"http://127.0.0.1:7340/api/hub",
		"http://127.0.0.1:7340?foo=1",
		"http://127.0.0.1:7340#hash",
		"http://user:pass@127.0.0.1:7340",
		"http://[::1",
		"http://127.0.0.1:7340 extra",
	] {
		assert!(native::parse_hub_address(bad).is_err(), "{bad:?}");
	}
}

#[test]
fn native_requests_match_the_hub_api_without_browser_origin_headers() {
	let base = "http://127.0.0.1:7340/";
	let hub = native::hub_info_request(base);
	assert_eq!(hub.method, HttpMethod::Get);
	assert_eq!(hub.url, "http://127.0.0.1:7340/api/hub");
	assert!(hub.body.is_empty());
	assert!(
		hub.headers
			.iter()
			.all(|(name, _)| !name.eq_ignore_ascii_case("origin")
				&& !name.eq_ignore_ascii_case("sec-fetch-site"))
	);

	let sessions = native::sessions_request(base);
	assert_eq!(sessions.method, HttpMethod::Get);
	assert_eq!(sessions.url, "http://127.0.0.1:7340/api/sessions");

	let special_id = SessionId::new("app/1 2");
	let session = native::session_state_request(base, &special_id);
	assert_eq!(session.method, HttpMethod::Get);
	assert_eq!(
		session.url,
		"http://127.0.0.1:7340/api/sessions/app%2F1%202"
	);

	let command = Command::Navigate {
		href: "/settings".into(),
	};
	let post = native::send_command_request(base, &special_id, &command).unwrap();
	assert_eq!(post.method, HttpMethod::Post);
	assert_eq!(
		post.url,
		"http://127.0.0.1:7340/api/sessions/app%2F1%202/commands"
	);
	assert!(post.headers.iter().any(|(name, value)| {
		name.eq_ignore_ascii_case("content-type") && value == "application/json"
	}));
	assert!(
		post.headers
			.iter()
			.all(|(name, _)| !name.eq_ignore_ascii_case("origin")
				&& !name.eq_ignore_ascii_case("sec-fetch-site"))
	);
	let decoded: Command = serde_json::from_slice(&post.body).unwrap();
	assert_eq!(decoded, command);
}

#[test]
fn response_decoding_extracts_hub_errors_and_accepts_204() {
	let ok_info = json_response(
		200,
		&serde_json::json!({ "version": "0.4.0", "root": "/work/app" }),
	);
	assert_eq!(
		native::decode_response::<HubInfo>(&ok_info).unwrap(),
		HubInfo {
			version: "0.4.0".into(),
			root: "/work/app".into(),
		}
	);

	let no_content = HttpResponse {
		status: 204,
		body: Vec::new(),
	};
	assert_eq!(native::check_empty_response(&no_content), Ok(()));

	let api_error = json_response(404, &serde_json::json!({ "error": "no such session" }));
	assert_eq!(
		native::decode_response::<HubInfo>(&api_error).unwrap_err(),
		"no such session (404)"
	);

	let plain_error = HttpResponse {
		status: 403,
		body: b"the Host header is not this hub".to_vec(),
	};
	assert_eq!(
		native::check_empty_response(&plain_error).unwrap_err(),
		"the Host header is not this hub (403)"
	);
}

#[test]
fn polling_loads_sessions_caches_hub_info_and_refreshes_only_selected_and_new() {
	let web_info = sample_info("web-1", Platform::Web, 10);
	let linux_info = sample_info("linux-1", Platform::Linux, 20);
	let web_state_v1 = sample_state(web_info.clone(), 1, "Initial web");
	let web_state_v2 = sample_state(web_info.clone(), 9, "Updated web");
	let linux_state = sample_state(linux_info.clone(), 2, "Desktop app");

	let mut model = Model {
		desktop: Some(Desktop::new(native::DEFAULT_ADDRESS)),
		..Model::default()
	};

	// First poll: hub info is unknown and no sessions are known yet.
	let urls = RefCell::new(Vec::new());
	let poll_1 = block_ready(native::poll_hub(
		native::DEFAULT_ADDRESS,
		model.hub.clone(),
		model.current.as_ref(),
		model.wanted.as_ref(),
		&BTreeSet::new(),
		|request: HttpRequest| {
			urls.borrow_mut().push(request.url.clone());
			let response = match request.url.as_str() {
				"http://127.0.0.1:7340/api/hub" => json_response(
					200,
					&serde_json::json!({ "version": "0.4.0", "root": "/work/commonplace" }),
				),
				"http://127.0.0.1:7340/api/sessions" => {
					json_response(200, &[web_info.clone(), linux_info.clone()])
				}
				"http://127.0.0.1:7340/api/sessions/web-1" => json_response(200, &web_state_v1),
				"http://127.0.0.1:7340/api/sessions/linux-1" => json_response(200, &linux_state),
				other => panic!("unexpected url {other}"),
			};

			async move { Ok(response) }
		},
	))
	.unwrap();

	assert_eq!(
		urls.into_inner(),
		[
			"http://127.0.0.1:7340/api/hub",
			"http://127.0.0.1:7340/api/sessions",
			"http://127.0.0.1:7340/api/sessions/web-1",
			"http://127.0.0.1:7340/api/sessions/linux-1",
		]
	);

	native::apply_poll_success(&mut model, poll_1);
	assert_eq!(model.connection, Connection::Live);
	assert_eq!(
		model.hub,
		Some(HubInfo {
			version: "0.4.0".into(),
			root: "/work/commonplace".into(),
		})
	);
	assert_eq!(model.current, Some(SessionId::new("web-1")));
	assert_eq!(model.sessions.len(), 2);

	// Select the node before the next poll so we can verify reselect by MatchKey.
	model.select(NodeRef::Native(1), MatchKey::new("src/app.rs:10:5#0"));

	// Second poll: hub info is cached, so only `/api/sessions` and the selected
	// session (`/api/sessions/web-1`) are requested.
	let known: BTreeSet<SessionId> = model.sessions.keys().cloned().collect();
	let urls = RefCell::new(Vec::new());
	let poll_2 = block_ready(native::poll_hub(
		native::DEFAULT_ADDRESS,
		model.hub.clone(),
		model.current.as_ref(),
		model.wanted.as_ref(),
		&known,
		|request: HttpRequest| {
			urls.borrow_mut().push(request.url.clone());
			let response = match request.url.as_str() {
				"http://127.0.0.1:7340/api/sessions" => {
					json_response(200, &[web_info.clone(), linux_info.clone()])
				}
				"http://127.0.0.1:7340/api/sessions/web-1" => json_response(200, &web_state_v2),
				other => panic!("unexpected url on steady-state poll: {other}"),
			};

			async move { Ok(response) }
		},
	))
	.unwrap();

	assert_eq!(
		urls.into_inner(),
		[
			"http://127.0.0.1:7340/api/sessions",
			"http://127.0.0.1:7340/api/sessions/web-1",
		]
	);

	native::apply_poll_success(&mut model, poll_2);
	// Selected session updated and selection followed the MatchKey to node 9.
	assert_eq!(
		model.selected.as_ref().map(|selection| &selection.node),
		Some(&NodeRef::Native(9))
	);
	assert_eq!(
		model.node().and_then(|node| node.text.as_deref()),
		Some("Updated web")
	);
	// Unselected session kept its cached view.
	assert!(
		model.sessions[&SessionId::new("linux-1")]
			.view
			.tree
			.is_some()
	);

	// Failed poll marks the connection lost with the error message.
	native::apply_poll_error(&mut model, "No hub answered at that address.".into());
	assert_eq!(model.connection, Connection::Lost);
	assert_eq!(
		model.desktop.as_ref().and_then(|d| d.error.as_deref()),
		Some("No hub answered at that address.")
	);
}

#[test]
fn connect_screen_shows_connecting_missing_validation_and_live_transitions() {
	// 1. Connecting state on startup with default address.
	store::update(|model| *model = Model::default());
	store::init_desktop(native::DEFAULT_ADDRESS);
	let _ = hub::take_reconnected();
	let _ = hub::take_retries();

	let mut tester = tester();
	tester.find(&Finder::test_id("connect-screen")).unwrap();
	tester.find(&Finder::text("leptoskit debugger")).unwrap();
	tester
		.find(&Finder::text("Connect to a DevTools hub"))
		.unwrap();
	tester
		.find(&Finder::text("Connecting to http://127.0.0.1:7340…"))
		.unwrap();
	tester.find(&Finder::text("leptoskit dev")).unwrap();
	assert!(tester.find(&Finder::text("Try again")).is_err());

	// 2. When no hub answers, the connect screen shows the failure and Retry button.
	store::update(|model| {
		native::apply_poll_error(model, "No hub answered at that address.".into());
	});
	tester = WidgetTester::new(view::page, 1440.0, 800.0).unwrap();
	tester
		.find(&Finder::text("No hub answered at http://127.0.0.1:7340"))
		.unwrap();
	tester
		.find(&Finder::text("No hub answered at that address."))
		.unwrap();
	tester.tap(&Finder::text("Try again")).unwrap();
	assert_eq!(hub::take_retries(), 1);
	assert_eq!(
		store::peek(|model| model.connection.clone()),
		Connection::Connecting
	);

	// 3. Invalid address disables Connect and shows a validation hint.
	tester
		.enter_text(&Finder::label("Hub address"), "not-a-hub")
		.unwrap();
	assert!(tester.tap(&Finder::text("Connect")).is_err());
	tester
		.find(&Finder::text(
			"Include the hub port, such as http://127.0.0.1:7340.",
		))
		.unwrap();

	// 4. Valid address normalizes and triggers a reconnect.
	tester
		.enter_text(&Finder::label("Hub address"), " 127.0.0.1:7341/ ")
		.unwrap();
	tester.tap(&Finder::text("Connect")).unwrap();
	assert_eq!(hub::take_reconnected(), ["http://127.0.0.1:7341"]);
	assert_eq!(
		store::peek(|model| model.desktop.as_ref().map(|d| d.address.clone())),
		Some("http://127.0.0.1:7341".to_owned())
	);

	// 5. Once a hub answers with a live session, the inspector renders using the
	// shared screen, and the header offers "Change hub".
	let linux_info = sample_info("linux-1", Platform::Linux, 50);
	let linux_state = sample_state(linux_info.clone(), 1, "Live widget");
	store::update(|model| {
		native::apply_poll_success(
			model,
			native::PollResult {
				hub: HubInfo {
					version: "0.4.0".into(),
					root: "/work/commonplace".into(),
				},
				infos: vec![linux_info],
				fetched: [(SessionId::new("linux-1"), linux_state)]
					.into_iter()
					.collect(),
			},
		);
	});
	tester = WidgetTester::new(view::page, 1440.0, 800.0).unwrap();
	assert!(tester.find(&Finder::test_id("connect-screen")).is_err());
	tester.find(&Finder::text("COMMONPLACE")).unwrap();
	tester.find(&Finder::text("Linux · desktop")).unwrap();
	tester
		.find(&Finder::label("App, Text, p-4, “Live widget”"))
		.unwrap();

	tester.find(&Finder::text("http://127.0.0.1:7341")).unwrap();

	// 6. Clicking "Change hub" re-opens the connect screen with a "Back" button.
	tester.tap(&Finder::text("Change hub")).unwrap();
	tester.find(&Finder::test_id("connect-screen")).unwrap();
	tester
		.find(&Finder::text(
			"Connected to leptoskit 0.4.0 at http://127.0.0.1:7341",
		))
		.unwrap();
	tester.tap(&Finder::text("Back")).unwrap();
	assert!(tester.find(&Finder::test_id("connect-screen")).is_err());
	tester.find(&Finder::text("COMMONPLACE")).unwrap();
}
