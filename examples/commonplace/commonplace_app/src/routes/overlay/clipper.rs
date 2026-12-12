//! `/overlay/clipper`: the clipper, in a frame on the page you're reading.
//! It takes the selection with a little text on each side, so the quote can
//! be found and highlighted on the page again.

use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

use commonplace_shared::ExtensionMessage;
use commonplace_shared::ExtensionReply;
use commonplace_shared::NewClipInput;
use leptoskit::prelude::*;

use crate::browser;
use crate::routes::Navigation;
use crate::store::Store;
use crate::ui;

static CONNECTED: AtomicBool = AtomicBool::new(false);

#[component]
pub fn Page(navigation: &Navigation) -> Element {
	let _ = navigation;

	if !browser::IN_EXTENSION {
		return ui::ExtensionOnly::builder().build();
	}

	if !CONNECTED.swap(true, Ordering::Relaxed) {
		crate::tasks::spawn(frame::connect());
	}

	let store = Store::current();
	let (quote, page, projects, chosen, draft, status) = store.with(|state| {
		(
			state.extension.quote.clone(),
			state.extension.page.clone(),
			state.library.ready().cloned().unwrap_or_default(),
			state.extension.project,
			state.clip.clone(),
			state.extension.status.clone(),
		)
	});
	let close = ui::Secondary::builder()
		.label("Close")
		.on_press(|| crate::tasks::spawn(frame::close()))
		.build();
	let Some(quote) = quote else {
		return View()
			.class("gap-2 p-3")
			.child(
				ui::Section::builder()
					.text("Clip to Commonplace")
					.build()
					.into_view(),
			)
			.child(Text("Select the passage you want, and it appears here.").class(ui::QUIET))
			.children(Fragment::new().with(close));
	};
	let ready = chosen.is_some() && page.is_some();
	View()
		.class("gap-2 p-3 bg-white dark:bg-stone-900")
		.child(
			ui::Section::builder()
				.text("Clip to Commonplace")
				.build()
				.into_view(),
		)
		.child(Text(format!("\u{201c}{}\u{201d}", quote.exact)).class("italic"))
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
			View()
				.class("flex-row flex-wrap gap-2")
				.child(
					ui::Primary::builder()
						.label("Save clip")
						.enabled(ready)
						.on_press(move || {
							let store = Store::current();
							let input = store.peek(|state| NewClipInput {
								project: state.extension.project,
								page: state.extension.page.clone().unwrap_or_default(),
								quote: state.extension.quote.clone().unwrap_or_default(),
								note: Some(state.clip.note.clone())
									.filter(|note| !note.trim().is_empty()),
								tags: state.clip.tags.clone(),
							});
							crate::tasks::spawn(async move {
								let reply =
									browser::ask(ExtensionMessage::Clip(Box::new(input))).await;
								let store = Store::current();
								if matches!(
									reply,
									ExtensionReply::Saved(_) | ExtensionReply::Queued
								) {
									store.clip().set(crate::store::ClipDraft::default());
								}

								store.extension().update(|extension| {
									extension.status = Some(browser::status(&reply))
								});
							});
						})
						.build()
						.into_view(),
				)
				.children(Fragment::new().with(close)),
		)
		.children(Fragment::new().with(match status {
			Some(status) => Status(status).class("text-sm"),
			None => View(),
		}))
}

/// The page this frame sits on.
mod frame {
	#[cfg(feature = "extension")]
	use std::cell::RefCell;

	#[cfg(feature = "extension")]
	use leptoskit::extension::page::Page;

	#[cfg(feature = "extension")]
	thread_local! {
		static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
	}

	/// Reads the selection and the page, follows the selection as it
	/// changes, and places the frame beside it.
	pub async fn connect() {
		#[cfg(all(feature = "extension", target_arch = "wasm32"))]
		{
			use commonplace_shared::PageInput;
			use commonplace_shared::TextQuote;
			use leptoskit::extension::page;
			use leptoskit::extension::page::PageEvent;
			use leptoskit::extension::page::Placement;
			use leptoskit::prelude::Update;

			use crate::store::Store;

			let Ok(page) = page::connect().await else {
				return;
			};
			let info = page.info().await.unwrap_or_default();
			let quote = |selection: page::Selection| TextQuote {
				exact: selection.text,
				prefix: Some(selection.before).filter(|text| !text.is_empty()),
				suffix: Some(selection.after).filter(|text| !text.is_empty()),
			};
			let selection = page.selection().await.ok().flatten();
			let found = selection.is_some();
			Store::current().extension().update(|extension| {
				extension.page = Some(PageInput {
					url: info.url,
					title: info.title,
					author: info.author,
					site: info.site,
					published: info.published,
				});
				extension.quote = selection.map(quote);
			});
			page.on_event(move |event| {
				if let PageEvent::Selection(Some(selection)) = event {
					Store::current().extension().update(|extension| {
						extension.quote = Some(quote(selection));
						extension.status = None;
					});
				}
			});
			let _ = page
				.place(if found {
					Placement::NearSelection {
						width: 380.0,
						height: 360.0,
					}
				} else {
					Placement::Corner {
						width: 380.0,
						height: 160.0,
					}
				})
				.await;
			PAGE.with_borrow_mut(|kept| *kept = Some(page));
		}
	}

	/// Takes the frame off the page.
	pub async fn close() {
		#[cfg(feature = "extension")]
		{
			let page = PAGE.with_borrow_mut(Option::take);

			if let Some(page) = page {
				let _ = page.close().await;
			}
		}
	}
}
