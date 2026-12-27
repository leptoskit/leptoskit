//! Compiled guest fixture: screen state across rebuilds in the native
//! interpreter.
//!
//! The counter screen reads its state in the body, so every press rebuilds
//! it. One count comes from `remember` and survives the rebuild; the other is
//! a `RwSignal::new` in the screen body, which the rebuild creates again. A
//! second screen stands in for another route: leaving the counter releases
//! what it remembered, and coming back starts over. Its list asks for data
//! and for another render while it is built, as a page that loads does.
//!
//! A third screen starts work while it is built: an effect, a task, and a
//! task for each row of a list. The runtime has to run them without waiting
//! for a plugin to answer or for the next event.
//!
//! A fourth screen remembers a count inside a part that updates on its own.
#![cfg(target_arch = "wasm32")]
#![allow(unsafe_code)] // Exported C names form the interpreter's entry points.

use leptoskit::component;
use leptoskit::prelude::*;
use leptoskit::reactive::UpdateUntracked;

/// The viewport width at which the app opens on [`Work`].
const WORK_WIDTH: f32 = 100.0;
/// The viewport width at which the app opens on [`Restless`].
const RESTLESS_WIDTH: f32 = 200.0;
/// The viewport width at which the app opens on [`Part`].
const PART_WIDTH: f32 = 400.0;

/// Mounts the counter, with a signal that says which screen is showing, or
/// the screen the test asked for by the width it opened the app at.
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_main() {
	match leptoskit::guest::viewport() {
		Some((WORK_WIDTH, _)) => return leptoskit::guest::mount(Work),
		Some((RESTLESS_WIDTH, _)) => {
			let builds = RwSignal::new(0_u32);
			return leptoskit::guest::mount(move || Restless(builds));
		}
		Some((PART_WIDTH, _)) => return leptoskit::guest::mount(Part),
		_ => {}
	}

	let counting = RwSignal::new(true);
	leptoskit::guest::mount(move || {
		if counting.get() {
			Counter(counting)
		} else {
			Elsewhere(counting)
		}
	});
}

/// Reports the viewport before the app starts and when it changes.
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_viewport(width: f32, height: f32) {
	leptoskit::guest::set_viewport(width, height);
}

/// Two counts, one remembered and one not, and a way to leave.
#[component]
fn Counter(counting: RwSignal<bool>) -> Element {
	let remembered = remember(|| 0_u32);
	let fresh = RwSignal::new(0_u32);
	let tap = move || {
		remembered.update(|count| *count += 1);
		fresh.update(|count| *count += 1);
	};
	View()
		.class("flex-col gap-2 p-4")
		.child(Button("Tap").on_press(tap))
		.child(Text(format!("Remembered: {}", remembered.get())))
		.child(Text(format!("Fresh: {}", fresh.get())))
		.child(Button("Leave").on_press(move || counting.set(false)))
}

/// Another route, which counts how often it was built. Each question adds a
/// row that fetches its answer.
#[component]
fn Elsewhere(counting: RwSignal<bool>) -> Element {
	let asked = remember(|| 0_u32);
	let answered = remember(|| 0_u32);
	let built = remember(|| 0_u32);
	built.update_untracked(|built| *built += 1);
	View()
		.class("flex-col gap-2 p-4")
		.child(Button("Back").on_press(move || counting.set(true)))
		.child(Button("Ask").on_press(move || asked.update(|asked| *asked += 1)))
		.child(Text(move || {
			format!("Asked {}, answered {}", asked.get(), answered.get())
		}))
		.child(Text(format!("Built: {}", built.get_untracked())))
		.child(For(
			move || vec![asked.get()],
			|question| *question,
			move |question| {
				if question > answered.get_untracked() {
					leptoskit::guest::spawn(async move { answered.set(question) });
					leptoskit::guest::render();
				}

				Text(format!("Question {question}"))
			},
		))
}

/// What its effect, its task, its rows, and its button started.
#[component]
fn Work() -> Element {
	let effect = RwSignal::new(0_u32);
	let task = RwSignal::new(0_u32);
	let rows = RwSignal::new(vec![1_u32, 2]);
	let started = RwSignal::new(0_u32);
	let pressed = RwSignal::new(0_u32);
	leptoskit::reactive::Effect::new(move |_| effect.set(rows.get().len() as u32));
	leptoskit::reactive::spawn_local(async move { task.set(1) });
	let press = move || {
		rows.update(|rows| rows.push(3));
		leptoskit::reactive::spawn_local(async move { pressed.update(|count| *count += 1) });
	};
	View()
		.child(Button("Add a row").on_press(press))
		.child(Text(move || format!("Effect: {}", effect.get())))
		.child(Text(move || format!("Task: {}", task.get())))
		.child(Text(move || format!("Rows started: {}", started.get())))
		.child(Text(move || format!("Pressed: {}", pressed.get())))
		.child(For(
			move || rows.get(),
			|row| *row,
			move |row| {
				leptoskit::guest::spawn(async move { started.update(|count| *count += 1) });
				Text(format!("Row {row}"))
			},
		))
}

/// A screen whose task builds it again, which queues the task again.
#[component]
fn Restless(builds: RwSignal<u32>) -> Element {
	let count = builds.get();
	leptoskit::reactive::spawn_local(async move { builds.set(count + 1) });
	View()
		.child(Button("Press"))
		.child(Text(format!("Builds: {count}")))
}

/// A button inside a [`Show`], which reads its own count and asks for focus on
/// each press, and one outside that rebuilds the screen around it.
#[component]
fn Part() -> Element {
	let rebuilds = remember(|| 0_u32);
	View()
		.child(
			Button(format!("Rebuilds: {}", rebuilds.get())).on_press(move || {
				rebuilds.update(|count| *count += 1);
			}),
		)
		.child(Show(
			|| true,
			|| {
				let presses = remember(|| 0_u32);
				let focus = FocusRequest::new();
				Button(format!("Presses: {}", presses.get()))
					.focus_on(focus)
					.on_press(move || {
						presses.update(|count| *count += 1);
						focus.request();
					})
			},
		))
}

/// Forwards platform-neutral events to the shared tree's handlers.
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_event(node: i64, kind: i32, ptr: i32, len: i32) -> i32 {
	leptoskit::guest::dispatch(node, kind, ptr, len)
}

/// Allocates the interpreter's event payload buffer.
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_alloc(len: i32) -> i32 {
	leptoskit::guest::alloc(len)
}

/// Reports the native UI bridge ABI this guest implements.
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_abi_version() -> i32 {
	leptoskit::guest::ABI_VERSION as i32
}
