//! Integration tests for cross-platform input events (`on_pointer`, `on_hover`,
//! `on_wheel`, `on_context_menu`, `on_layout`) and reactive `ErrorBoundary` /
//! `Suspense` boundaries on `NativeSurface`.

use std::sync::Arc;
use std::sync::Mutex;

use leptoskit_native::Element;
use leptoskit_native::ErrorBoundary;
use leptoskit_native::EventOutcome;
use leptoskit_native::HeadlessBackend;
use leptoskit_native::LayoutRect;
use leptoskit_native::NativeEvent;
use leptoskit_native::NativeSurface;
use leptoskit_native::PointerEvent;
use leptoskit_native::PointerKind;
use leptoskit_native::PointerPhase;
use leptoskit_native::Suspense;
use leptoskit_native::WheelEvent;
use leptoskit_native::components::*;
use leptoskit_reactive::Get as _;
use leptoskit_reactive::Owner;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::Set as _;

#[test]
fn pointer_wheel_context_menu_bubble_while_hover_and_layout_stay_on_target() {
	let log: Arc<Mutex<Vec<&'static str>>> = Arc::new(Mutex::new(Vec::new()));
	let log_parent_ptr = Arc::clone(&log);
	let log_parent_hover = Arc::clone(&log);
	let log_parent_wheel = Arc::clone(&log);
	let log_parent_ctx = Arc::clone(&log);
	let log_child_hover = Arc::clone(&log);
	let log_child_layout = Arc::clone(&log);

	let tree = View()
		.class("w-full h-full")
		.on_pointer(move |ev| {
			if ev.phase == PointerPhase::Down {
				log_parent_ptr.lock().unwrap().push("parent-pointer");
			}
			EventOutcome::Handled
		})
		.on_hover(move |_| {
			log_parent_hover.lock().unwrap().push("parent-hover");
		})
		.on_wheel(move |_| {
			log_parent_wheel.lock().unwrap().push("parent-wheel");
			EventOutcome::Handled
		})
		.on_context_menu(move |_, _| {
			log_parent_ctx.lock().unwrap().push("parent-context");
			EventOutcome::Handled
		})
		.child(
			View()
				.class("w-1/2 h-1/2")
				.on_hover(move |entered| {
					log_child_hover.lock().unwrap().push(if entered {
						"child-enter"
					} else {
						"child-leave"
					});
				})
				.on_layout(move |_rect| {
					log_child_layout.lock().unwrap().push("child-layout");
				}),
		);

	let mut surface = NativeSurface::new(HeadlessBackend::default());
	surface.set_viewport(400.0, 200.0);
	surface.set_root(&tree);

	let root = surface.root().unwrap();
	let child = surface.children(root)[0];

	// Initial layout delivered to `on_layout` listener and recorded in layout_changes.
	let initial_changes = surface.take_layout_changes();
	assert_eq!(initial_changes.len(), 1);
	assert_eq!(initial_changes[0].0, child);
	assert_eq!(
		initial_changes[0].1,
		LayoutRect {
			x: 0.0,
			y: 0.0,
			width: 200.0,
			height: 100.0,
		}
	);
	assert_eq!(*log.lock().unwrap(), vec!["child-layout"]);
	log.lock().unwrap().clear();

	// Viewport resize triggers a fresh layout callback only when bounds actually change.
	surface.set_viewport(600.0, 300.0);
	let resized = surface.take_layout_changes();
	assert_eq!(resized.len(), 1);
	assert_eq!(resized[0].1.width, 300.0);
	assert_eq!(resized[0].1.height, 150.0);
	assert_eq!(*log.lock().unwrap(), vec!["child-layout"]);
	log.lock().unwrap().clear();

	// Hover is target-only: child receives it, parent does NOT.
	assert_eq!(
		surface.dispatch_event(child, &NativeEvent::Hover { entered: true }),
		EventOutcome::Handled
	);
	assert_eq!(*log.lock().unwrap(), vec!["child-enter"]);
	log.lock().unwrap().clear();

	// Pointer, Wheel, and ContextMenu bubble from child to parent.
	let ptr_event = PointerEvent {
		phase: PointerPhase::Down,
		x: 20.0,
		y: 30.0,
		local_x: 20.0,
		local_y: 30.0,
		pointer_id: 1,
		kind: PointerKind::Mouse,
		button: 0,
		pressure: 0.5,
	};
	assert_eq!(
		surface.dispatch_event(child, &NativeEvent::Pointer(ptr_event)),
		EventOutcome::Handled
	);
	assert_eq!(
		surface.dispatch_event(
			child,
			&NativeEvent::Wheel(WheelEvent {
				delta_x: 0.0,
				delta_y: 12.0,
				ctrl: false,
				alt: false,
				shift: false,
				meta: false,
			})
		),
		EventOutcome::Handled
	);
	assert_eq!(
		surface.dispatch_event(child, &NativeEvent::ContextMenu { x: 15.0, y: 25.0 }),
		EventOutcome::Handled
	);
	assert_eq!(
		*log.lock().unwrap(),
		vec!["parent-pointer", "parent-wheel", "parent-context"]
	);
}

