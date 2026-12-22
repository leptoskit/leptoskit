//! The glossary: the words the admin uses, in two cards.

use leptoskit::prelude::*;

use crate::components;
use crate::style;

const GLOSSARY: &[(&str, &str)] = &[
	(
		"Plan",
		"The list of changes OpenTofu would make so what exists matches [infra]. Making one \
		 changes nothing.",
	),
	(
		"Apply",
		"Running exactly one reviewed plan. It's refused if the configuration, provider lock, or \
		 state moved since.",
	),
	(
		"Replace",
		"Deleting a resource and creating a new one, because the change can't be made in place.",
	),
	(
		"Drift",
		"A difference between [infra] and what exists that nobody planned: someone changed \
		 something by hand.",
	),
	(
		"First release",
		"The first deploy of a project: it creates the database and runs every migration.",
	),
	(
		"Maintenance",
		"A deploy that shows visitors a maintenance page and asks live connections to come back \
		 later.",
	),
	(
		"Rollback",
		"Moving traffic back to an older image. Database changes stay.",
	),
	(
		"p95",
		"The time 95 of every 100 requests finish within. The slowest 5 are what people remember.",
	),
	(
		"Error rate",
		"The share of requests that ended in a server error (5xx).",
	),
	(
		"Operation",
		"One action the control service ran for a project, with every step recorded.",
	),
];

const ANALYTICS_GLOSSARY: &[(&str, &str)] = &[
	(
		"Distinct id",
		"The id an event is sent under: an anonymous one before sign-in, the account's after. One \
		 person can have several.",
	),
	(
		"Session",
		"A run of events from one browser with no gap longer than 30 minutes.",
	),
	(
		"Bounce",
		"A session with one pageview and under 10 seconds. Bounce rate is the share of sessions \
		 that bounced.",
	),
	(
		"Channel",
		"Where a session came from, worked out once from its referrer and utm_* tags: Direct, \
		 Organic search, Referral, Social, Email, Paid search.",
	),
	(
		"Typed event",
		"An event declared as a Rust struct with #[derive(Event)]. It sends values in field \
		 order, without property names.",
	),
	(
		"Cohort",
		"The people who did something first in the same period: a row of the retention grid.",
	),
	(
		"Actors",
		"The people behind one number: a day of a trend, a funnel step, a retention cell.",
	),
];

const NOTIFICATIONS_GLOSSARY: &[(&str, &str)] = &[
	(
		"Topic",
		"A name people are subscribed to, such as news.sports. A send to a topic reaches its \
		 subscribers now and as the fanout reaches them.",
	),
	(
		"Condition",
		"A sentence over topics, attributes and devices, such as 'news' in topics && user.plan == \
		 'pro'. A send to one reaches whoever it holds for.",
	),
	(
		"Registry",
		"Everyone the notifications service knows: someone your server gave an attribute or a \
		 topic, who set a preference, or whose device enrolled. Everyone means the registry, not \
		 every account.",
	),
	(
		"Fanout",
		"Writing a send's inbox rows and pushes in batches of 500, walking a topic's subscribers \
		 or the registry, until the whole audience has its rows.",
	),
	(
		"Opt-out",
		"A person turning off a category. A send in that category skips them, so they're the part \
		 lost before the inbox.",
	),
	(
		"Provider acceptance",
		"APNs, FCM or Web Push taking a push. Accepted means the provider has it, not that the \
		 device showed it or anyone saw it.",
	),
	(
		"Silent message",
		"A data message your app's code receives without showing anything. It writes no inbox \
		 row, carries no sound, image or link, and browsers aren't sent one.",
	),
];

fn terms(entries: &[(&'static str, &'static str)]) -> Element {
	let mut list = View().class("flex-col gap-3");

	for (term, meaning) in entries {
		list = list.child(
			View()
				.class("flex-col gap-0.5 border-b border-[var(--admin-line)] pb-3")
				.child(Text(*term).class("text-[15px] font-semibold text-[var(--admin-ink)]"))
				.child(Text(*meaning).class(style::SECONDARY)),
		);
	}

	list
}

/// The glossary's content.
pub(crate) fn content() -> Element {
	View()
		.class("flex-col gap-5 max-w-[720px]")
		.child(Heading(1, "Glossary").class(style::PAGE_TITLE))
		.child(
			components::card("Analytics")
				.child(terms(ANALYTICS_GLOSSARY))
				.build(),
		)
		.child(
			components::card("Notifications")
				.test_id("glossary-notifications")
				.child(terms(NOTIFICATIONS_GLOSSARY))
				.build(),
		)
		.child(
			components::card("Infrastructure")
				.child(terms(GLOSSARY))
				.build(),
		)
}
