//! `/reading`: the extension's new tab page. Your projects, one tab away.

use leptoskit::prelude::*;

use crate::browser;
use crate::routes::Navigation;
use crate::ui;

#[component]
pub fn Page(navigation: &Navigation) -> Element {
	if !browser::IN_EXTENSION {
		return ui::ExtensionOnly::builder().build();
	}

	View()
		.class("gap-2")
		.child(Text("A new tab, and your research where you left it.").class(ui::QUIET))
		.child(crate::routes::index::Page(navigation))
}
