//! The counter, polished: a daily tap goal in the leptoskit brand palette.

use leptoskit::prelude::*;
use leptoskit_native::Color;
use leptoskit_yoga::Dimension;

use crate::ScreenState;
use crate::ui::Label;
use crate::ui::alpha;
use crate::ui::hex;
use crate::ui::type_scale;

/// The daily goal the progress bar fills toward.
pub const GOAL: i32 = 20;

struct Palette {
	paper: Color,
	ink: Color,
	muted: Color,
	ember: Color,
	mint: Color,
	/// Mint dark enough for text: 5.3:1 on the card, where the bar's mint
	/// is 2.3:1.
	mint_text: Color,
	card: Color,
}

fn palette() -> Palette {
	let ink = hex("#16111f");
	Palette {
		paper: hex("#faf6f0"),
		ink,
		// Every word on the screen holds 4.5:1 or more: muted text at 5.6:1,
		// white on the ember button at 5.6:1.
		muted: alpha(ink, 0.65),
		ember: hex("#c8243f"),
		mint: hex("#14bf9b"),
		mint_text: hex("#0b7a63"),
		card: hex("#ffffff"),
	}
}

/// The counter screen.
#[component]
pub fn Screen(state: &ScreenState) -> Element {
	let colors = palette();
	let count = state.count();
	let progress = (count as f32 / GOAL as f32).clamp(0.0, 1.0);
	let remaining = (GOAL - count).max(0);
	let status = if remaining == 0 {
		"Goal reached. Nicely done.".to_owned()
	} else if remaining == 1 {
		"1 tap to go".to_owned()
	} else {
		format!("{remaining} taps to go")
	};

	// The spacers center the hero on tall phones; short ones scroll instead.
	ScrollView()
		.class("w-full h-full")
		.background(colors.paper)
		.child(
			View()
				.class("flex-col gap-6 px-6 min-h-full pt-safe-offset-4 pb-safe-offset-4")
				.child(
					View()
						.class("flex-col gap-1")
						.child(Label(
							type_scale::EYEBROW,
							colors.ember,
							String::new(),
							Fragment::new().with("LEPTOSKIT"),
						))
						.child(Label(
							type_scale::LARGE_TITLE,
							colors.ink,
							String::new(),
							Fragment::new().with("Daily taps"),
						)),
				)
				.child(View().class("flex-1"))
				.child(
					View()
						.class("flex-col gap-2 items-center py-8 px-6")
						.background(colors.card)
						.class("rounded-[28px]")
						.border(1.0, alpha(colors.ink, 0.08))
						.child(Label(
							type_scale::EYEBROW,
							colors.muted,
							String::new(),
							Fragment::new().with("TODAY"),
						))
						.child(
							Text(count.to_string())
								.class("font-bold text-[112px]")
								.color(colors.ink),
						)
						.child(Label(
							type_scale::BODY,
							colors.muted,
							String::new(),
							Fragment::new().with(status),
						))
						.child(
							View()
								.class("flex-col gap-2 self-stretch pt-4")
								.child(
									View()
										.class("h-2")
										.background(alpha(colors.ink, 0.07))
										.class("rounded-[4px]")
										.child(
											View()
												.background(colors.mint)
												.class("h-full rounded-[4px]")
												.with_style(move |style| {
													style.width = Dimension::Percent(progress);
												}),
										),
								)
								.child(
									View()
										.class("flex-row justify-between items-center")
										.child(
											Label::builder()
												.style(type_scale::FOOTNOTE)
												.color(colors.muted)
												.children(
													Fragment::new()
														.with(count)
														.with(" of ")
														.with(GOAL),
												)
												.build()
												.into_view(),
										)
										.child(
											Label::builder()
												.style(type_scale::FOOTNOTE)
												.color(colors.mint_text)
												.children(
													Fragment::new()
														.with((progress * 100.0).round())
														.with("%"),
												)
												.build()
												.into_view(),
										),
								),
						),
				)
				.child(View().class("flex-1"))
				.child(
					View()
						.class("flex-row gap-3 items-center")
						.child(
							Button("−")
								.accessibility_label("Remove one")
								.class("font-medium text-[28px]")
								.color(colors.ink)
								.background(colors.card)
								.border(1.0, alpha(colors.ink, 0.12))
								.class("w-16 h-16 rounded-[32px]")
								.on_press(state.adjust_count(-1)),
						)
						.child(
							Button("Add one")
								.class("font-semibold text-[17px]")
								.class("text-[#ffffff]")
								.background(colors.ember)
								.class("flex-1 h-16 rounded-[32px]")
								.on_press(state.adjust_count(1)),
						),
				)
				.child(
					Button("Reset")
						.font(type_scale::BODY_STRONG.size, type_scale::BODY_STRONG.weight)
						.color(colors.muted)
						.background(Color::rgba(0, 0, 0, 0))
						.class("h-11")
						.on_press(state.reset_count()),
				)
				.child(
					Label::builder()
						.style(type_scale::CAPTION)
						.color(colors.muted)
						.class("text-center")
						.children(Fragment::new().with("One leptoskit screen, on every platform"))
						.build()
						.into_view(),
				),
		)
}
