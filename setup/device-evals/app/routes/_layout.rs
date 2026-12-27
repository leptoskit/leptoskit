//! The root layout: a tab bar around every screen.

use leptoskit::native::Role;
use leptoskit::prelude::Children;
use leptoskit::prelude::Element;
use leptoskit::prelude::ScrollView;
use leptoskit::prelude::component;
use leptoskit_router::navigators::Tab;
use leptoskit_router::navigators::TabPlacement;
use leptoskit_router::navigators::Tabs;

use crate::routes::Home;
use crate::routes::Order;
use crate::routes::Route;
use crate::routes::Trips;

/// The counter every new app starts with, a form, and a long list.
pub fn navigator() -> Tabs<Route> {
	Tabs::new([
		Tab::root(Home).title("Home"),
		Tab::root(Order).title("Order"),
		Tab::root(Trips).title("Trips"),
	])
	.placement(TabPlacement::Bottom)
	.class("h-screen bg-white text-slate-900")
}

#[component]
pub fn Layout(children: Children) -> Element {
	ScrollView()
		.role(Role::Main)
		.class("flex-1 min-h-0")
		.children(children)
}
