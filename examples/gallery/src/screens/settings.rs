//! A settings list with grouped rows and controlled platform switches.

use leptoskit::prelude::*;
use leptoskit_native::Color;

use crate::ScreenState;
use crate::ui::Label;
use crate::ui::hex;
use crate::ui::type_scale;

struct Palette {
	canvas: Color,
	group: Color,
	ink: Color,
	muted: Color,
	separator: Color,
	chevron: Color,
}

fn palette() -> Palette {
	Palette {
		canvas: hex("#eef1f6"),
		group: hex("#ffffff"),
		ink: hex("#111c2d"),
		// Secondary text at 4.7:1 or more on its grouped background.
		muted: hex("#535f72"),
		separator: hex("#e3e3e6"),
		// A row's chevron holds the 3:1 an icon needs.
		chevron: hex("#788398"),
	}
}

/// What sits at the trailing edge of a row.
#[derive(Clone, Copy)]
enum Accessory {
	/// A value and a disclosure chevron.
	Value(&'static str),
	/// Only a disclosure chevron.
	Disclosure,
	/// An on/off switch bound to a named setting.
	Switch(&'static str),
}

/// Decorative line art shared by the search field and row icons.
#[component]
fn Glyph(path: &'static str, tint: Color) -> Element {
	Vector(ViewBox::new(0.0, 0.0, 24.0, 24.0).expect("valid icon bounds"))
		.path(
			VectorPath::new(PathData::parse(path).expect("valid icon path")).stroke(
				Stroke::new(tint, 1.8)
					.expect("positive stroke width")
					.round(),
			),
		)
		.class("size-5")
}

#[component]
fn Tile(color: Color, path: &'static str) -> Element {
	View()
		.class("size-8 justify-center items-center rounded-[9px]")
		.background(color)
		.child(Glyph(path, hex("#ffffff")))
}

#[component]
fn Chevron(colors: &Palette) -> Element {
	Text("›")
		.class("font-normal text-[22px]")
		.color(colors.chevron)
}

/// One settings row.
#[component]
fn Row(
	state: &ScreenState,
	icon: Element,
	title: &'static str,
	accessory: Accessory,
	colors: &Palette,
) -> Element {
	let trailing = match accessory {
		Accessory::Value(value) => View()
			.class("flex-row gap-2 items-center")
			.child(
				Label::builder()
					.style(type_scale::BODY)
					.color(colors.muted)
					.children(Fragment::new().with(value))
					.build()
					.into_view(),
			)
			.child(Chevron(colors)),
		Accessory::Disclosure => Chevron(colors),
		// A controlled switch whose value remains owned by the shared screen
		// state.
		Accessory::Switch(name) => Switch(state.is_on(name))
			.accessibility_label(name)
			.on_toggle(state.set_switch(name)),
	};

	View()
		.class("flex-row gap-3 items-center py-2 px-4 min-h-[52px]")
		.children(Fragment::new().with(icon))
		.child(
			Label::builder()
				.style(type_scale::BODY)
				.color(colors.ink)
				.class("flex-1 text-[16px]")
				.children(Fragment::new().with(title))
				.build()
				.into_view(),
		)
		.children(Fragment::new().with(trailing))
}

/// A white, rounded group of rows with inset separators between them.
#[component]
fn Group(colors: &Palette, children: Children) -> Element {
	let count = children.len();
	let rows = children
		.into_iter()
		.enumerate()
		.map(|(index, row)| {
			// Separators start where the titles do, past the icon tiles.
			let separator = (index + 1 < count).then(|| {
				View()
					.background(colors.separator)
					.class("h-[1px] ml-[60px]")
			});
			Fragment::new().with(row).with(separator)
		})
		.collect::<Fragment>();

	View()
		.class("flex-col")
		.background(colors.group)
		.class("rounded-[16px]")
		.children(Fragment::new().with(rows))
}

/// A group with a small explanatory caption below it.
#[component]
fn WithFootnote(text: &'static str, colors: &Palette, children: Children) -> Element {
	View().class("flex-col gap-2").children(children).child(
		View().class("py-0 px-4").child(
			Label::builder()
				.style(type_scale::FOOTNOTE)
				.color(colors.muted)
				.children(Fragment::new().with(text))
				.build()
				.into_view(),
		),
	)
}

/// The settings screen.
#[component]
pub fn Screen(state: &ScreenState) -> Element {
	let colors = &palette();

	ScrollView()
		.class("w-full h-full")
		.background(colors.canvas)
		.child(
			View()
				.class("flex-col min-h-full gap-5 px-4 pt-safe-offset-5 pb-safe-offset-6")
				.background(colors.canvas)
				.child(
					View()
						.class("flex-col gap-3")
						.child(
							Label::builder()
								.style(type_scale::LARGE_TITLE)
								.color(colors.ink)
								.children(Fragment::new().with("Settings"))
								.build()
								.into_view(),
						)
						.child(
							View()
								.class("flex-row gap-2 items-center px-3 h-11")
								.class("bg-[#dde3eb]")
								.class("rounded-[12px]")
								.child(Glyph("M18 10.5 A7.5 7.5 0 1 1 3 10.5 A7.5 7.5 0 1 1 18 10.5 Z M16 16 L21 21", colors.muted))
								.child(
									TextInput()
										.value(state.draft("Search settings"))
										.placeholder("Search")
										.accessibility_label("Search settings")
										.on_change(state.set_draft("Search settings"))
										.font(type_scale::BODY.size, type_scale::BODY.weight)
										.color(colors.ink)
										.class("bg-[#00000000]")
										.class("flex-1 h-11"),
								),
						),
				)
				.child(
					View()
						.class("flex-row gap-3 items-center py-4 px-4")
						.background(colors.group)
						.class("rounded-[16px]")
						.child(
							Image(state.assets.avatar(2))
								.aria_hidden(true)
								.class("rounded-[30px] w-[60px] h-[60px]"),
						)
						.child(
							View()
								.class("flex-col flex-1 gap-0.5")
								.child(
									Label::builder()
										.style(type_scale::TITLE)
										.color(colors.ink)
										.children(Fragment::new().with("Tolu Bankole"))
										.build()
										.into_view(),
								)
								.child(
									Label::builder()
										.style(type_scale::FOOTNOTE)
										.color(colors.muted)
										.children(
											Fragment::new().with("Account, backups, and purchases"),
										)
										.build()
										.into_view(),
								),
						)
						.child(Chevron(colors)),
				)
				.child(Group(
					colors,
					Fragment::new()
						.with(Row(
							state,
							Tile(hex("#c45408"), "M3 13 L10 10 V5 Q12 0 14 5 V10 L21 13 V15 L14 14 V18 L16 20 V21 L12 20 L8 21 V20 L10 18 V14 L3 15 Z"),
							"Airplane Mode",
							Accessory::Switch("Airplane Mode"),
							colors,
						))
						.with(Row(
							state,
							Tile(hex("#0965ca"), "M2 8 Q12 0 22 8 M5 12 Q12 6 19 12 M8 16 Q12 12 16 16 M12 19 V20"),
							"Wi-Fi",
							Accessory::Value("Home 5G"),
							colors,
						))
						.with(Row(
							state,
							Tile(hex("#2455bc"), "M6 6 L18 16 L12 21 V3 L18 8 L6 18"),
							"Bluetooth",
							Accessory::Value("On"),
							colors,
						))
						.with(Row(
							state,
							Tile(hex("#168257"), "M4 18 V16 M9 18 V12 M14 18 V8 M19 18 V4"),
							"Mobile Data",
							Accessory::Disclosure,
							colors,
						)),
				))
				.child(WithFootnote(
					"Low Power Mode reduces background activity like downloads and mail fetch until \
					you charge your phone.",
					colors,
					Fragment::new().with(Group(
						colors,
						Fragment::new()
							.with(Row(
								state,
								Tile(hex("#d13243"), "M5 16 H19 L17 13 V9 A5 5 0 0 0 7 9 V13 Z M10 19 Q12 22 14 19 M12 3 V4"),
								"Notifications",
								Accessory::Disclosure,
								colors,
							))
							.with(Row(
								state,
								Tile(hex("#6151c4"), "M20 15 A9 9 0 0 1 9 4 A9 9 0 1 0 20 15 Z"),
								"Focus",
								Accessory::Value("Off"),
								colors,
							))
							.with(Row(
								state,
								Tile(hex("#be2862"), "M3 10 V14 M7 6 V18 M12 3 V21 M17 6 V18 M21 10 V14"),
								"Haptics",
								Accessory::Switch("Haptics"),
								colors,
							))
							.with(Row(
								state,
								Tile(hex("#a56a04"), "M3 7 H19 V17 H3 Z M22 10 V14 M6 10 V14 M9 10 V14"),
								"Low Power Mode",
								Accessory::Switch("Low Power Mode"),
								colors,
							)),
					)),
				)),
		)
}
