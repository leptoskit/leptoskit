use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicI32;
use std::sync::atomic::Ordering;

use super::Host;
use super::Tree;
use super::decode_event;
use super::invoke;
use super::plain_f32;
use crate::Element;
use crate::EventOutcome;
use crate::NativeEvent;
use crate::NativeEventSlot;
use crate::NativeKind;
use crate::SliderState;
use crate::reactive::Get;
use crate::reactive::Set;
use crate::wire::WireNode;

#[derive(Default)]
struct RecordedNode {
	kind: i32,
	wire: WireNode,
	wire_bytes: Vec<u8>,
	children: Vec<i64>,
}

#[derive(Default)]
struct RecordedHost {
	nodes: BTreeMap<i64, RecordedNode>,
	created: Vec<i64>,
	deleted: Vec<i64>,
	/// Every node whose properties were sent, in order.
	updated: Vec<i64>,
	commits: usize,
}

impl Host for RecordedHost {
	fn create(&mut self, id: i64, kind: i32) {
		assert!(!self.nodes.contains_key(&id));
		self.nodes.insert(
			id,
			RecordedNode {
				kind,
				..RecordedNode::default()
			},
		);
		self.created.push(id);
	}

	fn props(&mut self, id: i64, bytes: &[u8]) {
		self.updated.push(id);
		let node = self.nodes.get_mut(&id).unwrap();
		node.wire = WireNode::from_wire(bytes).unwrap();
		node.wire_bytes = bytes.to_vec();
	}

	fn insert(&mut self, parent: i64, child: i64, index: i32) {
		assert!(self.nodes.contains_key(&child));

		for node in self.nodes.values_mut() {
			node.children.retain(|&id| id != child);
		}

		self.nodes
			.get_mut(&parent)
			.unwrap()
			.children
			.insert(index as usize, child);
	}

	fn delete(&mut self, id: i64) {
		assert!(self.nodes.remove(&id).is_some());

		for node in self.nodes.values_mut() {
			node.children.retain(|&child| child != id);
		}

		self.deleted.push(id);
	}

	fn commit(&mut self) {
		let roots = self
			.nodes
			.keys()
			.filter(|id| !self.nodes.values().any(|node| node.children.contains(id)))
			.count();
		assert_eq!(roots, 1, "commits must contain exactly one connected tree");
		self.commits += 1;
	}
}

fn counter(count: &Arc<AtomicI32>) -> Element {
	let handler_count = Arc::clone(count);
	Element::view()
		.class("flex-col gap-4 p-6 dark:bg-slate-950")
		.child(Element::text(format!(
			"Count: {}",
			count.load(Ordering::Relaxed)
		)))
		.child(Element::button("Add one").on_press(move || {
			handler_count.fetch_add(1, Ordering::Relaxed);
		}))
}

#[cfg(feature = "rive")]
#[test]
fn rive_input_updates_reuse_only_the_asset_already_installed_on_the_same_node() {
	use leptoskit_rive::Asset;
	use leptoskit_rive::Input;
	use leptoskit_rive::Name;
	use leptoskit_rive::Playback;
	let mut bytes = vec![0; 1024 * 1024];
	bytes[..8].copy_from_slice(b"RIVE\x07\x00\x00\x00");
	let mut playback = Playback::new(Asset::new(&bytes).unwrap());
	let mut tree = Tree::default();
	let mut host = RecordedHost::default();
	tree.update(Element::rive(playback.clone()).aria_hidden(true), &mut host);
	let root = tree.root.unwrap();
	assert_eq!(host.nodes[&root].kind, 16);

	assert!(
		host.nodes[&root].wire.props.rive.is_some()
			&& host.nodes[&root].wire_bytes.len() > 1024 * 1024
	);
	playback
		.set_input(Name::new("amount").unwrap(), Input::Number(0.5), 0)
		.unwrap();
	tree.update(Element::rive(playback.clone()).aria_hidden(true), &mut host);
	let update = &host.nodes[&root];
	assert!(update.wire.props.rive.is_none());
	assert!(
		update
			.wire
			.rive_inputs
			.as_ref()
			.is_some_and(|inputs| inputs.contains_key(&Name::new("amount").unwrap()))
	);
	assert!(
		update.wire_bytes.len() < 8192,
		"an input update must not re-encode the asset"
	);
	// A different-kind node cannot inherit the previous node's scene.
	tree.update(
		Element::view().child(Element::rive(playback).aria_hidden(true)),
		&mut host,
	);

	let child = host.nodes[&tree.root.unwrap()].children[0];
	assert!(host.nodes[&child].wire.props.rive.is_some());
}

#[test]
fn shared_counter_preserves_wire_ids_after_its_handler_changes_state() {
	let count = Arc::new(AtomicI32::new(0));
	let mut tree = Tree::default();
	let mut host = RecordedHost::default();
	tree.update(counter(&count), &mut host);
	let root = tree.root.unwrap();
	let children = host.nodes[&root].children.clone();
	let button = children[1];
	let (event, handlers) = tree.handlers(button, NativeEvent::Press).unwrap();

	assert_eq!(invoke(&event, &handlers), EventOutcome::Handled);
	tree.update(counter(&count), &mut host);

	assert_eq!(
		host.nodes[&children[0]].wire.props.text.as_deref(),
		Some("Count: 1")
	);
	assert_eq!(host.nodes[&root].children, children);
	assert_eq!(host.nodes[&button].kind, 6);
	assert_eq!(host.created.len(), 3);
	assert_eq!(host.deleted, [] as [i64; 0]);
	assert_eq!(host.commits, 2);
	assert_eq!(
		host.nodes[&root].wire.class,
		"dark:bg-slate-950 flex-col gap-4 p-6"
	);
}

#[test]
fn refreshing_bindings_sends_only_the_labels_that_changed() {
	use crate::reactive::Get as _;
	use crate::reactive::RwSignal;
	use crate::reactive::Set as _;

	let owner = leptoskit_reactive::Owner::new();
	owner.set();
	let marked = RwSignal::new(false);
	let rows = |marked: RwSignal<bool>| {
		Element::view()
			.child(Element::text("fixed"))
			.child(Element::text_from(move || {
				if marked.get() {
					"Row !".to_owned()
				} else {
					"Row".to_owned()
				}
			}))
	};
	let mut tree = Tree::default();
	let mut host = RecordedHost::default();
	tree.update(rows(marked), &mut host);
	let root = tree.root.unwrap();

	let children = host.nodes[&root].children.clone();
	assert_eq!(host.commits, 1);

	host.updated.clear();

	marked.set(true);
	assert!(tree.settle(&mut host));
	assert_eq!(host.updated, vec![children[1]]);
	assert_eq!(host.commits, 2);
	assert_eq!(
		host.nodes[&children[1]].wire.props.text.as_deref(),
		Some("Row !")
	);
	assert_eq!(
		host.nodes[&children[0]].wire.props.text.as_deref(),
		Some("fixed")
	);

	// A refresh with nothing to send costs no commit, so a frame that changes
	// no bound value does not reach the host at all.
	assert!(!tree.settle(&mut host));
	assert_eq!(host.commits, 2);
	assert_eq!(host.created.len(), 3);
}

/// Enough labels bound to nothing that the screen's bindings follow their
/// signals.
fn followed() -> Vec<Element> {
	(0..super::READ_EVERY_BINDING_UP_TO)
		.map(|_| Element::text_from(|| FILLER.to_owned()))
		.collect()
}

const FILLER: &str = "·";

/// The texts the host shows, without [`followed`]'s.
fn shown(host: &RecordedHost) -> Vec<String> {
	texts(host)
		.into_iter()
		.filter(|text| text != FILLER)
		.collect()
}

