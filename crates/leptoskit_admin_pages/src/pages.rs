//! The pages this crate builds, each framed by the [`Shell`].

mod analytics;
mod compose;
mod crashes;
mod glossary;
mod health;
mod infra;
mod insight;
mod learn;
mod library;

mod live;
mod notifications;
mod people;
mod project;
mod signin;
mod users;
mod web;

use leptoskit::prelude::Element;
use leptoskit::reactive::Get as _;
pub use signin::host;
pub(crate) use web::path as web_path;

use crate::model::Page;
use crate::shell::Shell;

/// Gets the Users area's operator screens ready, in the owner that holds
/// the page's `QueryClient`: in the admin's look, and signing in again at
/// the main site.
pub(crate) fn provide_auth_screens() {
	users::provide();
}

/// The function that builds the page's tree, with the page's own state made
/// once beside it.
pub(crate) fn screen_of(shell: &Shell) -> Box<dyn Fn() -> Element + Send + Sync> {
	let shell = shell.clone();

	match &shell.model.page {
		Page::Operation(operation) if operation.running => {
			let follow = infra::Follow::open(&operation.id);
			Box::new(move || {
				let Page::Operation(operation) = &shell.model.page else {
					return shell.frame(content(&shell.model.page));
				};
				shell.frame(infra::operation(operation, Some(follow)))
			})
		}

		Page::Project(project) => {
			let actions = project::Actions::new(&project.id, shell.confirm, shell.notice);

			if let crate::model::project::Body::Changes(changes) = &project.body
				&& changes.workings_by_default
			{
				// The plan's Workings open by default the first three times.
				crate::shell::preference(r#"{"kind":"use_note","note":"plan-workings"}"#);
			}

			Box::new(move || {
				let Page::Project(project) = &shell.model.page else {
					return shell.frame(content(&shell.model.page));
				};
				shell.frame(project::page(project, Some(actions)))
			})
		}
		Page::People(people) => {
			let search = people::Search::new(people);
			Box::new(move || {
				let Page::People(people) = &shell.model.page else {
					return shell.frame(content(&shell.model.page));
				};
				shell.frame(people::list(people, Some(search)))
			})
		}
		Page::Person(person) => {
			let actions = people::Actions::new(person, shell.confirm, shell.notice);
			Box::new(move || {
				let Page::Person(person) = &shell.model.page else {
					return shell.frame(content(&shell.model.page));
				};
				shell.frame(people::person(person, Some(actions)))
			})
		}
		Page::Crash(crash) => {
			let actions = crashes::Actions::new(crash, shell.confirm, shell.notice);
			Box::new(move || {
				let Page::Crash(crash) = &shell.model.page else {
					return shell.frame(content(&shell.model.page));
				};
				shell.frame(crashes::crash(crash, Some(actions)))
			})
		}
		Page::Live(live) => {
			let watch = live::Watch::new(live);
			Box::new(move || {
				let Page::Live(live) = &shell.model.page else {
					return shell.frame(content(&shell.model.page));
				};
				shell.frame(live::page(live, Some(watch)))
			})
		}
		// The pages that read themselves again as events arrive; the
		// builders and the web overview also change in place.
		Page::Insight(_) | Page::Web(_) | Page::Dashboard(_) | Page::Notice(_) => {
			let swap = crate::analytics::swap::Swap::new(
				shell.page,
				shell.workings,
				&shell.model.viewer.app_name,
			);
			leptoskit_reactive::provide_context(swap);
			let actions = insight::Actions::new(shell.confirm, shell.notice);
			Box::new(move || {
				// The page a swap put in place, or the server's.
				let page = shell.page.get();
				shell.frame(match &page {
					Page::Insight(insight) => insight::page(insight, Some(actions)),
					Page::Web(web) => web::page(web, Some(actions)),
					page => content(page),
				})
			})
		}
		Page::Notifications(_) => {
			let actions = notifications::RowActions::new(shell.confirm, shell.notice);
			Box::new(move || {
				let Page::Notifications(list) = &shell.model.page else {
					return shell.frame(content(&shell.model.page));
				};
				shell.frame(notifications::page(list, Some(actions)))
			})
		}
		Page::NotificationResults(results) => {
			let actions = notifications::RowActions::new(shell.confirm, shell.notice);

			// Reading a send's results is a Learn lesson.
			if matches!(
				results.state,
				crate::model::notifications::State::Connected(_)
			) {
				crate::shell::preference(r#"{"kind":"use_note","note":"notification-results"}"#);
			}

			Box::new(move || {
				let Page::NotificationResults(results) = &shell.model.page else {
					return shell.frame(content(&shell.model.page));
				};
				shell.frame(notifications::results(results, Some(actions)))
			})
		}
		Page::Audiences(_) => {
			let actions = notifications::RowActions::new(shell.confirm, shell.notice);
			Box::new(move || {
				let Page::Audiences(audiences) = &shell.model.page else {
					return shell.frame(content(&shell.model.page));
				};
				shell.frame(notifications::audiences(audiences, Some(actions)))
			})
		}
		Page::Composer(composer) => {
			let writing = match &composer.state {
				crate::model::notifications::State::Connected(draft) => {
					Some(compose::Writing::new(draft, shell.page, shell.workings))
				}
				_ => None,
			};

			Box::new(move || {
				let Page::Composer(composer) = &shell.model.page else {
					return shell.frame(content(&shell.model.page));
				};
				shell.frame(compose::page(composer, writing))
			})
		}
		// Nobody is signed in to see the shell, so sign-in has none.
		Page::SignIn(_) => {
			let start = signin::Start::new();
			Box::new(move || {
				let Page::SignIn(sign_in) = &shell.model.page else {
					return content(&shell.model.page);
				};
				signin::page(&shell.model.viewer, sign_in, Some(start))
			})
		}
		_ => Box::new(move || shell.frame(content(&shell.model.page))),
	}
}

/// The content of `page`, without the frame, for a page that has no state
/// of its own. The admin uses it for the parts of a page it still renders
/// itself.
#[must_use]
pub fn content(page: &Page) -> Element {
	match page {
		Page::Glossary => glossary::content(),
		Page::Learn(learn) => learn::hub(learn),
		Page::Lesson(lesson) => learn::lesson(lesson),
		Page::Projects(cards) => infra::projects(cards),
		Page::Operation(operation) => infra::operation(operation, None),
		Page::Project(project) => project::page(project, None),
		Page::Library(library) => library::page(library),
		Page::People(people) => people::list(people, None),
		Page::Person(person) => people::person(person, None),
		Page::Crashes(crashes) => crashes::list(crashes),
		Page::Crash(crash) => crashes::crash(crash, None),
		Page::Insight(insight) => insight::page(insight, None),
		Page::Live(live) => live::page(live, None),
		Page::Web(web) => web::page(web, None),
		Page::Dashboard(dashboard) => analytics::dashboard(dashboard),
		Page::Actors(actors) => analytics::actors(actors),
		Page::Notice(notice) => analytics::notice(notice),
		Page::Notifications(notifications) => notifications::page(notifications, None),
		Page::NotificationResults(results) => notifications::results(results, None),
		Page::Audiences(audiences) => notifications::audiences(audiences, None),
		Page::Composer(composer) => compose::page(composer, None),
		Page::Users(users) => users::page(users),
		// Drawn by `screen_of`, which knows the viewer.
		Page::SignIn(_) => {
			leptoskit::prelude::Text("Sign in to see this page.").class(crate::style::MUTED)
		}
	}
}
