use super::*;

#[test]
fn automatic_and_explicit_runtime_requirements() {
	let unexpected_probe = || panic!("runtime already decided");

	assert_eq!(
		choose(None, None, true, true, || true).unwrap(),
		Runtime::Apksim
	);
	assert_eq!(
		choose(Some(Runtime::Apksim), None, true, true, || true).unwrap(),
		Runtime::Apksim
	);
	assert_eq!(
		choose(Some(Runtime::Emulator), None, true, true, unexpected_probe).unwrap(),
		Runtime::Emulator
	);
	assert_eq!(
		choose(None, None, true, true, || false).unwrap(),
		Runtime::Emulator
	);
	assert!(
		choose(Some(Runtime::Apksim), None, true, true, || false)
			.unwrap_err()
			.to_string()
			.contains("android update")
	);
	for (need, supported, installed, reason) in [
		(Some(Requirement::Remote), true, true, "remote"),
		(Some(Requirement::Avd), true, true, "AVD"),
		(Some(Requirement::PlayServices), true, true, "Play services"),
		(Some(Requirement::Specialized), true, true, "Wear OS"),
		(Some(Requirement::Shell), true, true, "shell"),
		(None, false, true, "Apple Silicon"),
		(None, true, false, "PATH"),
	] {
		assert_eq!(
			choose(None, need, supported, installed, unexpected_probe).unwrap(),
			Runtime::Emulator
		);
		assert!(
			choose(
				Some(Runtime::Apksim),
				need,
				supported,
				installed,
				unexpected_probe
			)
			.unwrap_err()
			.to_string()
			.contains(reason)
		);
	}
	assert!("unknown".parse::<Runtime>().is_err());
}

#[test]
fn adbd_registers_the_preceding_even_port() {
	const TEST_PORT: u16 = 5560;
	let headless = launch(TEST_PORT, "lk-test", true);
	assert_eq!(
		headless.get_args().collect::<Vec<_>>(),
		[
			"--no-metrics",
			"apksim",
			"--",
			"adbd",
			"--port",
			"5561",
			"--instance",
			"lk-test",
			"--headless"
		]
	);
	assert!(
		headless
			.get_envs()
			.any(|(k, v)| k == "ANDROID_CLI_APKSIM" && v == Some("1".as_ref()))
	);
	assert!(
		!launch(*CONSOLE_PORTS.start(), "lk-test", false)
			.get_args()
			.any(|arg| arg == "--headless")
	);

	let listing = "emulator-5554 device device:emu transport_id:2\nemulator-5560 device model:droidsim device:droidsim transport_id:3";
	assert!(!registered(listing, "emulator-5554"));
	assert!(registered(listing, "emulator-5560"));
	assert!(!registered(
		"emulator-5560 offline device:droidsim",
		"emulator-5560"
	));

	assert!(!available(*CONSOLE_PORTS.start(), listing));
	assert!(!available(*CONSOLE_PORTS.start() + 1, ""));
	assert_eq!(
		super::super::inventory::parse_android(listing)[1].kind,
		super::super::inventory::DeviceKind::AndroidApksim
	);
}

#[test]
fn real_android_17_views_keep_text_and_tappable_bounds() {
	use super::super::snapshot::{SnapshotOptions, render_snapshot};

	let xml = views::hierarchy(include_str!("../apksim-views.json")).unwrap();
	let snapshot = render_snapshot(&xml, &SnapshotOptions::default()).unwrap();
	assert!(xml.contains("Tap &amp; count"));
	assert!(xml.contains("bounds=\"[0,0][1080,126]\""));
	assert_eq!(snapshot.refs.len(), 2);
	assert!(views::hierarchy("{}").is_err());
}

#[test]
fn package_list_ignores_engine_output() {
	let listing = r#"W [engine] warning
[{"packageName":"dev.example.probe","activities":[{"name":"dev.example.probe.Demo","main":true,"launcher":true,"exported":true}]}]"#;
	assert_eq!(
		launcher(listing, "dev.example.probe").unwrap(),
		"dev.example.probe/dev.example.probe.Demo"
	);
	assert!(launcher(listing, "dev.other").is_err());
}
