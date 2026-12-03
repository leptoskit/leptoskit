//! Stress screens, fixtures, and the Windows desk.

use leptoskit::prelude::*;
use leptoskit::virtual_list::Axis;
use leptoskit::virtual_list::VirtualList;
use leptoskit::virtual_list::VirtualOptions;
use leptoskit::virtual_list::Virtualizer;

use crate::frame::Card;
use crate::frame::Choice;
use crate::frame::Frame;
use crate::frame::Note;

/// A window into a hundred thousand messages.
#[component]
pub fn MessagesStress() -> Element {
	let mut virtualizer = Virtualizer::new(VirtualOptions::fixed(100_000, 44.0).with_overscan(2));
	virtualizer.set_viewport(640.0);
	let list = VirtualList(
		&virtualizer,
		Axis::Vertical,
		|_| {},
		|item| {
			let label = format!("Message {}", item.index + 1);
			Text(label).class("h-8 px-1 text-sm text-slate-900")
		},
	)
	.expect("a fixed row is a valid estimate");
	Frame::builder()
		.title("Messages stress")
		.children(
			Fragment::new()
				.with(
					Note::builder()
						.text("100,000 messages. The window is the only thing built.")
						.build(),
				)
				.with(
					View()
						.class("h-[240px]")
						.children(Fragment::new().with(list)),
				),
		)
		.build()
}

/// One hundred and twenty-eight requests, finished together.
#[component]
pub fn CompletionStorm() -> Element {
	let done = remember(|| false);
	let finished = done.get();
	let status = if finished { "Done" } else { "Waiting" };
	Frame::builder()
		.title("Completion storm")
		.children(
			Fragment::new()
				.with(
					Note::builder()
						.text("128 requests. Eight of them stand in for the rest.")
						.build(),
				)
				.with(
					Choice::builder()
						.label("Run")
						.on_press(move || done.set(true))
						.build(),
				)
				.with(Text(status).class("text-sm font-semibold text-slate-900"))
				.with(Text("128 slots").class("text-xs text-slate-500")),
		)
		.build()
}

/// A stand-in for a 4 MiB document: the shape, not the bytes.
#[component]
pub fn MarkdownStress() -> Element {
	Frame::builder()
		.title("Markdown stress")
		.children(
			Fragment::new()
				.with(
					Note::builder()
						.text("A 4 MiB document. This screen shows the first slices.")
						.build(),
				)
				.with(
					Card()
						.child(Text("Paragraph · the opening").class("text-sm text-slate-900"))
						.child(Text("Code · a fenced block").class("text-sm text-slate-900"))
						.child(Text("Table · three columns").class("text-sm text-slate-900")),
				),
		)
		.build()
}

/// The native-module seam, as a panel the host would fill.
#[component]
pub fn NativeFixture() -> Element {
	let ready = remember(|| false);
	let on = ready.get();
	Frame::builder()
		.title("Native fixture")
		.children(
			Fragment::new()
				.with(
					Note::builder()
						.text("A hyphenated tag. The host draws the module inside it.")
						.build(),
				)
				.with(
					Card()
						.child(Text("exact-map").class("text-sm font-semibold text-slate-900"))
						.child(
							Text(if on { "Module ready" } else { "Waiting" })
								.class("text-sm text-slate-600"),
						)
						.child(
							Choice::builder()
								.label("Attach")
								.on_press(move || ready.set(true))
								.build()
								.into_view(),
						),
				),
		)
		.build()
}

const AUTH_STEPS: [&str; 3] = ["PAR", "DPoP", "PKCE"];

/// The OAuth steps, advanced one at a time.
#[component]
pub fn AuthFixture() -> Element {
	let step = remember(|| 0_usize);
	let index = step.get();
	Frame::builder()
		.title("Auth fixture")
		.children(
			Fragment::new()
				.with(
					Note::builder()
						.text("PAR, DPoP, and PKCE, against a local server in the original.")
						.build(),
				)
				.with(
					Card()
						.child(
							Text(AUTH_STEPS[index]).class("text-base font-semibold text-slate-900"),
						)
						.child(
							Choice::builder()
								.label("Continue")
								.on_press(move || step.set((index + 1) % AUTH_STEPS.len()))
								.build()
								.into_view(),
						),
				),
		)
		.build()
}

/// Native controls over a Contract-shaped desk.
#[component]
pub fn WindowsDesk() -> Element {
	let armed = remember(|| false);
	let on = armed.get();
	Frame::builder()
		.title("Windows desk")
		.children(
			Fragment::new()
				.with(
					Note::builder()
						.text("A button and a switch, the controls a Win32 desk draws.")
						.build(),
				)
				.with(
					Card()
						.child(
							Text(if on { "Armed" } else { "Idle" }).class("text-sm text-slate-900"),
						)
						.child(
							Choice::builder()
								.label("Arm")
								.on_press(move || armed.set(true))
								.build()
								.into_view(),
						),
				),
		)
		.build()
}
