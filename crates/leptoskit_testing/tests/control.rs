//! Web control runs against a fake W3C driver: the protocol boundary of
//! `leptoskit_testing::control`, not a real browser.

#![cfg(all(feature = "native-ui", not(target_arch = "wasm32")))]

use std::collections::BTreeMap;
use std::io::BufRead;
use std::io::BufReader;
use std::io::ErrorKind;
use std::io::Read;
use std::io::Write;
use std::net::TcpListener;
use std::net::TcpStream;
use std::time::Duration;
use std::time::Instant;

use base64::Engine;
use leptoskit_testing::control::Browser;
use leptoskit_testing::control::Direction;
use leptoskit_testing::control::Document;
use leptoskit_testing::control::Locator;
use leptoskit_testing::control::Point;
use leptoskit_testing::control::Step;
use leptoskit_testing::control::Target;
use leptoskit_testing::control::TargetKind;
use leptoskit_testing::control::remote::Remote;
use leptoskit_testing::control::run_with_remotes;
use serde_json::Value;
use serde_json::json;

const ELEMENT_KEY: &str = "element-6066-11e4-a52e-4f735466cecf";

struct Reply {
	path: &'static str,
	value: Value,
	/// Whether the same request may come again before the next one does, as when
	/// the screen is watched until nothing on it moves.
	again: bool,
}

fn reply(path: &'static str, value: Value) -> Reply {
	Reply {
		path,
		value,
		again: false,
	}
}

fn screen(path: &'static str, tree: &str) -> Reply {
	Reply {
		again: true,
		..reply(path, json!(tree))
	}
}

/// What a Mac's driver is asked before each click. It has one screen, unless a
/// reply says otherwise.
const SCREEN: &str = "/window/rect ";

/// One request per reply; panics on anything unexpected.
fn server(replies: Vec<Reply>) -> (String, std::thread::JoinHandle<Vec<Value>>) {
	server_at("http://127.0.0.1:0", replies)
}

/// [`server`] at an address an earlier one had, as a driver that stays up.
fn server_at(endpoint: &str, replies: Vec<Reply>) -> (String, std::thread::JoinHandle<Vec<Value>>) {
	let listener = TcpListener::bind(endpoint.trim_start_matches("http://")).unwrap();
	listener.set_nonblocking(true).unwrap();
	let endpoint = format!("http://{}", listener.local_addr().unwrap());
	let handle = std::thread::spawn(move || {
		let mut bodies = Vec::new();
		let mut last: Option<Reply> = None;

		for expected in replies {
			loop {
				let mut stream = accept(&listener, expected.path);
				let (first, sent) = request(&stream);
				let is_again = !first.contains(expected.path)
					&& last
						.as_ref()
						.is_some_and(|last| last.again && first.contains(last.path));

				if first.contains(SCREEN) && !expected.path.contains(SCREEN) {
					answer(
						&mut stream,
						&json!({"x": 0, "y": 0, "width": 1200, "height": 800}),
					);
					continue;
				}

				if let Some(last) = last.as_ref().filter(|_| is_again) {
					answer(&mut stream, &last.value);
					continue;
				}

				assert!(
					first.contains(expected.path),
					"{first} should contain {}",
					expected.path
				);
				bodies.push(sent);
				answer(&mut stream, &expected.value);
				break;
			}

			last = Some(expected);
		}

		bodies
	});
	(endpoint, handle)
}

fn accept(listener: &TcpListener, expected: &str) -> TcpStream {
	let deadline = Instant::now() + Duration::from_secs(10);

	loop {
		match listener.accept() {
			Ok((stream, _)) => {
				stream.set_nonblocking(false).unwrap();
				stream
					.set_read_timeout(Some(Duration::from_secs(5)))
					.unwrap();
				return stream;
			}

			Err(error) if error.kind() == ErrorKind::WouldBlock && Instant::now() < deadline => {
				std::thread::sleep(Duration::from_millis(5));
			}

			Err(error) => panic!("expected {expected}: {error}"),
		}
	}
}

/// The first line of a request and its body. Only what somebody has copied is
/// kept out of Appium's log.
fn request(stream: &TcpStream) -> (String, Value) {
	let mut reader = BufReader::new(stream);
	let mut first = String::new();
	reader.read_line(&mut first).unwrap();
	let mut length = 0;
	let mut unlogged = false;

	loop {
		let mut line = String::new();
		reader.read_line(&mut line).unwrap();

		if line == "\r\n" {
			break;
		}

		let line = line.to_lowercase();
		unlogged |= line.trim() == "x-appium-is-sensitive: true";

		if let Some(value) = line.strip_prefix("content-length:") {
			length = value.trim().parse().unwrap();
		}
	}

	let mut bytes = vec![0; length];
	reader.read_exact(&mut bytes).unwrap();
	let body = if bytes.is_empty() {
		Value::Null
	} else {
		serde_json::from_slice(&bytes).unwrap()
	};
	let script = body["script"].as_str().unwrap_or_default();
	assert_eq!(unlogged, script.ends_with("Clipboard"), "{body}");

	(first, body)
}

fn answer(stream: &mut TcpStream, value: &Value) {
	let body = json!({ "value": value }).to_string();
	write!(
		stream,
		"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: \
		 close\r\n\r\n{body}",
		body.len()
	)
	.unwrap();
}

fn png() -> Vec<u8> {
	let mut bytes = Vec::new();
	{
		let mut encoder = png::Encoder::new(&mut bytes, 2, 1);
		encoder.set_color(png::ColorType::Rgb);
		encoder
			.write_header()
			.unwrap()
			.write_image_data(&[255, 0, 0, 0, 255, 0])
			.unwrap();
	}
	bytes
}

/// The test target for a device kind, with the web fields cleared.
fn device_target(kind: TargetKind, device: &str) -> Target {
	Target {
		kind,
		device: Some(device.to_owned()),
		remote: None,
		application: None,
		url: None,
		browser: None,
		endpoint: None,
		capabilities: BTreeMap::default(),
		headless: true,
		startup_seconds: 300,
		command_seconds: 30,
		wait_seconds: 1,
		artifacts: std::env::temp_dir().join("leptoskit-control-tests"),
	}
}

fn web_target(endpoint: &str) -> Target {
	Target {
		kind: TargetKind::Web,
		device: None,
		remote: None,
		application: None,
		url: Some("https://example.com/journey".to_owned()),
		browser: Some(Browser::Chrome),
		endpoint: Some(endpoint.to_owned()),
		capabilities: BTreeMap::default(),
		headless: true,
		startup_seconds: 300,
		command_seconds: 30,
		wait_seconds: 1,
		artifacts: std::env::temp_dir().join("leptoskit-control-tests"),
	}
}

fn connect_replies() -> Vec<Reply> {
	vec![
		reply("GET /status ", json!({"ready": true})),
		reply("POST /session ", json!({"sessionId": "s"})),
		reply("POST /session/s/timeouts ", Value::Null),
		reply("POST /session/s/url ", Value::Null),
	]
}

#[test]
fn a_web_journey_navigates_taps_and_keeps_its_screenshot() {
	let bytes = png();
	// expect_visible, enter_text, tap, and expect_text all resolve the same
	// element; each step polls it afresh.
	let mut replies = connect_replies();
	replies.extend([
		reply("POST /session/s/elements ", json!([{ELEMENT_KEY: "one"}])),
		reply("GET /session/s/element/one/displayed ", json!(true)),
		reply("POST /session/s/elements ", json!([{ELEMENT_KEY: "one"}])),
		reply("GET /session/s/element/one/displayed ", json!(true)),
		reply("GET /session/s/element/one/enabled ", json!(true)),
		reply("POST /session/s/element/one/clear ", Value::Null),
		reply("POST /session/s/element/one/value ", Value::Null),
		reply("POST /session/s/elements ", json!([{ELEMENT_KEY: "one"}])),
		reply("GET /session/s/element/one/displayed ", json!(true)),
		reply("GET /session/s/element/one/enabled ", json!(true)),
		reply("POST /session/s/element/one/click ", Value::Null),
		reply("POST /session/s/elements ", json!([{ELEMENT_KEY: "one"}])),
		reply("GET /session/s/element/one/displayed ", json!(true)),
		reply("GET /session/s/element/one/text ", json!("Hello Ifiok")),
		reply(
			"GET /session/s/screenshot ",
			json!(base64::engine::general_purpose::STANDARD.encode(&bytes)),
		),
		reply("DELETE /session/s ", Value::Null),
	]);
	let (endpoint, server) = server(replies);
	let document = Document {
		schema_version: 1,
		target: web_target(&endpoint),
		steps: vec![
			Step::ExpectVisible {
				locator: Locator::Text("Leptoskit control".to_owned()),
			},
			Step::EnterText {
				locator: Locator::Css("#name".to_owned()),
				text: "Ifiok".to_owned(),
			},
			Step::Tap {
				locator: Locator::Css("#open".to_owned()),
			},
			Step::ExpectText {
				locator: Locator::Id("title".to_owned()),
				text: "Hello Ifiok".to_owned(),
			},
			Step::Screenshot {
				label: "after open".to_owned(),
			},
		],
	};
	let outcome = leptoskit_testing::control::run(&document);
	assert!(outcome.passed, "{:?}", outcome.error);
	assert_eq!(outcome.steps.len(), 5);

	assert_eq!(outcome.steps[2].action, "tap");
	let artifact = outcome.steps[4].artifact.as_ref().unwrap();
	assert_eq!(std::fs::read(artifact).unwrap(), bytes);
	assert!(
		artifact
			.file_name()
			.unwrap()
			.to_string_lossy()
			.contains("after-open")
	);
	let requests = server.join().unwrap();
	let capabilities = &requests[1]["capabilities"]["alwaysMatch"];
	assert_eq!(capabilities["browserName"], "chrome");
	assert_eq!(
		capabilities["goog:chromeOptions"]["args"],
		json!(["--headless=new"])
	);

	assert_eq!(requests[3]["url"], "https://example.com/journey");
	// The css locator reached the driver as a css selector, not an xpath:
	// the tap's element search, after the earlier steps' polls.
	assert_eq!(requests[11]["using"], json!("css selector"));
	assert_eq!(requests[11]["value"], json!("#open"));
	std::fs::remove_dir_all(outcome.artifacts.unwrap()).unwrap();
}

