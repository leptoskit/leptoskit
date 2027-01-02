//! The device command surface: every action command builds the document it
//! stands for, without needing a device attached.

use leptoskit_cli::device::AppArgs;
use leptoskit_cli::device::AppearanceArg;
use leptoskit_cli::device::BrowserArg;
use leptoskit_cli::device::DeviceCommand;
use leptoskit_cli::device::DeviceKindArg;
use leptoskit_cli::device::LocatorArgs;
use leptoskit_cli::device::TargetArgs;
use leptoskit_cli::device::TextArgs;
use leptoskit_cli::device::ThenArgs;
use leptoskit_cli::device::document;
use leptoskit_testing::control::Locator;
use leptoskit_testing::control::Point;
use leptoskit_testing::control::Step;
use leptoskit_testing::control::TargetKind;

fn target(kind: DeviceKindArg, device: Option<&str>) -> TargetArgs {
	TargetArgs {
		kind: Some(kind),
		device: device.map(str::to_owned),
		remote: None,
		local: false,
		app: None,
		url: None,
		browser: None,
		endpoint: None,
		headful: false,
		wait: None,
	}
}

fn words(text: &str) -> TextArgs {
	TextArgs {
		words: Some(text.to_owned()),
		text: None,
	}
}

fn app(name: &str) -> AppArgs {
	AppArgs {
		name: Some(name.to_owned()),
		identifier: None,
	}
}

fn web() -> TargetArgs {
	TargetArgs {
		kind: None,
		device: None,
		remote: None,
		local: false,
		app: None,
		url: Some("https://example.com".to_owned()),
		browser: Some(BrowserArg::Firefox),
		endpoint: None,
		headful: true,
		wait: None,
	}
}

#[test]
fn every_action_command_builds_its_document() {
	let cases: Vec<(DeviceCommand, &str, TargetKind)> = vec![
		(
			DeviceCommand::Record {
				target: target(DeviceKindArg::Android, Some("emulator-5554")),
				path: "clip.mp4".into(),
				seconds: 180,
			},
			"device_record",
			TargetKind::Android,
		),
		(
			DeviceCommand::Screenshot {
				target: target(DeviceKindArg::Android, Some("emulator-5554")),
				label: "home".to_owned(),
				path: None,
				out: None,
			},
			"device_screenshot",
			TargetKind::Android,
		),
		(
			DeviceCommand::Screenshot {
				target: web(),
				label: "page".to_owned(),
				path: None,
				out: None,
			},
			"screenshot",
			TargetKind::Web,
		),
		(
			DeviceCommand::Tap {
				target: web(),
				locator: LocatorArgs {
					locator_text: Some("Go".to_owned()),
					..Default::default()
				},
				at: None,
				then: ThenArgs::default(),
			},
			"tap",
			TargetKind::Web,
		),
		(
			DeviceCommand::EnterText {
				target: web(),
				locator: LocatorArgs {
					locator_css: Some("#name".to_owned()),
					..Default::default()
				},
				text: words("hi"),
				then: ThenArgs::default(),
			},
			"enter_text",
			TargetKind::Web,
		),
		(
			DeviceCommand::TypeText {
				target: web(),
				text: words("hi"),
				then: ThenArgs::default(),
			},
			"type_text",
			TargetKind::Web,
		),
		(
			DeviceCommand::ExpectVisible {
				target: web(),
				locator: LocatorArgs {
					locator_xpath: Some("//button".to_owned()),
					..Default::default()
				},
			},
			"expect_visible",
			TargetKind::Web,
		),
		(
			DeviceCommand::ExpectText {
				target: web(),
				locator: LocatorArgs {
					locator_id: Some("title".to_owned()),
					..Default::default()
				},
				text: words("Welcome"),
			},
			"expect_text",
			TargetKind::Web,
		),
		(
			DeviceCommand::Source { target: web() },
			"source",
			TargetKind::Web,
		),
		(
			DeviceCommand::StartApp {
				target: target(DeviceKindArg::IosSimulator, Some("udid")),
				app: app("dev.app"),
				then: ThenArgs::default(),
			},
			"start_app",
			TargetKind::IosSimulator,
		),
		(
			DeviceCommand::StopApp {
				target: target(DeviceKindArg::Android, Some("serial")),
				app: app("dev.app"),
			},
			"stop_app",
			TargetKind::Android,
		),
		(
			DeviceCommand::Logs {
				target: target(DeviceKindArg::Android, Some("serial")),
				tail: Some(10),
			},
			"logs",
			TargetKind::Android,
		),
	];

	for (command, action, kind) in cases {
		let built = document(command).unwrap_or_else(|error| panic!("{action}: {error}"));
		assert_eq!(built.target.kind, kind, "{action}");
		assert_eq!(built.steps.len(), 1, "{action}");
		assert_eq!(built.steps[0].action_name(), action);
	}
}

#[test]
fn snapshot_ref_and_four_device_commands_build_documents() {
	let cases: Vec<(DeviceCommand, &str, TargetKind)> = vec![
		(
			DeviceCommand::Snapshot {
				target: target(DeviceKindArg::Android, Some("serial")),
				interactive: true,
				depth: Some(2),
				unchanged_since: Some("0123456789ab".to_owned()),
				driver: false,
				show: false,
				json: false,
			},
			"snapshot",
			TargetKind::Android,
		),
		(
			DeviceCommand::OpenUrl {
				kind: Some(DeviceKindArg::Android),
				device: Some("serial".to_owned()),
				remote: None,
				local: false,
				app: None,
				address: Some("https://example.com/?a=1&b=two".to_owned()),
				url: None,
				then: ThenArgs::default(),
			},
			"open_url",
			TargetKind::Android,
		),
		(
			DeviceCommand::Appearance {
				target: target(DeviceKindArg::IosSimulator, Some("udid")),
				colors: Some(AppearanceArg::Dark),
				mode: None,
			},
			"set_appearance",
			TargetKind::IosSimulator,
		),
		(
			DeviceCommand::ClearAppData {
				target: target(DeviceKindArg::Android, Some("serial")),
				app: app("dev.example.app"),
			},
			"clear_app_data",
			TargetKind::Android,
		),
		(
			DeviceCommand::Tap {
				target: target(DeviceKindArg::Android, Some("serial")),
				locator: LocatorArgs {
					locator_ref: Some("e3".to_owned()),
					..Default::default()
				},
				at: None,
				then: ThenArgs::default(),
			},
			"tap",
			TargetKind::Android,
		),
		(
			DeviceCommand::EnterText {
				target: target(DeviceKindArg::Android, Some("serial")),
				locator: LocatorArgs {
					locator_ref: Some("@e2".to_owned()),
					..Default::default()
				},
				text: words("hello"),
				then: ThenArgs::default(),
			},
			"enter_text",
			TargetKind::Android,
		),
	];

	for (command, action, kind) in cases {
		let built = document(command).unwrap_or_else(|error| panic!("{action}: {error}"));
		assert_eq!(built.target.kind, kind, "{action}");
		assert_eq!(built.steps.len(), 1, "{action}");
		assert_eq!(built.steps[0].action_name(), action);
	}
}

#[test]
fn web_targets_carry_their_browser_and_headful_choice() {
	let built = document(DeviceCommand::Source { target: web() }).unwrap();
	assert_eq!(
		built.target.browser,
		Some(leptoskit_testing::control::Browser::Firefox)
	);
	assert!(!built.target.headless);
	assert_eq!(built.target.url.as_deref(), Some("https://example.com"));
}

#[test]
fn run_reads_a_file_with_only_its_steps() {
	let path = std::env::temp_dir().join(format!("leptoskit-steps-{}.json", std::process::id()));
	std::fs::write(
		&path,
		r#"[{"action": "tap", "locator": "Sign in"}, {"action": "snapshot"}]"#,
	)
	.unwrap();
	let run = |file: String, target: TargetArgs| {
		document(DeviceCommand::Run {
			file,
			from: None,
			target,
		})
	};
	let file = path.display().to_string();
	let mut phone = target(DeviceKindArg::Android, Some("emulator-5554"));
	phone.app = Some("dev.example.app".to_owned());
	let built = run(file.clone(), phone).unwrap();
	assert_eq!(built.target.device.as_deref(), Some("emulator-5554"));
	assert_eq!(
		built.target.application,
		Some(leptoskit_testing::native::Application::Identifier(
			"dev.example.app".to_owned()
		))
	);
	let names: Vec<_> = built.steps.iter().map(Step::action_name).collect();
	assert_eq!(names, ["tap", "snapshot"]);

	let nowhere = TargetArgs {
		kind: None,
		..target(DeviceKindArg::Android, None)
	};
	let error = format!("{:#}", run(file, nowhere).unwrap_err());
	assert!(error.contains("--device"), "{error}");
	std::fs::remove_file(path).unwrap();

	let missing = run(
		"leptoskit-no-such-journey.json".to_owned(),
		target(DeviceKindArg::Android, None),
	)
	.unwrap_err();
	assert!(missing.to_string().contains("reading"), "{missing}");
}

