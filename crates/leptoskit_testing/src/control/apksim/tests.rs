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

fn trail_maps_order_dump() -> &'static str {
	r##"{
		"display": {"width": 1080, "height": 2400},
		"windows": [{
			"focused": true,
			"hasWindowFocus": true,
			"root": {
				"class": "com.android.internal.policy.DecorView",
				"bounds": [0, 0, 1080, 2400],
				"shown": true, "visibility": "VISIBLE",
				"enabled": true, "clickable": false, "focused": false, "focusable": false,
				"children": [
					{
						"class": "dev.leptoskit.mobile.NativeScrollView",
						"bounds": [0, 0, 1080, 2274],
						"shown": true, "visibility": "VISIBLE",
						"enabled": true, "clickable": false, "focused": false, "focusable": true,
						"children": [
							{
								"class": "dev.leptoskit.mobile.NativeLabel",
								"bounds": [63, 63, 1017, 155],
								"shown": true, "visibility": "VISIBLE",
								"text": "Order a trail map",
								"enabled": true, "clickable": false, "focused": false, "focusable": false
							},
							{
								"class": "android.widget.EditText",
								"resourceId": "#0x1",
								"bounds": [63, 256, 1017, 383],
								"shown": true, "visibility": "VISIBLE",
								"text": "",
								"desc": "Full name",
								"enabled": true, "clickable": true, "focused": false, "focusable": true
							},
							{
								"class": "dev.leptoskit.mobile.NativeSlider",
								"bounds": [63, 1960, 1017, 2066],
								"shown": true, "visibility": "VISIBLE",
								"desc": "Donation",
								"progress": 35, "max": 100,
								"enabled": true, "clickable": false, "focused": false, "focusable": true
							},
							{
								"class": "dev.leptoskit.mobile.NativeTextArea",
								"resourceId": "#0x4",
								"bounds": [63, 2167, 1017, 2462],
								"shown": true, "visibility": "VISIBLE",
								"text": "",
								"desc": "Notes",
								"enabled": true, "clickable": true, "focused": false, "focusable": true
							},
							{
								"class": "dev.leptoskit.mobile.PressButton",
								"bounds": [63, 2290, 1017, 2380],
								"shown": true, "visibility": "VISIBLE",
								"text": "Hidden behind bar",
								"enabled": true, "clickable": true, "focused": false, "focusable": true
							},
							{
								"class": "dev.leptoskit.mobile.PressButton",
								"bounds": [63, 2503, 1017, 2610],
								"shown": true, "visibility": "VISIBLE",
								"text": "Place order",
								"enabled": true, "clickable": true, "focused": false, "focusable": true
							}
						]
					},
					{
						"class": "dev.leptoskit.mobile.PressFrame",
						"bounds": [359, 2273, 720, 2399],
						"shown": true, "visibility": "VISIBLE",
						"desc": "Order",
						"selected": true,
						"enabled": true, "clickable": true, "focused": false, "focusable": true
					}
				]
			}
		}]
	}"##
}