#[test]
fn a_website_gets_a_double_click() {
	let mut replies = connect_replies();
	replies.push(reply(
		"POST /session/s/elements ",
		json!([{ELEMENT_KEY: "word"}]),
	));
	replies.push(reply("GET /session/s/element/word/displayed ", json!(true)));
	replies.push(reply("POST /session/s/actions ", Value::Null));
	replies.push(reply("POST /session/s/actions ", Value::Null));
	replies.push(reply("DELETE /session/s ", Value::Null));
	let clicks = replies.len() - 3;
	let (endpoint, server) = server(replies);
	let outcome = leptoskit_testing::control::run(&Document {
		schema_version: 1,
		target: web_target(&endpoint),
		steps: vec![
			Step::DoubleTap {
				locator: Locator::Css("#word".to_owned()),
			},
			Step::DoubleTapPoint { x: 20, y: 40 },
		],
	});
	assert!(outcome.passed, "{:?}", outcome.error);

	let requests = server.join().unwrap();
	let [element, place] = [&requests[clicks], &requests[clicks + 1]].map(|request| {
		let mouse = &request["actions"][0];
		assert_eq!(mouse["parameters"]["pointerType"], "mouse");
		let actions = mouse["actions"].as_array().unwrap();
		let presses = actions.iter().filter(|one| one["type"] == "pointerDown");
		assert_eq!(presses.count(), 2);
		&actions[0]
	});
	assert_eq!(element["origin"][ELEMENT_KEY], "word");
	assert_eq!((&place["x"], &place["y"]), (&json!(20), &json!(40)));
	std::fs::remove_dir_all(outcome.artifacts.unwrap()).unwrap();
}

#[test]
fn a_drag_on_a_website_starts_when_both_ends_are_in_view() {
	let run = |points: Value, pressed: bool| {
		let mut replies = connect_replies();
		// The end is looked up first, the start last.
		for card in ["done", "card"] {
			replies.push(reply(
				"POST /session/s/elements ",
				json!([{ELEMENT_KEY: card}]),
			));
			replies.push(reply(
				if card == "done" {
					"GET /session/s/element/done/displayed "
				} else {
					"GET /session/s/element/card/displayed "
				},
				json!(true),
			));
		}

		replies.push(reply("POST /session/s/execute/sync ", points));

		if pressed {
			replies.push(reply("POST /session/s/actions ", Value::Null));
		}

		replies.push(reply("DELETE /session/s ", Value::Null));

		let (endpoint, server) = server(replies);
		let outcome = leptoskit_testing::control::run(&Document {
			schema_version: 1,
			target: web_target(&endpoint),
			steps: vec![
				serde_json::from_value(
					json!({"action": "drag", "start": "Cake", "end": {"after": "Done"}}),
				)
				.unwrap(),
			],
		});
		std::fs::remove_dir_all(outcome.artifacts.as_ref().unwrap()).unwrap();
		(outcome, server.join().unwrap())
	};

	let card = json!({"x1": 0, "y1": 0, "x2": 20, "y2": 40});
	let done = json!({"x1": 0, "y1": 80, "x2": 20, "y2": 120});
	let (outcome, requests) = run(json!([card, done]), true);
	assert!(outcome.passed, "{:?}", outcome.error);
	assert_eq!(
		requests[8]["args"][0],
		json!([
			{"place": {"element": {ELEMENT_KEY: "card"}}, "side": null},
			{"place": {"element": {ELEMENT_KEY: "done"}}, "side": "below"}
		])
	);

	// Points, because a driver scrolls to an element while the button is down.
	let moves = requests[9]["actions"][0]["actions"]
		.as_array()
		.unwrap()
		.iter()
		.filter(|action| action["type"] == "pointerMove")
		.map(|action| (action["x"].clone(), action["y"].clone()))
		.collect::<Vec<_>>();
	assert_eq!(moves.first(), Some(&(json!(10), json!(20))));
	assert_eq!(moves.last(), Some(&(json!(10), json!(114))));

	let (outcome, _) = run(Value::Null, false);
	assert!(!outcome.passed);
	assert!(outcome.error.unwrap().contains("both ends"));
}

#[test]
fn a_failed_step_stops_the_journey_and_reports_it() {
	let mut replies = connect_replies();
	replies.extend([
		// Two matches make the tap fail immediately instead of polling to the
		// wait deadline, so the fake server's replies stay enumerable.
		reply(
			"POST /session/s/elements ",
			json!([{ELEMENT_KEY: "one"}, {ELEMENT_KEY: "two"}]),
		),
		reply("GET /session/s/element/one/displayed ", json!(true)),
		reply("GET /session/s/element/two/displayed ", json!(true)),
		reply("DELETE /session/s ", Value::Null),
	]);
	let (endpoint, server) = server(replies);
	let document = Document {
		schema_version: 1,
		target: web_target(&endpoint),
		steps: vec![
			Step::Tap {
				locator: Locator::Text("Ambiguous".to_owned()),
			},
			Step::Screenshot {
				label: "never".to_owned(),
			},
		],
	};
	let outcome = leptoskit_testing::control::run(&document);
	assert!(!outcome.passed);
	assert_eq!(outcome.steps.len(), 1);
	assert_eq!(outcome.steps[0].status, "error");

	assert!(
		outcome.steps[0]
			.error
			.as_deref()
			.unwrap()
			.contains("matched 2")
	);
	let artifacts = outcome.artifacts.unwrap();
	std::fs::remove_dir_all(artifacts).unwrap();
	server.join().unwrap();
}

#[test]
fn invalid_targets_report_before_any_connection() {
	let document = Document {
		schema_version: 1,
		target: Target {
			kind: TargetKind::Web,
			device: None,
			remote: None,
			application: None,
			url: None,
			browser: None,
			endpoint: None,
			capabilities: BTreeMap::default(),
			headless: true,
			startup_seconds: 300,
			command_seconds: 30,
			wait_seconds: 15,
			artifacts: std::env::temp_dir().join("leptoskit-control-tests"),
		},
		steps: vec![],
	};
	let outcome = leptoskit_testing::control::run(&document);
	assert!(!outcome.passed);
	assert!(outcome.error.as_deref().unwrap().contains("require a url"));
	assert!(outcome.steps.is_empty());
}

/// Every driver step a document can carry, in one journey: each arm of the
/// executor's dispatch has to run at least once against a real W3C session.
#[test]
fn every_driver_step_runs_through_the_session() {
	let (endpoint, server) = server(vec![
		reply("GET /status ", json!({"ready": true})),
		reply("POST /session ", json!({"sessionId": "s"})),
		reply("POST /session/s/timeouts ", Value::Null),
		reply("POST /session/s/url ", Value::Null),
		// type_text: one key action.
		reply("POST /session/s/actions ", Value::Null),
		// press_key: one key action.
		reply("POST /session/s/actions ", Value::Null),
		// swipe: one pointer action.
		reply("POST /session/s/actions ", Value::Null),
		// perform_actions: raw sources.
		reply("POST /session/s/actions ", Value::Null),
		// expect_absent: one elements poll, no matches.
		reply("POST /session/s/elements ", json!([])),
		// alert_text.
		reply("GET /session/s/alert/text ", json!("Continue?")),
		// accept_alert reads then accepts.
		reply("GET /session/s/alert/text ", json!("Continue?")),
		reply("POST /session/s/alert/accept ", Value::Null),
		// dismiss_alert reads then dismisses.
		reply("GET /session/s/alert/text ", json!("Continue?")),
		reply("POST /session/s/alert/dismiss ", Value::Null),
		// native_command: a driver extension.
		reply("POST /session/s/execute/sync ", json!({"answer": 42})),
		// source: the page's markup.
		reply("GET /session/s/source ", json!("<html></html>")),
		reply("DELETE /session/s ", Value::Null),
	]);
	let document = Document {
		schema_version: 1,
		target: web_target(&endpoint),
		steps: vec![
			Step::TypeText {
				text: "hello".to_owned(),
			},
			Step::PressKey {
				key: "a".to_owned(),
				times: None,
			},
			Step::Swipe {
				start: Point { x: 10, y: 20 },
				end: Point { x: 10, y: 200 },
				duration_ms: Some(50),
			},
			Step::PerformActions {
				sources: json!([{"type": "key", "id": "raw", "actions": []}]),
			},
			Step::ExpectAbsent {
				locator: Locator::Text("Gone".to_owned()),
			},
			Step::AlertText,
			Step::AcceptAlert,
			Step::DismissAlert,
			Step::NativeCommand {
				script: "mobile: shake".to_owned(),
				arguments: json!(null),
			},
			Step::Source,
		],
	};
	let outcome = leptoskit_testing::control::run(&document);
	assert!(outcome.passed, "{:?}", outcome.error);
	assert_eq!(outcome.steps.len(), 10);
	let alert = outcome.steps[5].value.as_ref().unwrap();
	assert_eq!(alert, "Continue?");
	let command = outcome.steps[8].value.as_ref().unwrap();

	assert_eq!(command["answer"], 42);
	assert_eq!(
		outcome.steps[9].value.as_ref().and_then(Value::as_str),
		Some("<html></html>")
	);
	let requests = server.join().unwrap();
	// The swipe reached the driver as one pointer action sequence.
	let swipe = &requests[6];
	assert_eq!(swipe["actions"][0]["type"], "pointer");
	std::fs::remove_dir_all(outcome.artifacts.unwrap()).unwrap();
}

