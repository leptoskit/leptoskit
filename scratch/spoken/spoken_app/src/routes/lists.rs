//! `/lists`: lists, tables, pages and tabs.

use leptoskit::aria::Tabs;
use leptoskit::native::Role;
use leptoskit::prelude::*;
use leptoskit::table::Column;
use leptoskit::table::DataTable;
use leptoskit::table::TableLabels;
use leptoskit::table::TableState;
use leptoskit_router::Route;

use crate::components::last_action;
use crate::components::page;
use crate::components::section;

/// Names the route `Lists`.
#[derive(Route, Clone, Debug, PartialEq)]
pub struct Lists;

struct Planet {
	name: &'static str,
	moons: u8,
}

const PLANETS: [Planet; 4] = [
	Planet {
		name: "Earth",
		moons: 1,
	},
	Planet {
		name: "Mars",
		moons: 2,
	},
	Planet {
		name: "Neptune",
		moons: 16,
	},
	Planet {
		name: "Venus",
		moons: 0,
	},
];

/// Every way to show many things.
#[component]
pub fn Page(navigation: &crate::routes::Navigation) -> Element {
	let last = last_action();
	let table = remember(|| TableState::new().with_page_size(3));
	let number = remember(|| 2_usize);
	let selected = remember(|| 0_usize);
	let columns = [
		Column::new("name", "Name", |planet: &Planet| planet.name.to_owned()).sortable(),
		Column::new("moons", "Moons", |planet: &Planet| planet.moons.to_string())
			.sort_by(|a, b| a.moons.cmp(&b.moons)),
	];
	let tabs = Tabs::new("settings", 2, selected.get());

	page(
		"Many things",
		last,
		[
			navigation
				.link(crate::routes::Route::Room, "Open room 12")
				.class("py-3")
				.child(Text("Open room 12").class("text-blue-700")),
			Breadcrumb(&[
				BreadcrumbItem::link("Home", "https://leptoskit.dev/"),
				BreadcrumbItem::current("Lists"),
			]),
			section("Shopping"),
			View()
				.role(Role::List)
				.aria_label("Shopping")
				.class("gap-2")
				.children(
					["Milk", "Bread", "Coffee"]
						.map(|name| View().role(Role::ListItem).child(Text(name))),
				),
			section("Planets"),
			DataTable(
				&columns,
				&PLANETS,
				&table.get(),
				&TableLabels::default(),
				move |next| {
					table.set(next);
					last.set("table".to_owned());
				},
			),
			section("Pages"),
			Pagination(number.get(), 4, move |next| {
				number.set(next);
				last.set(format!("page {next}"));
			}),
			section("Tabs"),
			tabs.list(move |index| {
				selected.set(index);
				last.set(format!("tab {index}"));
			})
			.class("flex-row gap-4")
			.child(tabs.tab(0, "General").class("p-3"))
			.child(tabs.tab(1, "Alerts").class("p-3")),
			tabs.panel(0).child(Text("General settings")),
			tabs.panel(1).child(Text("Alert choices")),
			section("A long list"),
			View()
				.role(Role::List)
				.aria_label("Messages")
				.class("gap-2")
				.children((1..=30).map(|index| {
					View()
						.role(Role::ListItem)
						.child(Text(format!("Message {index}")))
				})),
			Text("The very end"),
		],
	)
}