#[test]
fn run_options_win_over_the_files_target() {
	let written = serde_json::json!({
		"target": {
			"kind": "ios_simulator",
			"device": "A",
			"remote": "studio",
			"application": "dev.example.one",
			"wait_seconds": 3,
		},
		"steps": [],
	});
	let none = leptoskit_testing::control::inventory::Inventory::empty();
	let bare = TargetArgs {
		kind: None,
		..target(DeviceKindArg::Android, None)
	};
	let complete = leptoskit_cli::device::complete_document;
	let kept = complete(written.clone(), &bare, &none).unwrap();
	assert_eq!(kept.target.device.as_deref(), Some("A"));
	assert_eq!(kept.target.remote.as_deref(), Some("studio"));
	let kind_only = target(DeviceKindArg::IosSimulator, None);
	let kept = complete(written.clone(), &kind_only, &none).unwrap();
	assert_eq!(kept.target.remote.as_deref(), Some("studio"));

	let other = target(DeviceKindArg::Android, Some("emulator-5554"));
	let changed = complete(written, &other, &none).unwrap();
	assert_eq!(changed.target.kind, TargetKind::Android);
	assert_eq!(changed.target.device.as_deref(), Some("emulator-5554"));
	assert_eq!(changed.target.remote, None);
	assert_eq!(changed.target.wait_seconds, 3);
}

#[test]
fn an_action_can_end_with_the_screen_and_take_a_point() {
	let phone = || target(DeviceKindArg::IosSimulator, Some("udid"));
	let tap = |element: Option<&str>, at: Option<Point>| {
		document(DeviceCommand::Tap {
			target: phone(),
			locator: LocatorArgs {
				element: element.map(str::to_owned),
				..Default::default()
			},
			at,
			then: ThenArgs { show: true },
		})
	};
	let by_ref = tap(Some("@e3"), None).unwrap();
	assert!(matches!(
		&by_ref.steps[..],
		[Step::Tap { locator: Locator::Ref(id) }, Step::Snapshot { .. }] if id == "@e3"
	));
	let by_text = tap(Some("Save"), None).unwrap();
	assert!(matches!(
		&by_text.steps[0],
		Step::Tap { locator: Locator::Text(text) } if text == "Save"
	));
	let place = Point { x: 20, y: 40 };
	let by_point = tap(None, Some(place)).unwrap();
	assert!(matches!(by_point.steps[0], Step::TapPoint { x: 20, y: 40 }));
	assert!(tap(Some("Save"), Some(place)).is_err());
	let nowhere = tap(None, None).unwrap_err().to_string();
	assert!(nowhere.contains("--at"), "{nowhere}");
}

#[test]
fn every_new_step_has_its_command() {
	use clap::Parser;

	for (line, action) in [
		("press-key cmd+a", "press_key"),
		("scroll", "scroll"),
		("scroll up --within @e2 --pages 1.5", "scroll"),
		("scroll-to Bluetooth --direction down", "scroll_to"),
		("swipe 10,20 30,40", "swipe"),
		("swipe --from 10,20 --to 30,40", "swipe"),
		("drag @e3 540,1000", "drag"),
		("drag-and-drop Clock @e9 --hold 1200", "drag"),
		("drag --from Clock --to 540,1000", "drag"),
		("drag @e3 --after @e9", "drag"),
		("drag --from @e3 --before Eggs", "drag"),
		("hold Row --duration 900", "hold"),
		("long-press --at 10,20", "long_press"),
		("back", "back"),
		("rotate landscape", "rotate"),
		("tap Save", "tap"),
		("tap --at 10,20", "tap_point"),
		// Places on a Mac's screen that is to the left of the first, or above.
		("tap --at -201,-730", "tap_point"),
		("hold --at -10,20", "long_press"),
		("swipe --from -10,20 --to -30,40", "swipe"),
		("drag --from -5,5 --to -540,1000", "drag"),
		("double-tap Notes", "double_tap"),
		("double-click --at 10,20", "double_tap_point"),
	] {
		let words = ["lk", "device"].into_iter().chain(line.split(' ')).chain([
			"--kind",
			"ios-simulator",
			"--device",
			"udid",
			"--show",
		]);
		let cli = leptoskit_cli::cli::Cli::try_parse_from(words)
			.unwrap_or_else(|error| panic!("{line}: {error}"));
		let leptoskit_cli::cli::Command::Device { command } = cli.command else {
			panic!("{line}");
		};
		let built = document(command).unwrap_or_else(|error| panic!("{line}: {error}"));
		let names: Vec<_> = built.steps.iter().map(Step::action_name).collect();
		assert_eq!(names, [action, "snapshot"], "{line}");
	}
}

#[test]
fn a_drag_ends_in_one_place() {
	use clap::Parser;

	for (line, end) in [
		("@e3 @e9", Some(serde_json::json!("@e9"))),
		(
			"@e3 --before Eggs",
			Some(serde_json::json!({"before": "Eggs"})),
		),
		("@e3 --after @e9", Some(serde_json::json!({"after": "@e9"}))),
		("@e3", None),
		("--from @e3", None),
		("@e3 @e9 --after @e9", None),
	] {
		let words = ["lk", "device", "drag", "--kind", "android", "--device", "x"];
		let cli = leptoskit_cli::cli::Cli::try_parse_from(words.into_iter().chain(line.split(' ')))
			.unwrap_or_else(|error| panic!("{line}: {error}"));
		let leptoskit_cli::cli::Command::Device { command } = cli.command else {
			panic!("{line}");
		};
		let built = document(command)
			.map(|document| serde_json::to_value(&document.steps[0]).unwrap()["end"].clone());

		match end {
			Some(end) => assert_eq!(built.unwrap(), written(&end), "{line}"),
			None => assert!(built.unwrap_err().to_string().contains("--after"), "{line}"),
		}
	}
}

/// The long form of an end of a drag.
fn written(end: &serde_json::Value) -> serde_json::Value {
	let end: leptoskit_testing::control::DragEnd = serde_json::from_value(end.clone()).unwrap();
	serde_json::to_value(end).unwrap()
}

#[test]
fn a_command_takes_its_value_with_or_without_the_option() {
	use clap::Parser;

	let steps = |line: &[&str]| {
		let words = ["lk", "device"]
			.iter()
			.chain(line)
			.chain(&["--kind", "android", "--device", "serial"]);
		let cli = leptoskit_cli::cli::Cli::try_parse_from(words)
			.unwrap_or_else(|error| panic!("{line:?}: {error}"));
		let leptoskit_cli::cli::Command::Device { command } = cli.command else {
			panic!("{line:?}");
		};
		let built = document(command).unwrap_or_else(|error| panic!("{line:?}: {error}"));
		serde_json::to_value(built.steps).unwrap()
	};

	for (plain, option) in [
		(
			&["enter-text", "Name", "Ada Lovelace"][..],
			&["enter-text", "Name", "--text", "Ada Lovelace"][..],
		),
		(&["type-text", "Ada"], &["type-text", "--text", "Ada"]),
		(
			&["expect-text", "@e1", "Ada"],
			&["expect-text", "--locator-ref", "@e1", "--text", "Ada"],
		),
		(
			&["open-url", "https://example.com/?a=1"],
			&["open-url", "--url", "https://example.com/?a=1"],
		),
		(&["appearance", "dark"], &["appearance", "--mode", "dark"]),
		(
			&["open", "com.example.app"],
			&["launch", "--identifier", "com.example.app"],
		),
		(
			&["start-app", "com.example.app"],
			&["start-app", "--app", "com.example.app"],
		),
		(
			&["stop-app", "com.example.app"],
			&["stop-app", "--identifier", "com.example.app"],
		),
		(&["install", "app.apk"], &["install", "--path", "app.apk"]),
	] {
		assert_eq!(steps(plain), steps(option), "{plain:?}");
	}

	// Text that starts with a dash needs the option.
	assert_eq!(
		steps(&["enter-text", "Discount", "--text", "-5%"])[0]["text"],
		"-5%"
	);
}

