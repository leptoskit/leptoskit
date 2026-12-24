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
		ink: hex("#25172e"),
		muted: hex("#675a6d"),
		line: hex("#dcd3df"),
		// 4.5:1 or more on its own 10% tint, as the small "PRO" badge is.
		accent: hex("#922452"),
	}
}

/// One figure in the stats strip.
#[component]
fn Stat(value: &'static str, caption: &'static str, colors: &Palette) -> Element {
	View()
		.class("flex-col flex-1 gap-1 items-center")
		.child(
			Label::builder()
				.style(type_scale::TITLE)
				.color(colors.ink)
				.children(Fragment::new().with(value))
				.build()
				.into_view(),
		)
		.child(
			Label::builder()
				.style(type_scale::FOOTNOTE)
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

/// The profile's follower, following, and project counts.
#[component]
fn Stats(following: bool, colors: &Palette) -> Element {
	View()
		.class("flex-row items-center py-4")
		.background(alpha(colors.accent, 0.055))
		.class("rounded-[18px]")
		.child(Stat(
			if following { "1,285" } else { "1,284" },
			"Followers",
			colors,
		))
		.child(StatDivider(colors))
		.child(Stat("312", "Following", colors))
		.child(StatDivider(colors))
		.child(Stat("86", "Projects", colors))
}

/// The pill buttons beside the avatar.
#[component]
fn Action(colors: &Palette, #[prop(optional)] filled: bool, children: Children) -> Element {
	let button = Button("")
		.font(type_scale::BODY_STRONG.size, type_scale::BODY_STRONG.weight)
		.class("flex-1 py-0 h-11 rounded-[22px]");

	let button = if filled {
		button.background(colors.accent).color(colors.surface)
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
							.class("w-full h-[156px]"),
					)
					.child(
						View()
							.class("flex-col gap-5 px-4")
							// Reserve the avatar and a gutter even when Follow becomes Following.
							.child(
								View()
									.class("flex-row gap-2 items-center pt-3 pl-[104px]")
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
													.class("text-[26px]")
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
									.class("text-[16px]")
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
							.child(Stats(following, colors))
							.child(
								View()
									.class("flex-row justify-between items-center mt-1")
									.child(
										Label::builder()
											.style(type_scale::TITLE)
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
								View().class("flex-row gap-2.5 items-center").children(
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
							.class("absolute left-4 p-1 w-24 h-24 top-[108px] rounded-[48px]")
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
	path: &'static str,
	#[prop(optional)] selected: bool,
	colors: &Palette,
) -> Element {
	let tint = if selected {
		colors.accent
	} else {
		colors.muted
	};

	let icon = Vector(ViewBox::new(0.0, 0.0, 24.0, 24.0).expect("valid icon bounds"))
		.path(
			VectorPath::new(PathData::parse(path).expect("valid icon path")).stroke(
				Stroke::new(tint, 1.8)
					.expect("positive stroke width")
					.round(),
			),
		)
		.class("size-6");

	View()
		.class("flex-col flex-1 gap-1 items-center justify-center min-h-11")
		.child(icon)
		.child(
			Text(title)
				.class("text-xs text-center")
				.class(if selected { "font-bold" } else { "font-medium" })
				.color(tint),
		)
}

/// The bottom navigation, with the profile tab selected.
#[component]
fn TabBar(colors: &Palette) -> Element {
	View()
		.class("flex-col")
		.child(View().background(colors.line).class("h-[1px]"))
		.child(
			View()
				.class("flex-row items-center px-2 pt-2 pb-safe-offset-2")
				.child(Tab(
					"Home",
					"M3 10 L12 3 L21 10 V21 H15 V14 H9 V21 H3 Z",
					false,
					colors,
				))
				.child(Tab(
					"Search",
					"M18 10.5 A7.5 7.5 0 1 1 3 10.5 A7.5 7.5 0 1 1 18 10.5 Z M16 16 L21 21",
					false,
					colors,
				))
				.child(Tab(
					"Inbox",
					"M3 13 L6 4 H18 L21 13 V20 H3 Z M3 13 H8 L10 16 H14 L16 13 H21",
					false,
					colors,
				))
				.child(Tab(
					"Profile",
					"M16 7 A4 4 0 1 1 8 7 A4 4 0 1 1 16 7 Z M4 21 C4 12 20 12 20 21 Z",
					true,
					colors,
				)),
		)
}
