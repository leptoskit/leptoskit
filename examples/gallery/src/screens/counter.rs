//! A daily tap goal with a tally that fills one mark per tap.

use leptoskit::prelude::*;
use leptoskit_native::Color;

use crate::ScreenState;
use crate::ui::alpha;
use crate::ui::hex;

/// The daily goal the tally fills toward.
pub const GOAL: i32 = 20;

/// One mark per tap, including an empty track when the count is reset.
#[component]
fn Tally(count: i32, mint: Color, track: Color) -> Element {
	let marks = (0..GOAL).map(|index| {
		View()
			.class("flex-1 h-8 rounded-[4px]")
			.background(if index < count { mint } else { track })
	});

	View()
		.class("flex-row gap-1 self-stretch")
		.aria_hidden(true)
		.children(marks.collect::<Fragment>())
}

/// The counter screen.
#[component]
pub fn Screen(state: &ScreenState) -> Element {
	let ink = hex("#211932");
	let paper = hex("#faf5ed");
	let ember = hex("#c8243f");
	let mint = hex("#58e3bc");
	let white = hex("#ffffff");
	let muted = hex("#62596c");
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

	// Keep the full canvas opaque on hosts with a transparent scroll viewport.
	ScrollView().class("w-full h-full").background(paper).child(
		View()
			.class("flex-col gap-4 px-5 min-h-full pt-safe-offset-6 pb-safe-offset-5")
			.background(paper)
			.child(
				View()
					.class("gap-1")
					.child(Text("LEPTOSKIT").class("text-xs font-bold").color(ember))
					.child(Text("Daily taps").class("text-[34px] font-bold").color(ink)),
			)
			.child(View().class("flex-1"))
			.child(
				View()
					.class("gap-3 items-center py-9 px-5 rounded-[32px]")
					.background(ink)
					.child(Text("TODAY").class("text-sm font-bold").color(mint))
					.child(
						Text(count.to_string())
							.class("font-bold text-center")
							.class(match count {
								0..=99 => "text-[124px]",
								100..=999 => "text-[96px]",
								1_000..=99_999 => "text-[64px]",
								_ => "text-[32px]",
							})
							.color(white),
					)
					.child(Text(status).class("text-[18px] font-medium").color(white))
					.child(
						View()
							.class("gap-3 self-stretch pt-7")
							.child(Tally(count, mint, hex("#493f59")))
							.child(
								View()
									.class("flex-row justify-between items-center")
									.child(
										Text(format!("{count} of {GOAL}"))
											.class("text-[15px] font-medium")
											.color(white),
									)
									.child(
										Text(format!("{:.0}%", progress * 100.0))
											.class("text-[15px] font-bold")
											.color(mint),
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
							.class("font-medium text-[32px] w-[72px] h-[72px] rounded-[36px]")
							.color(ink)
							.background(white)
							.border(1.0, alpha(ink, 0.16))
							.on_press(state.adjust_count(-1)),
					)
					.child(
						Button("Add one")
							.class("font-bold text-[19px] flex-1 h-[72px] rounded-[36px]")
							.color(white)
							.background(ember)
							.on_press(state.adjust_count(1)),
					),
			)
			.child(
				Button("Reset")
					.class("self-center px-5 h-11 rounded-[22px] text-[15px] font-semibold")
					.color(ink)
					.background(white)
					.border(1.0, alpha(ink, 0.16))
					.on_press(state.reset_count()),
			)
			.child(
				Text("One leptoskit screen, on every platform")
					.class("text-[13px] text-center")
					.color(muted),
			),
	)
}
