//! `/clip`: the extension's popup. Clip the page you're on, or hand over to
//! the clipper to pick a passage on the page itself.

use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

use commonplace_shared::ExtensionMessage;
use commonplace_shared::ExtensionReply;
use commonplace_shared::NewClipInput;
use commonplace_shared::TextQuote;
use leptoskit::prelude::*;

use crate::browser;
use crate::routes::Navigation;
use crate::store::Load;
use crate::store::Store;
use crate::ui;

/// The popup reads the tab once, when it opens.
static READ_TAB: AtomicBool = AtomicBool::new(false);

thread_local! {
	static TAB: std::cell::Cell<Option<(i64, Option<i64>)>> = const { std::cell::Cell::new(None) };
}

#[component]
pub fn Page(navigation: &Navigation) -> Element {
	let _ = navigation;

	if !browser::IN_EXTENSION {
		return ui::ExtensionOnly::builder().build();
	}

	let store = Store::current();

	if !READ_TAB.swap(true, Ordering::Relaxed) {
		let store = store.clone();
		crate::tasks::spawn(async move {
			if let Some((tab, window, page)) = browser::active_tab().await {
				TAB.set(Some((tab, window)));
				store.extension().update(|extension| extension.page = page);
			}
		});
	}

	let (page, projects, chosen, draft, status) = store.with(|state| {
		(
			state.extension.page.clone(),
			state.library.ready().cloned().unwrap_or_default(),
			state.extension.project,
			state.clip.clone(),
			state.extension.status.clone(),
		)
	});
	let Some(page) = page else {
		return View()
			.class("gap-3")
			.child(
				ui::Title::builder()
					.text("Clip this page")
					.build()
					.into_view(),
			)
			.child(Text("Open a web page to clip from it.").class(ui::QUIET));
	};
	if matches!(
		store.with(|state| state.library.clone()),
		Load::Idle | Load::Loading
	) {
		return ui::Loading::builder().what("your projects").build();
	}
	let ready = chosen.is_some() && !draft.quote.trim().is_empty();
	let save_page = page.clone();

	View()
		.class("gap-3")
		.child(
			ui::Title::builder()
				.text("Clip this page")
				.build()
				.into_view(),
		)
		.child(
			ui::PanelCard::builder()
				.build()
				.child(Text(page.title.clone()).class("font-semibold"))
				.child(Text(page.url.clone()).class(ui::QUIET)),
		)
		.child(
			ui::Primary::builder()
				.label("Clip a passage on the page")
				.enabled(true)
				.on_press(|| {
					crate::tasks::spawn(async {
						if let Some((tab, _)) = TAB.get() {
							match browser::clip_on(tab).await {
								Ok(()) => browser::close_window(),
								Err(message) => Store::current()
									.extension()
									.update(|extension| extension.status = Some(message)),
							}
						}
					});
				})
				.build()
				.into_view(),
		)
		.child(
			ui::Section::builder()
				.text("Or type the quote")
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
		.child(
			ui::Field::builder()
				.label("Quote")
				.value(&draft.quote)
				.placeholder("The passage worth keeping")
				.on_change(|value| {
					Store::current()
						.clip()
						.update(|clip| clip.quote = value.to_owned());
				})
				.build()
				.into_view(),
		)
		.child(
			ui::Field::builder()
				.label("Your note")
				.value(&draft.note)
				.placeholder("Optional")
				.on_change(|value| {
					Store::current()
						.clip()
						.update(|clip| clip.note = value.to_owned());
				})
				.build()
				.into_view(),
		)
		.child(
			ui::Field::builder()
				.label("Tags")
				.value(&draft.tags)
				.placeholder("method, cities")
				.on_change(|value| {
					Store::current()
						.clip()
						.update(|clip| clip.tags = value.to_owned());
				})
				.build()
				.into_view(),
		)
		.child(
			ui::Primary::builder()
				.label("Save clip")
				.enabled(ready)
				.on_press(move || {
					let store = Store::current();
					let (draft, project) =
						store.peek(|state| (state.clip.clone(), state.extension.project));
					let input = NewClipInput {
						project,
						page: save_page.clone(),
						quote: TextQuote {
							exact: draft.quote.trim().to_owned(),
							prefix: None,
							suffix: None,
						},
						note: Some(draft.note.clone()).filter(|note| !note.trim().is_empty()),
						tags: draft.tags.clone(),
					};
					crate::tasks::spawn(async move {
						let reply = browser::ask(ExtensionMessage::Clip(Box::new(input))).await;
						let store = Store::current();
						if matches!(reply, ExtensionReply::Saved(_) | ExtensionReply::Queued) {
							store.clip().set(crate::store::ClipDraft::default());
						}

						store
							.extension()
							.update(|extension| extension.status = Some(browser::status(&reply)));
					});
				})
				.build()
				.into_view(),
		)
		.children(Fragment::new().with(match status {
			Some(status) => Status(status).class("text-sm"),
			None => View(),
		}))
}
