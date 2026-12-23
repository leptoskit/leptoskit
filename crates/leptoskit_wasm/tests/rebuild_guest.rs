//! A compiled guest keeps what a screen remembers across the rebuilds the
//! native runtime runs, and releases it when the screen goes.

mod common;

use leptoskit_native::HeadlessBackend;
use leptoskit_native::NativeEvent;
use leptoskit_native::NativeKind;
use leptoskit_native::NativeSurface;
use leptoskit_wasm::WasmHost;
use leptoskit_yoga::NodeId;

#[test]
fn remembered_state_survives_a_rebuild_and_leaves_with_its_screen() {
	let Some(wasm) = common::load_guest_fixture(common::GuestFixture {
		env_var: "LEPTOSKIT_REBUILD_GUEST",
		package: "rebuild_guest_probe",
		release: false,
		features: &[],
		target_subdir: "",
	}) else {
		return;
	};
	let mut host = WasmHost::headless(&wasm).expect("the rebuild guest instantiates");
	host.start(320.0, 480.0).expect("the rebuild guest mounts");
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
	assert_eq!(texts(&host), ["Back", "Ask", "Asked 0, answered 0"]);

	press(&mut host, 0);
	assert_eq!(
		texts(&host),
		["Tap", "Remembered: 0", "Fresh: 0", "Leave"],
		"leaving the screen released what it remembered"
	);
}

/// A region builds its content while the runtime changes the tree. A page that
/// asks for its data there used to stop the application: the task ran at once
/// and read the tree again.
#[test]
fn a_region_can_start_a_task_while_it_is_built() {
	let Some(wasm) = common::load_guest_fixture(common::GuestFixture {
		env_var: "LEPTOSKIT_REBUILD_GUEST",
		package: "rebuild_guest_probe",
		release: false,
		features: &[],
		target_subdir: "",
	}) else {
		return;
	};
	let mut host = WasmHost::headless(&wasm).expect("the rebuild guest instantiates");
	host.start(320.0, 480.0).expect("the rebuild guest mounts");
	press(&mut host, 3);

	for turn in 1..=2 {
		press(&mut host, 1);
		assert_eq!(
			texts(&host),
			[
				"Back".to_owned(),
				"Ask".to_owned(),
				format!("Asked {turn}, answered {turn}")
			],
			"the task ran once the tree had changed, and what it wrote is shown"
		);
	}
}

/// Each list that changed used to be a commit of its own, and the host
/// assembled the whole page for every one until it refused to go on.
#[test]
fn one_press_that_changes_many_lists_is_one_commit() {
	let Some(wasm) = common::load_guest_fixture(common::GuestFixture {
		env_var: "LEPTOSKIT_REBUILD_GUEST",
		package: "rebuild_guest_probe",
		release: false,
		features: &[],
		target_subdir: "",
	}) else {
		return;
	};
	let mut host = WasmHost::headless(&wasm).expect("the rebuild guest instantiates");
	host.start(400.0, 480.0).expect("the rebuild guest mounts");
	assert_eq!(host.commits(), 1);

	press(&mut host, 0);
	assert_eq!(host.commits(), 2);
	let surface = host.surface();
	let root = surface.root().expect("a root node");

	for (list, &part) in surface.children(root)[1..].iter().enumerate() {
		let row = surface.children(surface.children(part)[1])[0];
		assert_eq!(
			surface.props(row).text.as_deref(),
			Some(format!("List {list} shows 1").as_str())
		);
	}
}

/// The text of each child of the root, in order. A region has its content's.
fn texts(host: &WasmHost<HeadlessBackend>) -> Vec<String> {
	fn text(surface: &NativeSurface<HeadlessBackend>, node: NodeId) -> String {
		surface.props(node).text.clone().unwrap_or_else(|| {
			surface
				.children(node)
				.iter()
				.map(|child| text(surface, *child))
				.collect()
		})
	}

	let surface = host.surface();
	let root = surface.root().expect("a root node");
	surface
		.children(root)
		.iter()
		.map(|child| text(surface, *child))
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
