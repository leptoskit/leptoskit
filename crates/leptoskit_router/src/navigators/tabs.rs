//! Tabs navigator: a bar of typed route roots.

use std::sync::Arc;

use leptoskit_native::Current;
use leptoskit_native::Element;
use leptoskit_native::Role;
use leptoskit_native::components::Text;
use leptoskit_native::components::View;

use super::route_matches_root;
use crate::Routable;
use crate::Router;

/// Where the tab bar sits relative to the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TabPlacement {
	/// Under the screen content.
	#[default]
	Bottom,
	/// Above the screen content.
	Top,
}

/// One tab: a typed root route and its label.
#[derive(Clone, Debug)]
pub struct Tab<R> {
	root: R,
	title: String,
}

impl<R> Tab<R>
where
	R: Routable + Clone,
{
	/// A tab that selects when the current route is `root` or under it.
	pub fn root(root: impl Into<R>) -> Self {
		let root = root.into();
		let title = root.href().as_str().to_owned();
		Self { root, title }
	}

	/// Sets the tab's visible title.
	#[must_use]
	pub fn title(mut self, title: impl Into<String>) -> Self {
		self.title = title.into();
		self
	}

	/// The tab's root route.
	pub fn route(&self) -> &R {
		&self.root
	}

	/// The tab's label.
	pub fn label(&self) -> &str {
		&self.title
	}
}

type BarRenderer<R> = Arc<dyn Fn(&TabBar<'_, R>) -> Element + Send + Sync>;

/// A tab bar for a directory of screens.
#[derive(Clone)]
pub struct Tabs<R: 'static> {
	entries: Vec<Tab<R>>,
	placement: TabPlacement,
	class: String,
	bar: Option<BarRenderer<R>>,
}

impl<R: std::fmt::Debug + 'static> std::fmt::Debug for Tabs<R> {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter
			.debug_struct("Tabs")
			.field("tabs", &self.entries)
			.field("placement", &self.placement)
			.field("class", &self.class)
			.field("bar", &self.bar.is_some())
			.finish()
	}
}

/// What a custom tab bar draws from: every tab, which one is selected, and
/// links that switch to a tab the way the built-in bar does.
pub struct TabBar<'a, R: 'static> {
	tabs: &'a Tabs<R>,
	navigation: &'a Router<R>,
	route: &'a R,
}

impl<R: 'static> TabBar<'_, R>
where
	R: Routable + Clone + PartialEq + Send + Sync + 'static,
{
	/// Each tab, in order, with whether the current route is under it.
	pub fn items(&self) -> impl Iterator<Item = (&Tab<R>, bool)> {
		self.tabs
			.entries
			.iter()
			.map(|tab| (tab, route_matches_root(self.route, &tab.root)))
	}

	/// The current route.
	pub fn route(&self) -> &R {
		self.route
	}

	/// The router the bar navigates.
	pub fn navigation(&self) -> &Router<R> {
		self.navigation
	}

	/// A link to `tab` around `child`: it `replace`s to the tab's root, is
	/// named by the tab's title, and has the built-in bar's `tab-<title>`
	/// test id. In an app of its own a screen reader calls it a tab, and says
	/// whether it is the selected one.
	pub fn link(&self, tab: &Tab<R>, child: Element) -> Element {
		let link = self
			.navigation
			.link_tab(tab.root.clone(), tab.title.clone())
			.test_id(format!("tab-{}", tab.title.to_ascii_lowercase()))
			.child(child);

		if self.navigation.on_page() {
			link
		} else {
			link.role(Role::Tab)
				.aria_selected(route_matches_root(self.route, &tab.root))
		}
	}
}