#[test]
fn a_refresh_reads_only_the_bindings_whose_signals_changed() {
	use crate::reactive::RwSignal;

	let owner = leptoskit_reactive::Owner::new();
	owner.set();
	let first = RwSignal::new(0);
	let second = RwSignal::new(0);
	let reads = Arc::new([AtomicI32::new(0), AtomicI32::new(0)]);
	let label = |index: usize, signal: RwSignal<i32>| {
		let reads = Arc::clone(&reads);
		Element::text_from(move || {
			reads[index].fetch_add(1, Ordering::Relaxed);
			format!("{index}: {}", signal.get())
		})
	};
	let mut tree = Tree::default();
	let mut host = RecordedHost::default();

	tree.update(
		Element::view()
			.children([label(0, first), label(1, second)])
			.children(followed()),
		&mut host,
	);
	let count = |index: usize| reads[index].load(Ordering::Relaxed);
	let built = [count(0), count(1)];

	// The first refresh reads each binding once, which subscribes it.
	assert!(!tree.settle(&mut host));
	assert_eq!([count(0), count(1)], [built[0] + 1, built[1] + 1]);

	// A frame that changed nothing reads nothing.
	assert!(!tree.settle(&mut host));
	assert_eq!([count(0), count(1)], [built[0] + 1, built[1] + 1]);

	// Several writes before a frame read the label once.
	second.set(1);
	second.set(2);
	assert!(tree.settle(&mut host));
	assert_eq!([count(0), count(1)], [built[0] + 1, built[1] + 2]);
	assert!(texts(&host).iter().any(|text| text == "1: 2"));
	assert!(texts(&host).iter().any(|text| text == "0: 0"));
}

#[test]
fn a_label_built_again_follows_the_signal_it_reads_now() {
	use crate::reactive::RwSignal;

	let owner = leptoskit_reactive::Owner::new();
	owner.set();
	let first = RwSignal::new(0);
	let second = RwSignal::new(10);
	let screen = |signal: RwSignal<i32>| {
		Element::view()
			.child(Element::text_from(move || signal.get().to_string()))
			.children(followed())
	};
	let mut tree = Tree::default();
	let mut host = RecordedHost::default();
	tree.update(screen(first), &mut host);

	tree.settle(&mut host);

	// The same node, built again with a binding that reads another signal.
	tree.update(screen(second), &mut host);
	tree.settle(&mut host);
	assert_eq!(shown(&host), ["10"]);

	second.set(11);
	assert!(tree.settle(&mut host));
	assert_eq!(shown(&host), ["11"]);

	// The signal the old binding read no longer reaches the label.
	first.set(5);
	assert!(!tree.settle(&mut host));
	assert_eq!(shown(&host), ["11"]);
}

#[test]
fn a_screen_of_few_labels_reads_them_all_and_a_crowded_one_follows_signals() {
	use crate::reactive::RwSignal;

	let owner = leptoskit_reactive::Owner::new();
	owner.set();
	let count = RwSignal::new(0);
	let reads = Arc::new(AtomicI32::new(0));
	let screen = |crowded: bool| {
		let reads = Arc::clone(&reads);
		let label = Element::text_from(move || {
			reads.fetch_add(1, Ordering::Relaxed);
			format!("Count: {}", count.get())
		});
		let screen = Element::view().child(label);

		if crowded {
			screen.children(followed())
		} else {
			screen
		}
	};
	let reads_now = || reads.load(Ordering::Relaxed);
	let mut tree = Tree::default();
	let mut host = RecordedHost::default();

	// A few labels: each refresh reads them, and the label follows nothing.
	tree.update(screen(false), &mut host);
	tree.settle(&mut host);
	let before = reads_now();
	assert!(!tree.settle(&mut host));
	assert_eq!(reads_now(), before + 1);
	count.set(1);
	assert!(tree.settle(&mut host));
	assert_eq!(shown(&host), ["Count: 1"]);

	// Crowded: a refresh reads only what changed.
	tree.update(screen(true), &mut host);
	tree.settle(&mut host);
	let before = reads_now();
	assert!(!tree.settle(&mut host));
	assert_eq!(reads_now(), before);
	count.set(2);
	assert!(tree.settle(&mut host));
	assert_eq!(reads_now(), before + 1);

	assert_eq!(shown(&host), ["Count: 2"]);

	// Back to a few: reads them all again, and still shows each change.
	tree.update(screen(false), &mut host);
	tree.settle(&mut host);
	count.set(3);
	assert!(tree.settle(&mut host));
	assert_eq!(shown(&host), ["Count: 3"]);
}

#[test]
fn removing_and_replacing_subtrees_removes_stale_host_nodes() {
	let mut tree = Tree::default();
	let mut host = RecordedHost::default();
	tree.update(
		Element::view()
			.child(Element::view().child(Element::text("remove me")))
			.child(Element::button("keep me")),
		&mut host,
	);
	let root = tree.root.unwrap();
	let original = host.nodes[&root].children.clone();
	let removed_child = host.nodes[&original[0]].children[0];
	tree.update(
		Element::view()
			.child(Element::text("replacement"))
			.child(Element::button("keep me")),
		&mut host,
	);
	let children = &host.nodes[&root].children;

	assert_ne!(children[0], original[0]);
	assert_eq!(children[1], original[1]);
	assert_eq!(host.nodes.len(), 3);
	assert!(host.deleted.contains(&original[0]));
	assert!(host.deleted.contains(&removed_child));

	tree.update(Element::text("new root"), &mut host);
	assert_eq!(host.nodes.len(), 1);
	assert_eq!(
		host.nodes[&tree.root.unwrap()].wire.props.text.as_deref(),
		Some("new root")
	);
}

#[test]
fn handlers_bubble_after_unhandled_children_and_stop_after_consumption() {
	let calls = Arc::new(Mutex::new(Vec::new()));
	let handler = |label, outcome| {
		let calls = Arc::clone(&calls);
		move |_: &NativeEvent| {
			calls.lock().unwrap().push(label);
			outcome
		}
	};
	let mut tree = Tree::default();
	let mut host = RecordedHost::default();
	tree.update(
		Element::view()
			.on(
				NativeEventSlot::Press,
				handler("root", EventOutcome::Handled),
			)
			.child(
				Element::view()
					.on(
						NativeEventSlot::Press,
						handler("parent", EventOutcome::Handled),
					)
					.child(Element::text("child").on(
						NativeEventSlot::Press,
						handler("child", EventOutcome::Unhandled),
					)),
			),
		&mut host,
	);
	let parent = host.nodes[&tree.root.unwrap()].children[0];
	let child = host.nodes[&parent].children[0];
	let (event, handlers) = tree.handlers(child, NativeEvent::Press).unwrap();

	assert_eq!(invoke(&event, &handlers), EventOutcome::Handled);
	assert_eq!(*calls.lock().unwrap(), ["child", "parent"]);
}

#[test]
fn a_press_finds_the_link_around_it() {
	let mut tree = Tree::default();
	let mut host = RecordedHost::default();
	tree.update(
		Element::view().children([
			crate::components::Pressable("Example")
				.href("https://example.com/")
				.child(Element::text("Example")),
			crate::components::Pressable("Plain").child(Element::text("Plain")),
			Element::text("Outside"),
		]),
		&mut host,
	);
	let children = host.nodes[&tree.root.unwrap()].children.clone();
	let label = host.nodes[&children[0]].children[0];

	for inside in [children[0], label] {
		assert_eq!(
			tree.pressed_link(inside).as_deref(),
			Some("https://example.com/")
		);
	}

	// A pressable with no link, text outside any pressable, and a node
	// that is gone have nothing to follow.
	assert_eq!(tree.pressed_link(children[1]), None);
	assert_eq!(tree.pressed_link(children[2]), None);
	assert_eq!(tree.pressed_link(999), None);
	assert!(!tree.is_text_field(children[1]));
	assert!(!tree.modal_open());
}

