//! A chat thread: grouped bubbles that wrap to three quarters of the width,
//! a photo message, a typing indicator, and a composer.

use leptoskit::prelude::*;
use leptoskit_native::Color;
use leptoskit_native::Role;
use leptoskit_yoga::Align;

use crate::ScreenState;
use crate::ui::Circle;
use crate::ui::Label;
use crate::ui::hex;
use crate::ui::type_scale;

struct Palette {
	surface: Color,
	ink: Color,
	muted: Color,
	line: Color,
	accent: Color,
	incoming: Color,
	online: Color,
}

fn palette() -> Palette {
	Palette {
		surface: hex("#ffffff"),
		ink: hex("#102a2b"),
		// Secondary text at 4.8:1 or more, on the page and in a bubble.
		muted: hex("#516566"),
		line: hex("#d6e3e0"),
		accent: hex("#086861"),
		incoming: hex("#edf4f2"),
		online: hex("#138559"),
	}
}

/// Who sent a message.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sender {
	Them,
	Me,
}

/// One entry in the thread.
enum Message {
	Text(Sender, &'static str),
	Photo(Sender, usize),
}

impl Message {
	fn sender(&self) -> Sender {
		match self {
			Self::Text(sender, _) | Self::Photo(sender, _) => *sender,
		}
	}
}

const THREAD: [Message; 7] = [
	Message::Text(
		Sender::Them,
		"Are you still coming to the type walk on Saturday?",
	),
	Message::Text(
		Sender::Them,
		"Kwame says the Accra foundry is opening its archive room for us 👀",
	),
	Message::Text(Sender::Me, "Yes! Wouldn't miss it."),
	Message::Text(
		Sender::Me,
		"I'm bringing the specimen book so we can compare the old wood type against the scans.",
	),
	Message::Photo(Sender::Me, 3),
	Message::Text(
		Sender::Them,
		"That cover is beautiful. Meet at the gate at 10?",
	),
	Message::Text(Sender::Me, "10 works. I'll save you a coffee ☕️"),
];

fn align_for(sender: Sender) -> Align {
	match sender {
		Sender::Them => Align::FlexStart,
		Sender::Me => Align::FlexEnd,
	}
}

/// One message, aligned to its sender's side.
#[component]
fn Bubble(message: &Message, state: &ScreenState, colors: &Palette) -> Element {
	let sender = message.sender();

	match message {
		Message::Text(_, text) => {
			let (background, foreground) = match sender {
				Sender::Them => (colors.incoming, colors.ink),
				Sender::Me => (colors.accent, colors.surface),
			};

			View()
				.with_style(|style| style.align_self = align_for(sender))
				.class("py-2.5 px-3.5 max-w-[75%]")
				.background(background)
				.class("rounded-[18px]")
				.child(
					Label::builder()
						.style(type_scale::BODY)
						.color(foreground)
						.children(Fragment::new().with(*text))
						.build()
						.into_view(),
				)
		}
		Message::Photo(_, photo) => Image(state.assets.photo(*photo))
			.accessibility_label("Photo")
			.with_style(|style| style.align_self = align_for(sender))
			.class("w-[196px] h-[196px] rounded-[18px]"),
	}
}

/// Three dots in an incoming bubble, announced as a polite live region.
#[component]
fn Typing(colors: &Palette) -> Element {
	View()
		.class("flex-row gap-1 items-center self-start p-3.5")
		.background(colors.incoming)
		.class("rounded-[18px]")
		.role(Role::Status)
		.aria_label("Typing")
		.child(
			Circle::builder()
				.diameter(8.0)
				.color(colors.muted)
				.class("opacity-[0.9]")
				.build()
				.into_view(),
		)
		.child(
			Circle::builder()
				.diameter(8.0)
				.color(colors.muted)
				.class("opacity-[0.6]")
				.build()
				.into_view(),
		)
		.child(
			Circle::builder()
				.diameter(8.0)
				.color(colors.muted)
				.class("opacity-[0.35]")
				.build()
				.into_view(),
		)
}

#[component]
fn Thread(state: &ScreenState, colors: &Palette) -> Element {
	let mut previous: Option<Sender> = None;
	let bubbles = THREAD
		.iter()
		.map(|message| {
			let bubble = Bubble(message, state, colors);
			// A change of sender opens a new group with more space above it.
			let opens_group = previous.is_some_and(|sender| sender != message.sender());
			previous = Some(message.sender());
			if opens_group {
				bubble.class("mt-2")
			} else {
				bubble
			}
		})
		.collect::<Fragment>();

	View()
		.class("flex-col gap-1 py-4 px-4")
		.child(
			View().class("pb-2").child(
				Label::builder()
					.style(type_scale::CAPTION)
					.color(colors.muted)
					.class("text-center")
					.children(Fragment::new().with("Today 9:41"))
					.build()
					.into_view(),
			),
		)
		.children(Fragment::new().with(bubbles))
		.child(
			Label::builder()
				.style(type_scale::CAPTION)
				.color(colors.muted)
				.class("self-end mt-1")
				.children(Fragment::new().with("Read 9:44"))
				.build()
				.into_view(),
		)
		.child(Typing(colors).class("mt-2"))
}

/// Decorative call controls in the contact strip.
#[component]
fn HeaderAction(colors: &Palette, path: &'static str) -> Element {
	let tint = colors.accent;
	View()
		.class("size-11 rounded-[22px] justify-center items-center")
		.background(colors.incoming)
		.child(
			Vector(ViewBox::new(0.0, 0.0, 24.0, 24.0).expect("valid icon bounds"))
				.path(
					VectorPath::new(PathData::parse(path).expect("valid icon path")).stroke(
						Stroke::new(tint, 1.8)
							.expect("positive stroke width")
							.round(),
					),
				)
				.class("size-[22px]"),
		)
}

#[component]
fn Header(state: &ScreenState, colors: &Palette) -> Element {
	View()
		.class("flex-col")
		.child(
			View()
				.class("flex-row gap-2 items-center px-3 pb-3 pt-safe-offset-3")
				.child(
					Text("‹")
						.class("font-normal text-[34px]")
						.color(colors.accent),
				)
				.child(
					Image(state.assets.avatar(1))
						.aria_hidden(true)
						.class("w-10 h-10 rounded-[20px]"),
				)
				.child(
					View()
						.class("flex-col flex-1 gap-0.5")
						.child(
							Label::builder()
								.style(type_scale::HEADLINE)
								.color(colors.ink)
								.children(Fragment::new().with("Kemi Adeyemi"))
								.build()
								.into_view(),
						)
						.child(
							View()
								.class("flex-row gap-1.5 items-center")
								.child(
									Circle::builder()
										.diameter(7.0)
										.color(colors.online)
										.build()
										.into_view(),
								)
								.child(
									Label::builder()
										.style(type_scale::CAPTION)
										.color(colors.muted)
										.children(Fragment::new().with("Active now"))
										.build()
										.into_view(),
								),
						),
				)
				.child(HeaderAction(
					colors,
					"M3 6 H15 V18 H3 Z M15 10 L21 6 V18 L15 14",
				))
				.child(HeaderAction(
					colors,
					"M21 12 A9 9 0 1 1 3 12 A9 9 0 1 1 21 12 Z M11 11 H12 V16 M11 16 H13 M12 7.5 V8",
				)),
		)
		.child(View().background(colors.line).class("h-[1px]"))
}

#[component]
fn Composer(state: &ScreenState, colors: &Palette) -> Element {
	View()
		.class("flex-col")
		.child(View().background(colors.line).class("h-[1px]"))
		.child(
			View()
				.class("flex-row gap-2 items-center px-3 pt-3 pb-safe-offset-3")
				.child(
					Button("+")
						.accessibility_label("Add an attachment")
						.class("font-normal text-[24px]")
						.color(colors.accent)
						.background(colors.incoming)
						.class("size-11 rounded-[22px]"),
				)
				.child(
					View()
						.class("flex-row flex-1 items-center px-3.5 h-11")
						.background(colors.incoming)
						.class("rounded-[22px]")
						.child(
							TextInput()
								.value(state.draft("Message"))
								.placeholder("Message")
								.accessibility_label("Message")
								.on_change(state.set_draft("Message"))
								.font(type_scale::BODY.size, type_scale::BODY.weight)
								.color(colors.ink)
								.class("bg-[#00000000]")
								.class("flex-1 h-11"),
						),
				)
				.child(
					Button("↑")
						.accessibility_label("Send message")
						.class("font-bold text-[22px]")
						.color(colors.surface)
						.background(colors.accent)
						.class("size-11 rounded-[22px]"),
				),
		)
}

/// The chat screen.
#[component]
pub fn Screen(state: &ScreenState) -> Element {
	let colors = &palette();
	View()
		.class("flex-col w-full h-full")
		.background(colors.surface)
		.child(Header(state, colors))
		.child(ScrollView().class("flex-1").child(Thread(state, colors)))
		.child(Composer(state, colors))
}