#[test]
fn error_boundary_and_suspense_switch_reactively_on_native_surface() {
	let owner = Owner::new();
	let result_sig = owner.with(|| RwSignal::new(Ok::<&'static str, &'static str>("loaded")));
	let ready_sig = owner.with(|| RwSignal::new(None::<&'static str>));

	let build = move || {
		View()
			.child(ErrorBoundary(
				move || result_sig.get().map(Text),
				|err| Text(format!("error:{err}")),
			))
			.child(Suspense(
				|| Text("loading"),
				move || ready_sig.get().map(Text),
			))
	};

	let mut surface = NativeSurface::new(HeadlessBackend::default());
	surface.set_viewport(320.0, 240.0);
	surface.set_root(&build());

	let texts = |surface: &NativeSurface<HeadlessBackend>| -> Vec<String> {
		let root = surface.root().unwrap();
		surface
			.children(root)
			.iter()
			.flat_map(|region| {
				surface
					.children(*region)
					.iter()
					.filter_map(|leaf| surface.props(*leaf).text.clone())
					.collect::<Vec<_>>()
			})
			.collect()
	};

	assert_eq!(texts(&surface), vec!["loaded", "loading"]);

	// ErrorBoundary transitions Ok -> Err and Suspense transitions None -> Some.
	result_sig.set(Err("offline"));
	ready_sig.set(Some("ready"));
	surface.set_root(&build());
	assert_eq!(texts(&surface), vec!["error:offline", "ready"]);

	// Recovery back to Ok and back to pending fallback.
	result_sig.set(Ok("recovered"));
	ready_sig.set(None);
	surface.set_root(&build());
	assert_eq!(texts(&surface), vec!["recovered", "loading"]);
}

#[test]
fn a_container_hears_focus_move_between_the_controls_inside_it() {
	let heard = Arc::new(Mutex::new(Vec::new()));
	let named = |element: Element, focus: &'static str, blur: &'static str| {
		let [came, left] = [&heard, &heard].map(Arc::clone);
		element
			.on_focus(move || came.lock().unwrap().push(focus))
			.on_blur(move || left.lock().unwrap().push(blur))
	};
	let mut surface = NativeSurface::new(HeadlessBackend::new());
	surface.set_root(
		&named(View(), "row focus", "row blur")
			.child(named(Button("Save"), "save focus", "save blur"))
			.child(Button("Cancel")),
	);
	let root = surface.root().unwrap();
	let &[save, cancel] = surface.children(root) else {
		panic!("the row has two buttons");
	};

	surface.dispatch_event(save, &NativeEvent::Focus);
	surface.dispatch_event(save, &NativeEvent::Blur);
	surface.dispatch_event(cancel, &NativeEvent::Focus);
	assert_eq!(
		*heard.lock().unwrap(),
		[
			"save focus",
			"row focus",
			"save blur",
			"row blur",
			"row focus"
		]
	);
}
