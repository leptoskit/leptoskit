//! A store dashboard: a dark sidebar, a grid of stat cards, a bar chart built
//! from views, and a ranked product list. Below the `lg` breakpoint the sidebar
//! hides and the page stacks into one scrolling column.

use leptoskit::prelude::*;
use leptoskit_native::Color;
use leptoskit_native::FontWeight;
use leptoskit_yoga::Dimension;

use crate::ScreenState;
use crate::ui::Circle;
use crate::ui::Label;
use crate::ui::alpha;
use crate::ui::hex;
use crate::ui::type_scale;

struct Palette {
	canvas: Color,
	card: Color,
	ink: Color,
	muted: Color,
	line: Color,
	accent: Color,
	accent_soft: Color,
	sidebar: Color,
	sidebar_text: Color,
	up: Color,
	up_soft: Color,
	down: Color,
	down_soft: Color,
}

fn palette() -> Palette {
	let accent = hex("#096450");
	Palette {
		canvas: hex("#f4f5ef"),
		card: hex("#ffffff"),
		ink: hex("#152b27"),
		// Secondary text at 4.5:1 or more on the page behind the cards.
		muted: hex("#52645f"),
		line: hex("#dce3db"),
		accent,
		accent_soft: hex("#a6cdbc"),
		sidebar: hex("#112f2a"),
		sidebar_text: hex("#bad0c9"),
		up: hex("#075c45"),
		up_soft: hex("#dff4e8"),
		down: hex("#9e3619"),
		down_soft: hex("#ffeadf"),
	}
}

/// A white card with a hairline border.
#[component]
fn Panel(colors: &Palette, #[prop(into)] class: String, children: Children) -> Element {
	View()
		.class("flex-col p-3 lg:p-5")
		.background(colors.card)
		.border(1.0, colors.line)
		.class("rounded-[16px]")
		.class(class)
		.children(children)
}

#[component]
fn NavItem(
	title: &'static str,
	path: &'static str,
	#[prop(optional)] selected: bool,
	colors: &Palette,
) -> Element {
	let white = hex("#ffffff");
	let (tint, background) = if selected {
		(white, alpha(white, 0.13))
	} else {
		(colors.sidebar_text, alpha(white, 0.0))
	};
	let weight = if selected {
		FontWeight::Semibold
	} else {
		FontWeight::Medium
	};

	View()
		.class("flex-row gap-3 items-center py-0 px-3 h-11")
		.background(background)
		.class("rounded-[8px]")
		.child(
			Vector(ViewBox::new(0.0, 0.0, 24.0, 24.0).expect("valid icon bounds"))
				.path(
					VectorPath::new(PathData::parse(path).expect("valid icon path")).stroke(
						Stroke::new(tint, 1.8)
							.expect("positive stroke width")
							.round(),
					),
				)
				.class("size-5"),
		)
		.child(Text(title).font(15.0, weight).color(tint))
}

#[component]
fn Section(colors: &Palette, children: Children) -> Element {
	View().class("px-3 pt-4 pb-2").child(
		Label::builder()
			.style(type_scale::EYEBROW)
			.color(colors.sidebar_text)
			.children(Fragment::new().with(children))
			.build()
			.into_view(),
	)
}

