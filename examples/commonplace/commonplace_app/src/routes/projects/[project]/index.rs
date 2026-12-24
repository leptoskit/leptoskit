//! `/projects/:project`: one project's sources and clips, its notes, and a
//! form to clip a quote by hand.

use commonplace_shared::ProjectDetail;
use commonplace_shared::ProjectId;
use leptoskit::prelude::*;
use leptoskit_router::Route;

use crate::routes::ClipPage;
use crate::routes::Export;
use crate::routes::Library;
use crate::routes::Navigation;
use crate::store::ClipDraft;
use crate::store::Load;
use crate::store::Store;
use crate::ui;

/// A project, by its ID.
#[derive(Route, Clone, Debug, PartialEq)]
pub struct Project {
	pub project: ProjectId,
}

#[component]
pub fn Page(route: &Project, navigation: &Navigation) -> Element {
	let store = Store::current();
	let id = route.project;
	store.open_project(id);
	let loaded = store.with(|state| match &state.project {
		Some((open, load)) if *open == id => load.clone(),
		_ => Load::Loading,
	});

	match loaded {
		Load::Idle | Load::Loading => ui::Loading::builder().what("the project").build(),
		Load::Failed(message) => ui::Problem::builder().message(&message).build(),
		Load::Ready(detail) => ProjectView(&detail, navigation),
	}
}

#[component]
fn ProjectView(detail: &ProjectDetail, navigation: &Navigation) -> Element {
	let id = detail.project.id;
	let to_library = navigation.clone();
	let header = View()
		.class("gap-1")
		.child(
			ui::Title::builder()
				.text(detail.project.title.clone())
				.build()
				.into_view(),
		)
		.children(Fragment::new().with(match &detail.project.question {
			Some(question) => Text(question.clone()).class("italic"),
			None => View(),
		}))
		.child(
			View()
				.class("flex-row flex-wrap items-center justify-between gap-2 mt-2")
				.child(
					navigation
						.link(
							Export {
								project: id,
								style: Default::default(),
							},
							"Export bibliography",
						)
						.class(ui::LINK)
						.child(Text("Export bibliography")),
				)
				.child(
					ui::Secondary::builder()
						.label("Delete project")
						.on_press(move || {
							let navigation = to_library.clone();
							Store::current()
								.delete_project(id, move || navigation.navigate(Library));
						})
						.build()
						.into_view()
						.class(ui::DANGER),
				),
		);

	let sources = if detail.sources.is_empty() {
		Text("Nothing clipped yet. Clip a quote by hand or with the browser extension.")
			.class(ui::QUIET)
	} else {
		View().class("gap-3").children(
			detail
				.sources
				.iter()
				.map(|source| {
					let clips = detail.clips_from(source).map(|clip| {
						navigation
							.link(
								ClipPage {
									project: id,
									clip: clip.id,
								},
								format!("Clip: {}", clip.quote),
							)
							.child(
								View()
									.class("gap-1 min-h-11 border-l-4 border-amber-600 pl-3 py-2")
									.child(
										Text(format!("\u{201c}{}\u{201d}", clip.quote))
											.class("font-serif text-lg leading-normal"),
									)
									.children(
										Fragment::new()
											.with(match &clip.note {
												Some(note) => Text(note.clone()).class(ui::QUIET),
												None => View(),
											})
											.with(if clip.tags.is_empty() {
												View()
											} else {
												Text(
													commonplace_shared::tags::parse(&clip.tags)
														.iter()
														.map(|tag| format!("#{tag}"))
														.collect::<Vec<_>>()
														.join(" "),
												)
												.class("text-sm text-amber-800 dark:text-amber-300")
											}),
									),
							)
					});

					ui::PanelCard::builder()
						.build()
						.child(Heading(3, source.title.clone()).class("text-lg font-semibold"))
						.child(
							Text(
								[
									source.author.clone(),
									source.site.clone(),
									source.published.clone(),
								]
								.into_iter()
								.flatten()
								.collect::<Vec<_>>()
								.join(" · "),
							)
							.class(ui::QUIET),
						)
						.child(View().class("gap-2").children(clips.collect::<Fragment>()))
				})
				.collect::<Fragment>(),
		)
	};

	let research = View()
		.class("min-w-0 gap-4 lg:flex-1")
		.child(header)
		.child(
			ui::Section::builder()
				.text("Sources and clips")
				.build()
				.into_view(),
		)
		.children(Fragment::new().with(sources))
		.child(Notes(detail));

	View()
		.class("gap-5 lg:flex-row lg:items-start lg:gap-8")
		.child(research)
		.child(ClipForm(id).class("lg:w-96"))
}

