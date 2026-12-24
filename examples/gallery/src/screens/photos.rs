//! A photo library: a segmented header over a scrolling CSS grid of
//! generated photos, with a feature tile spanning two columns and two rows.

use leptoskit::prelude::*;
use leptoskit_native::Color;
use leptoskit_native::FontWeight;
use leptoskit_yoga::GridStyle;
use leptoskit_yoga::TrackSizing;

use crate::ScreenState;
use crate::ui::Label;
use crate::ui::alpha;
use crate::ui::hex;
use crate::ui::type_scale;

struct Palette {
	surface: Color,
	ink: Color,
	muted: Color,
	accent: Color,
	fill: Color,
	line: Color,
}

fn palette() -> Palette {
	Palette {
		surface: hex("#15141c"),
		ink: hex("#fffaf3"),
		muted: hex("#c1becb"),
		accent: hex("#ffcc86"),
		fill: hex("#302e3a"),
		line: hex("#423f4e"),
	}
}

const COLUMNS: usize = 3;

/// One photo, optionally marked as a video with its duration.
#[component]
fn Tile(
	state: &ScreenState,
	photo: usize,
	#[prop(optional_no_strip)] duration: Option<&'static str>,
	#[prop(optional, into)] class: String,
) -> Element {
	View()
		.class(class)
		.child(
			Image(state.assets.photo(photo))
				.accessibility_label(if duration.is_some() { "Video" } else { "Photo" })
				.class("w-full h-full"),
		)
		.children(duration.map(|duration| {
			View()
				.class("absolute right-1.5 bottom-1.5 py-0.5 px-1.5")
				.background(alpha(hex("#000000"), 0.68))
				.class("rounded-[6px]")
				.child(
					Text(duration)
						.class("font-semibold text-[12px]")
						.class("text-[#ffffff]"),
				)
		}))
}

/// A month of photos: a header and a square grid, led by a feature tile.
#[component]
fn Month(
	state: &ScreenState,
	title: &'static str,
	places: &'static str,
	photos: std::ops::Range<usize>,
	colors: &Palette,
) -> Element {
	// The feature spans four cells, adding three to the photo count.
	let rows = (photos.len() + 3).div_ceil(COLUMNS);
	let first = photos.start;
	let rest = photos
		.skip(1)
		.map(|photo| {
			let duration = match photo % 5 {
				2 => Some("0:42"),
				4 => Some("1:08"),
				_ => None,
			};

			Tile(state, photo, duration, String::default())
		})
		.collect::<Fragment>();

	View()
		.class("flex-col")
		.child(
			View()
				.class("flex-row justify-between gap-2 items-center px-4 pt-4 pb-3")
				.child(
					Label::builder()
						.style(type_scale::HEADLINE)
						.color(colors.ink)
						.children(Fragment::new().with(title))
						.build()
						.into_view(),
				)
				.child(
					Label::builder()
						.style(type_scale::FOOTNOTE)
						.color(colors.muted)
						.children(Fragment::new().with(places))
						.build()
						.into_view(),
				),
		)
		.child(
			View()
				.class("grid w-full grid-cols-3 gap-0.5")
				.with_style(|style| {
					style.aspect_ratio = Some(COLUMNS as f32 / rows as f32);
					style.grid = Some(Box::new(GridStyle {
						auto_rows: TrackSizing::Fraction(1.0),
						..GridStyle::default()
					}));
				})
				.child(Tile(state, first, None, "col-span-2 row-span-2".into()))
				.children(Fragment::new().with(rest)),
		)
}

/// The view switcher under the title.
#[component]
fn Segmented(selected: &'static str, colors: &Palette) -> Element {
	let segments = ["Years", "Months", "Days", "All Photos"].map(|segment| {
		let button = Button(segment)
			.font(13.0, FontWeight::Medium)
			.color(colors.ink)
			.class("flex-1 h-11 rounded-[10px]");
		if segment == selected {
			button
				.background(colors.ink)
				.class("min-w-[84px]")
				.color(colors.surface)
				.font(13.0, FontWeight::Semibold)
		} else {
			button.background(alpha(colors.fill, 0.0))
		}
	});

	View()
		.class("flex-row items-center p-0.5")
		.background(colors.fill)
		.class("rounded-[12px]")
		.children(Fragment::new().with(segments))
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
				.class("font-medium text-xs text-center")
				.color(tint),
		)
}

/// The bottom navigation, with the library selected.
#[component]
fn TabBar(colors: &Palette) -> Element {
	View()
		.class("flex-col")
		.background(colors.surface)
		.child(View().background(colors.line).class("h-[1px]"))
		.child(
			View()
				.class("flex-row items-center px-2 pt-2 pb-safe-offset-2")
				.child(Tab(
					"Library",
					"M3 3 H10 V10 H3 Z M14 3 H21 V10 H14 Z M3 14 H10 V21 H3 Z M14 14 H21 V21 H14 Z",
					true,
					colors,
				))
				.child(Tab(
					"For You",
					"M12 3 Q13 11 21 12 Q13 13 12 21 Q11 13 3 12 Q11 11 12 3 Z M19 3 V7 M17 5 H21",
					false,
					colors,
				))
				.child(Tab(
					"Albums",
					"M3 9 H21 V21 H3 Z M5 6 H19 M8 3 H16",
					false,
					colors,
				))
				.child(Tab(
					"Search",
					"M18 10.5 A7.5 7.5 0 1 1 3 10.5 A7.5 7.5 0 1 1 18 10.5 Z M16 16 L21 21",
					false,
					colors,
				)),
		)
}

/// The photos screen.
#[component]
pub fn Screen(state: &ScreenState) -> Element {
	let colors = &palette();

	View()
		.class("flex-col w-full h-full")
		.background(colors.surface)
		.child(
			View()
				.class("flex-col gap-3 px-4 pb-2 pt-safe-offset-4")
				.child(
					View()
						.class("flex-row items-center")
						.child(
							View()
								.class("flex-col flex-1 gap-0.5")
								.child(
									Label::builder()
										.style(type_scale::LARGE_TITLE)
										.color(colors.ink)
										.children(Fragment::new().with("Library"))
										.build()
										.into_view(),
								)
								.child(
									Label::builder()
										.style(type_scale::FOOTNOTE)
										.color(colors.muted)
										.children(Fragment::new().with("1,204 photos · 86 videos"))
										.build()
										.into_view(),
								),
						)
						.child(
							Button("Select")
								.font(type_scale::BODY_STRONG.size, type_scale::BODY_STRONG.weight)
								.color(colors.surface)
								.background(colors.accent)
								.class("py-0 px-4 rounded-[22px] h-11"),
						),
				)
				.child(Segmented("All Photos", colors)),
		)
		.child(
			ScrollView().class("flex-1").child(
				View()
					.class("flex-col pb-6")
					.child(Month(state, "October 2026", "Lagos & Accra", 0..9, colors))
					.child(Month(state, "September 2026", "Cape Coast", 9..15, colors)),
			),
		)
		.child(TabBar(colors))
}