#[component]
fn Sidebar(state: &ScreenState, colors: &Palette) -> Element {
	let white = hex("#ffffff");
	View()
		.class("hidden flex-col gap-0.5 px-3 lg:flex w-[236px] pt-safe-offset-6 pb-safe-offset-6")
		.background(colors.sidebar)
		.child(
			View()
				.class("flex-row gap-3 items-center px-3 pb-3")
				.child(
					View()
						.class("size-9 rounded-[10px]")
						.background(colors.accent_soft)
						.class("justify-center items-center")
						.child(Text("H").class("font-bold text-[20px]").color(colors.sidebar)),
				)
				.child(
					Text("Harmattan")
						.class("font-bold text-[19px]")
						.color(white),
				),
		)
		.child(Section(colors, Fragment::new().with("STORE")))
		.child(NavItem("Overview", "M3 3 H10 V10 H3 Z M14 3 H21 V10 H14 Z M3 14 H10 V21 H3 Z M14 14 H21 V21 H14 Z", true, colors))
		.child(NavItem("Orders", "M4 7 H20 L21 21 H3 Z M9 10 V6 A3 3 0 0 1 15 6 V10", false, colors))
		.child(NavItem("Products", "M3 7 L12 2 L21 7 V17 L12 22 L3 17 Z M3 7 L12 12 L21 7 M12 12 V22 M7.5 4.5 L16.5 9.5", false, colors))
		.child(NavItem("Customers", "M14 8 A4 4 0 1 1 6 8 A4 4 0 1 1 14 8 Z M3 20 C3 12 17 12 17 20 M17 5 Q22 8 17 11 M19 15 Q22 16 22 20", false, colors))
		.child(Section(colors, Fragment::new().with("INSIGHTS")))
		.child(NavItem("Analytics", "M4 20 V13 H7 V20 Z M11 20 V8 H14 V20 Z M18 20 V3 H21 V20 Z", false, colors))
		.child(NavItem("Reports", "M5 3 H15 L20 8 V21 H5 Z M15 3 V8 H20 M9 12 H16 M9 16 H14", false, colors))
		.child(View().class("flex-1"))
		.child(
			View()
				.class("flex-col gap-2 p-4")
				.background(alpha(white, 0.06))
				.class("rounded-[12px]")
				.child(
					Text("Free plan")
						.font(14.0, FontWeight::Semibold)
						.color(white),
				)
				.child(
					Label::builder()
						.style(type_scale::FOOTNOTE)
						.color(colors.sidebar_text)
						.children(Fragment::new().with("2,400 of 3,000 orders used this month."))
						.build()
						.into_view(),
				)
				.child(
					View()
						.class("h-1.5")
						.background(alpha(white, 0.12))
						.class("rounded-[3px]")
						.child(
							View()
								.background(colors.accent_soft)
								.class("h-full rounded-[3px] w-[80%]"),
						),
				),
		)
		.child(
			View()
				.class("flex-row gap-3 items-center px-2 pt-4")
				.child(
					Image(state.assets.avatar(3))
						.aria_hidden(true)
						.class("w-[34px] h-[34px] rounded-[17px]"),
				)
				.child(
					View()
						.class("flex-col gap-0.5")
						.child(
							Text("Efua Mensah")
								.font(14.0, FontWeight::Semibold)
								.color(white),
						)
						.child(
							Label::builder()
								.style(type_scale::CAPTION)
								.color(colors.sidebar_text)
								.children(Fragment::new().with("efua@harmattan.example"))
								.build()
								.into_view(),
						),
				),
		)
}

/// A delta pill: green for growth, red for decline.
#[component]
fn Delta(#[prop(optional)] up: bool, colors: &Palette, children: Children) -> Element {
	let (tint, background) = if up {
		(colors.up, colors.up_soft)
	} else {
		(colors.down, colors.down_soft)
	};

	View()
		.class("py-0.5 px-2")
		.background(background)
		.class("rounded-[10px]")
		.child(
			Text("")
				.class("font-semibold text-[12px]")
				.color(tint)
				.children(children),
		)
}

#[component]
fn StatCard(
	title: &'static str,
	value: &'static str,
	change: &'static str,
	#[prop(optional)] up: bool,
	colors: &Palette,
) -> Element {
	Panel(
		colors,
		"gap-2".into(),
		Fragment::new()
			.with(
				Label::builder()
					.style(type_scale::FOOTNOTE)
					.color(colors.muted)
					.children(Fragment::new().with(title))
					.build(),
			)
			.with(
				Text(value)
					.class("font-bold text-[23px] lg:text-[28px]")
					.color(colors.ink),
			)
			.with(
				View()
					.class("flex-row flex-wrap gap-1.5 items-center")
					.child(Delta(up, colors, Fragment::new().with(change)))
					.child(
						Label::builder()
							.style(type_scale::CAPTION)
							.color(colors.muted)
							.children(Fragment::new().with("vs last week"))
							.build()
							.into_view(),
					),
			),
	)
}

/// Daily revenue over the last week, in thousands.
const WEEK: [(&str, f32); 7] = [
	("Wed", 2.4),
	("Thu", 2.9),
	("Fri", 3.8),
	("Sat", 4.6),
	("Sun", 4.1),
	("Mon", 2.7),
	("Tue", 3.3),
];

/// Weekly revenue over the last thirty days, in thousands.
const MONTH: [(&str, f32); 5] = [
	("Sep 22", 17.8),
	("Sep 29", 19.4),
	("Oct 6", 21.0),
	("Oct 13", 22.6),
	("Oct 20", 11.2),
];

/// A span of time the revenue chart can cover.
struct Range {
	/// The picker's label.
	name: &'static str,
	/// The period represented by the highlighted bar.
	current: &'static str,
	/// Each bar's label and revenue, in thousands.
	bars: &'static [(&'static str, f32)],
	/// The revenue at the top of the scale, in thousands.
	top: f32,
	/// The total the chart's heading shows.
	total: &'static str,
}

/// The ranges the chart covers, in the picker's order.
const RANGES: [Range; 3] = [
	Range {
		name: "7 days",
		current: "Today",
		bars: &WEEK,
		top: 5.0,
		total: "$23,840",
	},
	Range {
		name: "30 days",
		current: "This week",
		bars: &MONTH,
		top: 25.0,
		total: "$92,418",
	},
	Range {
		name: "12 months",
		current: "This month",
		bars: &REVENUE,
		top: 100.0,
		total: "$735,210",
	},
];