#[test]
fn install_open_and_sanity_build_documents() {
	let install = document(DeviceCommand::Install {
		target: target(DeviceKindArg::Android, Some("emulator-5554")),
		package: Some("app.apk".to_owned()),
		path: None,
	})
	.unwrap();
	assert_eq!(install.steps[0].action_name(), "install_app");

	let mut open_target = target(DeviceKindArg::Android, Some("emulator-5554"));
	open_target.app = Some("dev.example.app".to_owned());
	let open = document(DeviceCommand::Open {
		target: open_target,
		app: AppArgs::default(),
		then: ThenArgs::default(),
	})
	.unwrap();
	assert_eq!(open.steps[0].action_name(), "open_app");
	assert!(
		document(DeviceCommand::Open {
			target: target(DeviceKindArg::Android, Some("emulator-5554")),
			app: AppArgs::default(),
			then: ThenArgs::default(),
		})
		.is_err()
	);

	let mut sanity_target = target(DeviceKindArg::Linux, None);
	sanity_target.app = Some("/usr/bin/true".to_owned());
	let sanity = document(DeviceCommand::Sanity {
		target: sanity_target,
		path: None,
		driver: false,
		pointer: false,
	})
	.unwrap();
	let names: Vec<_> = sanity.steps.iter().map(Step::action_name).collect();
	assert_eq!(
		names,
		["open_app", "inject_tap", "inject_long_press", "inject_pan"]
	);
	let mut driven_target = target(DeviceKindArg::Linux, None);
	driven_target.app = Some("/usr/bin/true".to_owned());
	let driven = document(DeviceCommand::Sanity {
		target: driven_target,
		path: Some("/usr/bin/true".to_owned()),
		driver: true,
		pointer: false,
	})
	.unwrap();

	assert!(
		driven
			.steps
			.iter()
			.any(|step| step.action_name() == "pinch")
	);
	assert!(
		document(DeviceCommand::Sanity {
			target: target(DeviceKindArg::Android, Some("emulator-5554")),
			path: None,
			driver: false,
			pointer: false,
		})
		.is_err()
	);
}

#[test]
fn mobile_windows_are_opt_in_for_dev_and_device_boot() {
	use clap::Parser as _;
	use leptoskit_cli::cli::Cli;
	use leptoskit_cli::cli::Command;

	for mut args in [vec!["lk", "dev"], vec!["lk", "device", "boot", "Pixel"]] {
		for expected in [false, true] {
			let command = Cli::try_parse_from(&args).unwrap().command;

			let (Command::Dev { headful, .. }
			| Command::Device {
				command: DeviceCommand::Boot { headful, .. },
			}) = command
			else {
				unreachable!()
			};

			assert_eq!(headful, expected);
			args.push("--headful");
		}
	}
}

#[test]
fn boot_reports_unknown_devices() {
	let error = document(DeviceCommand::Boot {
		id: Some("leptoskit-no-such-device".to_owned()),
		android_runtime: None,
		headful: false,
		remote: None,
		local: true,
	})
	.unwrap_err();
	assert!(error.to_string().contains("device list"));
}