/// Every device step runs through the executor and fails fast when the
/// platform tool rejects its target — a bogus identifier on every platform,
/// with or without the tool installed.
#[test]
fn device_steps_report_tool_failures_per_step() {
	fn run_one(kind: TargetKind, device: &str, step: Step) -> leptoskit_testing::control::Outcome {
		let document = Document {
			schema_version: 1,
			target: device_target(kind, device),
			steps: vec![step],
		};
		let outcome = leptoskit_testing::control::run(&document);
		assert!(
			!outcome.passed,
			"{kind:?} step should fail against a bogus device"
		);
		assert_ne!(outcome.error.as_deref().unwrap_or_default(), "");
		outcome
	}
	let simulator = TargetKind::IosSimulator;
	let android = TargetKind::Android;
	run_one(
		simulator,
		"00000000-0000-0000-0000-000000000000",
		Step::Boot,
	);

	run_one(
		simulator,
		"00000000-0000-0000-0000-000000000000",
		Step::Shutdown,
	);
	run_one(
		simulator,
		"00000000-0000-0000-0000-000000000000",
		Step::StartApp {
			identifier: "no.such.app".to_owned(),
			arguments: Vec::new(),
			environment: BTreeMap::default(),
		},
	);
	run_one(
		simulator,
		"00000000-0000-0000-0000-000000000000",
		Step::StopApp {
			identifier: "no.such.app".to_owned(),
		},
	);
	run_one(
		simulator,
		"00000000-0000-0000-0000-000000000000",
		Step::DeviceScreenshot {
			label: "nothing".to_owned(),
		},
	);
	run_one(
		simulator,
		"00000000-0000-0000-0000-000000000000",
		Step::Logs {
			tail: Some(5),
			minutes: Some(1),
		},
	);
	run_one(
		android,
		"bogus-serial",
		Step::StartApp {
			identifier: "no.such.app".to_owned(),
			arguments: Vec::new(),
			environment: BTreeMap::default(),
		},
	);
	run_one(
		android,
		"bogus-serial",
		Step::StopApp {
			identifier: "no.such.app".to_owned(),
		},
	);
	run_one(
		android,
		"bogus-serial",
		Step::DeviceScreenshot {
			label: "nothing".to_owned(),
		},
	);

	run_one(android, "bogus-serial", Step::DeviceTap { x: 1, y: 1 });
	run_one(
		android,
		"bogus-serial",
		Step::DeviceSwipe {
			start: Point { x: 1, y: 1 },
			end: Point { x: 2, y: 2 },
			duration_ms: None,
		},
	);
	run_one(
		android,
		"bogus-serial",
		Step::DeviceKey {
			key: "BACK".to_owned(),
		},
	);
	run_one(
		android,
		"bogus-serial",
		Step::Logs {
			tail: Some(5),
			minutes: None,
		},
	);
}

/// A native (Appium) journey over the same document runner, against the fake
/// W3C driver: the control executor must reach the platform drivers it
/// already uses for native tests, not just browsers.
#[test]
fn a_native_journey_runs_through_the_shared_session() {
	let bytes = png();
	let (endpoint, server) = server(vec![
		reply("GET /status ", json!({"ready": true})),
		reply("POST /session ", json!({"sessionId": "n"})),
		reply("POST /session/n/timeouts ", Value::Null),
		// expect_visible.
		reply("POST /session/n/elements ", json!([{ELEMENT_KEY: "field"}])),
		reply("GET /session/n/element/field/displayed ", json!(true)),
		// enter_text: the app's snapshot doesn't show the id, so the driver has
		// to find it.
		screen("GET /session/n/source ", DRIVER_SNAPSHOT_XML),
		reply("POST /session/n/elements ", json!([{ELEMENT_KEY: "field"}])),
		reply("GET /session/n/element/field/displayed ", json!(true)),
		reply("GET /session/n/element/field/enabled ", json!(true)),
		reply("POST /session/n/element/field/clear ", Value::Null),
		reply("POST /session/n/element/field/value ", Value::Null),
		// type_text and press_key: one key action each.
		reply("POST /session/n/actions ", Value::Null),
		reply("POST /session/n/actions ", Value::Null),
		// swipe.
		reply("POST /session/n/execute/sync ", Value::Null),
		// tap: the button, then expect_text reads the title.
		screen("GET /session/n/source ", DRIVER_SNAPSHOT_XML),
		reply("POST /session/n/elements ", json!([{ELEMENT_KEY: "field"}])),
		reply("GET /session/n/element/field/displayed ", json!(true)),
		reply("GET /session/n/element/field/enabled ", json!(true)),
		reply("POST /session/n/element/field/click ", Value::Null),
		reply("POST /session/n/elements ", json!([{ELEMENT_KEY: "field"}])),
		reply("GET /session/n/element/field/displayed ", json!(true)),
		reply("GET /session/n/element/field/text ", json!("hello")),
		// expect_absent: no such text.
		reply("GET /session/n/source ", json!(DRIVER_SNAPSHOT_XML)),
		// alert_text, then accept and dismiss read before acting.
		reply("GET /session/n/alert/text ", json!("Allow?")),
		reply("GET /session/n/alert/text ", json!("Allow?")),
		reply("POST /session/n/alert/accept ", Value::Null),
		reply("GET /session/n/alert/text ", json!("Allow?")),
		reply("POST /session/n/alert/dismiss ", Value::Null),
		// native_command.
		reply("POST /session/n/execute/sync ", json!({"pressed": true})),
		// screenshot: where the app is, the Mac's screens, and the picture.
		reply("GET /session/n/source ", json!(MAC_XML)),
		reply(
			"POST /session/n/execute/sync ",
			json!({"1": {"id": 1, "rect": {"x": 0, "y": 0, "width": 1200, "height": 600}}}),
		),
		reply(
			"POST /session/n/execute/sync ",
			json!({"1": {"payload": base64::engine::general_purpose::STANDARD.encode(&bytes)}}),
		),
		reply("GET /session/n/source ", json!("<app><button/></app>")),
		reply("DELETE /session/n ", Value::Null),
	]);
	let document = Document {
		schema_version: 1,
		target: Target {
			kind: TargetKind::Macos,
			device: None,
			remote: None,
			application: Some(leptoskit_testing::native::Application::Identifier(
				"dev.example.app".to_owned(),
			)),
			url: None,
			browser: None,
			endpoint: Some(endpoint),
			capabilities: BTreeMap::default(),
			headless: true,
			startup_seconds: 300,
			command_seconds: 30,
			wait_seconds: 1,
			artifacts: std::env::temp_dir().join("leptoskit-control-tests"),
		},
		steps: vec![
			Step::ExpectVisible {
				locator: Locator::AccessibilityId("field".to_owned()),
			},
			Step::EnterText {
				locator: Locator::AccessibilityId("field".to_owned()),
				text: "hello".to_owned(),
			},
			Step::TypeText {
				text: "more".to_owned(),
			},
			Step::PressKey {
				key: "a".to_owned(),
				times: None,
			},
			Step::Swipe {
				start: Point { x: 1, y: 2 },
				end: Point { x: 1, y: 9 },
				duration_ms: None,
			},
			Step::Tap {
				locator: Locator::AccessibilityId("field".to_owned()),
			},
			Step::ExpectText {
				locator: Locator::AccessibilityId("field".to_owned()),
				text: "hello".to_owned(),
			},
			Step::ExpectAbsent {
				locator: Locator::Text("Gone".to_owned()),
			},
			Step::AlertText,
			Step::AcceptAlert,
			Step::DismissAlert,
			Step::NativeCommand {
				script: "mobile: pressButton".to_owned(),
				arguments: json!("Home"),
			},
			Step::Screenshot {
				label: "typed".to_owned(),
			},
			Step::Source,
		],
	};
	let outcome = leptoskit_testing::control::run(&document);
	assert!(outcome.passed, "{:?}", outcome.error);
	assert_eq!(outcome.steps.len(), 14);
	let requests = server.join().unwrap();
	let capabilities = &requests[1]["capabilities"]["alwaysMatch"];

	assert_eq!(capabilities["appium:automationName"], "Mac2");
	assert_eq!(capabilities["appium:bundleId"], "dev.example.app");
	std::fs::remove_dir_all(outcome.artifacts.unwrap()).unwrap();
}

