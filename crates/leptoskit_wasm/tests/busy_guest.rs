//! A compiled guest that does a lot in one turn keeps running: however many
//! parts of a screen one press changes, and however long a list it moves.

mod common;

use leptoskit_native::HeadlessBackend;
use leptoskit_native::NativeEvent;
use leptoskit_native::NativeKind;
use leptoskit_wasm::WasmHost;
use leptoskit_yoga::NodeId;

/// The width at which the guest opens a dashboard; the height is how many
/// widgets it has.
const DASHBOARD: f32 = 100.0;
/// The width at which the guest opens a list; the height is how many rows it
/// has.
const ROWS: f32 = 200.0;
/// The width at which the guest opens a list whose rows all follow one
/// selection, under a total of their counts; the height is how many rows it
/// has.
const TALLY: f32 = 300.0;
/// The width at which the guest opens one text; the height is how many
/// kilobytes long it is.
const ARTICLE: f32 = 400.0;

fn open(screen: f32, size: f32) -> Option<WasmHost<HeadlessBackend>> {
	let wasm = common::load_guest_fixture(common::GuestFixture {
		env_var: "LEPTOSKIT_BUSY_GUEST",
		package: "busy_guest_fixture",
		release: true,
		features: &[],
		target_subdir: "",
	})?;
	let mut host = WasmHost::headless(&wasm).expect("the busy guest instantiates");
	host.start(screen, size).expect("the busy guest mounts");
	host.take_mutations();
	Some(host)
}

fn children(host: &WasmHost<HeadlessBackend>, kind: NativeKind) -> Vec<NodeId> {
	let surface = host.surface();
	let root = surface.root().expect("a root");
	surface
		.children(root)
		.iter()
		.copied()
		.filter(|&child| surface.kind(child) == kind)
		.collect()
}

fn press(host: &mut WasmHost<HeadlessBackend>, button: usize) {
	let button = children(host, NativeKind::Button)[button];
	host.dispatch(button, &NativeEvent::Press)
		.expect("the app survives the press");
	host.take_mutations();
}

/// Every text under `node`, in order.
fn texts(host: &WasmHost<HeadlessBackend>, node: NodeId) -> Vec<String> {
	let surface = host.surface();
	let mut texts = Vec::new();
	let mut stack = vec![node];

	while let Some(node) = stack.pop() {
		texts.extend(surface.props(node).text.clone());
		stack.extend(surface.children(node).iter().rev());
	}

	texts
}

/// Each widget has a condition and four lists of six rows, and they all
/// follow one signal. Each used to be a commit, which rendered the whole
/// screen, so a press on 16 widgets passed the limit on host work and stopped
/// the app. More than 52 widgets passed a limit of 4,096 elements too.
#[test]
fn one_press_may_change_every_part_of_a_dashboard() {
	for widgets in [16_u8, 64] {
		let Some(mut host) = open(DASHBOARD, f32::from(widgets)) else {
			return;
		};

		for balance in 1..=2 {
			let before = host.commits();
			press(&mut host, 0);
			assert_eq!(host.commits() - before, 1, "{widgets} widgets");

			let cards = children(&host, NativeKind::View);
			assert_eq!(cards.len(), usize::from(widgets));

			for (widget, card) in cards.into_iter().enumerate() {
				let mut expected = Vec::new();

				if balance % 2 == 1 {
					expected.push(format!("Widget {widget} changed"));
				}

				for list in 0..4 {
					for row in 0..6 {
						expected.push(format!("{widget}.{list}.{row}"));
						expected.push(balance.to_string());
					}
				}

				assert_eq!(texts(&host, card), expected);
			}
		}
	}
}

/// Moving a row used to cost work for every row after it, so reversing a list
/// of about 1,200 rows passed the limit too, and none had more than 4,096.
#[test]
fn one_press_may_move_every_row_of_a_long_list() {
	let count = 6_000_u16;
	let Some(mut host) = open(ROWS, f32::from(count)) else {
		return;
	};
	let mut expected: Vec<u16> = (0..count).collect();
	let assert_rows = |host: &WasmHost<HeadlessBackend>, expected: &[u16]| {
		let list = children(host, NativeKind::View)[0];
		assert_eq!(
			texts(host, list),
			expected.iter().map(u16::to_string).collect::<Vec<_>>()
		);
	};
	assert_rows(&host, &expected);

	press(&mut host, 0);
	expected.reverse();
	assert_rows(&host, &expected);

	press(&mut host, 1);
	expected.remove(0);
	assert_rows(&host, &expected);

	press(&mut host, 2);
	expected.retain(|row| row % 2 == 0);
	assert_rows(&host, &expected);

	press(&mut host, 3);
	assert_rows(&host, &(0..count).collect::<Vec<_>>());
}

/// Every list that followed a signal used to look through all the others, and
/// through every node on the screen, to subscribe again, so four times the
/// widgets took a press fifteen times the work and passed the instruction
/// budget at a couple of hundred.
#[test]
fn a_press_costs_in_step_with_the_screen() {
	let work = |widgets: f32| {
		let mut host = open(DASHBOARD, widgets)?;
		press(&mut host, 0);
		Some(host.last_fuel_used())
	};
	let (Some(small), Some(large)) = (work(12.0), work(48.0)) else {
		return;
	};

	assert!(
		large < small * 5,
		"four times the widgets took {small} instructions to {large}"
	);
}

/// Thousands of readers of one signal, and one reader of thousands of
/// signals, are each subscribed without looking through the rest.
#[test]
fn every_row_may_follow_one_signal_and_one_total_every_row() {
	let count = 3_000_u16;
	let Some(mut host) = open(TALLY, f32::from(count)) else {
		return;
	};

	for selected in 1..=3_u16 {
		press(&mut host, 0);
		assert!(host.last_fuel_used() < 100_000_000);
		let root = host.surface().root().expect("a root");
		let shown = texts(&host, root);
		assert_eq!(shown[1], format!("{} in all", count + selected));

		for (row, text) in shown[2..].iter().enumerate() {
			if row == usize::from(selected) {
				assert_eq!(*text, format!("{row}, selected"));
			} else {
				assert_eq!(*text, row.to_string());
			}
		}
	}
}

/// One text used to be limited to 64 KiB, and all of them to 4 MiB.
#[test]
fn a_text_may_be_as_long_as_the_app_has_memory_for() {
	let Some(mut host) = open(ARTICLE, 48.0) else {
		return;
	};
	let mut length = 48 * 1024;

	for _ in 0..8 {
		press(&mut host, 0);
		length *= 2;
		let text = children(&host, NativeKind::Text)[0];
		assert_eq!(texts(&host, text)[0].len(), length);
	}

	assert_eq!(length, 12 * 1024 * 1024);
}