/// A minimal W3C driver, one reply per request, for driving `run` end to end.
fn fake_driver(replies: Vec<(&'static str, serde_json::Value)>) -> String {
	use std::io::BufRead;
	use std::io::BufReader;
	use std::io::Read;
	use std::io::Write;
	let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
	listener.set_nonblocking(true).unwrap();
	let endpoint = format!("http://{}", listener.local_addr().unwrap());
	std::thread::spawn(move || {
		for (expected, value) in replies {
			let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
			let mut stream = loop {
				match listener.accept() {
					Ok((stream, _)) => break stream,
					Err(error)
						if error.kind() == std::io::ErrorKind::WouldBlock
							&& std::time::Instant::now() < deadline =>
					{
						std::thread::sleep(std::time::Duration::from_millis(5));
					}
					Err(error) => panic!("expected {expected}: {error}"),
				}
			};

			stream.set_nonblocking(false).unwrap();
			let mut reader = BufReader::new(&stream);
			let mut first = String::new();
			reader.read_line(&mut first).unwrap();
			assert!(
				first.contains(expected),
				"{first} should contain {expected}"
			);
			let mut length = 0;
			loop {
				let mut line = String::new();
				reader.read_line(&mut line).unwrap();
				if line == "\r\n" {
					break;
				}
				if let Some(value) = line.to_lowercase().strip_prefix("content-length:") {
					length = value.trim().parse().unwrap();
				}
			}

			let mut bytes = vec![0; length];
			if length > 0 {
				reader.read_exact(&mut bytes).unwrap();
			}

			let body = serde_json::json!({"value": value}).to_string();
			write!(
				stream,
				"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: \
				 {}\r\nConnection: close\r\n\r\n{body}",
				body.len()
			)
			.unwrap();
		}
	});
	endpoint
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

#[test]
fn run_executes_documents_and_prints_their_outcome() {
	use base64::Engine;
	let encoded = base64::engine::general_purpose::STANDARD.encode(png());
	let endpoint = fake_driver(vec![
		("GET /status ", serde_json::json!({"ready": true})),
		("POST /session ", serde_json::json!({"sessionId": "s"})),
		("POST /session/s/timeouts ", serde_json::Value::Null),
		("POST /session/s/url ", serde_json::Value::Null),
		("GET /session/s/screenshot ", serde_json::json!(encoded)),
		("DELETE /session/s ", serde_json::Value::Null),
	]);
	let built = document(DeviceCommand::Screenshot {
		target: TargetArgs {
			url: Some("http://127.0.0.1:1/".to_owned()),
			endpoint: Some(endpoint),
			..web()
		},
		label: "journey".to_owned(),
		path: None,
		out: None,
	})
	.unwrap();
	leptoskit_cli::device::execute(&built).unwrap();
}

#[test]
fn list_prints_both_formats() {
	leptoskit_cli::device::run(DeviceCommand::List {
		json: true,
		local: true,
		remotes: Vec::new(),
	})
	.unwrap();
	leptoskit_cli::device::run(DeviceCommand::List {
		json: false,
		local: true,
		remotes: Vec::new(),
	})
	.unwrap();
}

#[test]
fn documents_parse_from_bytes_with_their_source_named() {
	let parsed = leptoskit_cli::device::parse_document(
		br#"{"schema_version": 1, "target": {"kind": "web", "url": "https://example.com"}, "steps": []}"#,
		"the test",
	)
	.unwrap();
	assert_eq!(parsed.steps.len(), 0);
	let error = leptoskit_cli::device::parse_document(b"{", "the test").unwrap_err();
	assert!(error.to_string().contains("parsing the test"));
}

#[test]
fn boot_infers_kinds_from_the_inventory() {
	use leptoskit_cli::device::infer_kind;
	use leptoskit_testing::control::inventory;
	let simulator = inventory::Device {
		id: "278DD3BE".to_owned(),
		name: "iPhone 17".to_owned(),
		kind: inventory::DeviceKind::IosSimulator,
		state: "Shutdown".to_owned(),
		remote: None,
	};
	let kind = infer_kind(
		"278DD3BE",
		&inventory::Inventory {
			schema_version: 1,
			devices: vec![simulator],
			remotes: Vec::new(),
		},
	)
	.unwrap();
	assert_eq!(kind, TargetKind::IosSimulator);
	// An installed AVD boots as an android target.
	let avd = inventory::Device {
		id: "Pixel_7".to_owned(),
		name: "Pixel 7".to_owned(),
		kind: inventory::DeviceKind::AndroidAvd,
		state: "shutdown".to_owned(),
		remote: None,
	};
	let kind = infer_kind(
		"Pixel_7",
		&inventory::Inventory {
			schema_version: 1,
			devices: vec![avd],
			remotes: Vec::new(),
		},
	)
	.unwrap();
	assert_eq!(kind, TargetKind::Android);
}

#[test]
fn commands_resolve_against_a_given_inventory() {
	use leptoskit_cli::device::document_with;
	use leptoskit_testing::control::inventory;
	let devices = |kind| inventory::Inventory {
		schema_version: 1,
		devices: vec![inventory::Device {
			id: "KNOWN".to_owned(),
			name: "known".to_owned(),
			kind,
			state: "available".to_owned(),
			remote: None,
		}],
		remotes: Vec::new(),
	};
	// --device alone resolves through the inventory.
	let resolved = TargetArgs {
		kind: None,
		device: Some("KNOWN".to_owned()),
		..target(DeviceKindArg::Android, None)
	}
	.resolve_with(&devices(inventory::DeviceKind::AndroidDevice))
	.unwrap();
	assert_eq!(resolved.kind, TargetKind::Android);
	// Boot and shutdown build their documents from the same inventory.
	let boot = document_with(
		DeviceCommand::Boot {
			id: Some("KNOWN".to_owned()),
			android_runtime: None,
			headful: false,
			remote: None,
			local: false,
		},
		&devices(inventory::DeviceKind::IosSimulator),
	)
	.unwrap();
	assert!(matches!(boot.steps[0], Step::Boot));
	assert!(boot.target.headless);
	let avd_boot = document_with(
		DeviceCommand::Boot {
			id: Some("KNOWN".to_owned()),
			android_runtime: None,
			headful: true,
			remote: None,
			local: false,
		},
		&devices(inventory::DeviceKind::AndroidAvd),
	)
	.unwrap();
	assert!(!avd_boot.target.headless);
	assert!(matches!(
		avd_boot.steps[0],
		Step::StartEmulator { port: None, .. }
	));
	let shutdown = document_with(
		DeviceCommand::Shutdown {
			id: "KNOWN".to_owned(),
			remote: None,
			local: false,
		},
		&devices(inventory::DeviceKind::AndroidEmulator),
	)
	.unwrap();

	assert!(matches!(shutdown.steps[0], Step::Shutdown));
	// An already-running emulator refuses to boot; its shutdown still builds.
	let error = document_with(
		DeviceCommand::Boot {
			id: Some("KNOWN".to_owned()),
			android_runtime: None,
			headful: true,
			remote: None,
			local: false,
		},
		&devices(inventory::DeviceKind::AndroidEmulator),
	)
	.unwrap_err();
	assert!(error.to_string().contains("already running"));
	// An unknown device id cannot be inferred.
	let error = TargetArgs {
		kind: None,
		device: Some("UNKNOWN".to_owned()),
		..target(DeviceKindArg::Android, None)
	}
	.resolve_with(&devices(inventory::DeviceKind::AndroidDevice))
	.unwrap_err();
	assert!(error.to_string().contains("cannot tell"));
}

#[test]
fn every_kind_and_browser_argument_maps_to_its_target() {
	use leptoskit_cli::device::BrowserArg;
	use leptoskit_cli::device::DeviceKindArg;
	for (argument, kind) in [
		(DeviceKindArg::IosSimulator, TargetKind::IosSimulator),
		(DeviceKindArg::IosDevice, TargetKind::IosDevice),
		(DeviceKindArg::Android, TargetKind::Android),
		(DeviceKindArg::Macos, TargetKind::Macos),
		(DeviceKindArg::Windows, TargetKind::Windows),
		(DeviceKindArg::Linux, TargetKind::Linux),
		(DeviceKindArg::Web, TargetKind::Web),
	] {
		let resolved: TargetKind = argument.into();
		assert_eq!(resolved, kind);
	}
	for (argument, browser) in [
		(
			BrowserArg::Chrome,
			leptoskit_testing::control::Browser::Chrome,
		),
		(
			BrowserArg::Firefox,
			leptoskit_testing::control::Browser::Firefox,
		),
		(
			BrowserArg::Safari,
			leptoskit_testing::control::Browser::Safari,
		),
	] {
		let resolved: leptoskit_testing::control::Browser = argument.into();
		assert_eq!(resolved, browser);
	}
}

#[test]
fn resolving_without_any_target_names_the_mistake() {
	let error = TargetArgs {
		kind: None,
		device: None,
		remote: None,
		local: false,
		app: None,
		url: None,
		browser: None,
		endpoint: None,
		headful: false,
		wait: None,
	}
	.resolve()
	.unwrap_err();
	assert!(
		error
			.to_string()
			.contains("pass --device, --url, or --kind")
	);
}

#[test]
fn screenshots_of_desktop_targets_use_the_session_camera() {
	// A desktop target with no application drives through a session, so the
	// step is the session screenshot rather than the device camera.
	let built = document(DeviceCommand::Screenshot {
		target: target(DeviceKindArg::Macos, None),
		label: "window".to_owned(),
		path: None,
		out: None,
	})
	.unwrap();
	assert!(matches!(built.steps[0], Step::Screenshot { .. }));
}

#[test]
fn the_cli_dispatch_reaches_the_device_section() {
	use leptoskit_cli::cli::Cli;
	use leptoskit_cli::cli::Command;
	leptoskit_cli::cli::run(Cli {
		app_target: None,
		flavor: None,
		command: Command::Device {
			command: DeviceCommand::List {
				json: true,
				local: true,
				remotes: Vec::new(),
			},
		},
	})
	.unwrap();
}

/// Puts an `adb` in this directory that lists one emulator and answers
/// everything else with `script`. Returns a `PATH` that finds it first.
#[cfg(unix)]
fn with_fake_adb(directory: &std::path::Path, script: &str) -> String {
	let script = format!(
		"if [ \"$1\" = devices ]; then\n\
		   printf 'List of devices attached\\nemulator-5554 device model:Test\\n'\n\
		   exit 0\n\
		 fi\n\
		 {script}"
	);
	with_fake(directory, "adb", &script)
}

/// Puts a `tool` in this directory that runs `script`. Returns a `PATH` that
/// finds it first.
#[cfg(unix)]
fn with_fake(directory: &std::path::Path, tool: &str, script: &str) -> String {
	// The launcher runs the script beside it. Starting a file this test had just
	// written fails now and then: see the launcher.
	std::os::unix::fs::symlink(
		concat!(
			env!("CARGO_MANIFEST_DIR"),
			"/tests/fixtures/fake_launcher.sh"
		),
		directory.join(tool),
	)
	.unwrap();
	std::fs::write(directory.join(format!("{tool}.sh")), script).unwrap();

	format!(
		"{}:{}",
		directory.display(),
		std::env::var("PATH").unwrap_or_default()
	)
}

/// Mark commands inside the fake SSH session so opening Simulator on the
/// wrong machine fails even when both machines have an `open` tool.
#[cfg(unix)]
#[test]
fn simulator_windows_open_only_on_the_host_that_booted_a_headful_device() {
	use std::fmt::Write as _;

	let temp = tempfile::tempdir().unwrap();
	let dir = temp.path();
	let path = with_fake(
		dir,
		"ssh",
		r#"export HOST_SIDE=lab
for command; do :; done
exec /bin/sh -c "$command""#,
	);
	with_fake(
		dir,
		"xcrun",
		r#"echo "$HOST_SIDE $*" >> calls
if [ "$*" = "simctl boot LIVE" ]; then echo Booted >&2; exit 1; fi"#,
	);
	with_fake(
		dir,
		"open",
		r#"echo "$HOST_SIDE open $*" >> calls
if [ -e xcode27 ]; then [ "$1" = "devices://device/open?id=HUB" ]; fi"#,
	);

	let run = |args: &[&str]| {
		let output = std::process::Command::new(env!("CARGO_BIN_EXE_leptoskit"))
			.current_dir(dir)
			.env("XDG_CONFIG_HOME", dir.join("xdg"))
			.env("PATH", &path)
			.env("LEPTOSKIT_SSH", dir.join("ssh"))
			.env("HOST_SIDE", "local")
			.arg("device")
			.args(args)
			.output()
			.unwrap();
		assert!(output.status.success(), "{output:?}");
	};
	run(&["remote", "add", "lab", "ssh://stubhost"]);

	for host in ["local", "lab"] {
		for (id, headless) in [
			("NEW", None),
			("NEW", Some(false)),
			("LIVE", Some(false)),
			("HUB", Some(false)),
		] {
			if id == "HUB" {
				std::fs::write(dir.join("xcode27"), "").unwrap();
			}

			let mut target = serde_json::json!({"kind":"ios_simulator", "device":id});

			if host == "lab" {
				target["remote"] = host.into();
			}

			if let Some(value) = headless {
				target["headless"] = value.into();
			}

			let doc = serde_json::json!({"target":target, "steps":[{"action":"boot"}]});
			std::fs::write(dir.join("boot.json"), doc.to_string()).unwrap();
			std::fs::write(dir.join("calls"), "").unwrap();
			run(&["run", "boot.json"]);

			let mut expected =
				format!("{host} simctl boot {id}\n{host} simctl bootstatus {id} -b\n");

			if id != "LIVE" && headless == Some(false) {
				writeln!(expected, "{host} open -a Simulator").unwrap();
			}

			if id == "HUB" {
				writeln!(expected, "{host} open devices://device/open?id=HUB").unwrap();
				std::fs::remove_file(dir.join("xcode27")).unwrap();
			}

			assert_eq!(
				std::fs::read_to_string(dir.join("calls")).unwrap(),
				expected
			);
		}
	}
}

/// Types "Zoë" into a Mac app, with a stand-in for the process that keeps the
/// clipboard. Returns what that was told, and what the command said.
#[cfg(unix)]
fn type_zoe(taken: &str, replies: Vec<(&'static str, serde_json::Value)>) -> (String, String) {
	let temp = tempfile::tempdir().unwrap();
	let path = with_fake(
		temp.path(),
		"osascript",
		&format!(
			"cd '{}'\n\
			 while read -r line; do echo \"$line\" >> told; echo ready; {taken}; done\n\
			 echo 'gave it back' >> told\n",
			temp.path().display()
		),
	);
	let mut all = vec![
		("GET /status ", serde_json::json!({ "ready": true })),
		("POST /session ", serde_json::json!({ "sessionId": "s" })),
		("POST /session/s/timeouts ", serde_json::Value::Null),
		// The driver reads the clipboard that the stand-in keeps.
		("/execute/sync ", serde_json::json!("bGVwdG9za2l0")),
		("POST /session/s/actions ", serde_json::Value::Null),
	];
	all.extend(replies);
	all.push(("DELETE /session/s ", serde_json::Value::Null));

	let ran = std::process::Command::new(env!("CARGO_BIN_EXE_leptoskit"))
		.current_dir(temp.path())
		.env("XDG_CONFIG_HOME", temp.path().join("xdg"))
		.env("PATH", path)
		.args(["device", "type-text", "Zoë", "--kind", "macos", "--app"])
		.args(["com.apple.TextEdit", "--endpoint", &fake_driver(all)])
		.output()
		.unwrap();
	let said = [ran.stdout, ran.stderr].concat();

	(
		std::fs::read_to_string(temp.path().join("told")).unwrap(),
		String::from_utf8_lossy(&said).into_owned(),
	)
}

/// An app that is busy pastes late, and must not find there what the person had
/// copied.
#[cfg(unix)]
#[test]
fn the_clipboard_of_a_mac_is_given_back_once_the_app_has_pasted() {
	let (told, said) = type_zoe("echo taken", Vec::new());
	assert_eq!(told, "bGVwdG9za2l0\nWm/Dqw==\ngave it back\n", "{said}");
	assert!(said.contains("\"passed\": true"), "{said}");

	let answers = ("GET /session/s/source ", serde_json::json!("<App/>"));
	let (told, said) = type_zoe("true", vec![answers]);
	assert!(told.ends_with("gave it back\n"), "{told}");
	assert!(said.contains("nothing pasted the text"), "{said}");

	let (told, said) = type_zoe("true", Vec::new());
	assert!(!told.contains("gave it back"), "{told}");
	assert!(said.contains("not on the clipboard any more"), "{said}");
}

/// A Mac behind a remote knows its apps by name, and starts only what it has.
#[cfg(unix)]
#[test]
fn an_app_of_a_mac_far_away_goes_by_its_name() {
	let temp = tempfile::tempdir().unwrap();
	let lk = |arguments: &[&str]| {
		let ran = std::process::Command::new(env!("CARGO_BIN_EXE_leptoskit"))
			.current_dir(temp.path())
			.env("XDG_CONFIG_HOME", temp.path().join("xdg"))
			.env("PATH", format!("{}:/usr/bin:/bin", temp.path().display()))
			.args(["device"])
			.args(arguments)
			.output()
			.unwrap();
		String::from_utf8([ran.stdout, ran.stderr].concat()).unwrap()
	};
	// The command comes last, behind the name of the host.
	let run_last = "for command; do :; done; exec /bin/sh -c \"$command\"";
	with_fake(temp.path(), "ssh", run_last);
	with_fake(
		temp.path(),
		"osascript",
		"printf 'com.apple.Notes\\tNotes\\ncom.google.Chrome\\tGoogle Chrome\\n'",
	);
	let opened = temp.path().join("opened");
	with_fake(
		temp.path(),
		"open",
		&format!("echo \"$@\" >> '{}'", opened.display()),
	);
	lk(&["remote", "add", "lab", "ssh://stubhost"]);
	let there = ["--kind", "macos", "--remote", "lab"];

	let said = lk(&[&["apps"], &there[..]].concat());
	assert!(said.contains("Google Chrome  com.google.Chrome"), "{said}");

	lk(&[&["open", "chrome"], &there[..]].concat());
	let said = lk(&[&["open", "Paint"], &there[..]].concat());
	assert!(said.contains("no app here is called"), "{said}");
	assert_eq!(
		std::fs::read_to_string(opened).unwrap(),
		"-b com.google.Chrome\n"
	);

	// The commands after it are for that app.
	let kept = std::fs::read_dir(temp.path().join("target/leptoskit-control/refs"))
		.unwrap()
		.map(|file| std::fs::read_to_string(file.unwrap().path()).unwrap())
		.collect::<Vec<_>>();
	assert_eq!(
		kept,
		[r#"{"kind":"identifier","value":"com.google.Chrome"}"#]
	);
}

/// Chrome hides a page from Android, but answers over its debugging socket.
#[cfg(unix)]
#[test]
fn cli_snapshot_asks_a_page_that_its_browser_hides() {
	use std::process::Command;

	let screen = r#"<hierarchy rotation="0" width="1080" height="2400"><node class="android.widget.FrameLayout" package="com.android.chrome" bounds="[0,0][1080,2400]"><node class="android.widget.FrameLayout" package="com.android.chrome" content-desc="Web View" focusable="true" bounds="[0,100][1080,2400]" hidden-page="true" devtools="chrome_devtools_remote" /><node class="android.widget.EditText" text="shop.test/cart" resource-id="com.android.chrome:id/url_bar" bounds="[0,100][1080,260]" /></node></hierarchy>"#;
	let tabs = serde_json::json!([
		{ "type": "page", "title": "News", "url": "https://news.test/" },
		{
			"type": "page",
			"title": "Cart",
			"url": "https://shop.test/cart",
			"webSocketDebuggerUrl": "ws://localhost/devtools/page/7",
		},
	])
	.to_string();
	// The page is asked until it says the same thing twice.
	let answers = [1, 2].map(|id| {
		let answer = serde_json::json!({ "id": id, "result": { "result": { "value": {
			"title": "Cart", "ready": true, "width": 1080, "height": 2140, "scrollable": false,
			"elements": [[0, [40, 40, 500, 140], {
				"class": "android.widget.CheckBox", "text": "Gift wrap", "clickable": true,
				"checkable": true, "checked": "true", "enabled": true,
			}]],
		} } } })
		.to_string();
		let size = u16::try_from(answer.len()).unwrap().to_be_bytes();
		[&[0x81, 126], &size[..], answer.as_bytes()].concat()
	});

	let temp = tempfile::tempdir().unwrap();
	std::fs::write(temp.path().join("screen"), screen).unwrap();
	std::fs::write(temp.path().join("tabs"), &tabs).unwrap();
	std::fs::write(temp.path().join("answers"), answers.concat()).unwrap();
	let path = with_fake_adb(
		temp.path(),
		&format!(
			"cd '{}'\n\
			 case \"$*\" in\n\
			   *'leptoskit.Screen tree'*) cat screen;;\n\
			   *' raw localabstract:chrome_devtools_remote')\n\
			     read -r asked\n\
			     case \"$asked\" in\n\
			       'GET /json/list '*) printf 'HTTP/1.1 200 OK\\r\\nContent-Length:{}\\r\\n\\r\\n'; cat tabs;;\n\
			       'GET /devtools/page/7 '*) printf 'HTTP/1.1 101 Switching\\r\\n\\r\\n'; cat answers;;\n\
			     esac\n\
			     cat > /dev/null;;\n\
			   *) exit 1;;\n\
			 esac\n",
			temp.path().display(),
			tabs.len()
		),
	);

	let ran = Command::new(env!("CARGO_BIN_EXE_leptoskit"))
		.current_dir(temp.path())
		.env("XDG_CONFIG_HOME", temp.path().join("xdg"))
		.env("PATH", &path)
		.env_remove("ANDROID_HOME")
		.env_remove("ANDROID_SDK_ROOT")
		.args(["device", "snapshot", "--device", "emulator-5554"])
		.output()
		.unwrap();
	let printed = String::from_utf8_lossy(&ran.stdout);

	assert!(ran.status.success(), "{ran:?}");
	assert!(printed.contains("webview \"Cart\""), "{printed}");
	assert!(
		printed.contains("checkbox \"Gift wrap\" checked"),
		"{printed}"
	);
}

/// On a Mac the other tools can take 20 seconds to list what they know.
#[cfg(unix)]
#[test]
fn cli_asks_only_adb_about_a_device_that_adb_knows() {
	use std::process::Command;

	let temp = tempfile::tempdir().unwrap();
	let asked = temp.path().join("asked");
	let slow = format!("echo \"$0 $*\" >> '{}'\n", asked.display());
	let answer = "case \"$*\" in *'wm size'*) echo 'Physical size: 1080x2400';; esac\n";
	let path = with_fake_adb(temp.path(), answer);

	for tool in ["emulator", "xcrun"] {
		with_fake(temp.path(), tool, &slow);
	}

	let ran = Command::new(env!("CARGO_BIN_EXE_leptoskit"))
		.current_dir(temp.path())
		.env("XDG_CONFIG_HOME", temp.path().join("xdg"))
		.env("PATH", &path)
		.env_remove("ANDROID_HOME")
		.env_remove("ANDROID_SDK_ROOT")
		.args(["device", "tap", "--at", "540,300"])
		.args(["--device", "emulator-5554"])
		.output()
		.unwrap();

	assert!(ran.status.success(), "{ran:?}");
	assert_eq!(std::fs::read_to_string(&asked).unwrap_or_default(), "");
}

/// Gestures on an Android device need no app, and no driver.
#[cfg(unix)]
#[test]
fn cli_gestures_on_android_go_through_adb_alone() {
	use std::process::Command;

	let temp = tempfile::tempdir().unwrap();
	let calls = temp.path().join("calls");
	let path = with_fake_adb(
		temp.path(),
		&format!(
			"case \"$*\" in *'wm size'*) echo 'Physical size: 1080x2400';; esac\n\
			 echo \"$@\" >> '{}'\n",
			calls.display()
		),
	);

	for (arguments, sent) in [
		(
			&["swipe", "540,1900", "540,600"][..],
			"input swipe 540 1900 540 600",
		),
		(
			&["drag", "416,477", "540,1000"],
			"input motionevent DOWN 416 477",
		),
		(&["tap", "--at", "540,300"], "input tap 540 300"),
		(
			&["double-tap", "--at", "540,300"],
			"input tap 540 300 && sleep 0.080 && input tap 540 300",
		),
		(&["hold", "--at", "540,300"], "input swipe 540 300 540 300"),
	] {
		std::fs::write(&calls, "").unwrap();
		let ran = Command::new(env!("CARGO_BIN_EXE_leptoskit"))
			.current_dir(temp.path())
			.env("XDG_CONFIG_HOME", temp.path().join("xdg"))
			.env("PATH", &path)
			// The adb of an installed SDK goes before the one on the PATH.
			.env_remove("ANDROID_HOME")
			.env_remove("ANDROID_SDK_ROOT")
			.arg("device")
			.args(arguments)
			.args(["--device", "emulator-5554"])
			.output()
			.unwrap();
		let calls = std::fs::read_to_string(&calls).unwrap();

		assert!(ran.status.success(), "{arguments:?}: {ran:?}");
		assert!(calls.contains(sent), "{arguments:?} sent {calls}");
	}
}

#[cfg(unix)]
#[test]
fn cli_remote_roundtrip_with_stub_ssh_and_temp_xdg_config() {
	use std::os::unix::fs::PermissionsExt as _;
	use std::process::Command;

	let temp = tempfile::tempdir().unwrap();
	let xdg = temp.path().join("xdg");
	let bin = temp.path().join("bin");
	std::fs::create_dir_all(&bin).unwrap();

	// Fake `adb` placed in remote's configured `path` so the stub SSH sees it.
	let fake_adb = bin.join("adb");
	std::fs::write(
		&fake_adb,
		"#!/bin/sh\n\
		 if [ \"$1\" = \"devices\" ]; then\n\
		   printf 'List of devices attached\\nSTUB123 device model:TestPhone\\n'\n\
		   exit 0\n\
		 fi\n\
		 exit 0\n",
	)
	.unwrap();
	std::fs::set_permissions(&fake_adb, std::fs::Permissions::from_mode(0o755)).unwrap();

	// Stub `ssh` that drops options up to `-- <dest>` and runs the remote command with /bin/sh -c.
	let stub_ssh = temp.path().join("stub-ssh");
	std::fs::write(
		&stub_ssh,
		"#!/bin/sh\n\
		 while [ $# -gt 0 ]; do\n\
		   if [ \"$1\" = \"--\" ]; then shift; shift; break; fi\n\
		   shift\n\
		 done\n\
		 exec /bin/sh -c \"$1\"\n",
	)
	.unwrap();
	std::fs::set_permissions(&stub_ssh, std::fs::Permissions::from_mode(0o755)).unwrap();

	let cli = env!("CARGO_BIN_EXE_leptoskit");

	let add = Command::new(cli)
		.env("XDG_CONFIG_HOME", &xdg)
		.env("LEPTOSKIT_SSH", &stub_ssh)
		.args([
			"device",
			"remote",
			"add",
			"lab",
			"ssh://stubhost",
			"--path",
			bin.to_str().unwrap(),
		])
		.output()
		.unwrap();
	assert!(add.status.success(), "{add:?}");

	let list_remotes = Command::new(cli)
		.env("XDG_CONFIG_HOME", &xdg)
		.args(["device", "remote", "list", "--json"])
		.output()
		.unwrap();
	assert!(list_remotes.status.success(), "{list_remotes:?}");
	let rows: serde_json::Value = serde_json::from_slice(&list_remotes.stdout).unwrap();
	assert_eq!(rows[0]["name"], "lab");
	assert_eq!(rows[0]["url"], "ssh://stubhost");

	let listed = Command::new(cli)
		.env("XDG_CONFIG_HOME", &xdg)
		.env("LEPTOSKIT_SSH", &stub_ssh)
		.args(["device", "list", "--json", "--remote", "lab"])
		.output()
		.unwrap();
	assert!(listed.status.success(), "{listed:?}");
	let inv: serde_json::Value = serde_json::from_slice(&listed.stdout).unwrap();
	assert_eq!(inv["remotes"][0]["name"], "lab");
	assert_eq!(inv["remotes"][0]["reachable"], true);
	let devices = inv["devices"].as_array().unwrap();
	assert!(
		devices
			.iter()
			.any(|d| d["id"] == "STUB123" && d["remote"] == "lab"),
		"{inv}"
	);

	let remove = Command::new(cli)
		.env("XDG_CONFIG_HOME", &xdg)
		.args(["device", "remote", "remove", "lab"])
		.output()
		.unwrap();
	assert!(remove.status.success(), "{remove:?}");
}

#[test]
fn local_commands_work_without_home_or_xdg_while_remote_add_fails() {
	use std::process::Command;

	let cli = env!("CARGO_BIN_EXE_leptoskit");

	let listed = Command::new(cli)
		.env_remove("HOME")
		.env_remove("XDG_CONFIG_HOME")
		.args(["device", "list", "--json"])
		.output()
		.unwrap();
	assert!(listed.status.success(), "{listed:?}");

	let add = Command::new(cli)
		.env_remove("HOME")
		.env_remove("XDG_CONFIG_HOME")
		.args(["device", "remote", "add", "studio", "ssh://macbookpro"])
		.output()
		.unwrap();
	assert!(!add.status.success(), "{add:?}");
	let stderr = String::from_utf8_lossy(&add.stderr);
	assert!(stderr.contains("HOME"), "{stderr}");
}

#[cfg(unix)]
fn recorder(dir: &std::path::Path, tool: &str, script: &str) -> std::process::Command {
	let path = with_fake(dir, tool, script);
	let mut cli = std::process::Command::new(env!("CARGO_BIN_EXE_leptoskit"));
	cli.current_dir(dir)
		.env_remove("ANDROID_HOME")
		.env_remove("ANDROID_SDK_ROOT")
		.env("XDG_CONFIG_HOME", dir.join("xdg"))
		.env("PATH", path)
		.arg("device");
	cli
}

#[cfg(unix)]
#[test]
fn android_record_pulls_from_the_selected_device_and_always_removes_the_clip() {
	let adb = r#"
if [ "$1" = devices ]; then
  printf 'List of devices attached\nother device\nemulator-5592 device\n'
  exit 0
fi
echo "$*" >> calls
[ "$1 $2" = "-s emulator-5592" ] || exit 2
shift 2
case "$1 $2" in
  'shell screenrecord') [ "$FAIL" != capture ] ;;
  'pull '*)
    printf '\000\000\000\011mdatX' > "$3"
    [ "$FAIL" != pull ] || exit 3
    if [ "$FAIL" != partial ]; then printf '\000\000\000\011moovY' >> "$3"; fi ;;
  'shell rm') [ "$FAIL" != cleanup ] ;;
  *) exit 4 ;;
esac"#;

	for failure in ["none", "capture", "pull", "partial", "cleanup"] {
		let dir = tempfile::tempdir().unwrap();
		let destination = dir.path().join("clip one.mp4");
		std::fs::write(&destination, "previous").unwrap();
		let output = recorder(dir.path(), "adb", adb)
			.env("FAIL", failure)
			.args([
				"record",
				"clip one.mp4",
				"--device",
				"emulator-5592",
				"--local",
			])
			.output()
			.unwrap();
		assert_eq!(
			output.status.success(),
			failure == "none",
			"{failure} {output:?}"
		);

		let log = std::fs::read_to_string(dir.path().join("calls")).unwrap();
		let mut calls = log.lines();
		let file = calls
			.next()
			.unwrap()
			.strip_prefix("-s emulator-5592 shell screenrecord --time-limit 10 ")
			.unwrap();
		assert!(file.starts_with("/data/local/tmp/leptoskit-"));
		assert_eq!(std::path::Path::new(file).extension().unwrap(), "mp4");

		if failure != "capture" {
			assert!(
				calls
					.next()
					.unwrap()
					.starts_with(&format!("-s emulator-5592 pull {file} "))
			);
		}

		assert_eq!(
			calls.next().unwrap(),
			format!("-s emulator-5592 shell rm -f {file}")
		);
		assert!(calls.next().is_none());

		if failure == "none" {
			assert_eq!(output.stdout, b"clip one.mp4\n");
			assert_eq!(
				std::fs::read(destination).unwrap(),
				b"\0\0\0\x09mdatX\0\0\0\x09moovY"
			);
		} else {
			assert_eq!(std::fs::read(destination).unwrap(), b"previous");
			assert_no_recording(dir.path());
		}
	}
}

