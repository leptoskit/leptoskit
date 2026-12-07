# Overlays and feedback

Dialogs, slide-over sheets, tooltips, callouts, live status banners, and loading skeletons need top-layer stacking, keyboard dismissal, and screen-reader announcements on every platform. leptoskit provides the low-level `Modal` and `Popover` primitives plus ready-to-use composed builders in `leptoskit::prelude`.

## Live interactive studio

Open the confirmation `AlertDialog`, slide out the `Sheet`, toggle the anchored `Tooltip`, and inspect the four `Callout` tones, `Status` live region, progress indicators, and `Skeleton` placeholders directly in WebAssembly.

<Gallery>
	<Play app="gallery" start="?screen=overlays" title="Overlays studio" description="The Overlays and Feedback studio with interactive AlertDialog, Sheet, Tooltip, four Callout tones, Status banner, ActivityIndicator, LinearProgressIndicator, and Skeleton placeholders." width="1200" height="800">Top-layer dialogs, slide-over sheets, anchored tooltips, tone-styled callouts, and loading states. Press **Open AlertDialog** or **Open Sheet**.</Play>
</Gallery>

## Composed overlays (`AlertDialog`, `Sheet`, `Tooltip`)

Applications own open state. Pressing Escape or clicking the backdrop calls `on_dismiss`; rendering with `open = false` closes the overlay cleanly on every platform.

```rust
use leptoskit::prelude::*;

#[component]
pub fn OverlayDemo(
	confirm_open: bool,
	sheet_open: bool,
	tip_open: bool,
	on_confirm: impl Fn() + Send + Sync + 'static,
	on_close_confirm: impl Fn() + Send + Sync + 'static,
	on_close_sheet: impl Fn() + Send + Sync + 'static,
	on_close_tip: impl Fn() + Send + Sync + 'static,
) -> Element {
	View()
		.class("gap-4")
		.child(
			AlertDialog(
				"delete-env",
				"Delete staging environment?",
				"This removes the environment and its ephemeral database.",
				"Delete",
				"Cancel",
				confirm_open,
				on_confirm,
				on_close_confirm,
			),
		)
		.child(
			Sheet(
				"inspector",
				"Inspector",
				SheetSide::Right,
				sheet_open,
				on_close_sheet,
				Text("Panel content rendered inside a modal sheet.").class("text-sm"),
			),
		)
		.child(
			Tooltip(
				"tip-trigger",
				"Press Escape or click outside to close.",
				tip_open,
			)
			.on_dismiss(on_close_tip),
		)
}
```

## Callouts, skeletons, and progress feedback

```rust
use leptoskit::prelude::*;

#[component]
pub fn FeedbackStack(progress: f64) -> Element {
	let fraction = ProgressValue::new(progress).expect("progress within 0..=1");

	View()
		.class("gap-3")
		.child(Callout(
			CalloutTone::Success,
			"Release verified",
			"All platform targets passed verification.",
		))
		.child(Callout(
			CalloutTone::Warning,
			"Quota at 85%",
			"Upgrade your plan or raise the spend cap.",
		))
		.child(
			LinearProgressIndicator(Progress::Determinate(fraction))
				.class("w-full")
				.accessibility_label("Upload progress"),
		)
		.child(
			View()
				.class("flex-row items-center gap-3")
				.child(SkeletonCircle(36.0))
				.child(View().class("flex-1 min-w-0").child(SkeletonText(2))),
		)
}
```

## Platform behavior

| Component                                      | Web DOM                                                                                                 | macOS / iOS / Android / Linux / Windows                                                          | Terminal                       |
| ---------------------------------------------- | ------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------ | ------------------------------ |
| `Modal`, `AlertDialog`, `Sheet`                | Top-layer `<dialog>` via `showModal()`, `role="alertdialog"` / `dialog`, focus capture & Escape dismiss | Native modal sheet / dialog window                                                               | Centered modal overlay layer   |
| `Popover`, `Tooltip`                           | Top-layer `[popover="auto"]` anchored to `anchor` id, `role="tooltip"`                                  | `NSPopover` / UIKit popover / Android `PopupWindow` / `GtkPopover` / Win32 popup                 | Anchored overlay box           |
| `Callout`, `Status`                            | Semantic container with `role="status"` or `role="alert"` live region                                   | Accessible live region (GTK announces on 4.14+)                                                  | Styled inline banner           |
| `LinearProgressIndicator`, `ActivityIndicator` | `<progress>` and reduced-motion-aware spinner                                                           | `NSProgressIndicator` / `UIProgressView` / `ProgressBar` / `GtkProgressBar` / Win32 progress bar | Unicode progress bar & spinner |
| `Skeleton`, `SkeletonCircle`, `SkeletonText`   | Decorative `aria-hidden="true"` placeholders                                                            | Styled native `View` blocks                                                                      | Shaded placeholder bars        |

For animated morphing toast notifications, see [Toasts](../guide/33-toasts.md).
