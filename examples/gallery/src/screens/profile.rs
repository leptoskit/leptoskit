//! A profile card: cover, overlapping avatar, bio, stats, and recent work.

use leptoskit::prelude::*;
use leptoskit_native::Color;
use leptoskit_yoga::Dimension;

use crate::ScreenState;
use crate::ui::Label;
use crate::ui::alpha;
use crate::ui::hex;
use crate::ui::type_scale;

struct Palette {
	surface: Color,
	ink: Color,
	muted: Color,
	line: Color,
	accent: Color,
}

fn palette() -> Palette {
	Palette {
		surface: hex("#ffffff"),
		ink: hex("#111827"),
		muted: hex("#6b7280"),
		line: hex("#e5e7eb"),
		// 4.5:1 or more on its own 10% tint, as the small "PRO" badge is.
		accent: hex("#1d4ed8"),
	}
}

/// One figure in the stats strip.
#[component]
fn Stat(value: &'static str, caption: &'static str, colors: &Palette) -> Element {
	View()
		.class("flex-col flex-1 gap-0.5 items-center")
		.child(
			Label::builder()
				.style(type_scale::HEADLINE)
				.color(colors.ink)
				.children(Fragment::new().with(value))
				.build()
				.into_view(),
		)
		.child(
			Label::builder()
				.style(type_scale::CAPTION)
				.color(colors.muted)
				.children(Fragment::new().with(caption))
				.build()
				.into_view(),
		)
}

/// A vertical rule between stats.
#[component]
fn StatDivider(colors: &Palette) -> Element {
	View().background(colors.line).class("h-7 w-[1px]")
}

/// The pill buttons beside the avatar.
#[component]
fn Action(colors: &Palette, #[prop(optional)] filled: bool, children: Children) -> Element {
	let button = Button("")
		.font(type_scale::BODY_STRONG.size, type_scale::BODY_STRONG.weight)
		.class("py-0 h-9 rounded-[18px] px-[18px]");

	let button = if filled {
		button.background(colors.ink).color(colors.surface)
	} else {
		button
			.background(colors.surface)
			.color(colors.ink)
			.border(1.0, colors.line)
	};

	button.children(children)
}

/// The follow button: filled until the reader follows, then outlined.
#[component]
fn Follow(
	following: bool,
	colors: &Palette,
	on_press: impl Fn() + Send + Sync + 'static,
) -> Element {
	let label = if following { "Following" } else { "Follow" };
	Action(colors, !following, Fragment::new().with(label)).on_press(on_press)
}

/// The name [`ScreenState`] keeps the follow button's state under.
const FOLLOWING: &str = "Following";

/// The profile screen.
#[component]
pub fn Screen(state: &ScreenState) -> Element {
	let colors = palette();
	let assets = &state.assets;
	let colors = &colors;
	let following = state.is_on(FOLLOWING);

	View()
		.class("flex-col w-full h-full")
		.background(colors.surface)
		// The cover runs under the status bar; everything above the tab bar
		// scrolls on short phones.
		.child(
			ScrollView().class("flex-1").child(
				View()
					.class("flex-col pb-5")
					.child(
						Image(assets.cover())
							.aria_hidden(true)
							.class("w-full h-[140px]"),
					)
					.child(
						View()
							.class("flex-col gap-4 px-5")
							// The actions share a band with the lower half of the avatar.
							.child(
								View()
									.class("flex-row gap-2 justify-end items-center pt-3 h-12")
									.child(Action(colors, false, Fragment::new().with("Message")))
									.child(Follow(following, colors, state.toggle(FOLLOWING))),
							)
							.child(
								View()
									.class("flex-col gap-1")
									.child(
										View()
											.class("flex-row gap-2 items-center")
											.child(
												Label::builder()
													.style(type_scale::TITLE)
													.color(colors.ink)
													.children(Fragment::new().with("Amara Okafor"))
													.build()
													.into_view(),
											)
											.child(
												View()
													.class("py-0.5 px-2")
													.background(alpha(colors.accent, 0.1))
													.class("rounded-[6px]")
													.child(
														Label::builder()
															.style(type_scale::EYEBROW)
															.color(colors.accent)
															.children(Fragment::new().with("PRO"))
															.build()
															.into_view(),
													),
											),
									)
									.child(
										Label::builder()
											.style(type_scale::FOOTNOTE)
											.color(colors.muted)
											.children(
												Fragment::new().with("@amara · Product designer"),
											)
											.build()
											.into_view(),
									),
							)
							.child(
								Label::builder()
									.style(type_scale::BODY)
									.color(colors.ink)
									.children(Fragment::new().with(
										"Designing calm software for loud cities. Currently building a field guide to West \
																	 African type foundries, one specimen at a time.",
									))
									.build()
									.into_view(),
							)
							.child(
								Label::builder()
									.style(type_scale::FOOTNOTE)
									.color(colors.muted)
									.children(Fragment::new().with(
										"Lagos, Nigeria  ·  Joined March 2021  ·  amara.design",
									))
									.build()
									.into_view(),
							)
							.child(
								View()
									.class("flex-row items-center py-3 px-0")
									.border(1.0, colors.line)
									.class("rounded-[14px]")
									.child(Stat(
										if following { "1,285" } else { "1,284" },
										"Followers",
										colors,
									))
									.child(StatDivider(colors))
									.child(Stat("312", "Following", colors))
									.child(StatDivider(colors))
									.child(Stat("86", "Projects", colors)),
							)
							.child(
								View()
									.class("flex-row justify-between items-center mt-1")
									.child(
										Label::builder()
											.style(type_scale::HEADLINE)
											.color(colors.ink)
											.children(Fragment::new().with("Recent work"))
											.build()
											.into_view(),
									)
									.child(
										Label::builder()
											.style(type_scale::BODY)
											.color(colors.accent)
											.children(Fragment::new().with("See all"))
											.build()
											.into_view(),
									),
							)
							.child(
								View().class("flex-row gap-2 items-center").children(
									(1..=3)
										.map(|index| {
											Image(assets.photo(index * 4))
												.accessibility_label(format!(
													"Recent work photo {index}"
												))
												.class("flex-1 rounded-[14px] aspect-square")
										})
										.collect::<Fragment>(),
								),
							)
							.child(Mutuals(state, colors)),
					)
					// The avatar straddles the cover's bottom edge, so it sits outside the
					// flow, over both.
					.child(
						View()
							.class("absolute left-5 p-1 w-24 h-24 top-[92px] rounded-[48px]")
							.background(colors.surface)
							.child(
								Image(assets.avatar(0))
									.accessibility_label("Profile photo")
									.class("w-full h-full rounded-[44px]"),
							),
					),
			),
		)
		.child(TabBar(colors))
}