/// Monthly revenue, in thousands, for the bar chart.
const REVENUE: [(&str, f32); 12] = [
	("Nov", 42.0),
	("Dec", 58.0),
	("Jan", 39.0),
	("Feb", 47.0),
	("Mar", 55.0),
	("Apr", 61.0),
	("May", 52.0),
	("Jun", 68.0),
	("Jul", 74.0),
	("Aug", 66.0),
	("Sep", 81.0),
	("Oct", 92.0),
];

/// The first character of a label, for axes too narrow for the whole label.
fn initial(label: &str) -> String {
	label.chars().take(1).collect()
}

#[component]
fn Legend(color: Color, colors: &Palette, children: Children) -> Element {
	View()
		.class("flex-row gap-1.5 items-center")
		.child(
			Circle::builder()
				.diameter(8.0)
				.color(color)
				.build()
				.into_view(),
		)
		.child(
			Label::builder()
				.style(type_scale::CAPTION)
				.color(colors.muted)
				.children(Fragment::new().with(children))
				.build()
				.into_view(),
		)
}

#[component]
fn RevenueChart(range: usize, colors: &Palette) -> Element {
	let Range {
		bars: revenue,
		current: period,
		top,
		total,
		..
	} = RANGES[range];
	let last = revenue.len() - 1;
	// The plot fills whatever height the card has; each bar is a fraction of
	// its column's plot area.
	let bars = revenue
		.iter()
		.enumerate()
		.map(|(index, (month, value))| {
			let current = index == last;
			let tint = if current { colors.ink } else { colors.muted };
			View()
				.class("flex-col flex-1 gap-2 items-center")
				.child(
					View().class("flex-col flex-1 justify-end w-full").child(
						View()
							.with_style(|style| style.height = Dimension::Percent(value / top))
							.class("rounded-[6px] items-center")
							.background(if current {
								colors.accent
							} else {
								colors.accent_soft
							})
							.child(
								Text(format!("{value}k"))
									.class("hidden lg:flex mt-2 text-xs font-semibold")
									.color(if current { colors.card } else { colors.ink }),
							),
					),
				)
				// Only the twelve-month view needs initials on a phone.
				.child(
					Label::builder()
						.style(type_scale::CAPTION)
						.color(tint)
						.class("lg:hidden")
						.children(Fragment::new().with(if revenue.len() == REVENUE.len() {
							initial(month)
						} else {
							(*month).to_owned()
						}))
						.build()
						.into_view(),
				)
				.child(
					Label::builder()
						.style(type_scale::CAPTION)
						.color(tint)
						.class("hidden lg:flex")
						.children(Fragment::new().with(*month))
						.build()
						.into_view(),
				)
		})
		.collect::<Fragment>();

	Panel(
		colors,
		"gap-6 h-80 lg:flex-1 lg:h-auto".into(),
		Fragment::new()
			.with(
				View()
					.class("flex-row flex-wrap gap-3 items-start")
					.child(
						View()
							.class("flex-col gap-1 min-w-0 grow shrink basis-48")
							.child(
								Label::builder()
									.style(type_scale::HEADLINE)
									.color(colors.ink)
									.children(Fragment::new().with("Revenue"))
									.build()
									.into_view(),
							)
							.child(
								View()
									.class("flex-row flex-wrap gap-2 items-center")
									.child(
										Text(total)
											.class("font-bold text-[26px]")
											.color(colors.ink),
									)
									.child(Delta(true, colors, Fragment::new().with("+18.2%"))),
							),
					)
					.child(
						View()
							.class("flex-row gap-4 items-center")
							.child(Legend(colors.accent, colors, Fragment::new().with(period)))
							.child(Legend(
								colors.accent_soft,
								colors,
								Fragment::new().with("Previous"),
							)),
					),
			)
			.with(
				View()
					.class("flex-row flex-1 gap-1 items-stretch lg:gap-1.5")
					.children(Fragment::new().with(bars)),
			),
	)
}

#[component]
fn ProductRow(
	state: &ScreenState,
	photo: usize,
	name: &'static str,
	category: &'static str,
	amount: &'static str,
	colors: &Palette,
) -> Element {
	View()
		.class("flex-row gap-3 items-center")
		.child(
			Image(state.assets.photo(photo))
				.aria_hidden(true)
				.class("w-10 h-10 rounded-[8px]"),
		)
		.child(
			View()
				.class("flex-col flex-1 gap-0.5")
				.child(
					Text(name)
						.font(15.0, FontWeight::Semibold)
						.color(colors.ink),
				)
				.child(
					Label::builder()
						.style(type_scale::CAPTION)
						.color(colors.muted)
						.children(Fragment::new().with(category))
						.build()
						.into_view(),
				),
		)
		.child(
			Text(amount)
				.font(14.0, FontWeight::Semibold)
				.color(colors.ink)
				.class("text-end"),
		)
}

