//! Changes take effect only on the owner's explicit button press.

use std::sync::Arc;

use leptoskit::native::Keyboard;
use leptoskit::native::Role;
use leptoskit::prelude::*;
use leptoskit::query::MutateCallbacks;
use leptoskit::query::SuccessArgs;
use leptoskit::rpc::client::Args;
use leptoskit::rpc::client::query_scope;
use leptoskit_cloud::projects;
use leptoskit_cloud::projects::CollectionChange;
use leptoskit_cloud::projects::CollectionSettings;
use leptoskit_cloud::projects::ProjectDetail;
use leptoskit_cloud::projects::SetProjectCollection;

use super::Settings;
use crate::components::Kind;
use crate::components::field_focused;
use crate::components::plain_button;
use crate::components::text_input;
use crate::console::Console;
use crate::console::project::CollectionDraft;
use crate::console::project::ProjectSettings;
use crate::console::rpc_refusal;
use crate::style;

/// The switches show the draft. Compare it with the saved permissions so
/// even an untouched suggestion requires a deliberate confirmation.
pub(super) fn card(console: &Console, settings: &Settings) -> Element {
	let state = console.project_settings;
	let saved = settings.collection;
	let draft = state
		.collection
		.get()
		.filter(|edit| edit.revision == saved.revision)
		.unwrap_or_else(|| CollectionDraft::from(saved));
	let send = state.save_collection;
	let busy = send.is_pending();
	let switch = |label: &'static str, hint: &str, on, field: fn(&mut CollectionDraft, bool)| {
		View()
			.class("flex-row items-center gap-4 w-full")
			.child(
				View()
					.class("flex-col flex-1 min-w-0 gap-1")
					.child(Text(label).class(style::BODY))
					.child(Text(hint.to_owned()).class(style::SECONDARY)),
			)
			.child(
				Switch(on)
					.accessibility_label(label)
					.enabled(!busy)
					.on_toggle(move |value| edit(state, saved, |form| field(form, value))),
			)
	};
	let starts = (draft.analytics && !saved.analytics) || (draft.crashes && !saved.crashes);
	let days = draft.days.trim().parse::<u16>().ok().filter(|d| *d > 0);
	let input = text_input(
		console,
		&draft.days,
		Keyboard::Number,
		!busy,
		move |value| edit(state, saved, |form| value.clone_into(&mut form.days)),
		// Enter in a retention field must never approve collection.
		Arc::new(|| {}),
		None,
	)
	.class(style::NUMBER_INPUT);
	let project = settings.project.slug.clone();
	let organization = settings.organization.slug.clone();
	let mut card = View()
		.class(style::CARD)
		.test_id("project-collection")
		.role(Role::Region)
		.accessibility_label("Crashes and analytics")
		.child(
			View()
				.class(style::CARD_HEAD)
				.child(Heading(2, "Crashes and analytics").class(style::CARD_TITLE))
				.child(
					Text(if saved.pending {
						"Collection is off until you confirm. Your app still needs each user’s consent."
					} else {
						"Your app must respect each user’s consent and opt-outs."
					})
					.class(style::SECONDARY),
				),
		)
		.child(switch(
			"Crash reports",
			"Free on every plan.",
			draft.crashes,
			|d, v| d.crashes = v,
		))
		.child(switch(
			"Usage analytics",
			"Events are counted without charge.",
			draft.analytics,
			|d, v| d.analytics = v,
		))
		.child(field_focused(
			"analytics-retention",
			"Keep usage events for (days)",
			input,
			days.is_none()
				.then_some("Enter a whole number from 1 to 65535."),
		))
		.child(
			Text("Shortening retention deletes older events at the next cleanup.")
				.class(style::SECONDARY),
		);

	if let Some(error) = send.error() {
		card = card.child(
			Text(rpc_refusal(&error))
				.role(Role::Alert)
				.class(style::BODY),
		);
	} else if send.is_success() {
		card = card.child(
			Text("Collection settings saved.")
				.role(Role::Status)
				.class(style::BODY),
		);
	}
	let label = if starts {
		"Confirm and start collection"
	} else {
		"Save collection settings"
	};

	card.child(
		plain_button(
			Kind::Primary,
			label,
			busy.then_some("Saving…"),
			move || {
				let Some(days) = days else { return };
				send.mutate_with(
					SetProjectCollection {
						organization: organization.clone(),
						project: project.clone(),
						revision: saved.revision,
						change: CollectionChange {
							analytics: Some(draft.analytics),
							crashes: Some(draft.crashes),
							retention_days: Some(days),
						},
						confirm: starts.then(|| project.clone()),
					},
					MutateCallbacks::new().on_success(saved_collection),
				);
			},
		)
		.enabled(days.is_some() && !busy),
	)
}

fn edit(
	state: ProjectSettings,
	saved: CollectionSettings,
	change: impl FnOnce(&mut CollectionDraft),
) {
	if state.save_collection.is_pending() {
		return;
	}

	state.save_collection.reset();
	state.collection.update(|draft| {
		let mut form = draft
			.take()
			.filter(|d| d.revision == saved.revision)
			.unwrap_or_else(|| saved.into());
		change(&mut form);
		*draft = Some(form);
	});
}

fn saved_collection(args: SuccessArgs<CollectionSettings, SetProjectCollection, ()>) {
	args.client.update_query_data(
		&query_scope::<projects::Project>(),
		Args::new(projects::Project {
			organization: args.variables.organization,
			slug: args.variables.project,
		}),
		|detail| {
			detail.map(|mut detail: ProjectDetail| {
				if detail.collection.revision <= args.data.revision {
					detail.collection = args.data;
				}

				detail
			})
		},
	);
}
