//! `/panel`: the side panel. A project's clips beside whatever you're
//! reading; pressing one opens its page.

use commonplace_shared::ProjectDetail;
use leptoskit::prelude::*;

use crate::browser;
use crate::routes::Navigation;
use crate::store::Load;
use crate::store::Store;
use crate::ui;

#[component]
pub fn Page(navigation: &Navigation) -> Element {
	let _ = navigation;

	if !browser::IN_EXTENSION {
		return ui::ExtensionOnly::builder().build();
	}

	let store = Store::current();
	let (projects, chosen) = store.with(|state| {
		(
			state.library.ready().cloned().unwrap_or_default(),
			state.extension.project,
		)
	});
	let chosen = chosen.or_else(|| projects.first().map(|summary| summary.project.id));

	let clips = match chosen {
		Some(id) => {
			store.open_project(id);
			match store.with(|state| state.project.clone()) {
				Some((open, Load::Ready(detail))) if open == id => Clips(&detail),

				Some((_, Load::Failed(message))) => {
					ui::Problem::builder().message(&message).build()
				}
				_ => ui::Loading::builder().what("the project").build(),
			}
		}
		None => View(),
	};

	View()
		.class("gap-3")
		.child(
			ui::Title::builder()
				.text("Your research")
				.build()
				.into_view(),
		)
		.child(
			ui::ProjectPicker::builder()
				.projects(&projects)
				.chosen(chosen)
				.on_pick(|project| {
					Store::current()
						.extension()
						.update(|extension| extension.project = Some(project));
					crate::tasks::spawn(browser::keep_project(project));
				})
				.build()
				.into_view(),
		)
		.children(Fragment::new().with(clips))
}

#[component]
fn Clips(detail: &ProjectDetail) -> Element {
	if detail.clips.is_empty() {
		return Text("Nothing clipped into this project yet.").class(ui::QUIET);
	}

	View().class("gap-2").children(
		detail
			.clips
			.iter()
			.map(|clip| {
				let source = detail.source_of(clip).cloned();
				let url = source
					.as_ref()
					.map(|source| source.url.clone())
					.unwrap_or_default();
				Pressable(format!("Open the page for: {}", clip.quote))
					.on_press(move || {
						let url = url.clone();
						crate::tasks::spawn(async move { browser::open(&url).await });
					})
					.child(
						ui::PanelCard::builder()
							.build()
							.child(
								Text(format!("\u{201c}{}\u{201d}", clip.quote))
									.class("font-serif text-lg leading-normal"),
							)
							.child(match source {
								Some(source) => Text(source.title).class(ui::QUIET),
								None => View(),
							}),
					)
			})
			.collect::<Fragment>(),
	)
}