#[test]
fn disabled_ancestor_rejects_events_and_missing_targets_are_unhandled() {
	let mut tree = Tree::default();
	let mut host = RecordedHost::default();
	tree.update(
		Element::view()
			.enabled(false)
			.child(Element::button("inactive").on_press(|| {
				panic!("a disabled descendant must not dispatch");
			})),
		&mut host,
	);
	let child = host.nodes[&tree.root.unwrap()].children[0];
	assert!(tree.handlers(child, NativeEvent::Press).is_none());
	assert!(tree.handlers(999, NativeEvent::Press).is_none());
}

#[test]
fn controlled_values_accept_only_valid_widget_proposals() {
	let mut tree = Tree::default();
	let mut host = RecordedHost::default();
	tree.update(
		Element::view()
			.child(Element::new(NativeKind::Switch))
			.child(
				Element::new(NativeKind::Slider)
					.slider(SliderState::new(0.0, 10.0, 0.0, Some(2.0)).unwrap()),
			)
			.child(Element::text("label")),
		&mut host,
	);
	let nodes = &host.nodes[&tree.root.unwrap()].children;
	assert!(
		tree.handlers(nodes[0], NativeEvent::Toggle { checked: true })
			.is_some()
	);
	assert!(
		tree.handlers(nodes[2], NativeEvent::Toggle { checked: true })
			.is_none()
	);
	assert!(
		tree.handlers(nodes[0], NativeEvent::ValueChange { value: 4.0 })
			.is_none()
	);
	let (normalized, _) = tree
		.handlers(nodes[1], NativeEvent::ValueChange { value: 5.0 })
		.unwrap();

	assert_eq!(normalized, NativeEvent::ValueChange { value: 6.0 });
}

