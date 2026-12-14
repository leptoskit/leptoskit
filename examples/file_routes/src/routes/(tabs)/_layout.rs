//! The tabbed part of the app. `navigator` owns the tab bar; this layout only
//! frames the selected tab.

use leptoskit::native::Current;
use leptoskit::prelude::*;
use leptoskit_router::navigators::Tab;
use leptoskit_router::navigators::Tabs;

use crate::routes::Map;
use crate::routes::Route;
use crate::routes::Today;

/// Four tabs whose roots are typed routes, not string names.
pub fn navigator() -> Tabs<Route> {
	Tabs::new([
		Tab::root(Today).title("Today"),
		Tab::root(Map { near: None }).title("Map"),
		Tab::root(Route::Notes).title("Notes"),
		Tab::root(Route::You).title("You"),
	])
	.bar(|bar| {
		let tabs = bar.items().map(|(tab, selected)| {
			let link = bar
				.link(tab, Text(tab.label().to_owned()))
				.class("flex-1 items-center justify-center min-h-12 py-3 text-sm sm:text-base");
			if selected {
				link.aria_current(Current::Page).class(
					"border-t-2 border-teal-700 font-bold text-teal-900 bg-teal-50 dark:border-teal-300 dark:text-teal-100 dark:bg-teal-950",
				)
			} else {
				link.class(
					"text-slate-600 hover:bg-slate-50 dark:text-slate-300 dark:hover:bg-slate-900",
				)
			}
		});
		View()
			.class("flex-row border-t border-slate-200 dark:border-slate-800")
			.test_id("tabs-bar")
			.children(tabs.collect::<Fragment>())
	})
}

/// Frames the selected tab's page.
#[component]
pub fn Layout(children: Children) -> Element {
	ScrollView().class("flex-1 min-h-0").children(children)
}
