//! Fieldnotes, Markdown, type, and text flow.

use leptoskit::prelude::*;

use crate::frame::Card;
use crate::frame::Choice;
use crate::frame::Choices;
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

	let specimen = match index {
		0 => "font-serif text-3xl font-bold",
		1 => "text-lg leading-relaxed",
		_ => "text-4xl font-bold tracking-tight",
	};

	Frame::builder()
		.title("Type tour")
		.children(
			Fragment::new()
				.with(
					Note::builder()
						.text("Compare the same line in three type styles.")
						.build(),
				)
				.with(Choices(&FACES, face))
				.with(
					Card()
						.child(Text(FACES[index]).class("text-sm font-semibold text-indigo-700"))
						.child(
							Text("The quick brown fox").class(format!("{specimen} text-slate-900")),
						),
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
				.with(Choices(&["Balls", "Dragon", "Masonry", "Spread"], study))
				.with(
					Card()
						.child(Text(STUDIES[index]).class("text-sm font-semibold text-slate-900"))
						.child(match index {
							0 => View()
								.class("flex-row gap-3 items-center")
								.child(View().class("size-12 rounded-full bg-indigo-600"))
								.child(
									Text("A line finds its way between two suns.")
										.class("flex-1 font-serif text-base text-indigo-900"),
								)
								.child(View().class("size-8 rounded-full bg-orange-400")),
							1 => View()
								.class("flex-row gap-3")
								.child(Text("🐉").class("text-4xl"))
								.child(
									Text("A dragon guards the edge of the page.")
										.class("flex-1 font-serif text-lg"),
								),
							2 => View()
								.class("flex-row gap-2")
								.child(
									Text("Morning light over the bay")
										.class("flex-1 bg-indigo-100 p-3"),
								)
								.child(Text("Dusk").class("flex-1 self-start bg-orange-100 p-3")),
							_ => {
								View()
									.class("flex-row gap-3")
									.child(Text("The Bay").class(
										"flex-1 font-serif text-3xl font-bold text-indigo-900",
									))
									.child(
										Text("At dusk the ferries turn for home.")
											.class("flex-1 text-sm"),
									)
							}
						}),
				),
		)
		.build()
}
