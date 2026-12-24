//! A compiled guest keeps what a screen remembers across the rebuilds the
//! native runtime runs, and releases it when the screen goes.

mod common;

use leptoskit_native::HeadlessBackend;
use leptoskit_native::NativeEvent;
use leptoskit_native::NativeKind;
use leptoskit_wasm::WasmHost;

#[test]
fn remembered_state_survives_a_rebuild_and_leaves_with_its_screen() {
	let Some(mut host) = open(320.0) else {
		return;
	};
	assert_eq!(texts(&host), ["Tap", "Remembered: 0", "Fresh: 0", "Leave"]);

	press(&mut host, 0);
	assert_eq!(
		texts(&host),
		["Tap", "Remembered: 1", "Fresh: 0", "Leave"],
		"the press rebuilt the screen: the remembered count kept its value, the fresh one reset"
	);

	press(&mut host, 0);
	assert_eq!(texts(&host), ["Tap", "Remembered: 2", "Fresh: 0", "Leave"]);

	press(&mut host, 3);
	assert_eq!(
		texts(&host),
		["Back", "Ask", "Asked 0, answered 0", "Built: 1", ""]
	);

	press(&mut host, 0);
	assert_eq!(
		texts(&host),
		["Tap", "Remembered: 0", "Fresh: 0", "Leave"],
		"leaving the screen released what it remembered"
	);
}

/// A press inside a `Show` updates that part alone, and one outside builds the
/// screen again with the part in it. Either way the part keeps its count, and
/// its request for focus reaches the button.
#[test]
fn a_part_that_updates_on_its_own_keeps_what_it_remembers() {
	let Some(mut host) = open(400.0) else {
		return;
	};
	let shown = |host: &WasmHost<HeadlessBackend>| {
		let surface = host.surface();
		let parts = surface.children(surface.root().expect("a root node"));
		let inside = surface.children(parts[1])[0];
		let props = surface.props(inside);

		(inside, props.text.clone(), props.focus_request)
	};
	let (button, text, focus) = shown(&host);
	assert_eq!((text.as_deref(), focus), (Some("Presses: 0"), None));

	for _ in 0..2 {
		host.dispatch(button, &NativeEvent::Press)
			.expect("the press reaches the guest");
	}

	let (_, text, focus) = shown(&host);
	assert_eq!(text.as_deref(), Some("Presses: 2"));
	assert!(focus.is_some(), "the button asked for focus");

	press(&mut host, 0);
	assert_eq!(texts(&host)[0], "Rebuilds: 1");
	assert_eq!(shown(&host).1.as_deref(), Some("Presses: 2"));
}

/// Nothing answers a plugin call here, so what a screen starts while it is
/// built has to run because the runtime runs it. The list's rows are in a box
/// of their own, so the last text is empty.
#[test]
fn work_a_screen_starts_runs_before_the_turn_ends() {
	let Some(mut host) = open(100.0) else {
		return;
	};
	assert_eq!(
		texts(&host),
		[
			"Add a row",
			"Effect: 2",
			"Task: 1",
			"Rows started: 2",
			"Pressed: 0",
			""
		]
	);

	// A list that changed builds each of its rows again.
	press(&mut host, 0);
	assert_eq!(
		texts(&host),
		[
			"Add a row",
			"Effect: 3",
			"Task: 1",
			"Rows started: 5",
			"Pressed: 1",
			""
		]
	);
}

/// A list builds its rows while the runtime changes the tree, so a row that
/// asked for a render then used to stop the application.
#[test]
fn a_row_can_ask_for_a_render_while_it_is_built() {
	let Some(mut host) = open(320.0) else {
		return;
	};
	press(&mut host, 3);

	for question in 1..=2 {
		press(&mut host, 1);
		let answered = format!("Asked {question}, answered {question}");
		let built = format!("Built: {}", question + 1);
		assert_eq!(texts(&host), ["Back", "Ask", &answered, &built, ""]);
	}
}

#[test]
fn a_screen_that_always_queues_more_work_gives_the_turn_back() {
	let Some(mut host) = open(200.0) else {
		return;
	};
	let opened = builds(&host);
	assert!(opened > 1, "its task ran: {opened}");

	press(&mut host, 0);
	assert!(builds(&host) > opened, "the next turn carries on");
}

/// How often the restless screen says it was built.
fn builds(host: &WasmHost<HeadlessBackend>) -> u32 {
	texts(host)[1]
		.strip_prefix("Builds: ")
		.and_then(|count| count.parse().ok())
		.expect("a build count")
}

/// Opens the app at a width, which picks its first screen.
fn open(width: f32) -> Option<WasmHost<HeadlessBackend>> {
	let wasm = common::load_guest_fixture(common::GuestFixture {
		env_var: "LEPTOSKIT_REBUILD_GUEST",
		package: "rebuild_guest_probe",
		release: false,
		features: &[],
		target_subdir: "",
	})?;
	let mut host = WasmHost::headless(&wasm).expect("the rebuild guest instantiates");
	host.start(width, 480.0).expect("the rebuild guest mounts");
	Some(host)
}

/// The text of each child of the root, in order.
fn texts(host: &WasmHost<HeadlessBackend>) -> Vec<String> {
	let surface = host.surface();
	let root = surface.root().expect("a root node");
	surface
		.children(root)
		.iter()
		.map(|child| surface.props(*child).text.clone().unwrap_or_default())
		.collect()
}

/// Presses the button at `index` among the root's children.
fn press(host: &mut WasmHost<HeadlessBackend>, index: usize) {
	let surface = host.surface();
	let root = surface.root().expect("a root node");
	let button = surface.children(root)[index];
	assert_eq!(surface.kind(button), NativeKind::Button);
	host.dispatch(button, &NativeEvent::Press)
		.expect("the press reaches the guest");
}