#[test]
fn event_payloads_decode_unicode_controls_and_reject_malformed_values() {
	assert_eq!(decode_event(0, b""), Some(NativeEvent::Press));
	assert_eq!(
		decode_event(1, br#"{"value":"a\u0000\u2713"}"#),
		Some(NativeEvent::Change {
			value: "a\0✓".into()
		})
	);
	assert_eq!(
		decode_event(2, br#"{"value":"done"}"#),
		Some(NativeEvent::Submit {
			value: "done".into()
		})
	);
	assert_eq!(decode_event(3, b""), Some(NativeEvent::Focus));
	assert_eq!(decode_event(4, b""), Some(NativeEvent::Blur));
	assert_eq!(
		decode_event(5, br#"{"x":1.5,"y":-2.0}"#),
		Some(NativeEvent::Scroll {
			offset_x: 1.5,
			offset_y: -2.0
		})
	);
	assert_eq!(
		decode_event(6, br#"{"checked":false}"#),
		Some(NativeEvent::Toggle { checked: false })
	);
	assert_eq!(
		decode_event(7, br#"{"value":3.5}"#),
		Some(NativeEvent::ValueChange { value: 3.5 })
	);

	for (kind, payload) in [
		(1, b"{}".as_slice()),
		(6, br#"{"checked":"false"}"#),
		(7, br#"{"value":1e999}"#),
		(10, b""),
		(10, br#"{"phase":"Down","kind":"Mouse","x":1e999,"y":0,"local_x":0,"local_y":0,"pointer_id":1,"button":0,"pressure":0}"#),
		(11, br#"{"entered":"yes"}"#),
		(12, br#"{"delta_x":1e999,"delta_y":0,"ctrl":false,"alt":false,"shift":false,"meta":false}"#),
		(13, br#"{"x":0}"#),
		(14, br#"{"x":0,"y":0,"width":1e999,"height":10}"#),
		(15, br#"{"recognizer_id":0}"#),
		(16, b""),
	] {
		assert!(decode_event(kind, payload).is_none(), "kind={kind}");
	}

	assert_eq!(decode_event(9, b""), Some(NativeEvent::Dismiss));
	// The host says whether its shortcuts use ⌘.
	for (command, primary) in [("", true), (r#""command":true,"#, false)] {
		let payload =
			format!(r#"{{{command}"key":"k","ctrl":true,"alt":false,"shift":false,"meta":false}}"#);
		let Some(NativeEvent::Key(press)) = decode_event(8, payload.as_bytes()) else {
			panic!("{payload} is a key");
		};
		assert_eq!(press, crate::KeyPress::new("k").ctrl());

		if !cfg!(target_vendor = "apple") {
			assert_eq!(press.is_primary(), primary);
		}
	}
	assert_eq!(
		decode_event(
			10,
			br#"{"phase":"Down","x":10.5,"y":20.0,"local_x":5.0,"local_y":6.0,"pointer_id":2,"kind":"Touch","button":0,"pressure":0.75}"#,
		),
		Some(NativeEvent::Pointer(crate::PointerEvent {
			phase: crate::PointerPhase::Down,
			x: 10.5,
			y: 20.0,
			local_x: 5.0,
			local_y: 6.0,
			pointer_id: 2,
			kind: crate::PointerKind::Touch,
			button: 0,
			pressure: 0.75,
		}))
	);
	assert_eq!(
		decode_event(11, br#"{"entered":true}"#),
		Some(NativeEvent::Hover { entered: true })
	);
	assert_eq!(
		decode_event(
			12,
			br#"{"delta_x":-4.0,"delta_y":12.5,"ctrl":true,"alt":false,"shift":false,"meta":false}"#,
		),
		Some(NativeEvent::Wheel(crate::WheelEvent {
			delta_x: -4.0,
			delta_y: 12.5,
			ctrl: true,
			alt: false,
			shift: false,
			meta: false,
		}))
	);
	assert_eq!(
		decode_event(13, br#"{"x":14.0,"y":28.5}"#),
		Some(NativeEvent::ContextMenu { x: 14.0, y: 28.5 })
	);
	assert_eq!(
		decode_event(14, br#"{"x":1.0,"y":2.0,"width":100.0,"height":50.0}"#),
		Some(NativeEvent::Layout(crate::LayoutRect {
			x: 1.0,
			y: 2.0,
			width: 100.0,
			height: 50.0,
		}))
	);
	assert_eq!(
		decode_event(
			15,
			br#"{"recognizer_id":3,"event":{"state":"Began","x":1.0,"y":2.0,"translation_x":3.0,"translation_y":4.0,"velocity_x":5.0,"velocity_y":6.0,"scale":1.0,"rotation":0.0,"pointers":1,"pointer":7,"kind":"Mouse"}}"#,
		),
		Some(NativeEvent::Gesture(crate::GestureCallbackEvent {
			recognizer_id: 3,
			event: crate::GestureEvent {
				state: crate::GestureState::Began,
				x: 1.0,
				y: 2.0,
				translation_x: 3.0,
				translation_y: 4.0,
				velocity_x: 5.0,
				velocity_y: 6.0,
				scale: 1.0,
				rotation: 0.0,
				pointers: 1,
				pointer: 7,
				kind: crate::PointerKind::Mouse,
			},
		}))
	);
}

#[test]
fn scroll_payloads_read_the_same_with_or_without_the_json_parser() {
	let scroll = |offset_x, offset_y| Some(NativeEvent::Scroll { offset_x, offset_y });

	// The shape hosts send, read without the JSON parser.
	assert_eq!(decode_event(5, br#"{"x":0,"y":25}"#), scroll(0.0, 25.0));
	assert_eq!(
		decode_event(5, br#"{"x":-0.1,"y":104729.5}"#),
		scroll(-0.1, 104_729.5)
	);
	assert_eq!(decode_event(5, br#"{"x":1e3,"y":2}"#), scroll(1000.0, 2.0));

	// Any other JSON shape still reads.
	assert_eq!(decode_event(5, br#"{"y":1,"x":2}"#), scroll(2.0, 1.0));
	assert_eq!(decode_event(5, br#"{ "x": 3, "y": 4 }"#), scroll(3.0, 4.0));

	// Offsets that are not finite numbers are dropped either way.
	for payload in [
		br#"{"x":inf,"y":0}"#.as_slice(),
		br#"{"x":NaN,"y":0}"#,
		br#"{"x":0,"y":1e999}"#,
		br#"{"x":,"y":0}"#,
		br#"{"x":0}"#,
	] {
		assert_eq!(decode_event(5, payload), None);
	}
}

#[test]
fn plain_offsets_read_as_the_full_parser_reads_them() {
	// Offsets as hosts write them: every step of a fine scroll, and the
	// shortest text of values spread across the range.
	let mut texts: Vec<String> = (0..20_000)
		.map(|step| format!("{}", step as f32 * 0.1))
		.collect();
	texts.extend((0..2_000).map(|step| format!("{}", -(step as f32) * 37.37)));
	texts.extend(
		[
			"1234.5678",
			"16777216",
			"16777217",
			"0.0000000001",
			"-0",
			"007",
		]
		.map(String::from),
	);

	for text in &texts {
		let full = text.parse::<f32>().unwrap();

		if let Some(plain) = plain_f32(text.as_bytes()) {
			assert_eq!(plain.to_bits(), full.to_bits(), "{text}");
		}
	}

	assert_eq!(plain_f32(b"25"), Some(25.0));
	assert_eq!(plain_f32(b"-104729.5"), Some(-104_729.5));
	// Past the fast path, the full parser reads it.
	assert_eq!(plain_f32(b"16777217"), None);
	assert_eq!(plain_f32(b"1e3"), None);
	assert_eq!(plain_f32(b"0.00000000001"), None);

	// Not plain numbers.
	for text in ["", "-", "1.", ".5", "1.2.3", "+1", "1 "] {
		assert_eq!(plain_f32(text.as_bytes()), None, "{text}");
	}
}

#[test]
fn invalid_control_trees_fail_before_host_mutation() {
	let mut tree = Tree::default();
	let mut host = RecordedHost::default();
	let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
		tree.update(
			Element::button("outer").child(Element::button("inner")),
			&mut host,
		);
	}));

	assert!(failed.is_err());
	assert!(host.nodes.is_empty());
	assert_eq!(host.commits, 0);
}

#[test]
fn unsupported_custom_widgets_are_rejected_instead_of_becoming_containers() {
	let mut tree = Tree::default();
	let mut host = RecordedHost::default();
	tree.update(Element::text("previous screen"), &mut host);
	let root = tree.root;
	let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
		tree.update(Element::new(NativeKind::Custom("special")), &mut host);
	}));

	assert!(failed.is_err());
	assert_eq!(tree.root, root);
	assert_eq!(host.nodes.len(), 1);
	assert_eq!(
		host.nodes[&root.unwrap()].wire.props.text.as_deref(),
		Some("previous screen")
	);
	assert_eq!(host.commits, 1);
}

#[cfg(feature = "devtools")]
#[test]
fn the_wire_names_where_each_node_was_built() {
	let mut tree = Tree::default();
	let mut host = RecordedHost::default();
	let line = line!() + 1;
	tree.update(Element::view().child(Element::text("hello")), &mut host);
	let root = tree.root.unwrap();
	let source = host.nodes[&root].wire.source.as_deref().unwrap();
	assert!(
		source.starts_with(&format!("{}:{line}:", file!())),
		"{source}"
	);
	let text = host.nodes[&root].children[0];

	assert!(host.nodes[&text].wire.source.is_some());
}

#[cfg(feature = "devtools")]
#[test]
fn a_node_built_somewhere_else_is_sent_again() {
	let first = || Element::view().child(Element::text("same"));
	let second = || Element::view().child(Element::text("same"));
	let mut tree = Tree::default();
	let mut host = RecordedHost::default();
	tree.update(first(), &mut host);
	host.updated.clear();
	tree.update(first(), &mut host);
	assert!(host.updated.is_empty(), "the same source sends nothing");

	tree.update(second(), &mut host);
	assert_eq!(
		host.updated.len(),
		2,
		"both nodes now come from other lines"
	);
}

#[test]
fn a_rerender_sends_properties_only_for_the_nodes_that_changed() {
	let list = |marked: usize| {
		Element::new(NativeKind::View).children((0..4).map(|row| {
			let suffix = if row == marked { " !" } else { "" };
			Element::text(format!("Row {row}{suffix}"))
		}))
	};
	let mut tree = Tree::default();
	let mut host = RecordedHost::default();
	tree.update(list(usize::MAX), &mut host);
	assert_eq!(host.updated.len(), 5, "the first render sends every node");

	host.updated.clear();
	tree.update(list(2), &mut host);
	let changed = host
		.nodes
		.iter()
		.find(|(_, node)| node.wire.props.text.as_deref() == Some("Row 2 !"))
		.map(|(id, _)| *id);
	assert_eq!(
		host.updated,
		vec![changed.unwrap()],
		"only the edited row is sent again"
	);

	host.updated.clear();
	tree.update(list(2), &mut host);
	assert!(host.updated.is_empty(), "an identical render sends nothing");
}

/// The id of the node showing `text`.
fn showing(host: &RecordedHost, text: &str) -> i64 {
	host.nodes
		.iter()
		.find(|(_, node)| node.wire.props.text.as_deref() == Some(text))
		.map_or_else(|| panic!("no node shows {text:?}"), |(id, _)| *id)
}

#[test]
fn keyed_rows_keep_their_nodes_when_they_move() {
	let list = |rows: &[u32]| {
		Element::view().children(
			rows.iter()
				.map(|&row| Element::text(format!("Row {row}")).key(row)),
		)
	};
	let mut tree = Tree::default();
	let mut host = RecordedHost::default();
	tree.update(list(&[1, 2, 3]), &mut host);
	let ids: Vec<i64> = (1..=3)
		.map(|row| showing(&host, &format!("Row {row}")))
		.collect();
	host.created.clear();
	host.updated.clear();

	// A row arrives at the top: the others keep their nodes and send nothing.
	tree.update(list(&[0, 1, 2, 3]), &mut host);
	assert_eq!(host.created.len(), 1, "only the new row is created");
	assert_eq!(
		host.updated,
		vec![host.created[0]],
		"only the new row is sent"
	);
	assert_eq!(host.deleted, Vec::<i64>::new());
	let root = tree.root.unwrap();
	assert_eq!(host.nodes[&root].children[1..], ids[..]);

	// Reversed rows are each the same node, in the new order.
	host.created.clear();
	host.updated.clear();
	tree.update(list(&[3, 2, 1, 0]), &mut host);
	assert_eq!(host.created, Vec::<i64>::new());
	assert_eq!(host.updated, Vec::<i64>::new());
	assert_eq!(
		host.nodes[&root].children[..3],
		[ids[2], ids[1], ids[0]],
		"each row moved with its node"
	);
}

#[test]
fn a_recycling_parent_hands_the_rows_that_left_to_the_rows_that_arrived() {
	let window = |first: u32| {
		Element::view()
			.recycle_children()
			.children((first..first + 3).map(|row| {
				Element::view()
					.key(row)
					.child(Element::text(format!("Row {row}")))
			}))
	};
	let mut tree = Tree::default();
	let mut host = RecordedHost::default();
	tree.update(window(0), &mut host);
	let root = tree.root.unwrap();
	let mut before = host.nodes[&root].children.clone();
	let kept = showing(&host, "Row 1");
	host.created.clear();

	// Scrolled by one: rows 1 and 2 stay, row 3 takes over row 0's nodes.
	tree.update(window(1), &mut host);
	assert_eq!(host.created, Vec::<i64>::new(), "no node is created");
	assert_eq!(host.deleted, Vec::<i64>::new(), "no node is deleted");
	assert_eq!(
		showing(&host, "Row 1"),
		kept,
		"a row that stayed is untouched"
	);
	assert_eq!(texts(&host).len(), 3);

	// A jump replaces every row on the same nodes.
	tree.update(window(500), &mut host);
	let mut after = host.nodes[&root].children.clone();
	before.sort_unstable();
	after.sort_unstable();
	assert_eq!(after, before);
	assert_eq!(host.created, Vec::<i64>::new());
	assert_eq!(host.deleted, Vec::<i64>::new());
}

/// Where a render's time goes, natively; the interpreter runs the same code
/// many times slower but in the same proportions. Run with
/// `cargo test -p leptoskit_native --features guest --release -- --ignored
/// --nocapture render_phases`.
#[test]
#[ignore = "a timing probe, not a check"]
fn render_phases() {
	use std::time::Instant;
	let cards = |marked: bool| {
		Element::new(NativeKind::View).children((0..1000_u32).map(|number| {
			let title = if marked && number.is_multiple_of(10) {
				format!("Card {number} !")
			} else {
				format!("Card {number}")
			};

			Element::new(NativeKind::View).class("px-4 py-2").children([
				Element::text(title),
				Element::text(format!("Subtitle {number}")).class("text-sm"),
			])
		}))
	};
	let time = |label: &str, run: &mut dyn FnMut()| {
		let start = Instant::now();

		for _ in 0..20 {
			run();
		}

		println!(
			"{label:>28}: {:>8.3} ms",
			start.elapsed().as_secs_f64() * 1000.0 / 20.0
		);
	};
	struct NullHost;
	impl Host for NullHost {
		fn create(&mut self, _: i64, _: i32) {}

		fn props(&mut self, _: i64, _: &[u8]) {}

		fn insert(&mut self, _: i64, _: i64, _: i32) {}

		fn delete(&mut self, _: i64) {}

		fn commit(&mut self) {}
	}
	time("build 1,000 cards", &mut || drop(cards(false)));
	let tree = cards(false);
	time("validate", &mut || tree.validate().unwrap());
	time("create (empty tree)", &mut || {
		Tree::default().update(cards(false), &mut NullHost);
	});
	let mut warm = Tree::default();
	warm.update(cards(false), &mut NullHost);
	time("update every tenth", &mut || {
		warm.update(cards(false), &mut NullHost);
		warm.update(cards(true), &mut NullHost);
	});
	time("identical render", &mut || {
		warm.update(cards(true), &mut NullHost);
	});

	let owner = leptoskit_reactive::Owner::new();
	owner.set();
	let open = crate::reactive::RwSignal::new(true);
	let mut screen = Tree::default();
	screen.update(
		Element::view().children([
			cards(false),
			crate::reactive::Show(move || open.get(), || Element::text("open")),
		]),
		&mut NullHost,
	);
	time("toggle a Show by 1,000 cards", &mut || {
		open.set(!open.get());
		screen.settle(&mut NullHost);
	});
}

#[test]
#[ignore = "a size probe, not a check"]
fn wire_size() {
	struct Capture(Vec<usize>, Vec<u8>);
	impl Host for Capture {
		fn create(&mut self, _: i64, _: i32) {}

		fn props(&mut self, _: i64, bytes: &[u8]) {
			self.0.push(bytes.len());
			self.1 = bytes.to_vec();
		}

		fn insert(&mut self, _: i64, _: i64, _: i32) {}

		fn delete(&mut self, _: i64) {}

		fn commit(&mut self) {}
	}
	let mut host = Capture(Vec::new(), Vec::new());
	Tree::default().update(
		Element::new(NativeKind::View)
			.class("px-4 py-2")
			.children([Element::text("Card 1").class("text-sm")]),
		&mut host,
	);
	println!(
		"bytes per node: {:?}\n{}",
		host.0,
		String::from_utf8_lossy(&host.1)
	);
}

/// The host hears about nodes in build order, parents before children, and
/// the same renders always produce the same calls, whatever order the tree's
/// map keeps them in.
#[test]
fn mutations_follow_the_build_order() {
	#[derive(Default)]
	struct Log(Vec<String>);
	impl Host for Log {
		fn create(&mut self, id: i64, kind: i32) {
			self.0.push(format!("create {id} {kind}"));
		}

		fn props(&mut self, id: i64, _: &[u8]) {
			self.0.push(format!("props {id}"));
		}

		fn insert(&mut self, parent: i64, child: i64, index: i32) {
			self.0.push(format!("insert {parent} {child} {index}"));
		}

		fn delete(&mut self, id: i64) {
			self.0.push(format!("delete {id}"));
		}

		fn commit(&mut self) {
			self.0.push("commit".into());
		}
	}
	let screen = |rows: u32| {
		Element::new(NativeKind::View).children((0..rows).map(|row| {
			Element::new(NativeKind::View)
				.child(Element::text(format!("row {row}")))
				.child(Element::text("label"))
		}))
	};
	let run = || {
		let mut tree = Tree::default();
		let mut log = Log::default();
		tree.update(screen(40), &mut log);
		tree.update(screen(25), &mut log);
		tree.update(screen(60), &mut log);
		log.0
	};
	let log = run();

	assert_eq!(log, run());
	let created: Vec<i64> = log
		.iter()
		.take_while(|line| *line != "commit")
		.filter_map(|line| line.strip_prefix("create "))
		.map(|rest| rest.split(' ').next().unwrap().parse().unwrap())
		.collect();
	assert_eq!(created.len(), 1 + 40 * 3);
	assert!(
		created.windows(2).all(|pair| pair[0] < pair[1]),
		"a fresh tree creates parents before children: {created:?}"
	);
	let deleted: Vec<&String> = log
		.iter()
		.filter(|line| line.starts_with("delete "))
		.collect();
	assert_eq!(
		deleted.len(),
		15 * 3,
		"shrinking deletes each removed row and its labels"
	);
}

fn texts(host: &RecordedHost) -> Vec<String> {
	host.nodes
		.values()
		.filter_map(|node| node.wire.props.text.as_deref())
		.map(str::to_owned)
		.collect()
}

#[test]
fn a_binding_settles_without_recreating_its_siblings() {
	let owner = leptoskit_reactive::Owner::new();
	owner.set();
	let count = crate::reactive::RwSignal::new(0);
	let mut tree = Tree::default();
	let mut host = RecordedHost::default();
	tree.update(
		Element::view().children([
			Element::text_from(move || format!("Count: {}", count.get())),
			Element::text("static"),
		]),
		&mut host,
	);
	let static_id = *host
		.nodes
		.iter()
		.find(|(_, node)| node.wire.props.text.as_deref() == Some("static"))
		.map(|(id, _)| id)
		.unwrap();
	host.created.clear();

	host.updated.clear();
	host.deleted.clear();
	count.set(1);
	tree.settle(&mut host);

	assert_eq!(host.created, Vec::<i64>::new());
	assert_eq!(host.deleted, Vec::<i64>::new());
	assert!(!host.updated.contains(&static_id));
	assert!(texts(&host).iter().any(|text| text == "Count: 1"));
}

#[test]
fn a_list_region_replaces_its_rows_and_leaves_the_rest_of_the_screen() {
	let owner = leptoskit_reactive::Owner::new();
	owner.set();
	let items = crate::reactive::RwSignal::new(vec!["a".to_owned(), "b".to_owned()]);
	let mut tree = Tree::default();
	let mut host = RecordedHost::default();
	tree.update(
		Element::view().children([
			Element::text("static"),
			crate::reactive::For(move || items.get(), Clone::clone, Element::text),
		]),
		&mut host,
	);
	let static_id = *host
		.nodes
		.iter()
		.find(|(_, node)| node.wire.props.text.as_deref() == Some("static"))
		.map(|(id, _)| id)
		.unwrap();
	host.created.clear();

	host.updated.clear();
	host.deleted.clear();
	items.set(vec!["a".to_owned(), "c".to_owned()]);
	tree.settle(&mut host);

	assert!(!host.created.contains(&static_id));
	assert!(!host.deleted.contains(&static_id));
	assert!(!host.updated.contains(&static_id));
	let rendered = texts(&host);
	assert!(rendered.iter().any(|text| text == "a"));
	assert!(rendered.iter().any(|text| text == "c"));
	assert!(!rendered.iter().any(|text| text == "b"));
}

#[test]
fn show_drops_its_child_without_touching_the_sibling() {
	let owner = leptoskit_reactive::Owner::new();
	owner.set();
	let open = crate::reactive::RwSignal::new(true);
	let mut tree = Tree::default();
	let mut host = RecordedHost::default();
	tree.update(
		Element::view().children([
			Element::text("static"),
			crate::reactive::Show(move || open.get(), || Element::text("open")),
		]),
		&mut host,
	);
	assert!(texts(&host).iter().any(|text| text == "open"));
	let static_id = *host
		.nodes
		.iter()
		.find(|(_, node)| node.wire.props.text.as_deref() == Some("static"))
		.map(|(id, _)| id)
		.unwrap();

	host.created.clear();
	host.deleted.clear();
	host.updated.clear();
	open.set(false);
	tree.settle(&mut host);

	assert!(!host.deleted.contains(&static_id));
	assert!(!host.updated.contains(&static_id));
	assert!(!texts(&host).iter().any(|text| text == "open"));
	assert!(texts(&host).iter().any(|text| text == "static"));
}

/// Regions that change together, some inside others, each run once, and leave
/// every bound label listed once, whichever of them built it last.
#[test]
fn regions_changed_together_run_once_and_list_each_binding_once() {
	use std::sync::Arc;
	use std::sync::atomic::AtomicUsize;
	use std::sync::atomic::Ordering;

	let owner = leptoskit_reactive::Owner::new();
	owner.set();
	let step = crate::reactive::RwSignal::new(0_u32);
	let runs = Arc::new(AtomicUsize::new(0));
	let label = move |name: String| Element::text_from(move || format!("{name} at {}", step.get()));
	let counted = Arc::clone(&runs);
	let mut tree = Tree::default();
	let mut host = RecordedHost::default();
	tree.update(
		Element::view()
			.child(label("title".into()))
			.children((0..20).map(|list| {
				let counted = Arc::clone(&counted);
				crate::reactive::For(
					move || {
						counted.fetch_add(1, Ordering::Relaxed);
						(step.get()..step.get() + 3).collect::<Vec<_>>()
					},
					|row| *row,
					move |row| {
						Element::view().children([
							label(format!("{list}.{row}")),
							crate::reactive::Show(
								move || step.get().is_multiple_of(2),
								move || label(format!("{list}.{row} even")),
							),
						])
					},
				)
			})),
		&mut host,
	);

	for now in 1..6 {
		runs.store(0, Ordering::Relaxed);
		host.commits = 0;
		step.set(now);
		tree.settle(&mut host);
		assert_eq!(runs.load(Ordering::Relaxed), 20, "each list ran once");
		assert_eq!(host.commits, 1);

		let mut listed = tree.bound.ids.clone();
		listed.sort_unstable();
		let mut bound: Vec<i64> = tree
			.nodes
			.iter()
			.filter(|(_, node)| !node.element.bindings().is_empty())
			.map(|(&id, _)| id)
			.collect();
		bound.sort_unstable();
		assert_eq!(listed, bound);
		assert_eq!(listed.len(), 1 + 20 * 3 * if now % 2 == 0 { 2 } else { 1 });

		let shown = texts(&host);
		assert!(
			shown
				.iter()
				.any(|text| *text == format!("19.{now} at {now}"))
		);
	}

	assert!(!tree.settle(&mut host), "nothing changed since");
}

/// A region's rebuild names exactly the nodes it replaced, reused, and
/// created, in build order, and touches nothing outside the region.
#[test]
fn a_region_splice_sends_only_its_own_subtree() {
	#[derive(Default)]
	struct Log(Vec<String>);
	impl Host for Log {
		fn create(&mut self, id: i64, kind: i32) {
			self.0.push(format!("create {id} {kind}"));
		}

		fn props(&mut self, id: i64, _: &[u8]) {
			self.0.push(format!("props {id}"));
		}

		fn insert(&mut self, parent: i64, child: i64, index: i32) {
			self.0.push(format!("insert {parent} {child} {index}"));
		}

		fn delete(&mut self, id: i64) {
			self.0.push(format!("delete {id}"));
		}

		fn commit(&mut self) {
			self.0.push("commit".into());
		}
	}
	let owner = leptoskit_reactive::Owner::new();
	owner.set();
	let items = crate::reactive::RwSignal::new(vec![1_u32, 2, 3]);
	let open = crate::reactive::RwSignal::new(true);
	let mut tree = Tree::default();
	let mut log = Log::default();
	tree.update(
		Element::view().children([
			Element::text("before"),
			crate::reactive::For(
				move || items.get(),
				|item| *item,
				move |item| {
					Element::view().children([
						Element::text(format!("row {item}")),
						crate::reactive::Show(
							move || open.get(),
							move || Element::text(format!("detail {item}")),
						),
					])
				},
			),
			Element::text("after"),
		]),
		&mut log,
	);

	log.0.clear();

	items.set(vec![3, 1, 4]);
	tree.settle(&mut log);
	log.0.push("--".into());
	open.set(false);
	tree.settle(&mut log);
	log.0.push("--".into());
	items.set(Vec::new());
	tree.settle(&mut log);

	assert_eq!(
		log.0,
		[
			// Reordering keeps rows 3 and 1, deletes row 2's four nodes
			// leaves-first so the host detaches from the tail in O(1), and
			// builds row 4.
			"delete 11",
			"delete 10",
			"delete 9",
			"delete 8",
			"create 17 0",
			"props 17",
			"create 18 1",
			"props 18",
			"create 19 0",
			"props 19",
			"create 20 1",
			"props 20",
			"insert 3 12 0",
			"insert 3 4 1",
			"insert 3 17 2",
			"insert 17 18 0",
			"insert 17 19 1",
			"insert 19 20 0",
			"commit",
			"--",
			// Each row's `Show` drops its own detail, all in one commit.
			"delete 15",
			"delete 7",
			"delete 20",
			"commit",
			"--",
			// Emptying the list deletes every row in reverse build order
			// (leaves and trailing siblings first).
			"delete 19",
			"delete 18",
			"delete 17",
			"delete 6",
			"delete 5",
			"delete 4",
			"delete 14",
			"delete 13",
			"delete 12",
			"commit",
		]
	);
}

/// One render the way the guest runtime does it: elements the tree already
/// shows from the same `memo` dependencies are skipped.
fn render(tree: &mut Tree, host: &mut RecordedHost, view: impl FnOnce() -> Element) {
	crate::memo::begin(tree.take_memos());
	let element = view();
	tree.restore_memos(crate::memo::close());
	tree.update(element, host);
	crate::memo::end();
}

#[test]
fn a_memo_row_with_the_same_dependencies_is_neither_built_nor_sent() {
	let builds = Arc::new(AtomicI32::new(0));
	let list = |titles: &'static [&'static str]| {
		let builds = Arc::clone(&builds);
		move || {
			Element::view().children(titles.iter().enumerate().map(|(index, &title)| {
				let builds = Arc::clone(&builds);
				Element::memo((index, title), move || {
					builds.fetch_add(1, Ordering::Relaxed);
					Element::view().child(Element::text(format!("{index}. {title}")))
				})
			}))
		}
	};
	let mut tree = Tree::default();
	let mut host = RecordedHost::default();
	render(&mut tree, &mut host, list(&["Mercury", "Venus", "Earth"]));
	assert_eq!(builds.load(Ordering::Relaxed), 3);
	host.created.clear();
	host.updated.clear();

	// The same rows: nothing is built, compared, or sent.
	render(&mut tree, &mut host, list(&["Mercury", "Venus", "Earth"]));
	assert_eq!(builds.load(Ordering::Relaxed), 3);
	assert_eq!(host.updated, Vec::<i64>::new());
	assert_eq!(texts(&host), ["0. Mercury", "1. Venus", "2. Earth"]);

	// One row's dependency changed: only that row is built and sent.
	render(&mut tree, &mut host, list(&["Mercury", "Mars", "Earth"]));
	assert_eq!(builds.load(Ordering::Relaxed), 4);
	assert_eq!(host.updated, vec![showing(&host, "1. Mars")]);
	assert_eq!(host.created, Vec::<i64>::new());
}

#[test]
fn a_scrolled_window_builds_only_the_rows_that_arrived() {
	let builds = Arc::new(AtomicI32::new(0));
	let window = |first: u32| {
		let builds = Arc::clone(&builds);
		move || {
			Element::view()
				.recycle_children()
				.children((first..first + 4).map(|row| {
					let builds = Arc::clone(&builds);
					Element::view().key(row).child(Element::memo(row, move || {
						builds.fetch_add(1, Ordering::Relaxed);
						Element::text(format!("Row {row}"))
					}))
				}))
		}
	};
	let mut tree = Tree::default();
	let mut host = RecordedHost::default();
	render(&mut tree, &mut host, window(0));
	let kept = showing(&host, "Row 2");
	host.created.clear();

	render(&mut tree, &mut host, window(1));
	assert_eq!(builds.load(Ordering::Relaxed), 5, "only row 4 is built");
	assert_eq!(host.created, Vec::<i64>::new(), "row 4 takes row 0's nodes");
	assert_eq!(showing(&host, "Row 2"), kept);
	let mut shown = texts(&host);
	shown.sort();
	assert_eq!(shown, ["Row 1", "Row 2", "Row 3", "Row 4"]);

	// Back where it was: row 0 is built again, the others are kept.
	render(&mut tree, &mut host, window(0));
	assert_eq!(builds.load(Ordering::Relaxed), 6);
}

#[test]
fn a_row_around_a_kept_item_is_kept_with_it() {
	let builds = Arc::new(AtomicI32::new(0));
	let wraps = Arc::new(AtomicI32::new(0));
	// Rows `first..first + 4`, each placed `gap` apart, around a memoized item
	// whose title is `titles[row]`.
	let window = |first: u32, gap: u32, titles: [&'static str; 6]| {
		let builds = Arc::clone(&builds);
		let wraps = Arc::clone(&wraps);
		move || {
			Element::view()
				.recycle_children()
				.children((first..first + 4).map(|row| {
					let builds = Arc::clone(&builds);
					let wraps = Arc::clone(&wraps);
					let title = titles[row as usize];
					let item = Element::memo((row, title), move || {
						builds.fetch_add(1, Ordering::Relaxed);
						Element::text(format!("{row}. {title}"))
					});
					Element::memo_around(row * gap, item, move |item| {
						wraps.fetch_add(1, Ordering::Relaxed);
						Element::view()
							.key(row)
							.test_id(format!("at {}", row * gap))
							.child(item)
					})
				}))
		}
	};
	let titles = ["a", "b", "c", "d", "e", "f"];
	let mut tree = Tree::default();
	let mut host = RecordedHost::default();
	render(&mut tree, &mut host, window(0, 10, titles));
	assert_eq!(
		(
			builds.load(Ordering::Relaxed),
			wraps.load(Ordering::Relaxed)
		),
		(4, 4)
	);

	host.created.clear();
	host.updated.clear();

	// Scrolled by one: the rows that stayed are neither built nor wrapped,
	// and the row that arrived takes over the nodes of the one that left.
	render(&mut tree, &mut host, window(1, 10, titles));
	assert_eq!(
		(
			builds.load(Ordering::Relaxed),
			wraps.load(Ordering::Relaxed)
		),
		(5, 5)
	);
	assert_eq!(host.created, Vec::<i64>::new());
	let arrived = showing(&host, "4. e");
	let parent = host
		.nodes
		.iter()
		.find(|(_, node)| node.children.contains(&arrived))
		.map(|(id, _)| *id)
		.expect("the row holds its item");
	let mut updated = host.updated.clone();
	updated.sort_unstable();
	let mut expected = vec![parent, arrived];

	expected.sort_unstable();
	assert_eq!(updated, expected);
	host.updated.clear();

	// The rows moved: each row is wrapped again, and each item is kept.
	render(&mut tree, &mut host, window(1, 20, titles));
	assert_eq!(
		(
			builds.load(Ordering::Relaxed),
			wraps.load(Ordering::Relaxed)
		),
		(5, 9)
	);
	assert_eq!(host.updated.len(), 4, "only the rows' own props change");
	host.updated.clear();

	// An item changed: its row is wrapped and built again, alone.
	let mut changed = titles;
	changed[2] = "C";
	render(&mut tree, &mut host, window(1, 20, changed));
	assert_eq!(
		(
			builds.load(Ordering::Relaxed),
			wraps.load(Ordering::Relaxed)
		),
		(6, 10)
	);
	assert_eq!(host.updated, vec![showing(&host, "2. C")]);
	let mut shown = texts(&host);
	shown.sort();
	assert_eq!(shown, ["1. b", "2. C", "3. d", "4. e"]);
}

#[test]
fn a_kept_row_stands_in_as_the_row_around_its_item() {
	let window = || {
		Element::view()
			.recycle_children()
			.children((0..2_u32).map(|row| {
				let item = Element::memo(row, move || Element::text(format!("Row {row}")));
				Element::memo_around(row, item, move |item| Element::view().key(row).child(item))
			}))
	};
	let mut tree = Tree::default();
	let mut host = RecordedHost::default();
	render(&mut tree, &mut host, window);

	// The item's stand-in becomes the row's: the row's kind and key, so the
	// keyed plan pairs it with the row it keeps.
	crate::memo::begin(tree.take_memos());
	let element = window();
	tree.restore_memos(crate::memo::close());

	for (row, child) in (0..2_u32).zip(&element.children) {
		assert!(child.is_kept());
		assert_eq!(child.kind, NativeKind::View);
		assert_eq!(child.keying.key(), Element::view().key(row).keying.key());
	}

	tree.update(element, &mut host);

	crate::memo::end();
	let mut shown = texts(&host);
	shown.sort();
	assert_eq!(shown, ["Row 0", "Row 1"]);
}

#[test]
fn a_row_around_an_item_that_is_not_memoized_is_always_built() {
	let wraps = Arc::new(AtomicI32::new(0));
	let screen = {
		let wraps = Arc::clone(&wraps);
		move || {
			let wraps = Arc::clone(&wraps);
			Element::view().child(Element::memo_around(
				1,
				Element::text("plain"),
				move |item| {
					wraps.fetch_add(1, Ordering::Relaxed);
					Element::view().child(item)
				},
			))
		}
	};
	let mut tree = Tree::default();
	let mut host = RecordedHost::default();
	render(&mut tree, &mut host, screen.clone());
	render(&mut tree, &mut host, screen);
	assert_eq!(wraps.load(Ordering::Relaxed), 2);
	assert_eq!(texts(&host), ["plain"]);
}

/// The children the view's root shows, by their text, in order.
fn shown_rows(tree: &Tree, host: &RecordedHost) -> Vec<String> {
	let root = tree.root.expect("the screen has a root");
	let list = host.nodes[&root].children[0];
	host.nodes[&list]
		.children
		.iter()
		.map(|row| {
			let item = host.nodes[row].children[0];
			host.nodes[&item].wire.props.text.clone().unwrap()
		})
		.collect()
}

/// The view `screen` returns, built inside a render the way the guest
/// runtime builds it, without committing it.
fn built(tree: &mut Tree, screen: impl FnOnce() -> Element) -> Element {
	crate::memo::begin(tree.take_memos());
	let element = screen();
	tree.restore_memos(crate::memo::close());
	crate::memo::end();
	element
}

#[test]
fn a_list_whose_rows_were_all_kept_is_kept_whole() {
	let builds = Arc::new(AtomicI32::new(0));
	// A list of rows `rows`, each a keyed container around a memoized item.
	let window = |rows: &[u32]| {
		let rows = rows.to_vec();
		let builds = Arc::clone(&builds);
		move || {
			let list = Element::view()
				.recycle_children()
				.children(rows.into_iter().map(|row| {
					let builds = Arc::clone(&builds);
					let item = Element::memo(row, move || {
						builds.fetch_add(1, Ordering::Relaxed);
						Element::text(format!("Row {row}"))
					});
					Element::memo_around(row, item, move |item| {
						Element::view().key(row).child(item)
					})
				}))
				.memo_children("rows");
			Element::view().child(list)
		}
	};
	let mut tree = Tree::default();
	let mut host = RecordedHost::default();
	render(&mut tree, &mut host, window(&[0, 1, 2]));
	assert_eq!(builds.load(Ordering::Relaxed), 3);

	// Nothing changed: the list itself stands in for the one shown.
	let again = built(&mut tree, window(&[0, 1, 2]));
	assert!(again.children[0].is_kept());
	assert!(again.children[0].children.is_empty());
	host.created.clear();
	host.updated.clear();
	render(&mut tree, &mut host, window(&[0, 1, 2]));
	assert_eq!(builds.load(Ordering::Relaxed), 3);
	assert_eq!(
		(host.created.len(), host.updated.len(), host.deleted.len()),
		(0, 0, 0)
	);

	assert_eq!(shown_rows(&tree, &host), ["Row 0", "Row 1", "Row 2"]);

	// A row scrolled in: the list is built again around its kept rows.
	render(&mut tree, &mut host, window(&[1, 2, 3]));
	assert_eq!(builds.load(Ordering::Relaxed), 4);
	assert_eq!(shown_rows(&tree, &host), ["Row 1", "Row 2", "Row 3"]);
	assert!(!built(&mut tree, window(&[2, 1, 3])).children[0].is_kept());

	// The same rows in another order are not the list shown.
	render(&mut tree, &mut host, window(&[2, 1, 3]));
	assert_eq!(builds.load(Ordering::Relaxed), 4);
	assert_eq!(shown_rows(&tree, &host), ["Row 2", "Row 1", "Row 3"]);
	assert!(built(&mut tree, window(&[2, 1, 3])).children[0].is_kept());
}

#[test]
fn a_list_with_a_row_that_is_not_memoized_is_always_built() {
	let screen = || {
		Element::view().child(
			Element::view()
				.children([
					Element::memo("kept", || Element::text("kept")),
					Element::text("plain"),
				])
				.memo_children("rows"),
		)
	};
	let mut tree = Tree::default();
	let mut host = RecordedHost::default();
	render(&mut tree, &mut host, screen);
	let again = built(&mut tree, screen);
	assert!(!again.children[0].is_kept());
	assert_eq!(again.children[0].children.len(), 2);
	render(&mut tree, &mut host, screen);

	let mut shown = texts(&host);
	shown.sort();
	assert_eq!(shown, ["kept", "plain"]);
}

#[test]
fn a_list_kept_whole_still_follows_its_rows_bound_values() {
	let owner = leptoskit_reactive::Owner::new();
	owner.set();
	let count = crate::reactive::RwSignal::new(0);
	let screen = move || {
		Element::view().child(
			Element::view()
				.children([Element::memo("counter", move || {
					Element::view().child(Element::text_from(move || {
						format!("Count: {}", count.get())
					}))
				})])
				.memo_children("rows"),
		)
	};
	let mut tree = Tree::default();
	let mut host = RecordedHost::default();
	render(&mut tree, &mut host, screen);
	render(&mut tree, &mut host, screen);

	assert!(built(&mut tree, screen).children[0].is_kept());
	render(&mut tree, &mut host, screen);
	count.set(5);
	tree.settle(&mut host);
	assert_eq!(texts(&host), ["Count: 5"]);
}

#[test]
fn a_skipped_row_that_moved_is_rebuilt_from_what_it_stood_for() {
	// Unkeyed rows match by position, so a row that moves to another
	// position finds a different node there and is built from its copy.
	let list = |order: &[u32]| {
		let order = order.to_vec();
		move || {
			Element::view().children(
				order
					.into_iter()
					.map(|row| Element::memo(row, move || Element::text(format!("Row {row}")))),
			)
		}
	};
	let mut tree = Tree::default();
	let mut host = RecordedHost::default();
	render(&mut tree, &mut host, list(&[1, 2, 3]));
	render(&mut tree, &mut host, list(&[3, 1, 2]));
	let root = tree.root.unwrap();
	let shown: Vec<_> = host.nodes[&root]
		.children
		.iter()
		.map(|id| host.nodes[id].wire.props.text.clone().unwrap())
		.collect();
	assert_eq!(shown, ["Row 3", "Row 1", "Row 2"]);

	// The rows can be kept again from their new places.
	host.updated.clear();
	render(&mut tree, &mut host, list(&[3, 1, 2]));
	assert_eq!(host.updated, Vec::<i64>::new());
}

#[test]
fn a_skipped_row_whose_parent_was_replaced_is_rescued() {
	// The first child's kind changes, so its subtree, memo row included, is
	// evicted before the stand-in in the second child reaches for it.
	let screen = |first: NativeKind, row_in_first: bool| {
		move || {
			let row = || Element::memo("row", || Element::text("the row"));
			let mut a = Element::new(first);
			let mut b = Element::view();

			if row_in_first {
				a = a.child(row());
			} else {
				b = b.child(row());
			}

			Element::view().children([a, b])
		}
	};
	let mut tree = Tree::default();
	let mut host = RecordedHost::default();
	render(&mut tree, &mut host, screen(NativeKind::View, true));
	render(&mut tree, &mut host, screen(NativeKind::ScrollView, false));
	assert_eq!(texts(&host), ["the row"]);
}

#[test]
fn a_repeated_memo_builds_its_second_copy() {
	let list = || {
		Element::view().children((0..2).map(|_| Element::memo("same", || Element::text("twin"))))
	};
	let mut tree = Tree::default();
	let mut host = RecordedHost::default();
	render(&mut tree, &mut host, list);
	render(&mut tree, &mut host, list);
	assert_eq!(texts(&host), ["twin", "twin"]);
}

#[test]
fn a_kept_row_still_follows_its_bound_values() {
	let owner = leptoskit_reactive::Owner::new();
	owner.set();
	let count = crate::reactive::RwSignal::new(0);
	let screen = move || {
		Element::view().child(Element::memo("counter", move || {
			Element::view().child(Element::text_from(move || {
				format!("Count: {}", count.get())
			}))
		}))
	};
	let mut tree = Tree::default();
	let mut host = RecordedHost::default();
	render(&mut tree, &mut host, screen);
	render(&mut tree, &mut host, screen);

	count.set(5);
	tree.settle(&mut host);
	assert_eq!(texts(&host), ["Count: 5"]);
}

#[test]
fn a_memo_around_a_list_is_always_built() {
	let owner = leptoskit_reactive::Owner::new();
	owner.set();
	let builds = Arc::new(AtomicI32::new(0));
	let screen = {
		let builds = Arc::clone(&builds);
		move || {
			let builds = Arc::clone(&builds);
			Element::view().child(Element::memo("list", move || {
				builds.fetch_add(1, Ordering::Relaxed);
				crate::reactive::For(
					|| vec![1, 2],
					|item| *item,
					|item| Element::text(item.to_string()),
				)
			}))
		}
	};
	let mut tree = Tree::default();
	let mut host = RecordedHost::default();
	render(&mut tree, &mut host, screen.clone());
	render(&mut tree, &mut host, screen);

	assert_eq!(
		builds.load(Ordering::Relaxed),
		2,
		"a region subscribes as it builds"
	);
	assert_eq!(texts(&host), ["1", "2"]);
}
