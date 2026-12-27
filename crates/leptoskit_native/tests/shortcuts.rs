//! A key no element takes runs the app's shortcut for it, wherever focus is.

use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

use leptoskit_native::Element;
use leptoskit_native::EventOutcome;
use leptoskit_native::HeadlessBackend;
use leptoskit_native::KeyPress;
use leptoskit_native::NativeEvent;
use leptoskit_native::NativeKind;
use leptoskit_native::NativeSurface;
use leptoskit_native::components::*;
use leptoskit_native::shortcut::Shortcut;
use leptoskit_native::shortcut::use_shortcut;
use leptoskit_reactive::Owner;

/// A screen with `/` as its search shortcut, which `runs` counts.
struct Screen {
	surface: NativeSurface<HeadlessBackend>,
	runs: Arc<AtomicUsize>,
	_owner: Owner,
}

fn screen(root: &Element) -> Screen {
	let runs = Arc::new(AtomicUsize::new(0));
	let owner = Owner::new();
	owner.with(|| {
		let runs = Arc::clone(&runs);
		use_shortcut(Shortcut::key("/").unless_typing(), move || {
			runs.fetch_add(1, Ordering::Relaxed);
		});
	});
	let mut surface = NativeSurface::new(HeadlessBackend::new());
	surface.set_viewport(320.0, 480.0);
	surface.set_root(root);
	Screen {
		surface,
		runs,
		_owner: owner,
	}
}

impl Screen {
	/// Presses `/` at the first element of `kind`, and counts the runs so
	/// far.
	fn press(&self, kind: NativeKind) -> (EventOutcome, usize) {
		let mut nodes = vec![self.surface.root().unwrap()];
		let mut next = 0;

		while self.surface.kind(nodes[next]) != kind {
			nodes.extend_from_slice(self.surface.children(nodes[next]));
			next += 1;
		}

		let outcome = self
			.surface
			.dispatch_event(nodes[next], &NativeEvent::Key(KeyPress::new("/")));

		(outcome, self.runs.load(Ordering::Relaxed))
	}
}

#[test]
fn a_key_no_element_takes_runs_a_shortcut() {
	let screen = screen(
		&View()
			.child(Button("Save"))
			.child(TextInput().aria_label("Name"))
			.child(Pressable("Slash").on_key(|_| EventOutcome::Handled)),
	);

	assert_eq!(screen.press(NativeKind::Button), (EventOutcome::Handled, 1));
	assert_eq!(
		screen.press(NativeKind::TextInput),
		(EventOutcome::Unhandled, 1),
		"a letter typed into a field stays a letter"
	);
	assert_eq!(
		screen.press(NativeKind::Pressable),
		(EventOutcome::Handled, 1),
		"the element took it"
	);
}

#[test]
fn an_open_modal_keeps_its_keys() {
	let tree = |open| {
		View()
			.child(Button("Save"))
			.child(Modal(open).aria_label("Sure?").child(Pressable("Yes")))
	};

	assert_eq!(
		screen(&tree(true)).press(NativeKind::Pressable),
		(EventOutcome::Unhandled, 0)
	);
	assert_eq!(
		screen(&tree(false)).press(NativeKind::Button),
		(EventOutcome::Handled, 1)
	);
}