#[cfg(unix)]
fn assert_no_recording(dir: &std::path::Path) {
	for run in std::fs::read_dir(dir.join("target/leptoskit-control")).unwrap() {
		assert!(
			std::fs::read_dir(run.unwrap().path())
				.unwrap()
				.next()
				.is_none()
		);
	}
}

#[cfg(unix)]
#[test]
fn simulator_record_waits_for_readiness_then_interrupts_and_finalizes() {
	let dir = tempfile::tempdir().unwrap();
	let script = r#"
[ "$1 $2 $3 $4 $5" = "simctl io SIM recordVideo --codec=h264" ] || exit 2
printf '\000\000\000\011mdatX' > "$6"
trap 'printf "\000\000\000\011moovY" >> "$6"; exit 0' INT
sleep 0.4
printf 'Recording started' >&2
sleep 8
exit 5"#;
	let start = std::time::Instant::now();
	let output = recorder(dir.path(), "xcrun", script)
		.args([
			"record",
			"one.mov",
			"--device",
			"SIM",
			"--kind",
			"ios-simulator",
			"--seconds",
			"1",
		])
		.output()
		.unwrap();
	assert!(output.status.success(), "{output:?}");
	assert!(start.elapsed() >= std::time::Duration::from_millis(1400));
	assert_eq!(output.stdout, b"one.mov\n");
	assert_eq!(
		std::fs::read(dir.path().join("one.mov")).unwrap(),
		b"\0\0\0\x09mdatX\0\0\0\x09moovY"
	);
}