impl<R> Tabs<R>
where
	R: Routable + Clone + PartialEq + Send + Sync + 'static,
{
	/// Tabs for `items`, bottom placement by default.
	pub fn new(items: impl IntoIterator<Item = Tab<R>>) -> Self {
		Self {
			entries: items.into_iter().collect(),
			placement: TabPlacement::Bottom,
			class: String::new(),
			bar: None,
		}
	}

	/// Places the bar above or below the content.
	#[must_use]
	pub fn placement(mut self, placement: TabPlacement) -> Self {
		self.placement = placement;
		self
	}

	/// Adds Tailwind classes to the element around the screen and the bar,
	/// such as a background and a text color for both.
	///
	/// When the tabs are the outermost part of an app, a phone also paints
	/// a solid background from here behind its status bar and home indicator.
	#[must_use]
	pub fn class(mut self, class: impl Into<String>) -> Self {
		self.class = class.into();
		self
	}

	/// Draws the bar with `render` instead of the built-in row of titles,
	/// so an app can give its tabs its own look. [`TabBar::link`] keeps
	/// switching tabs the same.
	#[must_use]
	pub fn bar(
		mut self,
		render: impl Fn(&TabBar<'_, R>) -> Element + Send + Sync + 'static,
	) -> Self {
		self.bar = Some(Arc::new(render));
		self
	}

	/// The configured tabs.
	pub fn items(&self) -> &[Tab<R>] {
		&self.entries
	}

	/// The tab that matches `route`, if any.
	pub fn selected(&self, route: &R) -> Option<&Tab<R>> {
		self.entries
			.iter()
			.find(|tab| route_matches_root(route, &tab.root))
	}

	/// Wraps `children` with a tab bar of links. Selecting another tab
	/// [`replace`](Router::replace)s to that tab's root so nested history
	/// under the previous tab is not left on the stack. The screen gets the
	/// room the bar leaves, so a screen that is taller scrolls when it, or the
	/// layout around it, is a `ScrollView`. Each tab has its own, so one opens
	/// at the top wherever the last one was scrolled to.
	pub fn shell(&self, children: Element, navigation: &Router<R>, route: &R) -> Element {
		let bar = tab_bar(self, navigation, route);
		let tab = self.selected(route).map(|tab| tab.root.href());
		let screen = View()
			.class("flex-1 min-h-0")
			.key(tab.as_ref().map(crate::Href::as_str))
			.child(children);
		let column = View()
			.class("flex-1")
			.class(self.class.as_str())
			.test_id("tabs-shell");

		match self.placement {
			TabPlacement::Bottom => column.child(screen).child(bar),
			TabPlacement::Top => column.child(bar).child(screen),
		}
	}
}

fn tab_bar<R>(tabs: &Tabs<R>, navigation: &Router<R>, route: &R) -> Element
where
	R: Routable + Clone + PartialEq + Send + Sync + 'static,
{
	let bar = TabBar {
		tabs,
		navigation,
		route,
	};
	let row = match &tabs.bar {
		Some(render) => render(&bar),
		None => row_of_titles(&bar),
	};

	if navigation.on_page() {
		row
	} else {
		tab_list(row)
	}
}

/// The built-in bar: the tabs' titles beside each other, the current one in
/// bold.
fn row_of_titles<R>(bar: &TabBar<'_, R>) -> Element
where
	R: Routable + Clone + PartialEq + Send + Sync + 'static,
{
	let links = bar.items().map(|(tab, selected)| {
		let link = bar
			.link(tab, Text(tab.title.clone()).class("text-center"))
			.class("flex-1 items-center justify-center min-h-12 px-1 py-3");

		if selected {
			link.class("font-semibold").aria_current(Current::Page)
		} else {
			link.class("opacity-60")
		}
	});

	View()
		.role(Role::Navigation)
		.class("flex-row")
		.test_id("tabs-bar")
		.children(links)
}

/// Makes a row of tabs what a platform calls a tab bar, so that a screen
/// reader counts them: "Notes, tab, 2 of 3". A page's row stays a landmark
/// around links, and so does a bar that holds more than its tabs.
fn tab_list(mut row: Element) -> Element {
	let is_tab = |child: &Element| child.props.aria().role == Some(Role::Tab);

	if row.children.is_empty() || !row.children.iter().all(is_tab) {
		return row;
	}

	for tab in &mut row.children {
		// A page's current link is a tab bar's selected tab.
		tab.props.aria_mut().current = None;
	}

	row.role(Role::TabList)
}
