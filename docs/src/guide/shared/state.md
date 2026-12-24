# Screen state

A shared screen keeps its own values, and reacts to time passing and to the app around it, the same way on the web and in native apps. This page covers updating one value without rebuilding the screen, keeping a screen's state across rebuilds, timers, stores, animating from app code, the app leaving the screen, and saving preferences.

## Update a value without rebuilding the screen

Re-rendering costs every element on the screen. A list of 1,000 cards is about 3,000 elements, so changing 100 labels that way rebuilds 3,000 to change 100. Write the label against the signal instead, and the renderer updates that node:

```rust
use leptoskit::prelude::*;

let count = RwSignal::new(0);

View()
	.class("flex-col gap-2 p-4")
	.child(Text(move || format!("Count: {}", count.get())))
	.child(Text("A row that does not change"));
```

`Text` takes a string or a closure. A closure is a binding: `Text` reads it while it builds the element, so the first frame is right, and the native host then reads it again after every turn — a press, the poll that runs your tasks, a plugin reply. In the browser, the node rewrites itself when a signal it read changes. Writing `count.set(…)` is the whole change; nothing else to call, and the same code works on every platform. `background`, and the other value props that take a closure, do the same.

Only the nodes that read application state are visited, and only the ones whose value differs are sent, so a screen that changes a hundred rows out of a thousand pays for a hundred. A press that writes one of those signals does not rebuild the screen around them.

A list or a condition is the same idea for structure. `For` rebuilds its own rows when the collection changes, and `Show` swaps its child when the condition changes. The header above either one stays where it was:

```rust
use leptoskit::prelude::*;

let items = RwSignal::new(vec!["Ada".to_owned(), "Grace".to_owned()]);
let show_count = RwSignal::new(true);

View()
	.child(Show(move || show_count.get(), || Text("People")))
	.child(For(
		move || items.get(),
		|name| name.clone(),
		|name| Text(name),
	))
```

`items.set(…)` replaces the rows. `show_count.set(false)` removes the heading. A press handler can do either, and the view function does not run again to make it so.

The view function runs again when it reads a signal. `let n = count.get();` in the body rebuilds the screen, which is how a value chooses the shape of the tree, and it is the slow way to change a label. A read inside `Text`, `For`, or `Show` stays with that piece. A screen that stores its state in a plain value still rebuilds after a press, because that is how the new value reaches the screen. A handler that knows it changed nothing on screen can call `leptoskit::guest::unchanged()` to skip that rebuild, and one that calls `leptoskit::guest::render()` gets one rebuild when it returns, however many times it called it.