#[cfg(unix)]
#[test]
fn simulator_record_rejects_early_exit_and_bounds_start_and_finalization() {
	for mode in ["exit", "never-ready", "never-finish"] {
		let dir = tempfile::tempdir().unwrap();
		let script = r#"
echo partial > "$6"
if [ "$MODE" = never-ready ]; then exec sleep 30; fi
trap '' INT
echo 'Recording started' >&2
if [ "$MODE" = exit ]; then exit 0; fi
exec sleep 30"#;
		let doc = serde_json::json!({
			"target":{"kind":"ios_simulator","device":"SIM","command_seconds":1,"startup_seconds":1},
			"steps":[{"action":"device_record","seconds":1}]
		});
		std::fs::write(dir.path().join("record.json"), doc.to_string()).unwrap();

		let start = std::time::Instant::now();
		let output = recorder(dir.path(), "xcrun", script)
			.env("MODE", mode)
			.args(["run", "record.json"])
			.output()
			.unwrap();
		assert!(!output.status.success(), "{mode} {output:?}");
		assert!(start.elapsed() < std::time::Duration::from_secs(10));

		let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
		assert_eq!(report["steps"][0]["action"], "device_record");
		assert!(report["steps"][0]["artifact"].is_null());
		assert_no_recording(dir.path());
	}
}