#[test]
fn gesture_steps_reach_the_driver_as_pointer_actions() {
	let (endpoint, server) = server(vec![
		reply("GET /status ", json!({"ready": true})),
		reply("POST /session ", json!({"sessionId": "s"})),
		reply("POST /session/s/timeouts ", Value::Null),
		reply("POST /session/s/url ", Value::Null),
		reply("POST /session/s/actions ", Value::Null),
		reply("POST /session/s/actions ", Value::Null),
		reply("POST /session/s/actions ", Value::Null),
		reply("POST /session/s/actions ", Value::Null),
		reply("DELETE /session/s ", Value::Null),
	]);
	let document = Document {
		schema_version: 1,
		target: web_target(&endpoint),
		steps: vec![
			Step::TapPoint { x: 200, y: 400 },
			Step::LongPress {
				x: 200,
				y: 400,
				duration_ms: Some(600),
			},
			Step::Pan {
				start: Point { x: 200, y: 400 },
				end: Point { x: 280, y: 400 },
				duration_ms: Some(300),
			},
			Step::Pinch {
				x: 200,
				y: 400,
				start_span: 80,
				end_span: 160,
				duration_ms: Some(300),
			},
		],
	};
	let outcome = leptoskit_testing::control::run(&document);
	assert!(outcome.passed, "{:?}", outcome.error);
	let requests = server.join().unwrap();
	let actions = &requests[4]["actions"];
	assert_eq!(actions[0]["id"], "leptoskit-tap");
	assert_eq!(requests[5]["actions"][0]["actions"][2]["duration"], 600);

	assert_eq!(requests[6]["actions"][0]["actions"][2]["x"], 280);
	assert_eq!(requests[7]["actions"].as_array().unwrap().len(), 2);
	assert_eq!(actions[0]["parameters"]["pointerType"], "touch");
	std::fs::remove_dir_all(outcome.artifacts.unwrap()).unwrap();
}

const EXECUTE: &str = "POST /session/s/execute/sync ";

/// What the Mac's driver was told, as the command and its arguments.
fn mac_command(request: &Value) -> (&str, &Value) {
	(request["script"].as_str().unwrap(), &request["args"][0])
}

#[test]
fn a_mac_is_controlled_with_the_commands_of_its_driver() {
	let (endpoint, server) = server(vec![
		reply("GET /status ", json!({"ready": true})),
		reply("POST /session ", json!({"sessionId": "s"})),
		reply("POST /session/s/timeouts ", Value::Null),
		reply(
			"GET /session/s/window/rect ",
			json!({"x": -1200, "y": 100, "width": 1200, "height": 800}),
		),
		reply(EXECUTE, Value::Null),
		reply(EXECUTE, Value::Null),
		reply(EXECUTE, Value::Null),
		reply(EXECUTE, Value::Null),
		reply("DELETE /session/s ", Value::Null),
	]);
	let document = Document {
		schema_version: 1,
		target: macos_driver_target(endpoint, &std::env::temp_dir()),
		steps: vec![
			// On a second screen to the left, which has the focus.
			Step::TapPoint { x: -200, y: 400 },
			Step::LongPress {
				x: 200,
				y: 400,
				duration_ms: Some(600),
			},
			Step::Pan {
				start: Point { x: 200, y: 400 },
				end: Point { x: 280, y: 400 },
				duration_ms: Some(400),
			},
			Step::Swipe {
				start: Point { x: 10, y: 10 },
				end: Point { x: 10, y: 40 },
				duration_ms: Some(200),
			},
		],
	};
	let outcome = leptoskit_testing::control::run(&document);
	assert!(outcome.passed, "{:?}", outcome.error);

	let requests = server.join().unwrap();
	// The driver counts from the corner of that screen.
	assert_eq!(
		mac_command(&requests[4]),
		("macos: click", &json!({"x": 1000, "y": 300}))
	);

	let (script, hold) = mac_command(&requests[5]);
	assert_eq!(script, "macos: clickAndDragAndHold");
	assert_eq!((&hold["startX"], &hold["endX"]), (&json!(200), &json!(200)));
	assert_eq!(hold["duration"], 0.6);

	let (script, pan) = mac_command(&requests[6]);
	assert_eq!(script, "macos: clickAndDragAndHold");
	assert_eq!((&pan["startX"], &pan["endX"]), (&json!(200), &json!(280)));
	assert_eq!(pan["velocity"], 200.0);
	assert_eq!(mac_command(&requests[7]).1["velocity"], 150.0);

	std::fs::remove_dir_all(outcome.artifacts.unwrap()).unwrap();
}

/// A Mac's window with a list that has more rows than fit, a pop-up menu, and
/// a closed menu in the menu bar. `{rows}` is where the first row is, and
/// `{menu}` what is in the pop-up menu.
const MAC_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<XCUIElementTypeApplication elementType="2" identifier="" label="" title="Demo" enabled="false" selected="false" x="0" y="0" width="0" height="0">
  <XCUIElementTypeWindow elementType="4" identifier="_NS:10" label="" title="Trips" enabled="false" selected="false" x="100" y="100" width="400" height="300">
    <XCUIElementTypePopUpButton elementType="14" identifier="_NS:20" label="" title="" value="Weekly" enabled="true" selected="false" x="180" y="140" width="120" height="24">{menu}</XCUIElementTypePopUpButton>
    <XCUIElementTypeStaticText elementType="48" identifier="_NS:21" label="" title="" value="Repeat:" enabled="true" selected="false" x="110" y="140" width="60" height="24"/>
    <XCUIElementTypeScrollView elementType="46" identifier="_NS:30" label="" title="" enabled="false" selected="false" x="100" y="200" width="400" height="200">
      <XCUIElementTypeTable elementType="35" identifier="_NS:31" label="" title="" enabled="false" selected="false" x="100" y="{rows}" width="400" height="1000">
        <XCUIElementTypeTableRow elementType="37" identifier="" label="" title="" enabled="false" selected="false" x="100" y="{rows}" width="400" height="40">
          <XCUIElementTypeCell elementType="75" identifier="" label="" title="" enabled="false" selected="false" x="100" y="{rows}" width="400" height="40">
            <XCUIElementTypeStaticText elementType="48" identifier="" label="" title="" value="Oslo" enabled="true" selected="false" x="110" y="{rows}" width="100" height="40"/>
          </XCUIElementTypeCell>
        </XCUIElementTypeTableRow>
        <XCUIElementTypeTableRow elementType="37" identifier="" label="" title="" enabled="false" selected="false" x="100" y="{far}" width="400" height="40">
          <XCUIElementTypeCell elementType="75" identifier="" label="" title="" enabled="false" selected="false" x="100" y="{far}" width="400" height="40">
            <XCUIElementTypeStaticText elementType="48" identifier="" label="" title="" value="Zagreb" enabled="true" selected="false" x="110" y="{far}" width="100" height="40"/>
          </XCUIElementTypeCell>
        </XCUIElementTypeTableRow>
      </XCUIElementTypeTable>
    </XCUIElementTypeScrollView>
  </XCUIElementTypeWindow>
  <XCUIElementTypeMenuBar elementType="55" identifier="" label="" title="" enabled="false" selected="false" x="0" y="0" width="1200" height="24">
    <XCUIElementTypeMenuBarItem elementType="56" identifier="" label="" title="File" enabled="true" selected="false" x="60" y="0" width="40" height="24">
      <XCUIElementTypeMenu elementType="53" identifier="" label="" title="File" enabled="false" selected="false" x="0" y="800" width="0" height="0">
        <XCUIElementTypeMenuItem elementType="54" identifier="" label="" title="Export…" enabled="true" selected="false" x="0" y="800" width="0" height="0"/>
      </XCUIElementTypeMenu>
    </XCUIElementTypeMenuBarItem>
  </XCUIElementTypeMenuBar>
</XCUIElementTypeApplication>"#;

const MAC_MENU: &str = r#"<XCUIElementTypeMenu elementType="53" identifier="" label="" title="" enabled="false" selected="false" x="170" y="120" width="140" height="60">
  <XCUIElementTypeMenuItem elementType="54" identifier="" label="" title="Weekly" enabled="true" selected="false" x="170" y="125" width="140" height="22"/>
  <XCUIElementTypeMenuItem elementType="54" identifier="" label="" title="Monthly" enabled="true" selected="false" x="170" y="147" width="140" height="22"/>
</XCUIElementTypeMenu>"#;

fn mac_tree(rows: i64, menu: &str) -> String {
	MAC_XML
		.replace("{rows}", &rows.to_string())
		.replace("{far}", &(rows + 800).to_string())
		.replace("{menu}", menu)
}

fn mac_screen(rows: i64, menu: &str) -> Reply {
	screen("GET /session/s/source ", &mac_tree(rows, menu))
}

/// Runs one step on the window above, and returns what the driver was told
/// and what the step said. It is another Mac, so nothing touches the clipboard
/// of the one that runs this.
fn on_the_mac(step: Step, replies: Vec<Reply>) -> (Vec<Value>, Result<String, String>) {
	let mut all = vec![
		reply("GET /status ", json!({"ready": true})),
		reply("POST /session ", json!({"sessionId": "s"})),
		reply("POST /session/s/timeouts ", Value::Null),
	];
	all.extend(replies);
	let (endpoint, server) = server(all);
	let mut target = macos_driver_target(endpoint, &std::env::temp_dir());
	target.remote = Some("studio".to_owned());
	let studio = Remote::new("studio", "ssh://studio", None, Vec::new()).unwrap();
	let document = Document {
		schema_version: 1,
		target,
		steps: vec![step],
	};
	let outcome = run_with_remotes(&document, &[studio]);

	let said = match outcome.error {
		Some(error) => Err(error),
		None => Ok(outcome.steps[0]
			.value
			.as_ref()
			.and_then(Value::as_str)
			.unwrap_or_default()
			.to_owned()),
	};

	std::fs::remove_dir_all(outcome.artifacts.unwrap()).unwrap();
	(server.join().unwrap(), said)
}

/// Chooses "Monthly" in the pop-up menu, which shows `value` afterwards.
fn choose_monthly(value: &str) -> (Vec<Value>, Result<String, String>) {
	let after = MAC_XML
		.replace("{rows}", "200")
		.replace("{far}", "1000")
		.replace("{menu}", "")
		.replace("Weekly", value);

	on_the_mac(
		Step::EnterText {
			locator: Locator::Text("Repeat".to_owned()),
			text: "monthly".to_owned(),
		},
		vec![
			mac_screen(200, ""),
			reply(EXECUTE, Value::Null),
			mac_screen(200, MAC_MENU),
			reply(EXECUTE, Value::Null),
			screen("GET /session/s/source ", &after),
			reply("DELETE /session/s ", Value::Null),
		],
	)
}