#[component]
fn TopProducts(state: &ScreenState, colors: &Palette) -> Element {
	Panel(
		colors,
		"gap-4 w-full lg:w-80 lg:justify-between".into(),
		Fragment::new()
			.with(
				View()
					.class("flex-row justify-between items-center")
					.child(
						Label::builder()
							.style(type_scale::HEADLINE)
							.color(colors.ink)
							.children(Fragment::new().with("Top products"))
							.build()
							.into_view(),
					)
					.child(
						Label::builder()
							.style(type_scale::FOOTNOTE)
							.color(colors.accent)
							.children(Fragment::new().with("View all"))
							.build()
							.into_view(),
					),
			)
			.with(ProductRow(
				state,
				1,
				"Linen field jacket",
				"Outerwear",
				"$48,210",
				colors,
			))
			.with(ProductRow(
				state,
				3,
				"Clay pour-over set",
				"Kitchen",
				"$36,940",
				colors,
			))
			.with(ProductRow(
				state,
				6,
				"Kente weekender",
				"Bags",
				"$29,115",
				colors,
			))
			.with(ProductRow(
				state,
				4,
				"Shea wax candle",
				"Home",
				"$21,780",
				colors,
			))
			.with(ProductRow(
				state,
				10,
				"Indigo throw",
				"Home",
				"$18,402",
				colors,
			))
			.with(ProductRow(
				state,
				8,
				"Brass desk lamp",
				"Lighting",
				"$15,960",
				colors,
			))
			.with(ProductRow(
				state,
				12,
				"Raffia market tote",
				"Bags",
				"$12,337",
				colors,
			)),
	)
}

/// A segmented range picker that chooses what the chart covers.
#[component]
fn RangePicker(state: &ScreenState, colors: &Palette) -> Element {
	let ranges = RANGES
		.iter()
		.enumerate()
		.map(|(index, range)| {
			let selected = index == state.range();
			let weight = if selected {
				FontWeight::Semibold
			} else {
				FontWeight::Medium
			};

			let button = Button(range.name)
				.font(13.0, weight)
				.color(if selected { colors.card } else { colors.muted })
				.class("py-0 px-2 lg:px-3 rounded-[9px] h-11")
				.on_press(state.select_range(index));
			if selected {
				button.background(colors.accent)
			} else {
				button.background(alpha(colors.card, 0.0))
			}
		})
		.collect::<Fragment>();

	View()
		.class("flex-row items-center p-0.5")
		.background(colors.card)
		.border(1.0, colors.line)
		.class("rounded-[12px]")
		.children(Fragment::new().with(ranges))
}

/// The dashboard screen.
#[component]
pub fn Screen(state: &ScreenState) -> Element {
	let colors = &palette();

	View()
		.class("overflow-scroll w-full h-full lg:overflow-hidden lg:flex-row lg:items-stretch")
		.background(colors.canvas)
		.child(Sidebar(state, colors))
		.child(
			View()
				.class("flex-col gap-6 px-4 lg:flex-1 lg:px-6 pt-safe-offset-4 pb-safe-offset-6 lg:pt-safe-offset-8 lg:pb-safe-offset-8")
				.child(
					View()
						.class("flex-row flex-wrap gap-3 items-center")
						.child(
							View()
								.class("flex-col gap-1 min-w-0 grow shrink basis-64")
								.child(
									Text("Overview")
										.class("font-bold text-[28px]")
										.color(colors.ink),
								)
								.child(
									Label::builder()
										.style(type_scale::BODY)
										.color(colors.muted)
										.children(
											Fragment::new()
												.with("Tuesday, 20 October · Store performance across every channel"),
										)
										.build()
										.into_view(),
								),
						)
						.child(RangePicker(state, colors))
						.child(
							Button("Export")
								.font(13.0, FontWeight::Semibold)
								.color(colors.card)
								.background(colors.ink)
								.class("py-0 px-3 lg:px-4 h-11 rounded-[10px]"),
						),
				)
				.child(
					View()
						.class("grid grid-cols-2 gap-3 lg:gap-4 lg:grid-cols-4")
						.child(StatCard("Revenue", "$92,418", "+12.4%", true, colors))
						.child(StatCard("Orders", "1,864", "+8.1%", true, colors))
						.child(StatCard("Average order", "$49.58", "+3.9%", true, colors))
						.child(StatCard("Refund rate", "2.1%", "−0.6%", false, colors)),
				)
				.child(
					View()
						.class("flex-col gap-4 items-stretch lg:flex-row lg:flex-1")
						.child(RevenueChart(state.range(), colors))
						.child(TopProducts(state, colors)),
				),
		)
}
