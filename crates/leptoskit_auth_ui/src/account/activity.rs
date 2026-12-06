//! "Recent activity": what happened to the account lately, newest first,
//! each with when, the browser, and where it came from.

use leptoskit_auth::Activity;
use leptoskit_auth::ActivityQuery;
use leptoskit_auth::ErrorResponse;
use leptoskit_auth::Event;
use leptoskit_auth::client::activity;
use leptoskit_db::Id;
use leptoskit_native::Element;
use leptoskit_native::components::Button;
use leptoskit_native::components::Status;
use leptoskit_native::components::View;
use leptoskit_query::QueryHandle;
use leptoskit_query::QueryObserverOptions;
use leptoskit_query::use_query_with;
use leptoskit_reactive::Get;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::Set;

use super::devices::browser_name;
use super::devices::whereabouts;
use crate::Element as Part;
use crate::parts::row;
use crate::parts::section;
use crate::parts::unloaded;
use crate::use_appearance;
use crate::use_messages;

/// How many entries the server sends at a time.
const PAGE: usize = 50;

/// The recent activity section's state.
#[derive(Clone, Copy)]
pub(crate) struct ActivityState {
	list: QueryHandle<Vec<Activity>, ErrorResponse>,
	/// The entry the page shown starts after, or `None` for the newest.
	before: RwSignal<Option<Id<Event>>>,
}

impl ActivityState {
	pub(crate) fn new(enabled: impl Fn() -> bool + Send + Sync + 'static) -> Self {
		let before = RwSignal::new(None);

		Self {
			list: use_query_with(
				activity(),
				move || ActivityQuery {
					before: before.get(),
				},
				QueryObserverOptions::default().with_enabled(enabled),
			),
			before,
		}
	}

	pub(crate) fn view(&self) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let mut body = Vec::new();
		let before = self.before;

		match self.list.data() {
			Some(entries) if entries.is_empty() && before.get().is_none() => {
				body.push(Status(messages.no_activity()).class(appearance.class(Part::Empty)));
			}
			Some(entries) => {
				body.extend(entries.iter().map(entry));

				let older = (entries.len() >= PAGE)
					.then(|| entries.last().map(|last| last.id))
					.flatten()
					.map(|last| {
						Button(messages.older_activity())
							.on_press(move || before.set(Some(last)))
							.class(appearance.class(Part::SecondaryButton))
					});
				let newest = before.get().is_some().then(|| {
					Button(messages.newest_activity())
						.on_press(move || before.set(None))
						.class(appearance.class(Part::LinkButton))
				});

				if older.is_some() || newest.is_some() {
					body.push(
						View()
							.class(appearance.class(Part::RowActions))
							.children(older)
							.children(newest),
					);
				}
			}
			None => {
				let list = self.list;
				body.push(unloaded(self.list.error(), move || drop(list.refetch())));
			}
		}

		section(
			messages.activity_title(),
			messages.activity_description(),
			body,
		)
	}
}

/// One entry: what happened, when, who did it if support did, from which
/// browser, and where.
pub(crate) fn entry(activity: &Activity) -> Element {
	let messages = use_messages();
	let what = messages.activity(activity.kind, activity.detail.as_deref());
	let when = messages.date_time(activity.at);
	let browser = browser_name(
		messages.as_ref(),
		activity.browser.as_deref(),
		activity.browser_version.as_deref(),
		activity.os.as_deref(),
	);
	let from = whereabouts(activity.place.as_ref(), activity.ip_address.as_deref());
	// Only operators are told which of them, or which platform, did it.
	let by = match activity.actor_name.as_deref() {
		Some(name) => Some(messages.by_named(name)),
		None => activity.by_operator.then(|| messages.by_operator()),
	};
	let detail = [Some(when), by, browser, from]
		.into_iter()
		.flatten()
		.collect::<Vec<_>>()
		.join(" · ");

	row(what, [], [detail], [])
}
