//! A compiled guest whose screen keeps its state in a plain value: the
//! native runtime builds it once per event, however the handler asks, and
//! not at all for an event the handler says changed nothing.

mod common;

use leptoskit_native::HeadlessBackend;
use leptoskit_native::NativeEvent;
use leptoskit_native::NativeKind;
use leptoskit_wasm::WasmHost;

#[test]
fn a_plain_screen_builds_once_per_event_and_not_for_one_that_changed_nothing() {
	let Some(wasm) = common::load_guest_fixture(common::GuestFixture {
		env_var: "LEPTOSKIT_PLAIN_GUEST",
		package: "plain_guest_probe",
		release: false,
		features: &[],
		target_subdir: "",
	}) else {
		return;
	};
	let mut host = WasmHost::headless(&wasm).expect("the plain guest instantiates");
	host.start(320.0, 480.0).expect("the plain guest mounts");
	assert_eq!(count(&host), "Count: 0");

	let commits = press(&mut host, 0);
	assert_eq!(count(&host), "Count: 1");
	assert_eq!(
		commits, 1,
		"a press that changed a plain value builds the screen"
	);

	let commits = press(&mut host, 1);
	assert_eq!(
		count(&host),
		"Count: 3",
		"the build at the end of the turn shows both additions"
	);
	assert_eq!(commits, 1, "two renders inside one handler build once");

	let commits = press(&mut host, 2);
	assert_eq!(count(&host), "Count: 3");
	assert_eq!(commits, 0, "an event that changed nothing builds nothing");

	let commits = press(&mut host, 3);
	assert_eq!(
		count(&host),
		"Count: 13",
		"the task the handler spawned ran before its turn settled"
	);
	assert_eq!(
		commits, 1,
		"the spawned task's render joins the handler's turn"
	);
}

/// The count the screen shows, its last child.
fn count(host: &WasmHost<HeadlessBackend>) -> String {
	let surface = host.surface();
	let root = surface.root().expect("a root node");
	let label = *surface.children(root).last().expect("the count");
	surface.props(label).text.clone().unwrap_or_default()
}

/// Presses the button at `index` among the root's children, and returns how
/// many commits the press made.
fn press(host: &mut WasmHost<HeadlessBackend>, index: usize) -> u32 {
	let surface = host.surface();
	let root = surface.root().expect("a root node");
	let button = surface.children(root)[index];
	assert_eq!(surface.kind(button), NativeKind::Button);
	let before = host.commits();
	host.dispatch(button, &NativeEvent::Press)
		.expect("the press reaches the guest");
	host.commits() - before
}
