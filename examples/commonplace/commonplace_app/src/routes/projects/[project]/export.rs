//! `/projects/:project/export?style=`: the project's bibliography, ready to
//! copy, in APA, MLA, or BibTeX.

use commonplace_shared::ProjectId;
use commonplace_shared::cite::Style;
use commonplace_shared::cite::bibliography;
use leptoskit::prelude::*;
use leptoskit_router::Route;

use crate::routes::Navigation;
use crate::routes::Project;
use crate::store::Load;
use crate::store::Store;
use crate::ui;

/// A project's bibliography in one style.
#[derive(Route, Clone, Debug, PartialEq)]
pub struct Export {
	pub project: ProjectId,
	#[route(default)]
	pub style: Style,
}

#[component]
pub fn Page(route: &Export, navigation: &Navigation) -> Element {
	let store = Store::current();
	let id = route.project;
	store.open_project(id);
	let loaded = store.with(|state| match &state.project {
		Some((open, load)) if *open == id => load.clone(),
		_ => Load::Loading,
	});

	let detail = match loaded {
		Load::Ready(detail) => detail,
		Load::Failed(message) => return ui::Problem::builder().message(&message).build(),
		Load::Idle | Load::Loading => {
			return ui::Loading::builder().what("the bibliography").build();
		}
	};

	let styles = View().class("flex-row flex-wrap gap-2").children(
		Style::ALL
			.into_iter()
			.map(|style| {
				let label = if style == route.style {
					format!("{} (shown)", style.label())
				} else {
					style.label().to_owned()
				};

				navigation
					.link(Export { project: id, style }, label.clone())
					.class("min-h-11 justify-center rounded-lg px-3 py-2")
					.class(if style == route.style {
						"bg-amber-700 text-white font-semibold"
					} else {
						"border border-stone-300 dark:border-stone-600"
					})
					.child(Text(label))
			})
			.collect::<Fragment>(),
	);
	let text = bibliography(&detail.sources, route.style);
	View()
		.class("gap-4")
		.child(
			ui::Title::builder()
				.text(format!("Bibliography: {}", detail.project.title))
				.build()
				.into_view(),
		)
		.child(
			navigation
				.link(Project { project: id }, "Back to the project")
				.class(ui::LINK)
				.child(Text("Back to the project")),
		)
		.children(Fragment::new().with(styles).with(if text.is_empty() {
			Text("No sources yet.").class(ui::QUIET)
		} else {
			ui::PanelCard::builder().build().child(
				Text(text)
					.class("text-base leading-relaxed")
					.accessibility_label("Bibliography"),
			)
		}))
}
