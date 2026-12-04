//! Fieldnotes, Markdown, type, and text flow.

use leptoskit::prelude::*;

use crate::frame::Card;
use crate::frame::Choice;
use crate::frame::Frame;
use crate::frame::Note;

const NOTES: [(&str, bool); 3] = [("Pier 42", true), ("Reading list", false), ("Keys", true)];

/// A local notebook: pins, and a filter that keeps them.
#[component]
pub fn Fieldnotes() -> Element {
	let pins = remember(|| true);
	let pinned = pins.get();
	let show = move || pins.set(!pins.get_untracked());
	let filter = if pinned {
		"Showing pins"
	} else {
		"Showing all"
	};
	Frame::builder()
		.title("Fieldnotes")
		.children(
			Fragment::new()
				.with(
					Note::builder()
						.text("Notes kept on the device. Pins stay when you ask for them.")
						.build(),
				)
				.with(Choice::builder().label(filter).on_press(show).build())
				.with(
					NOTES
						.into_iter()
						.filter(|(_, pin)| !pinned || *pin)
						.map(|(title, pin)| {
							let badge = if pin { "Pinned" } else { "Loose" };
							Card()
								.child(Text(title).class("text-sm font-semibold text-slate-900"))
								.child(Text(badge).class("text-xs text-slate-500"))
						})
						.collect::<Fragment>(),
				),
		)
		.build()
}

/// A Markdown reader for one short document.
#[component]
pub fn Markdown() -> Element {
	Frame::builder()
		.title("Markdown")
		.children(
			Fragment::new()
				.with(
					Note::builder()
						.text("Opens a file and shows it. This one is the sample chapter.")
						.build(),
				)
				.with(
					Card()
						.child(Text("Chapter 1").class("text-base font-semibold text-slate-900"))
						.child(Text("Write the view once.").class("text-sm text-slate-700"))
						.child(
							Text("let ready = true;").class("text-xs font-semibold text-slate-500"),
						),
				),
		)
		.build()
}

const FACES: [&str; 3] = ["News", "Text", "Display"];

/// Phone screens as a type specimen.
#[component]
pub fn TypeTour() -> Element {
	let face = remember(|| 0_usize);
	let index = face.get();
	Frame::builder()
		.title("Type tour")
		.children(
			Fragment::new()
				.with(
					Note::builder()
						.text("Three faces, set as a specimen. No script runs this screen.")
						.build(),
				)
				.with(
					View()
						.class("flex-row flex-wrap gap-2")
						.child(
							Choice::builder()
								.label("News")
								.on_press(move || face.set(0))
								.build()
								.into_view(),
						)
						.child(
							Choice::builder()
								.label("Text")
								.on_press(move || face.set(1))
								.build()
								.into_view(),
						)
						.child(
							Choice::builder()
								.label("Display")
								.on_press(move || face.set(2))
								.build()
								.into_view(),
						),
				)
				.with(
					Card()
						.child(Text(FACES[index]).class("text-2xl font-bold text-slate-900"))
						.child(Text("The quick brown fox").class("text-sm text-slate-600")),
				),
		)
		.build()
}

/// Text beside shapes, the way `shape-outside` would wrap it.
#[component]
pub fn Textflow() -> Element {
	let orb = remember(|| 0_usize);
	let index = orb.get();
	Frame::builder()
		.title("Textflow")
		.children(
			Fragment::new()
				.with(
					Note::builder()
						.text("Text beside a shape. Nudge the orb and the column stays.")
						.build(),
				)
				.with(
					View()
						.class("flex-row gap-3 items-center")
						.child(View().class("w-[72px] h-[72px] rounded-full bg-indigo-500"))
						.child(
							Text("The sentence keeps its place while the orb moves.")
								.class("flex-1 text-sm text-slate-700"),
						),
				)
				.with(Text(format!("Orb {index}")).class("text-sm font-semibold text-slate-900"))
				.with(
					Choice::builder()
						.label("Nudge orb")
						.on_press(move || orb.update(|value| *value += 1))
						.build(),
				),
		)
		.build()
}

const STUDIES: [&str; 4] = [
	"Text around balls",
	"A dragon in the margin",
	"Masonry of captions",
	"A magazine spread",
];

/// Typography studies: pick one and read what it is about.
#[component]
pub fn Reflow() -> Element {
	let study = remember(|| 0_usize);
	let index = study.get();
	Frame::builder()
		.title("Reflow")
		.children(
			Fragment::new()
				.with(
					Note::builder()
						.text("Seven studies of type. Four of them fit this phone.")
						.build(),
				)
				.with(
					View()
						.class("flex-row flex-wrap gap-2")
						.child(
							Choice::builder()
								.label("Balls")
								.on_press(move || study.set(0))
								.build()
								.into_view(),
						)
						.child(
							Choice::builder()
								.label("Dragon")
								.on_press(move || study.set(1))
								.build()
								.into_view(),
						)
						.child(
							Choice::builder()
								.label("Masonry")
								.on_press(move || study.set(2))
								.build()
								.into_view(),
						)
						.child(
							Choice::builder()
								.label("Spread")
								.on_press(move || study.set(3))
								.build()
								.into_view(),
						),
				)
				.with(
					Card()
						.child(Text(STUDIES[index]).class("text-sm font-semibold text-slate-900")),
				),
		)
		.build()
}
