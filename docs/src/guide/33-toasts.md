# Toasts

A toast is a short status message that appears over the screen, confirms an action, or reports an error without taking the user away from what they were doing. leptoskit's toasts follow [Ding](https://github.com/YusufCeng1z/ding): one pill at a time that arrives as a compact shape, springs open into a pill with text, morphs in place when a newer message arrives, and shrinks before it leaves.

```rust,ignore
use std::sync::Arc;
use std::time::Duration;

use leptoskit::prelude::*;
use leptoskit::query::now_ms;
use leptoskit::query::sleep;

// ToastViewport takes shared callbacks, so this sample uses builders.
#[component]
fn Screen() -> Element {
	let toaster = RwSignal::new(Toaster::new());
	let save = move || {
		toaster.update(|toaster| {
			toaster.success("Saved", ToastOptions::new());
		});
		run(toaster);
	};
	let dismiss = move |id: String| {
		toaster.update(|toaster| toaster.dismiss(Some(&id), false));
		run(toaster);
	};
	let act = move |id: String, secondary: bool| {
		toaster.update(|toaster| toaster.act(&id, secondary));
		run(toaster);
	};
	// A toast stays for as long as the pointer is on it.
	let hold = move |inside: bool| {
		let now = Duration::from_millis(now_ms());
		toaster.update(|toaster| {
			if inside {
				toaster.pause_at(None, now);
			} else {
				toaster.resume(None);
			}
		});
		run(toaster);
	};

	View()
		.class("flex-1")
		.child(
			Button("Save")
				.class("rounded-lg bg-emerald-600 px-4 py-2 text-white")
				.on_press(save),
		)
		.child(
			ToastViewport(
				&toaster.with(|toaster| toaster.state().clone()),
				Arc::new(dismiss),
				Arc::new(act),
			)
			.on_hover(hold),
		)
}

/// Opens and closes the toasts in time, until all of them wait for the user.
fn run(toaster: RwSignal<Toaster>) {
	leptoskit::reactive::spawn_local(async move {
		loop {
			let now = Duration::from_millis(now_ms());
			let Some(Some(wait)) = toaster.try_update(|toaster| toaster.poll_at(now)) else {
				break;
			};
			sleep(wait).await;
		}
	});
}
```

Hold a `Toaster` in app state and rebuild the tree (or a binding) from `toaster.state()`. Call `success`, `error`, `warning`, `info`, or `loading` to show a toast.

`poll_at` moves the toasts on: 450 ms to open, 5 s to read unless you say otherwise, 340 ms to shrink, and 220 ms to leave. It takes the time on any clock that only goes forward, and returns how long to wait until the next call, or `None` when nothing changes until you show, update, resume or dismiss a toast. Start polling again after each of these. `leptoskit::query`, behind the `query` feature, has a clock and a timer that work in web apps, generated native apps and servers alike. A host you write yourself can use `poll` with `Instant::now()` instead; that panics in an app that runs as Wasm.

## What the pill does

| Phase     | Look                                                              | Motion                                              |
| --------- | ----------------------------------------------------------------- | --------------------------------------------------- |
| `Enter`   | 44 px circle with the status icon                                 | Enter spring 320 / 26 from off-screen at half scale |
| `Open`    | Expanded pill with title, optional description, actions, progress | Morph spring 340 / 27; body fades and slides in     |
| `Closing` | Compact circle again                                              | Morph spring, firmer close                          |
| `Exit`    | Gone                                                              | 150 ms ease-out leave (scale 0.92, slight drift)    |

Stack shuffle uses spring 400 / 36. Errors and loading toasts, and any toast with a button, stay until dismissed. `pause_at` and `resume` hold the life timer, as `hold` does above while the pointer is on a toast. Some people need longer than five seconds to read one, so keep this in your app.

A second call while a toast is live morphs that toast instead of stacking a second pill. Only the newest caller may `update` it, so a slow upload cannot overwrite a newer message. Repeating the exact same toast bumps a ×N counter.

## Actions and updates

```rust,ignore
use leptoskit::components::toast::ToastAction;
use leptoskit::components::toast::ToastKind;
use leptoskit::components::toast::ToastOptions;
use leptoskit::components::toast::ToastPatch;

let id = toaster.loading(
	"Uploading photo…",
	ToastOptions::new().id("upload").progress(0.0),
);
toaster.update(
	&id,
	ToastPatch::new()
		.progress(Some(0.6)),
);
toaster.update(
	&id,
	ToastPatch::new()
		.kind(ToastKind::Success)
		.title("Photo uploaded")
		.progress(None),
);

toaster.success(
	"Message deleted",
	ToastOptions::new().action(ToastAction::new("Undo", || {
		Some(ToastPatch::new().kind(ToastKind::Info).title("Restored"))
	})),
);
```

Returning a patch from an action morphs the pill; returning `None` dismisses it.

## Platforms

The toast tree is ordinary `View`, `Text`, `Button`, and `Vector` builders, so every backend that draws those kinds can show a toast. Spring enter, morph, and stack motion run where [animations](32-animations.md) already run: strongest on the generated iOS, Android, and macOS apps. The web plays entering springs as CSS `linear()` easings; `layout_transition` and `exiting` are not wired in the browser yet, so size morph and leave may jump there. Windows, Linux, the terminal, and HarmonyOS show the correct resting phase without interpolating.

## Screen readers

`ToastViewport` has a polite and an assertive live region that nobody sees. A new toast's words go there, so a screen reader says them at once: errors right away, everything else once it has finished its sentence. `poll_at` empties the regions a second later. After that the words are only on the toast itself, where a user finds them for as long as it is open.