Keep a signal in application state, or in [`remember`](#keep-a-screens-own-state-across-rebuilds), rather than creating one inside a view function: a signal lives as long as the guest, so one created on every render is never freed.

On the web, `leptoskit_web` patches the same reactive bindings in place when their signals change, using the same `RwSignal` from `leptoskit::prelude`.

## Keep a screen's own state across rebuilds

A chosen filter or a half-typed search belongs to one screen, not to the whole app, but `RwSignal::new(false)` inside the screen runs again on every rebuild, so the value resets the moment the screen redraws. `remember` hands back the same signal on every build instead:

```rust
use leptoskit::prelude::*;

#[component]
pub fn Tasks() -> Element {
	// Created on the first build; every rebuild after it gets the same signal.
	let open_only = remember(|| false);
	let toggle = move || open_only.update(|open| *open = !*open);
	let label = if open_only.get() { "Open tasks" } else { "All tasks" };
	View()
		.class("flex-col gap-2 p-4")
		.child(Text(label).class("text-xl font-bold"))
		.child(Button("Switch").on_press(move || toggle()))
}
```

This works the same on the web and on every native platform. Each `remember` call is named by where it is in your code and by how many times that line already ran in the build, so a component used twice keeps two values. Inside `For` the row's key counts too, so a value follows its row when rows move. Rows you build with a loop name their value with `remember_keyed(&task.id, || …)` instead.

A value lives as long as the screen keeps asking for it. When a whole rebuild finishes without reaching a `remember` call — you navigated to another route, or a branch stopped rendering — its value is released, and coming back starts from the closure again. State that must outlive a screen, such as a signed-in user, still goes in a signal you create before mounting the app.

An app that hydrates a page from the server may have to create that state while its first screen builds, where the server's answers are at hand. Two things keep it: an owner of its own, which lives as long as the app, and `leptoskit::remember::outside`, so that nothing in it, such as a `FocusRequest`, belongs to the screen and is released with it:

```rust,ignore
let app = std::sync::OnceLock::new();
leptoskit::web::hydrate_element_body(move || {
	let (owner, state) = app.get_or_init(|| {
		let owner = Owner::new_root(Owner::current_shared_context());
		let state = owner.with(|| leptoskit::remember::outside(AppState::new));
		(owner, state)
	});
	owner.with(|| screen(state))
})
.forget();
```

The same goes for what you remember inside `Show`, `For`, `Suspense` or `ErrorBoundary`. Each of them keeps its values while it updates on its own and while the screen around it is rebuilt, and releases the ones it stops asking for: a panel that `Show` hides starts over when it opens again.

`leptoskit::guest::mount` keeps remembered values for a native app. In the browser, `leptoskit::web::mount_element_to_body(move || …)` (or `hydrate_element_body`) rebuilds reactively and keeps remembered values; `leptoskit::web::screen` performs a single-pass render with its own `remember` scope for SSR. Outside both, as in a test that builds a screen once, `remember` falls back to `RwSignal::new`.

## Count time passing

A countdown to midnight, a "Copied" label that clears itself after a second, a banner that hides after five: each needs time to pass with nobody pressing anything. The browser has `setTimeout` and a native app has its own timer, and a shared screen should not care which one it is running on.

`use_clock` returns a signal that holds the time since you called it, and moves forward by itself:

```rust
use std::time::Duration;

use leptoskit::hooks::use_clock;
use leptoskit::hooks::use_timeout_fn;
use leptoskit::prelude::*;

#[component]
fn CopyButton(text: String) -> Element {
	let copied = remember(|| false);
	let clock = use_clock(Duration::from_millis(100));
	let clear = use_timeout_fn(
		clock,
		move || copied.set(false),
		Duration::from_millis(1200),
	);
	(clear.stop)();

	Pressable("Copy")
		.class("rounded-lg px-3 py-2")
		.on_press(move || {
			copy(&text);
			copied.set(true);
			(clear.start)();
		})
		.child(Text(move || if copied.get() { "Copied" } else { "Copy" }))
}
```

The argument is how often the clock moves. A countdown shown in seconds wants one second. A label that should clear close to on time wants a tenth of a second. Read the clock inside a `Text` closure and only that text updates:

```rust
let clock = use_clock(Duration::from_secs(1));
let left = move || seconds_to_midnight(started_at + clock.get());

Text(move || format!("Resets in {} s", left()))
```

The value is measured, not counted. A browser tab that was asleep for ten minutes wakes to a clock ten minutes on, in one step, and timers built on the clock fire once for what they missed.

Turn on the `clock` feature of `leptoskit`, which brings the `use` and `query` features with it. Every hook that takes a clock accepts this one: `use_timeout_fn`, `use_interval_fn`, `use_interval`, `use_debounce_fn`, `use_throttle_fn`, `signal_debounced` and `signal_throttled`. One clock can drive all of them.

Call `use_clock` where code runs once: in a component whose body reads no signals, or beside the app state you create before mounting. A view function that rebuilds starts a new clock each time it runs, so create the clock outside it and pass it in.

- **Web:** the clock runs on `setTimeout`, and stops when the component that made it leaves the page. Browsers slow timers in background tabs, so the clock moves in larger steps there and still shows the right time.
- **macOS, iOS, Android, Windows, Linux and terminal apps:** the clock runs on the app's timer plugin. A native app keeps its state for as long as it runs, so a clock made there keeps going after its screen leaves. Make one for the app and share it. Each tick wakes the app, so prefer one second to a few milliseconds.
- **On the server:** the clock reads zero while the page renders.

## Group a state struct into a store

A screen's state outgrows one value: a form has its fields, a session has its messages. Keeping the whole struct in one `RwSignal` works, but the signal cannot tell the fields apart, so every screen that read any of them rebuilds when any field changes. Wrapping each field in its own signal by hand fixes that, at the cost of the struct no longer being a plain value.

A store keeps the struct a plain Rust value and gives each field its own signal. Derive `leptoskit::store::Store` on the struct, hold it in an `ArcStore`, and read and write fields through the getters the derive adds:

```rust
use leptoskit::prelude::*;
use leptoskit::store::ArcStore;

#[derive(Default, leptoskit::store::Store)]
struct Library {
	title: String,
	open: bool,
}

let library = ArcStore::new(Library::default());
let open = library.clone().open();

View()
	.class("gap-2")
	.child(Text(move || library.clone().title().get()))
	.child(
		Button("Toggle")
			.on_press(move || open.update(|open| *open = !*open)),
	);
```

The generated getters take the store by value, so an `ArcStore` is cloned for each field — a reference bump — or kept as the field handle `open` is above. Writing a field notifies the readers of that field, and of the fields that contain it, but never of its siblings: a screen that shows the title does not rebuild because the library opened. The same code runs on every platform — web, iOS, Android, macOS, Windows, Linux, the terminal, and HarmonyOS (experimental) — because a field is a signal like any other: on native a binding over it rewrites its own node, and on the web the binding updates in place when the field changes.

Deriving `leptoskit::store::Patch` on the same structs adds `.patch(next)`: apply a whole new value — a reducer's output, or fresh data from the server — and only the fields that changed notify. Every field type must take part in patching, which the primitives, `String`, `Option`, `Vec`, and tuples do, and any other struct or enum that derives `Patch` does; when field types come from a crate that should stay free of reactive types, write the fields directly instead. The `opencode` example runs its whole state this way, with `Patch` for its actions, and `commonplace` writes one field at a time.

Both `Store` and `Patch` derives and the store types (`ArcStore`, `Store`) are re-exported directly from `leptoskit::store` (and `leptoskit::reactive`), with no extra dependency. `ArcStore` lives as long as a clone of it does, like `ArcRwSignal`, which suits state a whole app shares. `Store::new` follows the current reactive owner, is disposed with it, and is `Copy`, so its getters need no clone. Two neighbours still apply: handles and values that must never notify, such as a subscription key, stay in `StoredValue`, and state whose names are decided at run time — a document's variables, say — stays one signal per value in a map.

## Animate from app code

Some screens change on every frame: a counter that ticks, a progress value, or a list your code scrolls. A timer drifts against the display, so updates land between frames and the motion stutters. Wait for the display instead. `leptoskit::guest::next_frame` resolves once per display frame, like `requestAnimationFrame` in a browser, and a signal you write before awaiting it again reaches the screen on the next frame. The counter's label is a binding, so the write is the whole update:

```rust
use leptoskit::guest::next_frame;

use crate::Counter;

/// Adds one to the counter on each of the next `frames` display frames.
async fn count_frames(
	counter: Counter,
	frames: u32,
) -> Result<(), leptoskit::guest::Error> {
	for _ in 0..frames {
		next_frame().await?;
		counter.increment();
	}

	Ok(())
}
```

Run it on your app's executor, as you would any other async plugin call. The `Frame` it returns carries `timestamp_ns` and `period_ns`, the frame's time and the display's refresh period, for motion that should follow elapsed time rather than the number of frames. On iOS and macOS, frames come from `CADisplayLink`; on Android, from the `Choreographer`. Your render happens inside that frame's callback, so a render that fits in one frame never waits an extra one. The display link runs only while your code waits for a frame.

On Windows, Linux, and HarmonyOS, `next_frame` returns `leptoskit::guest::Error::Unavailable`. Fall back to `leptoskit::guest::sleep(Duration)` there rather than treating it as a failure: `sleep` waits on the host's real timer across generated macOS, iOS, Android, Windows, Linux, and terminal apps (experimental HarmonyOS answers `Unavailable`, so drive updates from input or host events there).

While the app is not on screen no frames come: a wait lasts until the person is back, as it does in a browser's hidden tab. Motion that follows elapsed time then sees one long gap, so cap the step you take from it.

## Follow the app leaving the screen

A game should pause when the person switches to another app, and a screen that polls a server has no one to show the answer to. Ask for the app's state, then wait for it to change:

```rust
use leptoskit::lifecycle::AppState;
use leptoskit::lifecycle::app_state;
use leptoskit::lifecycle::app_state_change;

use crate::Game;

/// Pauses the game whenever the app is not on screen.
async fn follow_the_app(game: Game) -> Result<(), leptoskit::lifecycle::Error> {
	let mut state = app_state().await?;

	loop {
		game.set_paused(!state.is_visible());
		state = app_state_change(state).await?;
	}
}
```

`app_state_change` takes the state you last saw and answers at once when the app is already in another, so a change between two calls is never missed. Dropping the future stops waiting. Like `next_frame`, it answers once; run the loop on your app's executor.

| State        | iOS                                           | Android                                                                                 | Browser             |
| ------------ | --------------------------------------------- | --------------------------------------------------------------------------------------- | ------------------- |
| `Active`     | The scene is active                           | The activity is resumed                                                                 | The page is visible |
| `Inactive`   | Behind a system alert, or in the app switcher | Paused but on screen: behind a permission dialog, or beside another app in split screen | Never               |
| `Background` | The scene is in the background                | The activity is stopped, or the app runs without one, such as for an alarm              | The page is hidden  |

`is_visible()` is true for the first two. Pause on `Background` rather than `Inactive` when the person should keep seeing the app move, such as behind a permission dialog your own screen asked for.

On macOS, Windows, Linux, the terminal, and HarmonyOS both calls return `leptoskit::lifecycle::Error::Unavailable`. Treat that as `Active`: the example above simply ends, with the game running.

## Persist shared application state

Enable the `storage` feature to use `leptoskit::hooks::use_async_storage` with persistent preferences. The browser host opens a `LocalStorage<T>` namespace. A native host opens an application-private data directory. Both implement the same `AsyncStorage<T>` contract and return the same reactive handle for shared screen code.

```rust
let initialize = owner.with(|| {
	leptoskit::hooks::use_async_storage(
		storage,
		"name",
		String::from("Guest"),
	)
});
let preferences = initialize.await?;
```

Read `preferences.value` when constructing the shared tree. A button callback passes `(preferences.set_value)(new_name)` to the host's local executor. The hook updates the displayed value after persistence succeeds and returns errors without replacing the last successful value. Native file operations run on worker threads. Browser local storage completes immediately; custom async adapters can use IndexedDB or a host service.

The owner scopes the model across awaits. Saves, reloads, and removal serialize per handle. Disposing the owner while an operation is pending returns a typed disposal error. The host also supplies viewport dimensions; use `Viewport<f32>` to retain native Tailwind's fractional logical pixels.