/// Overlapping faces of people you both follow, with a summary.
#[component]
fn Mutuals(state: &ScreenState, colors: &Palette) -> Element {
	const FACE: f32 = 28.0;
	const OVERLAP: f32 = 10.0;
	let faces = (1..=3)
		.map(|index| {
			View()
				.class("absolute top-0")
				.with_style(|style| {
					style.inset.left = Dimension::Points((index - 1) as f32 * (FACE - OVERLAP));
				})
				.class("p-0.5 w-7 h-7")
				.background(colors.surface)
				.class("rounded-[14px]")
				.child(
					Image(state.assets.avatar(index))
						.aria_hidden(true)
						.class("w-full h-full rounded-[12px]"),
				)
		})
		.collect::<Fragment>();

	View()
		.class("flex-row gap-2 items-center")
		.child(
			View()
				.class("w-16 h-7")
				.children(Fragment::new().with(faces)),
		)
		.child(
			Label::builder()
				.style(type_scale::FOOTNOTE)
				.color(colors.muted)
				.class("flex-1")
				.children(Fragment::new().with("Followed by Kemi, Tolu, and 12 others"))
				.build()
				.into_view(),
		)
}

/// One destination in the tab bar.
#[component]
fn Tab(
	title: &'static str,
	icon: Element,
	#[prop(optional)] selected: bool,
	colors: &Palette,
) -> Element {
	let tint = if selected { colors.ink } else { colors.muted };
	View()
		.class("flex-col flex-1 gap-1 items-center")
		.child(icon.opacity(if selected { 1.0 } else { 0.7 }))
		.child(
			Label::builder()
				.style(type_scale::CAPTION)
				.color(tint)
				.class("text-center")
				.children(Fragment::new().with(title))
				.build()
				.into_view(),
		)
}

/// The bottom navigation, with the profile tab selected.
#[component]
fn TabBar(colors: &Palette) -> Element {
	let outline = |radius: f32| {
		View()
			.class("w-[22px] h-[22px]")
			.corner_radius(radius)
			.border(2.0, colors.muted)
	};
	View()
		.class("flex-col")
		.child(View().background(colors.line).class("h-[1px]"))
		.child(
			View()
				.class("flex-row items-center px-2 pt-2 pb-safe-offset-2")
				.child(Tab("Home", outline(6.0), false, colors))
				.child(Tab("Search", outline(11.0), false, colors))
				.child(Tab("Inbox", outline(4.0), false, colors))
				.child(Tab(
					"Profile",
					View()
						.class("w-[22px] h-[22px] rounded-[11px]")
						.background(colors.ink),
					true,
					colors,
				)),
		)
}