#[component]
fn Notes(detail: &ProjectDetail) -> Element {
	let id = detail.project.id;
	let draft = Store::current().with(|state| state.note.clone());
	ui::PanelCard::builder()
		.build()
		.child(ui::Section::builder().text("Notes").build())
		.children(detail.notes.iter().map(|note| {
			let note_id = note.id;
			View()
				.class("gap-2 items-start sm:flex-row sm:justify-between")
				.child(Text(note.body.clone()).class("sm:flex-1 leading-relaxed"))
				.child(
					ui::Secondary::builder()
						.label("Delete note")
						.on_press(move || {
							Store::current().delete_note(id, note_id);
						})
						.build()
						.into_view()
						.class(ui::DANGER),
				)
		}))
		.child(
			ui::Field::builder()
				.label("New note")
				.value(&draft)
				.placeholder("What did you notice?")
				.on_change(|value| {
					Store::current().note().set(value.to_owned());
				})
				.build(),
		)
		.child(
			ui::Primary::builder()
				.label("Add note")
				.enabled(!draft.trim().is_empty())
				.on_press(move || {
					Store::current().add_note(id);
				})
				.build(),
		)
}

#[component]
fn ClipForm(id: ProjectId) -> Element {
	let store = Store::current();
	let (draft, busy) = store.with(|state| (state.clip.clone(), state.busy));
	let ready = !draft.url.trim().is_empty() && !draft.quote.trim().is_empty();
	let edit = |change: fn(&mut ClipDraft, &str)| {
		move |value: &str| Store::current().clip().update(|clip| change(clip, value))
	};
	ui::PanelCard::builder()
		.build()
		.child(ui::Section::builder().text("Clip a quote by hand").build())
		.child(
			ui::Field::builder()
				.label("Quote")
				.value(&draft.quote)
				.placeholder("The passage worth keeping")
				.on_change(edit(|draft, value| draft.quote = value.to_owned()))
				.build(),
		)
		.child(
			ui::Field::builder()
				.label("Page address")
				.value(&draft.url)
				.placeholder("https://")
				.on_change(edit(|draft, value| draft.url = value.to_owned()))
				.build(),
		)
		.child(
			ui::Field::builder()
				.label("Page title")
				.value(&draft.title)
				.placeholder("")
				.on_change(edit(|draft, value| draft.title = value.to_owned()))
				.build(),
		)
		.child(
			ui::Field::builder()
				.label("Author")
				.value(&draft.author)
				.placeholder("Optional")
				.on_change(edit(|draft, value| draft.author = value.to_owned()))
				.build(),
		)
		.child(
			ui::Field::builder()
				.label("Site")
				.value(&draft.site)
				.placeholder("Optional")
				.on_change(edit(|draft, value| draft.site = value.to_owned()))
				.build(),
		)
		.child(
			ui::Field::builder()
				.label("Published")
				.value(&draft.published)
				.placeholder("YYYY-MM-DD, optional")
				.on_change(edit(|draft, value| draft.published = value.to_owned()))
				.build(),
		)
		.child(
			ui::Field::builder()
				.label("Your note")
				.value(&draft.note)
				.placeholder("Optional")
				.on_change(edit(|draft, value| draft.note = value.to_owned()))
				.build(),
		)
		.child(
			ui::Field::builder()
				.label("Tags")
				.value(&draft.tags)
				.placeholder("method, cities")
				.on_change(edit(|draft, value| draft.tags = value.to_owned()))
				.build(),
		)
		.child(
			ui::Primary::builder()
				.label("Save clip")
				.enabled(ready && !busy)
				.on_press(move || Store::current().add_clip(id))
				.build(),
		)
}
