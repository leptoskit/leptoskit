//! A settings list with grouped rows and controlled platform switches.

use leptoskit::prelude::*;
use leptoskit_native::Color;

use crate::ScreenState;
use crate::ui::Circle;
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
		canvas: hex("#f2f2f7"),
		group: hex("#ffffff"),
		ink: hex("#000000"),
		// Secondary text at 4.7:1 or more on its grouped background.
		muted: hex("#6c6c70"),
		separator: hex("#e3e3e6"),
		// A row's chevron holds the 3:1 an icon needs.
		chevron: hex("#8e8e93"),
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

/// A rounded icon tile: a white glyph shape on a colored square.
#[component]
fn Tile(color: Color, glyph: Glyph) -> Element {
	let white = hex("#ffffff");

	let mark = match glyph {
		Glyph::Dot => Circle::builder().diameter(12.0).color(white).build(),
		Glyph::Ring => View().class("w-3.5 h-3.5 rounded-[7px]").border(2.5, white),
		Glyph::Bar => View().class("w-3.5 h-1 rounded-[2px]").background(white),
		Glyph::Square => View().class("w-3 h-3 rounded-[3px]").background(white),
	};

	View()
		.class("w-[30px] h-[30px]")
		.background(color)
		.class("justify-center items-center rounded-[7px]")
		.children(Fragment::new().with(mark))
}

/// The white shapes standing in for SF Symbols.
#[derive(Clone, Copy)]
enum Glyph {
	Dot,
	Ring,
	Bar,
	Square,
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
		.class("flex-row gap-3 items-center py-0 px-4 h-[46px]")
		.children(Fragment::new().with(icon))
		.child(
			Label::builder()
				.style(type_scale::BODY)
				.color(colors.ink)
				.class("flex-1")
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
					.class("h-[1px] ml-[58px]")
			});
			Fragment::new().with(row).with(separator)
		})
		.collect::<Fragment>();

	View()
		.class("flex-col")
		.background(colors.group)
		.class("rounded-[12px]")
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
				.class("flex-col gap-6 px-4 pt-safe-offset-4 pb-safe-offset-6")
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
								.class("flex-row gap-2 items-center py-0 px-3 h-9")
								.class("bg-[#e3e3e8]")
								.class("rounded-[10px]")
								.child(
									View()
										.class("w-[13px] h-[13px] rounded-[6.5px]")
										.border(2.0, colors.muted),
								)
								.child(
									TextInput()
										.value(state.draft("Search settings"))
										.placeholder("Search")
										.accessibility_label("Search settings")
										.on_change(state.set_draft("Search settings"))
										.font(type_scale::BODY.size, type_scale::BODY.weight)
										.color(colors.ink)
										.class("bg-[#00000000]")
										.class("flex-1 h-5"),
								),
						),
				)
				.child(
					View()
						.class("flex-row gap-3 items-center py-3 px-4")
						.background(colors.group)
						.class("rounded-[12px]")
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
							Tile(hex("#ff9500"), Glyph::Square),
							"Airplane Mode",
							Accessory::Switch("Airplane Mode"),
							colors,
						))
						.with(Row(
							state,
							Tile(hex("#007aff"), Glyph::Ring),
							"Wi-Fi",
							Accessory::Value("Home 5G"),
							colors,
						))
						.with(Row(
							state,
							Tile(hex("#007aff"), Glyph::Dot),
							"Bluetooth",
							Accessory::Value("On"),
							colors,
						))
						.with(Row(
							state,
							Tile(hex("#34c759"), Glyph::Bar),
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
								Tile(hex("#ff3b30"), Glyph::Dot),
								"Notifications",
								Accessory::Disclosure,
								colors,
							))
							.with(Row(
								state,
								Tile(hex("#5856d6"), Glyph::Ring),
								"Focus",
								Accessory::Value("Off"),
								colors,
							))
							.with(Row(
								state,
								Tile(hex("#ff2d55"), Glyph::Bar),
								"Haptics",
								Accessory::Switch("Haptics"),
								colors,
							))
							.with(Row(
								state,
								Tile(hex("#ffcc00"), Glyph::Square),
								"Low Power Mode",
								Accessory::Switch("Low Power Mode"),
								colors,
							)),
					)),
				)),
		)
}