#[cfg(unix)]
#[test]
fn recording_rejects_invalid_requests_before_starting_adb() {
	let requests = [
		"run record.json --remote lab",
		"record wrong.mov --kind android --device phone",
		"record clip.mp4 --kind android",
		"record clip.mp4 --kind android --device phone --remote lab",
		"record clip.mp4 --kind android --device phone --seconds 0",
		"record clip.mp4 --kind android --device phone --seconds 181",
		"record clip.mp4 --device absent --local",
	];
	let adb = r#"if [ "$1" = devices ]; then
		printf 'List of devices attached\nphone device\n'
	else
		echo unexpected >> calls
	fi"#;

	for args in requests {
		let dir = tempfile::tempdir().unwrap();
		std::fs::write(
			dir.path().join("record.json"),
			r#"{"target":{"kind":"android","device":"phone"},"steps":[{"action":"device_record"}]}"#,
		)
		.unwrap();
		let output = recorder(dir.path(), "adb", adb)
			.args(args.split_ascii_whitespace())
			.output()
			.unwrap();
		assert!(!output.status.success(), "{args:?} {output:?}");
		assert!(!dir.path().join("calls").exists(), "{args:?}");
	}
}

#[cfg(all(
	unix,
	any(
		all(target_os = "macos", target_arch = "aarch64"),
		all(target_os = "linux", target_arch = "x86_64")
	)
))]
#[test]
fn apksim_boot_control_and_shutdown_share_one_instance() {
	let temp = tempfile::tempdir().unwrap();
	let root = temp.path();
	let path = apksim_boot_tools(root);

	let device = |args: &[&str]| {
		std::process::Command::new(env!("CARGO_BIN_EXE_leptoskit"))
			.current_dir(root)
			.env("HOME", root)
			.env("XDG_CONFIG_HOME", root.join("xdg"))
			.env("PATH", &path)
			.env_remove("ANDROID_HOME")
			.env_remove("ANDROID_SDK_ROOT")
			.env("LEPTOSKIT_ANDROID_RUNTIME", "emulator")
			.arg("device")
			.args(args)
			.arg("--local")
			.output()
			.unwrap()
	};

	let boot = device(&["boot", "--android-runtime", "apksim"]);
	assert!(boot.status.success(), "{boot:?}");
	let endpoint = std::fs::read_to_string(root.join("endpoint")).unwrap();
	let (serial, instance) = endpoint.trim().split_once(' ').unwrap();
	assert_ne!(serial, "emulator-5554");

	let tap = device(&["tap", "Tap & count", "--device", serial]);
	let video = device(&["record", "video.mp4", "--device", serial]);
	std::fs::write(
		root.join("gestures.json"),
		r#"[
			{"action":"inject_long_press","x":23,"y":64,"duration_ms":650},
			{"action":"inject_pan","start":{"x":50,"y":90},"end":{"x":10,"y":21},"duration_ms":400},
			{"action":"device_swipe","start":{"x":10,"y":52},"end":{"x":20,"y":81},"duration_ms":300},
			{"action":"inject_pinch","x":350,"y":220,"start_span":140,"end_span":280,"duration_ms":300},
			{"action":"device_key","key":"KEYCODE_ENTER"},
			{"action":"type_text","text":"Hello world"},
			{"action":"type_text","text":"Hello 世界"},
			{"action":"set_appearance","mode":"dark"},
			{"action":"rotate","orientation":"landscape"}
		]"#,
	)
	.unwrap();
	let gestures = device(&["run", "gestures.json", "--device", serial]);

	// A serial can be reused while a PID file survives.
	std::fs::write(root.join("endpoint"), format!("{serial} lk-reused\n")).unwrap();
	let stale = device(&["shutdown", serial]);
	std::fs::write(root.join("endpoint"), &endpoint).unwrap();
	let stopped = device(&["shutdown", serial]);

	assert!(stopped.status.success(), "{stopped:?}");
	assert!(!stale.status.success(), "{stale:?}");
	assert!(!root.join("endpoint").exists());
	assert!(tap.status.success(), "{tap:?}");
	assert!(gestures.status.success(), "{gestures:?}");

	let calls = std::fs::read_to_string(root.join("calls")).unwrap();

	for action in [
		"tap 540 63",
		"swipe 23 64 23 64 650",
		"swipe 50 90 10 21 400",
		"swipe 10 52 20 81 300",
		"pinch 350 220 70 140 300",
		"key ENTER",
		"text Hello world",
	] {
		assert!(
			calls.contains(&format!("input {instance} {action}")),
			"missing {action} in {calls}"
		);
	}
	assert!(
		calls.contains(&format!(
			r#"ctl {instance} input text "Hello \u4e16\u754c""#
		)),
		"missing escaped Unicode ctl input in {calls}"
	);
	assert!(
		calls.contains(&format!("ctl {instance} night yes")),
		"{calls}"
	);
	assert!(calls.contains(&format!("rotate {instance} 90")), "{calls}");
	assert!(!video.status.success());
	assert!(
		format!(
			"{}{}",
			String::from_utf8_lossy(&video.stdout),
			String::from_utf8_lossy(&video.stderr)
		)
		.contains("--android-runtime emulator"),
		"{video:?}"
	);
}