#[test]
fn a_pop_up_menu_is_set_by_the_name_in_front_of_it() {
	let (requests, said) = choose_monthly("Monthly");
	assert_eq!(
		said.as_deref(),
		Ok(r#"set popupbutton "Repeat" to "Monthly""#)
	);
	assert_eq!(
		mac_command(&requests[4]),
		("macos: click", &json!({"x": 240, "y": 152}))
	);
	assert_eq!(
		mac_command(&requests[6]),
		("macos: click", &json!({"x": 240, "y": 158}))
	);
}

#[test]
fn a_pop_up_menu_that_stays_as_it_was_is_an_error() {
	let (_, said) = choose_monthly("Weekly");
	let error = said.unwrap_err();
	assert!(
		error.contains(r#"still shows "Weekly" after a click on "Monthly""#),
		"{error}"
	);
}

/// "Monthly" is far below the end of a menu that has room for one item, and
/// below the screen. The wheel gets it there.
#[test]
fn a_long_menu_is_scrolled_to_the_item() {
	let menu = |weekly: i64, monthly: i64| {
		MAC_MENU
			.replace(r#"height="60""#, r#"height="49""#)
			.replace(r#"y="125""#, &format!(r#"y="{weekly}""#))
			.replace(r#"y="147""#, &format!(r#"y="{monthly}""#))
	};
	let (requests, said) = on_the_mac(
		Step::Tap {
			locator: Locator::Text("Monthly".to_owned()),
		},
		vec![
			mac_screen(200, &menu(125, 900)),
			reply(EXECUTE, Value::Null),
			mac_screen(200, &menu(103, 144)),
			reply(EXECUTE, Value::Null),
			reply("DELETE /session/s ", Value::Null),
		],
	);

	assert_eq!(
		said.as_deref(),
		Ok(r#"tapped menuitem "Monthly" at 240,911"#)
	);
	// 922, where the item ends, is 777 below 145, where the arrow begins. That
	// is 36 items, and the wheel moves a menu by one item for each point.
	assert_eq!(
		mac_command(&requests[4]),
		(
			"macos: scroll",
			&json!({"x": 240, "y": 144, "deltaX": 0, "deltaY": -36})
		)
	);
	assert_eq!(
		mac_command(&requests[6]),
		("macos: click", &json!({"x": 240, "y": 155}))
	);
}

#[test]
fn an_open_menu_of_a_mac_scrolls_by_items() {
	let later = MAC_MENU.replace("Weekly", "Quarterly");
	let (requests, said) = on_the_mac(
		Step::Scroll {
			direction: Direction::Down,
			within: None,
			pages: None,
		},
		vec![
			mac_screen(200, MAC_MENU),
			reply(EXECUTE, Value::Null),
			mac_screen(200, &later),
			mac_screen(200, &later),
			reply("DELETE /session/s ", Value::Null),
		],
	);
	assert_eq!(said.as_deref(), Ok("scrolled down"));
	assert_eq!(
		mac_command(&requests[4]),
		(
			"macos: scroll",
			&json!({"x": 240, "y": 147, "deltaX": 0, "deltaY": -2})
		)
	);
}

#[test]
fn typing_into_a_menu_of_a_mac_is_refused() {
	let (_, said) = on_the_mac(
		Step::EnterText {
			locator: Locator::Text("File".to_owned()),
			text: "report".to_owned(),
		},
		vec![
			mac_screen(200, ""),
			reply("DELETE /session/s ", Value::Null),
		],
	);
	let error = said.unwrap_err();
	assert!(
		error.contains(r#"menubaritem "File" is nothing to type into"#),
		"{error}"
	);
}

/// Replaces a note that a Mac shows as `after` says, one for each time that it
/// is typed.
fn write_note(after: &[&str]) -> (Vec<Value>, Result<String, String>) {
	let note = |text: &str| {
		let tree = MAC_XML
			.replace("{rows}", "200")
			.replace("{far}", "1000")
			.replace("{menu}", "")
			.replace("PopUpButton", "TextView")
			.replace("Weekly", text);
		screen("GET /session/s/source ", &tree)
	};
	let mut replies = vec![note("old text"), reply(EXECUTE, Value::Null)];

	for text in after {
		replies.extend([
			reply("POST /session/s/actions ", Value::Null),
			reply("POST /session/s/actions ", Value::Null),
			note(text),
		]);
	}

	replies.push(reply("DELETE /session/s ", Value::Null));
	on_the_mac(
		Step::EnterText {
			locator: Locator::Text("Repeat".to_owned()),
			text: "Bring the kettle".to_owned(),
		},
		replies,
	)
}

/// A busy page in Safari selected the old text only after the first letter of
/// the new one, and the second letter replaced both.
#[test]
fn a_text_that_lost_its_first_letter_is_typed_again() {
	let typed = Ok(r#"typed into textfield "Repeat" at 240,152"#);
	assert_eq!(write_note(&["Bring the kettle"]).1.as_deref(), typed);

	let (requests, said) = write_note(&["ring the kettle", "Bring the kettle"]);
	assert_eq!(said.as_deref(), typed);
	assert_eq!(requests[6], requests[9]);
	assert_eq!(requests[6]["actions"][0]["actions"][0]["value"], "B");

	// A launcher that listens to the keyboard swallowed the spaces.
	let (_, said) = write_note(&["Bringthekettle", "Bring thekettle", "Bring the kettle"]);
	assert_eq!(said.as_deref(), typed);
}

#[test]
fn a_text_that_keeps_losing_letters_is_an_error() {
	let error = write_note(&["ring the kettle", "g the kettle", "Bringthe kettle"])
		.1
		.unwrap_err();
	assert!(
		error.contains(r#""Repeat" loses letters of the text, and shows "Bringthe kettle" now"#),
		"{error}"
	);
}

#[test]
fn an_input_that_leaves_out_spaces_says_what_it_shows() {
	let said = write_note(&["Bringthekettle", "Bringthekettle"]).1.unwrap();
	assert!(
		said.ends_with(r#"at 240,152, which made "Bringthekettle" of it"#),
		"{said}"
	);
}

/// The panel that saves a file, with `name` in its "Save As" field, and with the
/// field for a folder open over it if `folder` has a text.
fn save_panel(name: &str, folder: Option<&str>) -> Reply {
	let field = |id: &str, y: i64, text: &str| {
		format!(
			r#"<XCUIElementTypeTextField elementType="49" identifier="{id}" label="" title="" value="{text}" enabled="true" selected="false" x="200" y="{y}" width="200" height="20"/>"#
		)
	};
	let folder = folder.map(|folder| field("PathTextField", 250, folder));
	let tree = format!(
		r#"<XCUIElementTypeApplication elementType="2" identifier="" label="" title="Demo" enabled="false" selected="false" x="0" y="0" width="0" height="0">
  <XCUIElementTypeWindow elementType="4" identifier="" label="" title="Untitled" enabled="false" selected="false" x="100" y="100" width="400" height="300">
    <XCUIElementTypeSheet elementType="5" identifier="save-panel" label="save" title="" enabled="false" selected="false" x="120" y="120" width="360" height="260">{}{}</XCUIElementTypeSheet>
  </XCUIElementTypeWindow>
</XCUIElementTypeApplication>"#,
		field("saveAsNameTextField", 140, name),
		folder.unwrap_or_default(),
	);
	screen("GET /session/s/source ", &tree)
}

fn save_as(text: &str, replies: Vec<Reply>) -> (Vec<Value>, Result<String, String>) {
	on_the_mac(
		Step::EnterText {
			locator: Locator::Id("saveAsNameTextField".to_owned()),
			text: text.to_owned(),
		},
		replies,
	)
}

/// What the driver is asked to do, without the looks at the screen.
fn typed(requests: &[Value]) -> Vec<String> {
	let keys = |sent: &Value| {
		let steps = sent["actions"][0]["actions"].as_array()?;
		Some(
			steps
				.iter()
				.filter(|step| step["type"] == "keyDown")
				.filter_map(|step| step["value"].as_str())
				.collect::<String>()
				.replace('\u{e03d}', "cmd+")
				.replace('\u{e008}', "shift+")
				.replace('\u{e007}', "enter")
				.replace('\u{e00c}', "escape"),
		)
	};
	requests.iter().filter_map(keys).collect()
}

/// A `/` in "Save As" opens the panel's field for a folder too late: "Users" had
/// gone into the name by then.
#[test]
fn a_file_is_saved_under_its_path_on_a_mac() {
	let keys = || reply("POST /session/s/actions ", Value::Null);
	let there = |folder: Option<&str>| save_panel("Untitled", folder);
	let (requests, said) = save_as(
		"/Users/Shared/list",
		vec![
			there(None),
			keys(),
			there(Some("/Users/ada/")),
			keys(),
			keys(),
			there(Some("/Users/Shared/")),
			keys(),
			there(None),
			reply(EXECUTE, Value::Null),
			keys(),
			keys(),
			save_panel("list", None),
			reply("DELETE /session/s ", Value::Null),
		],
	);
	assert_eq!(
		said.as_deref(),
		Ok(
			r#"typed into textfield at 300,150: the name "list", after going to the folder "/Users/Shared/""#
		)
	);
	assert_eq!(
		typed(&requests),
		[
			"cmd+shift+g",
			"cmd+a",
			"/Users/Shared/",
			"enter",
			"cmd+a",
			"list"
		]
	);
}

/// The panel ignores `cmd+shift+g` for a moment after its field for a folder
/// was closed.
#[test]
fn a_save_panel_is_asked_for_its_folder_again() {
	let keys = || reply("POST /session/s/actions ", Value::Null);
	let there = |folder: Option<&str>| save_panel("Untitled", folder);
	let (requests, said) = save_as(
		"/Users/Shared/",
		vec![
			there(None),
			keys(),
			there(None),
			keys(),
			there(Some("/Users/ada/")),
			keys(),
			keys(),
			there(Some("/Users/Shared/")),
			keys(),
			there(None),
			reply("DELETE /session/s ", Value::Null),
		],
	);
	assert!(said.is_ok(), "{said:?}");
	assert_eq!(
		typed(&requests),
		[
			"cmd+shift+g",
			"cmd+shift+g",
			"cmd+a",
			"/Users/Shared/",
			"enter"
		]
	);
}

#[test]
fn a_folder_that_is_not_there_is_an_error() {
	let keys = || reply("POST /session/s/actions ", Value::Null);
	let there = |folder: Option<&str>| save_panel("Untitled", folder);
	let (requests, said) = save_as(
		"~/Nowhere/list",
		vec![
			there(Some("/Users/ada/")),
			keys(),
			keys(),
			there(Some("~/Nowhere/")),
			keys(),
			there(Some("~/Nowhere/")),
			keys(),
			there(None),
			reply("DELETE /session/s ", Value::Null),
		],
	);
	let error = said.unwrap_err();
	assert!(
		error.contains(r#"there is no folder "~/Nowhere/" on this Mac"#),
		"{error}"
	);
	assert_eq!(typed(&requests), ["cmd+a", "~/Nowhere/", "enter", "escape"]);

	// A name would go into the field for a folder.
	let (requests, said) = save_as(
		"list",
		vec![
			there(Some("/Users/ada/")),
			reply("DELETE /session/s ", Value::Null),
		],
	);
	assert!(said.unwrap_err().contains("`escape` closes it"));
	assert!(typed(&requests).is_empty());
}

/// Runs `steps` on a Mac's window that never changes. Without an app, the target
/// has none of its own.
fn on_a_still_window(
	steps: Vec<Step>,
	application: Option<&str>,
	artifacts: &std::path::Path,
	replies: Vec<Reply>,
) -> (Vec<Value>, leptoskit_testing::control::Outcome) {
	let mut all = vec![
		reply("GET /status ", json!({"ready": true})),
		reply("POST /session ", json!({"sessionId": "s"})),
		reply("POST /session/s/timeouts ", Value::Null),
	];
	all.extend(replies);
	all.push(reply("DELETE /session/s ", Value::Null));
	let (endpoint, server) = server(all);
	let mut target = macos_driver_target(endpoint, artifacts);
	target.application = application.map(leptoskit_testing::native::Application::from_short);
	let outcome = leptoskit_testing::control::run(&Document {
		schema_version: 1,
		target,
		steps,
	});
	assert!(outcome.passed, "{:?}", outcome.error);
	(server.join().unwrap(), outcome)
}

/// An empty folder of the test's own.
fn scratch(name: &str) -> std::path::PathBuf {
	let folder = std::env::temp_dir().join(format!("leptoskit-{name}-{}", std::process::id()));
	let _ = std::fs::remove_dir_all(&folder);
	folder
}

fn look() -> Step {
	Step::Snapshot {
		interactive: false,
		depth: None,
		unchanged_since: None,
		driver: false,
	}
}

#[test]
fn steps_that_name_no_app_go_to_the_one_used_last() {
	let artifacts = scratch("last-app");
	let app =
		|requests: &[Value]| requests[1]["capabilities"]["alwaysMatch"]["appium:bundleId"].clone();

	let nobody = leptoskit_testing::control::run(&Document {
		schema_version: 1,
		target: Target {
			application: None,
			..macos_driver_target("http://127.0.0.1:9".to_owned(), &artifacts)
		},
		steps: vec![look()],
	});
	assert!(nobody.error.unwrap().contains("say which app on macos"));

	let notes = Some("dev.example.notes");
	let see = || vec![mac_screen(200, "")];
	let (requests, _) = on_a_still_window(vec![look()], notes, &artifacts, see());
	assert_eq!(app(&requests), "dev.example.notes");

	let (requests, outcome) = on_a_still_window(vec![look()], None, &artifacts, see());
	assert_eq!(app(&requests), "dev.example.notes");
	assert_eq!(
		serde_json::to_value(outcome).unwrap()["target"]["application"]["value"],
		"dev.example.notes"
	);
	std::fs::remove_dir_all(artifacts).unwrap();
}

/// Apple's Chess lists its squares upside down, so a click on "e2" hits "e7".
#[test]
fn a_click_that_does_nothing_says_so() {
	let artifacts = scratch("idle-click");
	let tap = Step::Tap {
		locator: Locator::Text("Oslo".to_owned()),
	};
	let said = |steps: Vec<Step>, replies| {
		let (_, outcome) = on_a_still_window(steps, Some("dev.example.app"), &artifacts, replies);
		outcome.steps.last().unwrap().text().unwrap()
	};
	let note = "nothing that the app lists changed after the click";
	let click = || reply(EXECUTE, Value::Null);

	let idle = said(
		vec![tap.clone(), look()],
		vec![mac_screen(200, ""), click(), mac_screen(200, "")],
	);
	assert!(idle.contains(note), "{idle}");

	let moved = said(
		vec![tap.clone(), look()],
		vec![mac_screen(200, ""), click(), mac_screen(180, "")],
	);
	assert!(!moved.contains(note), "{moved}");

	// Game Center's button in the same app says something else now and then.
	let overlaid = |label: &str| {
		let overlay = format!(
			r#"<XCUIElementTypeWindow elementType="4" identifier="" label="" title="Demo" enabled="false" selected="false" x="200" y="100" width="200" height="40"><XCUIElementTypeButton elementType="9" identifier="GameOverlayViewService.page_access_point" label="{label}" title="" enabled="true" selected="false" x="250" y="105" width="80" height="30"/></XCUIElementTypeWindow>"#
		);
		let window = "<XCUIElementTypeWindow";
		let tree = mac_tree(200, "").replacen(window, &format!("{overlay}{window}"), 1);
		screen("GET /session/s/source ", &tree)
	};
	let game = said(
		vec![tap.clone(), look()],
		vec![
			overlaid("Signed in as, ada"),
			click(),
			overlaid("Achievements, 19 Achievements"),
		],
	);
	assert!(
		game.contains("Achievements, 19") && game.contains(note),
		"{game}"
	);

	let unasked = said(vec![look()], vec![mac_screen(200, "")]);
	assert!(!unasked.contains(note), "{unasked}");
	std::fs::remove_dir_all(artifacts).unwrap();
}

/// The driver writes a line break as it is, which XML takes for a space.
#[test]
fn a_text_on_a_mac_keeps_its_lines() {
	let artifacts = scratch("mac-lines");
	let note = r#"<XCUIElementTypeTextView elementType="52" identifier="" value="Call the venue
Order food" label="" title="" enabled="true" selected="false" x="100" y="80" width="300" height="60"/></XCUIElementTypeWindow>"#;
	let tree = mac_tree(200, "").replacen("</XCUIElementTypeWindow>", note, 1);
	let (_, outcome) = on_a_still_window(
		vec![look()],
		Some("dev.example.app"),
		&artifacts,
		vec![screen("GET /session/s/source ", &tree)],
	);

	let shown = outcome.steps[0].text().unwrap();
	assert!(
		shown.contains(r#"textfield value="Call the venue\nOrder food""#),
		"{shown}"
	);
	std::fs::remove_dir_all(artifacts).unwrap();
}

#[test]
fn a_key_is_pressed_many_times_in_one_step() {
	let press = |times: u32| Step::PressKey {
		key: "shift+right".to_owned(),
		times: Some(times),
	};
	let (requests, said) = on_the_mac(
		press(3),
		(0..3)
			.map(|_| reply("POST /session/s/actions ", Value::Null))
			.chain([reply("DELETE /session/s ", Value::Null)])
			.collect(),
	);
	assert!(said.is_ok(), "{said:?}");
	assert_eq!(typed(&requests), ["shift+\u{e014}"; 3]);

	let target = macos_driver_target("http://127.0.0.1:9".to_owned(), &std::env::temp_dir());
	let outcome = leptoskit_testing::control::run(&Document {
		schema_version: 1,
		target,
		steps: vec![press(0)],
	});
	assert!(outcome.error.unwrap().contains("up to 200 times"));
}

/// Safari makes "21ª2" of an arrow that is typed. The line break stays a key,
/// and what the person had copied is on the clipboard again afterwards.
#[test]
fn letters_without_a_key_are_pasted_on_a_mac() {
	let clipboard = |content: &str| reply(EXECUTE, json!(content));
	let done = |path| reply(path, Value::Null);
	let (requests, said) = on_the_mac(
		Step::TypeText {
			text: "Tea → Zoë\nand milk\nпривет".to_owned(),
		},
		vec![
			clipboard(""),
			clipboard("cGljdHVyZQ=="),
			done(EXECUTE),
			done("POST /session/s/actions "),
			mac_screen(200, ""),
			done("POST /session/s/actions "),
			done("POST /session/s/actions "),
			done(EXECUTE),
			done("POST /session/s/actions "),
			mac_screen(200, ""),
			done(EXECUTE),
			done("DELETE /session/s "),
		],
	);
	assert_eq!(said.as_deref(), Ok(""));

	let copied = |kind: &str, content: &str| {
		(
			"macos: setClipboard".to_owned(),
			json!({ "contentType": kind, "content": content }),
		)
	};
	let told = |request: &Value| {
		let (command, arguments) = mac_command(request);
		(command.to_owned(), arguments.clone())
	};
	let keys = |request: &Value| -> String {
		request["actions"][0]["actions"]
			.as_array()
			.unwrap()
			.iter()
			.filter(|action| action["type"] == "keyDown")
			.filter_map(|action| action["value"].as_str())
			.collect()
	};
	assert_eq!(
		told(&requests[3]),
		(
			"macos: getClipboard".to_owned(),
			json!({ "contentType": "plaintext" })
		)
	);
	assert_eq!(told(&requests[5]), copied("plaintext", "VGVhIOKGkiBab8Or"));
	assert_eq!(keys(&requests[6]), "\u{e03d}v");
	assert_eq!(keys(&requests[8]), "\n");
	assert_eq!(keys(&requests[9]), "and milk\n");
	assert_eq!(told(&requests[10]), copied("plaintext", "0L/RgNC40LLQtdGC"));
	assert_eq!(keys(&requests[11]), "\u{e03d}v");
	assert_eq!(told(&requests[13]), copied("image", "cGljdHVyZQ=="));
}

#[test]
fn holding_something_on_a_mac_is_a_right_click() {
	let (requests, said) = on_the_mac(
		Step::Hold {
			locator: Locator::Text("Oslo".to_owned()),
			duration_ms: None,
		},
		vec![
			mac_screen(200, ""),
			reply(EXECUTE, Value::Null),
			reply("DELETE /session/s ", Value::Null),
		],
	);
	assert_eq!(
		said.as_deref(),
		Ok(r#"right-clicked row "Oslo" at 300,220"#)
	);
	assert_eq!(
		mac_command(&requests[4]),
		("macos: rightClick", &json!({"x": 300, "y": 220}))
	);
}

#[test]
fn a_mac_gets_a_double_click() {
	let (requests, said) = on_the_mac(
		Step::DoubleTap {
			locator: Locator::Text("Oslo".to_owned()),
		},
		vec![
			mac_screen(200, ""),
			reply(EXECUTE, Value::Null),
			reply("DELETE /session/s ", Value::Null),
		],
	);
	assert_eq!(
		said.as_deref(),
		Ok(r#"double-clicked row "Oslo" at 300,220"#)
	);
	assert_eq!(
		mac_command(&requests[4]),
		("macos: doubleClick", &json!({"x": 300, "y": 220}))
	);
}

#[test]
fn a_row_of_a_list_on_a_mac_is_scrolled_to_at_once() {
	let (requests, said) = on_the_mac(
		Step::ScrollTo {
			locator: Locator::Text("Zagreb".to_owned()),
			direction: None,
		},
		vec![
			mac_screen(200, ""),
			reply(EXECUTE, Value::Null),
			mac_screen(-520, ""),
			reply("DELETE /session/s ", Value::Null),
		],
	);
	assert_eq!(said.as_deref(), Ok(r#"row "Zagreb" is at 300,300"#));
	assert_eq!(
		mac_command(&requests[4]),
		(
			"macos: scroll",
			&json!({"x": 300, "y": 300, "deltaX": 0, "deltaY": -720})
		)
	);
}

/// Takes a picture of the window above with `menu` open, on a white screen with
/// four pixels for each point. Returns what the step said, the brightness of
/// each pixel, and how wide the picture is and the sharper one beside it.
fn picture_of_the_mac(menu: &str) -> (String, Vec<u8>, [usize; 2]) {
	let (width, height) = (2400, 1600);
	let mut white = Vec::new();
	let mut encoder = png::Encoder::new(&mut white, width, height);
	encoder.set_color(png::ColorType::Grayscale);
	encoder
		.write_header()
		.unwrap()
		.write_image_data(&vec![255; (width * height) as usize])
		.unwrap();

	let (endpoint, server) = server(vec![
		reply("GET /status ", json!({"ready": true})),
		reply("POST /session ", json!({"sessionId": "s"})),
		reply("POST /session/s/timeouts ", Value::Null),
		mac_screen(200, menu),
		// The app is on the second screen, which is to the right and lower.
		reply(
			EXECUTE,
			json!({
				"1": {"id": 1, "rect": {"x": -1000, "y": 0, "width": 1050, "height": 700}},
				"5": {"id": 5, "rect": {"x": 50, "y": -20, "width": 1200, "height": 800}},
			}),
		),
		reply(
			EXECUTE,
			json!({"5": {"payload": base64::engine::general_purpose::STANDARD.encode(&white)}}),
		),
		reply("DELETE /session/s ", Value::Null),
	]);
	let outcome = leptoskit_testing::control::run(&Document {
		schema_version: 1,
		target: macos_driver_target(endpoint, &std::env::temp_dir()),
		steps: vec![Step::Screenshot {
			label: "app".to_owned(),
		}],
	});
	assert!(outcome.passed, "{:?}", outcome.error);
	let requests = server.join().unwrap();
	assert_eq!(mac_command(&requests[5]).1["displayId"], 5);

	let read = |path: &std::path::Path| {
		let file = std::fs::File::open(path).unwrap();
		let mut reader = png::Decoder::new(file).read_info().unwrap();
		let mut pixels = vec![0; reader.output_buffer_size()];
		let size = reader.next_frame(&mut pixels).unwrap();
		(pixels, size.width as usize)
	};
	let artifact = outcome.steps[0].artifact.as_ref().unwrap();
	let (pixels, width) = read(artifact);
	let (_, sharp) = read(&artifact.with_file_name("00-app-2x.png"));
	std::fs::remove_dir_all(outcome.artifacts.unwrap()).unwrap();
	(outcome.steps[0].text().unwrap(), pixels, [width, sharp])
}

#[test]
fn a_picture_of_a_mac_shows_only_the_app() {
	// The window is from 100,100 to 500,400.
	let (said, pixels, widths) = picture_of_the_mac("");
	assert_eq!(
		said,
		"starts at 100,100 and has one pixel for each point of a snapshot's coordinates. To click \
		 on something in it, add 100 to its x and 100 to its y"
	);
	assert_eq!((widths, pixels.len()), ([400, 800], 400 * 300));
	assert!(pixels.iter().all(|pixel| *pixel == 255));

	// With a menu open, the menu bar is in the picture too: "File" is from 60,0
	// to 100,24. What lies between is someone else's.
	let (said, pixels, widths) = picture_of_the_mac(MAC_MENU);
	assert!(said.contains("add 60 to its x and 0 to its y"), "{said}");
	assert_eq!((widths, pixels.len()), ([440, 880], 440 * 400));
	let is_shown = |x: usize, y: usize| pixels[y * 440 + x] == 255;
	assert!(is_shown(0, 0) && is_shown(39, 23) && is_shown(40, 100) && is_shown(439, 399));
	assert!(!is_shown(40, 23) && !is_shown(39, 100) && !is_shown(439, 99));
}

/// "Save As…" is where "Duplicate" is, and shows only with `option`. Which of
/// the two is there tells the one that the mouse marks.
#[test]
fn an_item_that_shows_only_with_option_is_clicked_with_it() {
	let both = MAC_MENU
		.replace("Weekly", "Save As…")
		.replace("Monthly", "Duplicate")
		.replace(r#"y="147""#, r#"y="125""#);
	let marked = both.replace(
		r#""Duplicate" enabled="true" selected="false""#,
		r#""Duplicate" enabled="true" selected="true""#,
	);
	let click = |name: &str| {
		let (requests, said) = on_the_mac(
			Step::Tap {
				locator: Locator::Text(name.to_owned()),
			},
			vec![
				mac_screen(200, &both),
				mac_screen(200, &both),
				reply(EXECUTE, Value::Null),
				mac_screen(200, &both),
				mac_screen(200, &marked),
				reply(EXECUTE, Value::Null),
				reply("DELETE /session/s ", Value::Null),
			],
		);
		assert_eq!(said, Ok(format!("tapped menuitem {name:?} at 240,136")));
		assert_eq!(
			mac_command(&requests[5]),
			("macos: hover", &json!({"x": 240, "y": 136}))
		);
		let (command, how) = mac_command(&requests[8]);
		assert_eq!(command, "macos: click");
		how.clone()
	};

	assert_eq!(click("Duplicate"), json!({"x": 240, "y": 136}));
	assert_eq!(
		click("Save As…"),
		json!({"x": 240, "y": 136, "keyModifierFlags": 8})
	);
}

#[test]
fn an_item_of_a_closed_menu_says_where_it_is() {
	let (_, said) = on_the_mac(
		Step::Tap {
			locator: Locator::Text("Export".to_owned()),
		},
		vec![
			mac_screen(200, ""),
			reply("DELETE /session/s ", Value::Null),
		],
	);
	let error = said.unwrap_err();
	assert!(
		error.contains(r#""Export…" is in the closed menu File; tap "File" first"#),
		"{error}"
	);
}

const DRIVER_SNAPSHOT_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<AppiumAUT>
  <XCUIElementTypeApplication type="XCUIElementTypeApplication" name="Demo" label="Demo" enabled="true" visible="true" x="0" y="0" width="800" height="600">
    <XCUIElementTypeWindow type="XCUIElementTypeWindow" enabled="true" visible="true" x="0" y="0" width="800" height="600">
      <XCUIElementTypeButton type="XCUIElementTypeButton" name="go_btn" label="Go" enabled="true" visible="true" x="100" y="200" width="200" height="60" />
      <XCUIElementTypeTextField type="XCUIElementTypeTextField" name="query_input" label="Search" enabled="true" visible="true" x="100" y="300" width="400" height="40" />
    </XCUIElementTypeWindow>
  </XCUIElementTypeApplication>
</AppiumAUT>"#;

fn macos_driver_target(endpoint: String, artifacts_root: &std::path::Path) -> Target {
	let mut target = device_target(TargetKind::Macos, "ignored");
	target.device = None;
	target.application = Some(leptoskit_testing::native::Application::Identifier(
		"dev.example.app".to_owned(),
	));
	target.endpoint = Some(endpoint);
	target.artifacts = artifacts_root.to_path_buf();
	target
}

#[test]
fn driver_snapshot_refs_work_in_the_same_run_and_the_next_one() {
	let artifacts_root =
		std::env::temp_dir().join(format!("leptoskit-driver-snapshot-{}", std::process::id()));
	let _ = std::fs::remove_dir_all(&artifacts_root);

	let (endpoint, server1) = server(vec![
		reply("GET /status ", json!({"ready": true})),
		reply("POST /session ", json!({"sessionId": "s"})),
		reply("POST /session/s/timeouts ", Value::Null),
		reply("GET /session/s/source ", json!(DRIVER_SNAPSHOT_XML)),
		// tap @e1 looks where the button is now: at the center of
		// (100..300, 200..260).
		reply("GET /session/s/source ", json!(DRIVER_SNAPSHOT_XML)),
		reply(EXECUTE, Value::Null),
		// enter_text e2 clicks the center of (100..500, 300..340), marks what
		// the input holds, types over it, and looks at what it holds then.
		screen("GET /session/s/source ", DRIVER_SNAPSHOT_XML),
		reply(EXECUTE, Value::Null),
		reply("POST /session/s/actions ", Value::Null),
		reply("POST /session/s/actions ", Value::Null),
		screen("GET /session/s/source ", DRIVER_SNAPSHOT_XML),
		reply("DELETE /session/s ", Value::Null),
	]);

	let target = macos_driver_target(endpoint.clone(), &artifacts_root);
	let document = Document {
		schema_version: 1,
		target: target.clone(),
		steps: vec![
			Step::Snapshot {
				interactive: false,
				depth: None,
				unchanged_since: None,
				driver: false,
			},
			Step::Tap {
				locator: Locator::Ref("@e1".to_owned()),
			},
			Step::EnterText {
				locator: Locator::Ref("e2".to_owned()),
				text: "rust".to_owned(),
			},
		],
	};

	let outcome = leptoskit_testing::control::run(&document);
	assert!(outcome.passed, "{:?}", outcome.error);
	let snap_text = outcome.steps[0].value.as_ref().unwrap().as_str().unwrap();
	assert!(snap_text.starts_with("screen 800x600 hash="), "{snap_text}");
	assert!(
		snap_text.contains(r#"@e1 button "Go" id=go_btn"#),
		"{snap_text}"
	);
	assert!(
		snap_text.contains(r#"@e2 textfield "Search" id=query_input"#),
		"{snap_text}"
	);
	assert_eq!(
		outcome.steps[1].value.as_ref().and_then(Value::as_str),
		Some(r#"tapped e1 button "Go" at 200,230"#)
	);
	assert_eq!(
		outcome.steps[2].value.as_ref().and_then(Value::as_str),
		Some(r#"typed into e2 textfield "Search" at 300,320"#)
	);

	let snap_artifact = outcome.steps[0].artifact.as_ref().unwrap();
	assert!(
		snap_artifact
			.file_name()
			.unwrap()
			.to_string_lossy()
			.ends_with("00-snapshot.txt")
	);

	let requests = server1.join().unwrap();
	assert_eq!(mac_command(&requests[5]).1, &json!({"x": 200, "y": 230}));
	assert_eq!(mac_command(&requests[7]).1, &json!({"x": 300, "y": 320}));
	assert_eq!(requests[8]["actions"][0]["actions"][1]["value"], "a");
	assert_eq!(requests[9]["actions"][0]["actions"][0]["value"], "r");

	// The next command uses the same refs. The button moved down since, and a
	// new one took its place.
	let moved = DRIVER_SNAPSHOT_XML.replace(
		r#"<XCUIElementTypeButton type="XCUIElementTypeButton" name="go_btn" label="Go" enabled="true" visible="true" x="100" y="200" width="200" height="60" />"#,
		r#"<XCUIElementTypeButton type="XCUIElementTypeButton" name="stop_btn" label="Stop" enabled="true" visible="true" x="100" y="200" width="200" height="60" />
		<XCUIElementTypeButton type="XCUIElementTypeButton" name="go_btn" label="Go" enabled="true" visible="true" x="100" y="400" width="200" height="60" />"#,
	);
	let step = |source: String| {
		vec![
			reply("GET /status ", json!({"ready": true})),
			reply("POST /session ", json!({"sessionId": "s"})),
			reply("POST /session/s/timeouts ", Value::Null),
			reply("GET /session/s/source ", json!(source)),
			reply(EXECUTE, Value::Null),
			reply("DELETE /session/s ", Value::Null),
		]
	};
	let (endpoint, server2) = server_at(&endpoint, step(moved));
	assert_eq!(Some(&endpoint), target.endpoint.as_ref());
	let next = Document {
		schema_version: 1,
		// The snapshot knows which app it showed.
		target: Target {
			application: None,
			..target
		},
		steps: vec![Step::Tap {
			locator: Locator::Ref("e1".to_owned()),
		}],
	};
	let outcome = leptoskit_testing::control::run(&next);
	assert!(outcome.passed, "{:?}", outcome.error);
	assert_eq!(
		outcome.steps[0].value.as_ref().and_then(Value::as_str),
		Some(r#"tapped e1 button "Go" at 200,430"#)
	);

	let requests = server2.join().unwrap();
	assert_eq!(
		requests[1]["capabilities"]["alwaysMatch"]["appium:bundleId"],
		"dev.example.app"
	);
	let _ = std::fs::remove_dir_all(&artifacts_root);
}

#[test]
fn driver_snapshot_unchanged_and_pinned_ref_enforcement() {
	let artifacts_root = std::env::temp_dir().join(format!(
		"leptoskit-driver-snapshot-pin-{}",
		std::process::id()
	));
	let _ = std::fs::remove_dir_all(&artifacts_root);

	let rendered = leptoskit_testing::control::snapshot::render_snapshot(
		DRIVER_SNAPSHOT_XML,
		&leptoskit_testing::control::snapshot::SnapshotOptions::default(),
	)
	.unwrap();
	let hash = rendered.hash;

	// Run using unchanged_since matches the hash, writes no artifact,
	// and does not rewrite the on-disk ref file.
	let (endpoint2, server2) = server(vec![
		reply("GET /status ", json!({"ready": true})),
		reply("POST /session ", json!({"sessionId": "s2"})),
		reply("POST /session/s2/timeouts ", Value::Null),
		reply("GET /session/s2/source ", json!(DRIVER_SNAPSHOT_XML)),
		reply("DELETE /session/s2 ", Value::Null),
	]);
	let target2 = macos_driver_target(endpoint2, &artifacts_root);
	let ref_file = leptoskit_testing::control::snapshot::ref_table_path(&target2);
	let doc2 = Document {
		schema_version: 1,
		target: target2,
		steps: vec![Step::Snapshot {
			interactive: false,
			depth: None,
			unchanged_since: Some(hash.clone()),
			driver: false,
		}],
	};
	let outcome2 = leptoskit_testing::control::run(&doc2);
	assert!(outcome2.passed, "{:?}", outcome2.error);
	assert_eq!(
		outcome2.steps[0].value.as_ref().and_then(Value::as_str),
		Some(format!("unchanged hash={hash}").as_str())
	);
	assert!(outcome2.steps[0].artifact.is_none());

	assert!(
		!ref_file.exists(),
		"unchanged snapshot must not rewrite the ref file"
	);
	server2.join().unwrap();

	// Inside one run, a pinned ref with matching hash succeeds and a stale pin fails.
	let (endpoint4, server4) = server(vec![
		reply("GET /status ", json!({"ready": true})),
		reply("POST /session ", json!({"sessionId": "s4"})),
		reply("POST /session/s4/timeouts ", Value::Null),
		reply("GET /session/s4/source ", json!(DRIVER_SNAPSHOT_XML)),
		reply("GET /session/s4/source ", json!(DRIVER_SNAPSHOT_XML)),
		reply("POST /session/s4/execute/sync ", Value::Null),
		reply("DELETE /session/s4 ", Value::Null),
	]);
	let target4 = macos_driver_target(endpoint4, &artifacts_root);
	let doc4 = Document {
		schema_version: 1,
		target: target4,
		steps: vec![
			Step::Snapshot {
				interactive: false,
				depth: None,
				unchanged_since: None,
				driver: false,
			},
			Step::Tap {
				locator: Locator::Ref(format!("e1@{hash}")),
			},
			Step::Tap {
				locator: Locator::Ref("e1@000000000000".to_owned()),
			},
		],
	};
	let outcome4 = leptoskit_testing::control::run(&doc4);
	assert!(!outcome4.passed);
	assert_eq!(outcome4.steps[1].status, "ok");
	assert_eq!(outcome4.steps[2].status, "error");
	assert!(
		outcome4
			.error
			.as_deref()
			.unwrap_or_default()
			.contains("the screen was snapshotted again since; take a new snapshot"),
		"{:?}",
		outcome4.error
	);

	server4.join().unwrap();
	let _ = std::fs::remove_dir_all(&artifacts_root);
}