#[test]
fn droidsim_views_preserve_desc_custom_roles_and_scroll_clip() {
	use super::super::snapshot::{SnapshotOptions, render_snapshot_with_hints};

	let xml = views::hierarchy(trail_maps_order_dump()).unwrap();
	assert!(xml.starts_with(r#"<hierarchy width="1080" height="2400">"#));
	assert!(xml.contains(r#"content-desc="Full name""#));
	assert!(xml.contains(r#"range="0,100,35""#));
	assert!(xml.contains(r#"scrollable="true""#));
	// Notes is clipped to the scroll viewport (2274) so its tap center stays above the tab bar.
	assert!(xml.contains(r#"bounds="[63,2167][1017,2274]""#));
	// Hidden behind bar stays in XML for `source` while shifted off screen.
	assert!(xml.contains("Hidden behind bar"));

	let (snapshot, hints) = render_snapshot_with_hints(&xml, &SnapshotOptions::default()).unwrap();
	assert_eq!((snapshot.width, snapshot.height), (1080, 2400));
	assert!(snapshot.output.contains(r#"text "Order a trail map""#));
	assert!(snapshot.output.contains(r#"textfield "Full name""#));
	assert!(snapshot.output.contains(r#"slider "Donation" value="35%""#));
	assert!(snapshot.output.contains(r#"textfield "Notes""#));
	assert!(snapshot.output.contains(r#"button "Order" selected"#));
	assert!(
		snapshot
			.output
			.contains(r#"scroll down to reach: "Hidden behind bar", "Place order""#)
	);

	let notes = snapshot
		.refs
		.values()
		.find(|entry| entry.label.as_deref() == Some("Notes"))
		.expect("Notes ref");
	assert_eq!(notes.bounds.y2, 2274);
	assert!(notes.bounds.center().1 < 2273);
	assert!(hints.empty_inputs.contains(&notes.bounds));
	assert!(
		!snapshot
			.refs
			.values()
			.any(|entry| entry.label.as_deref() == Some("Hidden behind bar"))
	);
}

#[test]
fn droidsim_focused_popup_omits_background_and_marks_list_items_clickable() {
	use super::super::snapshot::{SnapshotOptions, render_snapshot_with_hints};

	// When a focused Spinner PopupWindow is open, background windows are omitted
	// and DropDownListView items become distinct actionable options.
	let popup = r#"{
		"display": {"width": 1080, "height": 2400},
		"windows": [
			{
				"focused": false, "hasWindowFocus": false,
				"root": {
					"class": "com.android.internal.policy.DecorView",
					"bounds": [0, 0, 1080, 2400],
					"shown": true, "visibility": "VISIBLE",
					"enabled": true, "clickable": false, "focused": false, "focusable": false,
					"children": [{
						"class": "android.widget.CheckedTextView",
						"bounds": [63, 938, 1017, 1064],
						"shown": true, "visibility": "VISIBLE",
						"text": "Background duplicate",
						"enabled": true, "clickable": false, "focused": false, "focusable": false
					}]
				}
			},
			{
				"focused": true, "hasWindowFocus": true,
				"root": {
					"class": "android.widget.PopupWindow$PopupDecorView",
					"bounds": [63, 938, 1017, 1316],
					"shown": true, "visibility": "VISIBLE",
					"enabled": true, "clickable": false, "focused": false, "focusable": false,
					"children": [{
						"class": "android.widget.DropDownListView",
						"bounds": [63, 938, 1017, 1316],
						"shown": true, "visibility": "VISIBLE",
						"enabled": true, "clickable": true, "focused": true, "focusable": true,
						"children": [
							{"class": "android.widget.CheckedTextView", "bounds": [63, 938, 1017, 1064], "shown": true, "visibility": "VISIBLE", "text": "Small (A5)", "enabled": true, "clickable": false, "focused": false, "focusable": false},
							{"class": "android.widget.CheckedTextView", "bounds": [63, 1064, 1017, 1190], "shown": true, "visibility": "VISIBLE", "text": "Medium (A3)", "enabled": true, "clickable": false, "focused": false, "focusable": false},
							{"class": "android.widget.CheckedTextView", "bounds": [63, 1190, 1017, 1316], "shown": true, "visibility": "VISIBLE", "text": "Large (A1)", "enabled": true, "clickable": false, "focused": false, "focusable": false}
						]
					}]
				}
			}
		]
	}"#;

	let popup_xml = views::hierarchy(popup).unwrap();
	let (popup_snap, _) =
		render_snapshot_with_hints(&popup_xml, &SnapshotOptions::default()).unwrap();
	assert!(!popup_snap.output.contains("Background duplicate"));

	for option in ["Small (A5)", "Medium (A3)", "Large (A1)"] {
		assert!(
			popup_snap
				.refs
				.values()
				.any(|entry| entry.label.as_deref() == Some(option)),
			"missing ref for {option}: {}",
			popup_snap.output
		);
	}
}

#[test]
fn apksim_input_text_validates_control_characters_and_handles_empty() {
	assert!(input_text("lk-test", "", Duration::from_secs(1)).is_ok());
	assert!(input_text("lk-test", "bad\rline", Duration::from_secs(1)).is_err());
	assert!(input_text("lk-test", "bad\0nul", Duration::from_secs(1)).is_err());
	let message = no_running_app_error().to_string();
	assert!(message.contains("no app is running on apksim"), "{message}");
	assert!(message.contains("lk device open"), "{message}");

	let tricky = "Crème brûlée & co: 100% $HOME 'a' \"b\" #1 (50%s) 🍮";
	let encoded = ascii_json_string(tricky);
	assert!(encoded.is_ascii(), "{encoded}");
	assert_eq!(serde_json::from_str::<String>(&encoded).unwrap(), tricky);
	assert!(encoded.contains(r"\u00e8") && encoded.contains(r"\ud83c\udf6e"));

	assert!(is_utf8_locale("en_US.UTF-8"));
	assert!(is_utf8_locale("C.utf8"));
	assert!(!is_utf8_locale("POSIX"));
	assert!(!is_utf8_locale("C"));
}
