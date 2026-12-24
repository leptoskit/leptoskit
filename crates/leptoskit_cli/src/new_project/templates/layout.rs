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
use crate::routes::Kit;
use crate::routes::Platforms;
use crate::routes::Route;

/// Home, the control kit, and the platform list. The classes color the screen
/// and the tab bar, and a phone paints the background behind its status bar.
pub fn navigator() -> Tabs<Route> {
	Tabs::new([
		Tab::root(Home).title("Home"),
		Tab::root(Kit).title("Kit"),
		Tab::root(Platforms).title("Platforms"),
	])
	.placement(TabPlacement::Bottom)
	.class("h-screen bg-slate-950 text-white")
}

/// Puts every screen in a scroll view, so nothing is cut off on a small
/// screen or when someone has large text turned on. It is the page's main
/// landmark, which a screen reader can jump to past the tab bar.
#[component]
pub fn Layout(children: Children) -> Element {
	ScrollView()
		.role(Role::Main)
		.class("flex-1 min-h-0")
		.children(children)
}
