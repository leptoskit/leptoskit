//! The root layout: a tab bar around every screen.

use leptoskit::prelude::*;
use leptoskit_router::navigators::Tab;
use leptoskit_router::navigators::TabPlacement;
use leptoskit_router::navigators::Tabs;

use crate::routes::Fields;
use crate::routes::Home;
use crate::routes::Lists;
use crate::routes::Overlays;
use crate::routes::Press;
use crate::routes::Route;
use crate::routes::Trip;

/// One tab for each kind of thing a screen reader meets.
pub fn navigator() -> Tabs<Route> {
	Tabs::new([
		Tab::root(Home).title("Read"),
		Tab::root(Press).title("Press"),
		Tab::root(Fields).title("Fields"),
		Tab::root(Overlays).title("Open"),
		Tab::root(Lists).title("Lists"),
		Tab::root(Trip).title("Trip"),
	])
	.placement(TabPlacement::Bottom)
	.class("h-screen bg-white text-slate-900")
}

/// Puts every screen in a scroll view.
#[component]
pub fn Layout(children: Children) -> Element {
	ScrollView().class("flex-1 min-h-0").children(children)
}
