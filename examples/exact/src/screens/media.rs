//! Recorder, photo, video, motion, canvas, and SVG.

use leptoskit::prelude::*;

use crate::frame::Card;
use crate::frame::Choice;
use crate::frame::Frame;
use crate::frame::Note;

/// A microphone screen: ready, then recording.
#[component]
pub fn Recorder() -> Element {
	let recording = remember(|| false);
	let on = recording.get();
	let label = if on { "Stop" } else { "Record" };
	let status = if on { "Recording" } else { "Ready" };
	Frame::builder()
		.title("Recorder")
		.children(
			Fragment::new()
				.with(
					Note::builder()
						.text("The microphone, as a button. Nothing is written to disk.")
						.build(),
				)
				.with(
					Card()
						.child(Text(status).class("text-base font-semibold text-slate-900"))
						.child(
							View()
								.class("flex-row gap-1 items-end h-8")
								.child(View().class("w-2 h-3 bg-indigo-500"))
								.child(View().class("w-2 h-6 bg-indigo-500"))
								.child(View().class("w-2 h-4 bg-indigo-500"))
								.child(View().class("w-2 h-7 bg-indigo-500")),
						)
						.child(
							Choice::builder()
								.label(label)
								.on_press(move || recording.set(!on))
								.build()
								.into_view(),
						),
				),
		)
		.build()
}

/// Rotate and crop, as choices rather than a native gesture module.
#[component]
pub fn PhotoEditor() -> Element {
	let turns = remember(|| 0_u32);
	let crop = remember(|| "Free");
	let quarter = turns.get() % 4;
	let frame = crop.get();
	Frame::builder()
		.title("Photo editor")
		.children(
			Fragment::new()
				.with(
					Note::builder()
						.text("Rotate, then pick a crop. The picture is a stand-in.")
						.build(),
				)
				.with(
					View()
						.class("h-[180px] items-center justify-center rounded-xl bg-slate-200")
						.child(
							Text(format!("Turn {quarter} · {frame}"))
								.class("text-sm text-slate-900"),
						),
				)
				.with(
					View()
						.class("flex-row flex-wrap gap-2")
						.child(
							Choice::builder()
								.label("Rotate")
								.on_press(move || turns.update(|value| *value += 1))
								.build()
								.into_view(),
						)
						.child(
							Choice::builder()
								.label("Square")
								.on_press(move || crop.set("Square"))
								.build()
								.into_view(),
						)
						.child(
							Choice::builder()
								.label("Wide")
								.on_press(move || crop.set("Wide"))
								.build()
								.into_view(),
						),
				),
		)
		.build()
}

/// A clip that shrinks when the keyboard is open.
#[component]
pub fn VideoPlayer() -> Element {
	let playing = remember(|| false);
	let keyboard = remember(|| false);
	let play = playing.get();
	let keys = keyboard.get();
	let stage = if keys { "h-[96px]" } else { "h-[200px]" };
	let play_label = if play { "Pause" } else { "Play" };
	Frame::builder()
		.title("Video player")
		.children(
			Fragment::new()
				.with(
					Note::builder()
						.text("The clip shrinks when the keyboard opens.")
						.build(),
				)
				.with(
					View()
						.class(format!(
							"{stage} items-center justify-center rounded-xl bg-slate-900"
						))
						.child(
							Text(if play { "Playing" } else { "Paused" })
								.class("text-sm text-white"),
						),
				)
				.with(
					View()
						.class("flex-row gap-2")
						.child(
							Choice::builder()
								.label(play_label)
								.on_press(move || playing.set(!play))
								.build()
								.into_view(),
						)
						.child(
							Choice::builder()
								.label("Keyboard")
								.on_press(move || keyboard.set(!keys))
								.build()
								.into_view(),
						),
				),
		)
		.build()
}

/// Animated images and a keyframe you can start.
#[component]
pub fn MotionGallery() -> Element {
	let playing = remember(|| false);
	let on = playing.get();
	Frame::builder()
		.title("Motion gallery")
		.children(
			Fragment::new()
				.with(
					Note::builder()
						.text("GIF, WebP, and a CSS keyframe, compared by playing one.")
						.build(),
				)
				.with(
					Card()
						.child(Text("GIF · a looping frame").class("text-sm text-slate-900"))
						.child(
							Text("WebP · one still, then motion").class("text-sm text-slate-900"),
						)
						.child(
							Text(if on {
								"Keyframe running"
							} else {
								"Keyframe resting"
							})
							.class("text-sm font-semibold text-slate-900"),
						)
						.child(
							Choice::builder()
								.label("Play keyframe")
								.on_press(move || playing.set(true))
								.build()
								.into_view(),
						),
				),
		)
		.build()
}

const CANVAS_PAGES: [&str; 3] = ["Filled rects", "An arc", "Filled text"];

/// Canvas 2D pages. The marks are views, not a bitmap.
#[component]
pub fn CanvasGallery() -> Element {
	let page = remember(|| 0_usize);
	let index = page.get();
	Frame::builder()
		.title("Canvas gallery")
		.children(
			Fragment::new()
				.with(
					Note::builder()
						.text("Rects, an arc, and text: the canvas pages, as views.")
						.build(),
				)
				.with(
					View()
						.class("flex-row flex-wrap gap-2")
						.child(
							Choice::builder()
								.label("Rects")
								.on_press(move || page.set(0))
								.build()
								.into_view(),
						)
						.child(
							Choice::builder()
								.label("Arc")
								.on_press(move || page.set(1))
								.build()
								.into_view(),
						)
						.child(
							Choice::builder()
								.label("Text")
								.on_press(move || page.set(2))
								.build()
								.into_view(),
						),
				)
				.with(
					Card()
						.child(
							Text(CANVAS_PAGES[index]).class("text-sm font-semibold text-slate-900"),
						)
						.child(
							View()
								.class("flex-row gap-2")
								.child(View().class("w-8 h-8 bg-indigo-500"))
								.child(View().class("w-8 h-8 rounded-full bg-slate-900")),
						),
				),
		)
		.build()
}

const SVG_PAGES: [&str; 3] = ["Rectangle", "Circle", "Path"];

/// SVG pages, one feature at a time.
#[component]
pub fn SvgGallery() -> Element {
	let page = remember(|| 0_usize);
	let index = page.get();
	Frame::builder()
		.title("SVG gallery")
		.children(
			Fragment::new()
				.with(
					Note::builder()
						.text("One page per SVG feature. These three are the start.")
						.build(),
				)
				.with(
					View()
						.class("flex-row flex-wrap gap-2")
						.child(
							Choice::builder()
								.label("Rectangle")
								.on_press(move || page.set(0))
								.build()
								.into_view(),
						)
						.child(
							Choice::builder()
								.label("Circle")
								.on_press(move || page.set(1))
								.build()
								.into_view(),
						)
						.child(
							Choice::builder()
								.label("Path")
								.on_press(move || page.set(2))
								.build()
								.into_view(),
						),
				)
				.with(
					Card().child(
						Text(SVG_PAGES[index]).class("text-sm font-semibold text-slate-900"),
					),
				),
		)
		.build()
}
