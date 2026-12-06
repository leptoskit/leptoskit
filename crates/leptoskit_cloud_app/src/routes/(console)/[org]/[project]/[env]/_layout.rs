//! The environment frame around every page of one environment: the project,
//! the environment switch, and the environment's sections.

use leptoskit::prelude::*;

use crate::routes::Navigation;
use crate::routes::Route;

/// Puts the page in the environment's frame.
#[component]
pub fn Layout(children: Children, route: &Route, navigation: &Navigation) -> Element {
	crate::screens::environment::frame(children, route, navigation)
}
