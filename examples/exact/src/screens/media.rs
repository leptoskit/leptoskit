//! Recorder, photo, video, motion, canvas, and SVG.

use leptoskit::prelude::*;

use crate::frame::Card;
use crate::frame::Choice;
use crate::frame::Choices;
use crate::frame::Frame;
use crate::frame::Note;

fn fill(data: &str, rgba: u32) -> VectorPath {
	VectorPath::new(PathData::parse(data).expect("valid illustration path"))
		.fill(Paint::Color(Color(rgba)))
}

fn waveform(on: bool) -> Element {
	let bars = [
		2, 4, 7, 4, 9, 16, 10, 5, 3, 6, 12, 22, 31, 19, 14, 7, 12, 4, 3, 6, 12, 18, 10, 8, 15, 26,
		20, 9, 5, 3, 7, 12, 6, 4, 2,
	];
	let ink = if on { "bg-rose-600" } else { "bg-indigo-500" };
	View()
		.aria_hidden(true)
		.class("flex-row items-center gap-1 h-24 rounded-lg bg-slate-50 px-2")
		.children(
			bars.into_iter()
				.map(|level| {
					let height = if on { level * 3 } else { level * 2 };
					View().class(format!("flex-1 rounded-full {ink} h-[{height}px]"))
				})
				.collect::<Fragment>(),
		)
}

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
						.child(waveform(on))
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

// Keep the artwork square so every quarter turn fills the crop.
fn photograph(quarter: u32, frame: &str) -> Element {
	let bounds = match frame {
		"Square" => "size-52",
		"Wide" => "w-64 h-36",
		_ => "w-64 h-52",
	};

	let angle = quarter * 90;
	let print = Vector(ViewBox::new(0., 0., 256., 256.).expect("square print"))
		.class(format!("size-64 shrink-0 rotate-{angle}"))
		.path(fill("M0 0H256V256H0Z", 0xffdf_bdff))
		.path(fill(
			"M140 92A32 32 0 1 1 204 92A32 32 0 1 1 140 92Z",
			0xf97c_4bff,
		))
		.path(fill(
			"M0 151L54 86L94 132L120 109L161 145L224 90L256 122V256H0Z",
			0x9286_aeff,
		))
		.path(fill(
			"M0 115L38 138L75 116L121 152L191 134L256 148V256H0Z",
			0x494a_80ff,
		))
		.path(fill("M0 157H256V256H0Z", 0x638f_aaff))
		.path(fill(
			"M143 161H201L158 165ZM155 169H187L171 172ZM149 177H182L165 180Z",
			0xffdf_aaff,
		))
		.path(fill(
			"M0 154L86 192L19 202L145 256H0ZM256 163L200 191L231 197L152 236\
				L132 256H256Z",
			0x182d_49ff,
		));
	View()
		.class("items-center gap-3 rounded-xl bg-slate-900 py-4")
		.child(
			View()
				.aria_hidden(true)
				.class(format!(
					"{bounds} justify-center items-center overflow-hidden"
				))
				.child(print),
		)
		.child(Text(format!("Turn {quarter} · {frame}")).class("text-sm font-semibold text-white"))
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
				.with(photograph(quarter, frame))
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

fn night_sail(play: bool, keys: bool) -> Element {
	let size = if keys { "w-36 h-[72px]" } else { "w-72 h-36" };
	let boat = if play {
		"M173 93L202 51V93ZM207 65L222 93H207ZM168 96H227L217 104H177Z"
	} else {
		"M69 93L98 51V93ZM103 65L118 93H103ZM64 96H123L113 104H73Z"
	};

	Vector(ViewBox::new(0., 0., 288., 144.).expect("widescreen frame"))
		.class(size)
		.aria_hidden(true)
		.path(fill("M0 0H288V144H0Z", 0x3237_75ff))
		.path(fill(
			"M175 45A24 24 0 1 1 223 45A24 24 0 1 1 175 45Z",
			0xffd6_a1ff,
		))
		.path(fill(
			"M0 36L64 68L97 60L156 83L209 73L288 48V144H0Z",
			0x191f_4cff,
		))
		.path(fill("M0 85H288V144H0Z", 0x3855_91ff))
		.path(fill(
			"M159 89H237L180 92ZM170 97H221L198 102ZM183 110H214L192 113Z\
				M30 119H98L47 122ZM121 130H181L153 132Z",
			0x96b4_eaff,
		))
		.path(fill(boat, 0xfff2_d7ff))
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
						.child(night_sail(play, keys))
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
						.text("Play the keyframe in the browser to see the dot travel.")
						.build(),
				)
				.with(
					Card()
						.child(Text("GIF · a looping frame").class("text-sm text-slate-900"))
						.child(
							Text("WebP · one still, then motion").class("text-sm text-slate-900"),
						)
						.child(
							View()
								.class("bg-indigo-50 rounded-full")
								.aria_hidden(true)
								.child({
									let dot = View().class("size-6 rounded-full bg-indigo-700");
									if on { dot.id("exact-keyframe") } else { dot }
								}),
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
								.label(if on { "Stop keyframe" } else { "Play keyframe" })
								.on_press(move || playing.set(!on))
								.build()
								.into_view(),
						),
				),
		)
		.build()
}

/// A common display area, with the page name as the accessible caption.
#[component]
fn Sample(caption: &'static str, mark: Element) -> Element {
	Card()
		.child(
			View()
				.class("h-44 rounded-lg bg-indigo-50 items-center justify-center")
				.aria_hidden(true)
				.child(mark),
		)
		.child(Text(caption).class("text-base font-semibold text-slate-900"))
}

/// A single stroked path in a 120-unit square.
#[component]
fn Outline(data: &'static str) -> Element {
	let path = VectorPath::new(PathData::parse(data).expect("valid gallery path")).stroke(
		Stroke::new(Paint::CurrentColor, 10.0)
			.expect("positive stroke width")
			.round(),
	);
	Vector(ViewBox::new(0.0, 0.0, 120.0, 120.0).expect("positive gallery bounds"))
		.path(path)
		.class("size-32 text-indigo-700")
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
						.text("Choose a mark to see it drawn with views.")
						.build(),
				)
				.with(Choices(&["Rects", "Arc", "Text"], page))
				.with(Sample(
					CANVAS_PAGES[index],
					match index {
						0 => View()
							.class("size-28")
							.child(View().class("absolute top-0 left-0 size-20 bg-indigo-700"))
							.child(View().class("absolute bottom-0 right-0 size-20 bg-orange-400")),
						1 => Outline("M60 16 A44 44 0 1 1 16 60"),
						_ => Text("Aa").class("text-[72px] font-bold text-indigo-700"),
					},
				)),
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
						.text("Compare three shapes drawn with the same stroke.")
						.build(),
				)
				.with(Choices(&SVG_PAGES, page))
				.with(Sample(
					SVG_PAGES[index],
					Outline(match index {
						0 => "M12 26 H108 V94 H12 Z",
						1 => "M60 16 A44 44 0 1 1 60 104 A44 44 0 1 1 60 16 Z",
						_ => "M10 80 C25 -20 95 140 110 40",
					}),
				)),
		)
		.build()
}
