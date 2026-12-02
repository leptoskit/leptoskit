//! The Messaging area's Notifications page: the four figures over the send
//! list, read from the notifications service, or what to set when the admin
//! isn't connected to it.

use leptoskit::prelude::*;

use crate::components;
use crate::components::Tone;
use crate::model::notifications::Figure;
use crate::model::notifications::Figures;
use crate::model::notifications::Notifications;
use crate::model::notifications::State;
use crate::style;

/// What connects the admin to the notifications service.
const CONNECT: &str = r"# Wherever the admin runs: the main site's notifications service,
# at an address the admin can reach, and the token its server uses.
export LEPTOSKIT_SERVICE_NOTIFICATIONS_URL=http://127.0.0.1:3120
export LEPTOSKIT_SERVICE_NOTIFICATIONS_TOKEN=…   # the same token as the site's server
lk admin serve --main-site https://notes.example";

/// How the app's server sends: every send it makes is counted here.
const FIRST_SEND: &str = "use leptoskit_notifications::SendSpec;
use leptoskit_notifications::SendTarget;
use leptoskit_rpc::client::call_as_app;

call_as_app(leptoskit_notifications::Send {
    idempotency_key: format!(\"invoice-paid-{invoice_id}\"),
    spec: SendSpec {
        category: \"billing\".into(),
        title: \"Invoice paid\".into(),
        ..SendSpec::default()
    },
    target: SendTarget::Topic(\"billing\".into()),
    validate_only: false,
})
.await?;";

/// The Notifications page.
pub(crate) fn page(notifications: &Notifications) -> Element {
	let header = components::header(
		"Notifications",
		"What your app's server sends: to an inbox on every device, and as a push where the \
		 person has one.",
		Vec::new(),
	);

	match &notifications.state {
		State::NotConfigured => {
			View()
				.class("flex-col gap-5")
				.test_id("notifications-not-configured")
				.child(header)
				.child(components::empty_state(
					"Connect the admin to your notifications",
					"The admin is its own app, so it reads your site's notifications the way your \
					 site's server does: from the notifications service, signed with the \
					 service's token. It hasn't been given either yet. Set both where the admin \
					 runs, then reload:",
					Some((CONNECT, "shell")),
					"The token is the app's: with it the admin can send to anyone, so keep it in \
					 the admin's environment, never in a page. AdminBuilder::notifications does \
					 the same from Rust.",
				))
		}
		State::Unreachable(failure) => {
			View()
				.class("flex-col gap-5")
				.test_id("notifications-unreachable")
				.child(header)
				.child(
					components::card("The notifications service didn't answer")
						.child(components::status_word(Tone::Bad, "Not connected"))
						.child(Text(failure.clone()).class(style::BODY))
						.child(
							Text(
								"Nothing on this page is guessed, so it shows nothing until the \
								 service answers. Reload once it's back.",
							)
							.class(style::MUTED),
						)
						.build(),
				)
		}
		State::Connected(figures) => {
			View()
				.class("flex-col gap-5")
				.test_id("notifications")
				.child(header)
				.child(tiles(figures))
				.child(
					components::card("Send from your server")
						.aside("every send it makes counts here")
						.child(
							Text(
								"Your server sends with the service's token, the one the admin \
								 reads with. A stable idempotency key makes a retry count once:",
							)
							.class(style::SECONDARY),
						)
						.child(components::paper_code(FIRST_SEND, "Rust"))
						.build(),
				)
		}
	}
}

/// The four figures, four across on a wide screen, two on a tablet, and
/// one above another on a phone.
fn tiles(figures: &Figures) -> Element {
	View()
		.class("grid grid-cols-4 gap-4 max-lg:grid-cols-2 max-sm:grid-cols-1")
		.test_id("notification-figures")
		.child(tile("reach", &figures.reach))
		.child(tile("push", &figures.push))
		.child(tile("sent-this-week", &figures.sent_this_week))
		.child(tile("read-rate", &figures.read_rate))
}

fn tile(id: &str, figure: &Figure) -> Element {
	let mut card = components::card(figure.label.clone());

	if !figure.value.is_empty() {
		card = card.child(
			Text(figure.value.clone())
				.class(style::HERO_NUMBER)
				.test_id("stat-value"),
		);
	}

	if !figure.parts.is_empty() {
		let mut parts = View().class("flex-col gap-1").test_id("stat-parts");

		for part in &figure.parts {
			let mut row = View()
				.class("flex-row items-center gap-2")
				.child(
					Text(part.label.clone())
						.class("min-w-0 flex-1 truncate text-sm text-[var(--admin-ink-2)]"),
				)
				.child(
					Text(part.value.clone())
						.class("text-lg font-semibold tabular-nums text-[var(--admin-ink)]"),
				);

			if let Some(note) = &part.note {
				row = row.child(Text(note.clone()).class(style::LABEL));
			}

			parts = parts.child(row);
		}

		card = card.child(parts);
	}

	card.child(Text(figure.detail.clone()).class("text-[13px] text-[var(--admin-ink-3)]"))
		.build()
		.test_id(format!("stat:{id}"))
}