#[cfg(all(
	unix,
	any(
		all(target_os = "macos", target_arch = "aarch64"),
		all(target_os = "linux", target_arch = "x86_64")
	)
))]
fn apksim_boot_tools(root: &std::path::Path) -> String {
	std::fs::write(
		root.join("views.json"),
		include_str!("../../leptoskit_testing/src/control/apksim-views.json"),
	)
	.unwrap();
	assert!(
		std::process::Command::new("mkfifo")
			.arg(root.join("gate"))
			.status()
			.unwrap()
			.success()
	);

	with_fake(
		root,
		"adb",
		r#"
case "$*" in
	'devices -l')
		echo 'List of devices attached'
		echo 'emulator-5554 device model:Pixel device:emu transport_id:1'
		if [ -f endpoint ]; then
			read -r serial name < endpoint
			echo "$serial device model:droidsim device:droidsim transport_id:2"
		fi ;;
	*'shell getprop ro.droidsim.instance') cut -d' ' -f2 endpoint ;;
	*) echo "unexpected adb call: $*" >&2; exit 1 ;;
esac"#,
	);
	with_fake(
		root,
		"android",
		r#"
if [ "$ANDROID_CLI_APKSIM $*" = "1 --no-metrics --help" ]; then echo '  apksim  Run an APK'; exit 0; fi
[ "$ANDROID_CLI_APKSIM $1 $2 $3" = "1 --no-metrics apksim --" ] || exit 2
shift 3
echo "$*" >> calls
case "$1" in
	adbd)
		[ "$2 $4 $6" = "--port --instance --headless" ] || exit 3
		# Keep the shell alive until the owner terminates its process group.
		trap 'rm -f endpoint; exit 0' TERM
		echo "emulator-$(( $3 - 1 )) $5" > endpoint
		exec 3<>gate
		read -r hold <&3 ;;
	ctl)
		case "$3" in
			display) echo '{"width":1080,"height":2400}' ;;
			dump-views) cat views.json ;;
			input) exit 0 ;;
			night) exit 0 ;;
			*) exit 4 ;;
		esac ;;
	input|rotate) exit 0 ;;
	*) exit 5 ;;
esac"#,
	)
}

#[cfg(unix)]
#[test]
fn apksim_stops_before_adb_replaces_restarts_or_clears_an_app() {
	let temp = tempfile::tempdir().unwrap();
	let root = temp.path();
	with_fake(
		root,
		"adb",
		r#"
case "$*" in
	'devices -l') echo 'emulator-5554 device device:droidsim transport_id:1' ;;
	*'getprop ro.droidsim.instance') echo lk-test ;;
	*'install -r '*) echo install >> calls ;;
	*'am start '*'-S'*) echo restart >> calls ;;
	*'am start '*) echo open >> calls ;;
	*'pm clear '*com.example.app*) echo clear >> calls ;;
	*) echo "unexpected adb call: $*" >&2; exit 1 ;;
esac"#,
	);
	let path = with_fake(
		root,
		"android",
		r#"
[ "$ANDROID_CLI_APKSIM $1 $2 $3" = "1 --no-metrics apksim --" ] || exit 2
shift 3
case "$*" in
	'dumpsys --instance lk-test activity')
		echo inspect >> calls
		if grep -q '^open$' calls; then
			echo '    realActivity=com.example.app/.MainActivity'
		else
			echo '    realActivity=com.example.previous/.MainActivity'
		fi ;;
	'am --instance lk-test force-stop com.example.previous')
		echo switch >> calls
		exit "$STOP_RESULT" ;;
	'am --instance lk-test force-stop com.example.app')
		echo stop >> calls
		exit "$STOP_RESULT" ;;
	'dumpsys --instance lk-test window') echo 'mCurrentFocus=Window{1 com.example.app/.MainActivity}' ;;
	*) echo "unexpected android call: $*" >&2; exit 1 ;;
esac"#,
	);

	std::fs::write(root.join("app.apk"), "test").unwrap();
	std::fs::write(
		root.join("steps.json"),
		r#"[
			{"action":"install_app","path":"app.apk"},
			{"action":"start_app","identifier":"com.example.app/.MainActivity"},
			{"action":"start_app","identifier":"com.example.app/.MainActivity"},
			{"action":"start_app","identifier":"com.example.app/.MainActivity","arguments":["-S"]},
			{"action":"clear_app_data","identifier":"com.example.app"}
		]"#,
	)
	.unwrap();

	for result in ["0", "3", "2"] {
		std::fs::write(root.join("calls"), "").unwrap();
		let output = std::process::Command::new(env!("CARGO_BIN_EXE_leptoskit"))
			.current_dir(root)
			.env("HOME", root)
			.env("PATH", &path)
			.env_remove("ANDROID_HOME")
			.env_remove("ANDROID_SDK_ROOT")
			.env("STOP_RESULT", result)
			.args([
				"device",
				"run",
				"steps.json",
				"--device",
				"emulator-5554",
				"--local",
			])
			.output()
			.unwrap();
		let calls = std::fs::read_to_string(root.join("calls")).unwrap();

		if result == "2" {
			assert!(!output.status.success(), "{output:?}");
			assert_eq!(calls, "inspect\nswitch\n");
		} else {
			assert!(output.status.success(), "{output:?}");
			assert_eq!(
				calls,
				"inspect\nswitch\ninstall\ninspect\nswitch\nopen\ninspect\nopen\ninspect\nstop\nrestart\nstop\nclear\n"
			);
		}
	}
}

#[cfg(all(
	unix,
	any(
		all(target_os = "macos", target_arch = "aarch64"),
		all(target_os = "linux", target_arch = "x86_64")
	)
))]
#[test]
fn apksim_boot_failure_falls_back_to_android_emulator_in_auto_mode() {
	let temp = tempfile::tempdir().unwrap();
	let root = temp.path();

	assert!(
		std::process::Command::new("mkfifo")
			.arg(root.join("gate"))
			.status()
			.unwrap()
			.success()
	);

	with_fake(
		root,
		"adb",
		r#"
case "$*" in
	'devices -l')
		echo 'List of devices attached'
		if [ -f emu_booted ]; then
			echo 'emulator-5554 device model:Pixel device:emu transport_id:1'
		fi ;;
	*'get-state')
		if [ -f emu_booted ]; then echo device; else exit 1; fi ;;
	*'emu avd name') printf 'Pixel_Fallback\nOK\n' ;;
	*'getprop sys.boot_completed'*) echo 1 ;;
	*) echo "unexpected adb call: $*" >&2; exit 1 ;;
esac"#,
	);
	with_fake(
		root,
		"emulator",
		r#"
echo "$*" >> emu_calls
if [ "$1" = "-list-avds" ]; then
	echo Pixel_Fallback
	exit 0
fi
echo $$ > emu.pid
trap 'exit 0' TERM
touch emu_booted
exec 3<>gate
read -r hold <&3"#,
	);
	let path = with_fake(
		root,
		"android",
		r#"
if [ "$ANDROID_CLI_APKSIM $*" = "1 --no-metrics --help" ]; then echo '  apksim  Run an APK'; exit 0; fi
echo "broken apksim adbd" >&2
exit 2"#,
	);

	let boot = |extra: &[&str]| {
		std::process::Command::new(env!("CARGO_BIN_EXE_leptoskit"))
			.current_dir(root)
			.env("HOME", root)
			.env("XDG_CONFIG_HOME", root.join("xdg"))
			.env("PATH", &path)
			.env_remove("ANDROID_HOME")
			.env_remove("ANDROID_SDK_ROOT")
			.env_remove("LEPTOSKIT_ANDROID_RUNTIME")
			.args(["device", "boot", "--local"])
			.args(extra)
			.output()
			.unwrap()
	};

	let explicit = boot(&["--android-runtime", "apksim"]);
	assert!(!explicit.status.success(), "{explicit:?}");
	assert!(!root.join("emu_booted").exists());

	let fallback = boot(&[]);

	if let Ok(pid) = std::fs::read_to_string(root.join("emu.pid")) {
		let _ = std::process::Command::new("kill")
			.args(["-TERM", pid.trim()])
			.status();
	}

	assert!(fallback.status.success(), "{fallback:?}");
	let stderr = String::from_utf8_lossy(&fallback.stderr);
	assert!(
		stderr.contains("Using the Android Emulator because apksim failed to start"),
		"{stderr}"
	);
	assert!(root.join("emu_booted").exists());
	let emu_calls = std::fs::read_to_string(root.join("emu_calls")).unwrap();
	assert!(emu_calls.contains("-avd Pixel_Fallback"), "{emu_calls}");
	assert!(emu_calls.contains("-no-window"), "{emu_calls}");
}
