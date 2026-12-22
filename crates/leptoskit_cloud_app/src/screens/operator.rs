//! `/operator`: who gets into an invite-only cloud, and on which plan
//! (`docs/agents/cloud-design.md` §15), pricing and organisation limits.
//! Only operators see the page: the shell draws the
//! not-found page for anyone else, and nobody else's browser asks for what
//! it shows.

mod pricing;

use std::sync::Arc;

use leptoskit::db::Timestamp;
use leptoskit::native::Capitalize;
use leptoskit::native::Keyboard;
use leptoskit::native::Role;
use leptoskit::native::SubmitLabel;
use leptoskit::prelude::*;
use leptoskit::query::MutateCallbacks;
use leptoskit::query::SuccessArgs;
use leptoskit::rpc::FnError;
use leptoskit::rpc::client::query_scope;
use leptoskit_cloud::billing::Plans;
use leptoskit_cloud::operator::AdmissionSkipped;
use leptoskit_cloud::operator::AdmitFromWaitlist;
use leptoskit_cloud::operator::CloudInviteSummary;
use leptoskit_cloud::operator::CloudInvites;
use leptoskit_cloud::operator::GrantPlan;
use leptoskit_cloud::operator::IssueCloudInvite;
use leptoskit_cloud::operator::IssuedCloudInvite;
use leptoskit_cloud::operator::MAX_GRANT_NOTE_LEN;
use leptoskit_cloud::operator::MAX_INVITE_DAYS;
use leptoskit_cloud::operator::MAX_INVITE_NOTE_LEN;
use leptoskit_cloud::operator::MAX_INVITE_USES;
use leptoskit_cloud::operator::PlanGrantSummary;
use leptoskit_cloud::operator::PlanGrants;
use leptoskit_cloud::operator::RevokeCloudInvite;
use leptoskit_cloud::operator::RevokePlanGrant;
use leptoskit_cloud::operator::Waitlist;
use leptoskit_cloud::operator::WaitlistEntrySummary;

use super::account::date;
use super::thousands;
use crate::components::ICON_BIN;
use crate::components::IconTone;
use crate::components::Kind;
use crate::components::OnceValue;
use crate::components::PlanChoice;
use crate::components::RowQuestion;
use crate::components::Stamp;
use crate::components::StampSize;
use crate::components::Tone;
use crate::components::button;
use crate::components::field_focused;
use crate::components::field_with_buttons;
use crate::components::focus_ring;
use crate::components::icon_button;
use crate::components::notice;
use crate::components::plain_button;
use crate::components::plan_days;
use crate::components::problem;
use crate::console::Console;
use crate::console::FormProblem;
use crate::console::GrantForm;
use crate::console::InviteForm;
use crate::console::Load;
use crate::console::OperatorControl;
use crate::console::OperatorEdit;
use crate::console::OperatorState;
use crate::console::rpc_problem;
use crate::data::plan_name;
use crate::routes::Navigation;
use crate::style;

/// The catalogue's plans as the forms offer them: slug and name.
pub type Catalogue = Vec<(String, String)>;

/// What "Usual plan" means, under each choice that offers it.
/// The words of a refusal of Issue invite as a whole, which describe it.
const ISSUE_PROBLEM: &str = "operator-issue-problem";
/// The words of a refusal of Grant plan as a whole, which describe it.
const GRANT_PROBLEM: &str = "operator-grant-problem";
const USUAL_PLAN: &str = "The usual plan is the one anyone signing up gets: this cloud's trial, if \
                          it has one, then its free plan.";

/// Something a key or a button does.
type Action = Arc<dyn Fn() + Send + Sync>;

/// `/operator`.
pub fn page(_navigation: &Navigation) -> Element {
	let console = Console::get();
	view(&console, chrono::Utc::now())
}

/// The page, as it stands at `now`, which says which invites have expired.
pub fn view(console: &Console, now: Timestamp) -> Element {
	let state = console.operator;
	let catalogue = match Load::of(&state.plans, rpc_problem) {
		Load::Ready(list) => list
			.plans
			.into_iter()
			.map(|plan| (plan.id, plan.name))
			.collect(),
		_ => Vec::new(),
	};

	View()
		.class("flex-col gap-6")
		.class(style::PAGE_NARROW)
		.test_id("operator")
		.child(
			View()
				.class(style::PAGE_HEAD)
				.class("w-full")
				.child(
					// Refresh's words on the title's baseline.
					View()
						.class("flex-row flex-wrap items-start gap-x-3 gap-y-4 w-full")
						.test_id("pair")
						.child(
							Heading(1, "Operator")
								.class(style::PAGE_TITLE)
								.class("grow"),
						)
						.child(refresh(console)),
				)
				.child(
					Text(
						"While this cloud is invite-only, invites and the waitlist decide who gets \
						 in. Plan grants, limits and prices decide what each organisation may use.",
					)
					.class(style::SECONDARY),
				),
		)
		// The cards are one stack at every width, so the waitlist and the
		// grants are screens down under the invite form: these take focus
		// to their headings, as New project's jump to an empty project
		// does.
		.child(
			View()
				.class("flex-row flex-wrap gap-x-6 -my-2")
				.child(jump(console, "Waitlist ↓", "operator-waitlist"))
				.child(jump(console, "Plan grants ↓", "operator-grants"))
				.child(jump(console, "Limits ↓", "operator-limits"))
				.child(jump(console, "Plans and prices ↓", "operator-catalogue")),
		)
		// Its cards are one stack, 16px apart, as cards stack everywhere.
		.child(
			View()
				.class("flex-col gap-4 w-full")
				.child(card(
					&console.operator,
					"Invites",
					"operator-invites",
					"A code lets someone in while this cloud is invite-only.",
					invites(console, &catalogue, now),
				))
				.child(card(
					&console.operator,
					"Waitlist",
					"operator-waitlist",
					"People who asked to get in, the longest waiting first.",
					waitlist(console, &catalogue),
				))
				.child(card(
					&console.operator,
					"Plan grants",
					"operator-grants",
					"A plan for an organisation without payment, for as long as you say.",
					grants(console, &catalogue, now),
				))
				.child(card(
					&console.operator,
					"Organisation limits",
					"operator-limits",
					"Raise or lower what one organisation may use. Its plan and billing stay the same.",
					pricing::limits(console, &catalogue),
				))
				.child(card(
					&console.operator,
					"Plans and prices",
					"operator-catalogue",
					"What every plan costs and includes, for everyone on this cloud.",
					pricing::catalogue(console),
				)),
		)
}

/// Asks again for every list on the page. The lists are asked for again on
/// their own when the tab comes back into view, but nothing tells the page
/// when someone joins the waitlist or redeems an invite elsewhere while it
/// stays in view, as beside another window.
/// Refresh, busy while the lists load again, and a polite status that
/// says when they have (or which didn't), since nothing else on the page
/// may change.
fn refresh(console: &Console) -> Element {
	let state = console.operator;
	let now = state.refresh.get();
	let busy = now == crate::console::Refresh::Fetching;
	let button = plain_button(
		Kind::Quiet,
		"Refresh",
		busy.then_some("Refreshing"),
		move || {
			let Some(client) = state.invites.client() else {
				return;
			};

			state.refresh.set(crate::console::Refresh::Fetching);
			let invites = client.invalidate_scope(&query_scope::<CloudInvites>());
			let waitlist = client.invalidate_scope(&query_scope::<Waitlist>());
			let grants = client.invalidate_scope(&query_scope::<PlanGrants>());
			let plans = client.invalidate_scope(&query_scope::<Plans>());
			let prices = state.catalogue.refetch();
			let limits = state
				.lookup
				.get_untracked()
				.is_some()
				.then(|| state.limits.refetch());
			leptoskit::reactive::spawn_local(async move {
				invites.await;
				waitlist.await;
				grants.await;
				plans.await;
				drop(prices.await);
				if let Some(limits) = limits {
					drop(limits.await);
				}
				let failed = state.invites.is_error()
					|| state.waitlist.is_error()
					|| state.grants.is_error()
					|| state.catalogue.is_error()
					|| state.limits.is_error();
				state.refresh.set(if failed {
					crate::console::Refresh::Failed
				} else {
					crate::console::Refresh::Done
				});
			});
		},
	)
	// Its name starts with the words it shows, busy or not.
	.accessibility_label(if busy {
		"Refreshing the lists, limits and prices"
	} else {
		"Refresh the lists, limits and prices"
	});

	// Its 44px target reaches past the heading's line rather than
	// pushing the page down.
	View()
		.class("-my-2.5")
		.child(focus_ring(console.focus, "operator-refresh", button))
		.child(
			Status(match now {
				crate::console::Refresh::Done => "Refreshed the lists, limits and prices.",
				crate::console::Refresh::Failed => {
					"Refreshed, but a list didn't load: its card says why."
				}
				_ => "",
			})
			.aria_live(leptoskit::native::Live::Polite)
			.test_id("refresh-note"),
		)
}

fn card(
	state: &OperatorState,
	title: &str,
	id: &'static str,
	purpose: &str,
	body: Vec<Element>,
) -> Element {
	let heading = Heading(2, title).class(style::CARD_TITLE);
	let heading = if state.landing.get() == Some(id) {
		heading.focus_on(state.card_focus)
	} else {
		heading
	};

	View()
		.class(style::CARD)
		.role(Role::Region)
		.accessibility_label(title)
		// Not busy while Refresh loads its list again: a busy region would
		// hold back the form in it from a screen reader. Refresh says what
		// it's doing, and what came of it.
		.test_id(id)
		// What the card is for under its title, so the first field's label
		// isn't read as its subtitle.
		.child(
			View()
				.class(style::FORM_HEAD)
				.child(heading)
				.child(Text(purpose.to_owned()).class(style::SECONDARY)),
		)
		.children(body)
}

/// A plan's name from the catalogue, or from its slug when the catalogue
/// hasn't loaded or no longer has it.
#[must_use]
pub fn named(catalogue: &Catalogue, slug: &str) -> String {
	catalogue
		.iter()
		.find(|(id, _)| id == slug)
		.map_or_else(|| plan_name(slug), |(_, name)| name.clone())
}

/// The names a server message puts between backticks, such as `acme` in "no
/// organisation has the slug `acme`".
fn ticked(message: &str) -> Vec<&str> {
	message.split('`').skip(1).step_by(2).collect()
}

/// A refusal's code, such as `subscribed`, and its sentence.
fn coded(error: &FnError) -> (Option<String>, String) {
	let message = crate::console::rpc_message(error);

	match message.split_once(": ") {
		Some((code, sentence))
			if !code.is_empty()
				&& code
					.chars()
					.all(|letter| letter.is_ascii_lowercase() || letter == '_') =>
		{
			(Some(code.to_owned()), sentence.to_owned())
		}
		_ => (None, message),
	}
}

/// The server's own sentence as a problem says it: its code on chips, a
/// capital, a stop (`console::chipped_sentence`).
fn plainly(sentence: &str) -> String {
	crate::console::chipped_sentence(sentence)
}

/// What to say when the server refuses something on this page, in plain
/// words, and which field of its form it's about, when it's about one.
#[must_use]
pub fn refusal(error: &FnError) -> FormProblem {
	if let FnError::Network(_) = error {
		return FormProblem {
			field: None,
			text: crate::console::UNREACHABLE.to_owned(),
		};
	}

	let (code, sentence) = coded(error);
	let names = ticked(&sentence);
	let (field, text) = match (code.as_deref(), names.as_slice()) {
		(Some("subscribed"), _) => {
			// What they pay for is the server's words: "the Pro plan", or "a
			// subscription" when the plan isn't known.
			let paid = sentence
				.split_once(" already pays for ")
				.and_then(|(_, rest)| rest.split_once(", and "))
				.map_or("a subscription", |(paid, _)| paid);
			(
				None,
				format!("They pay for {paid}; a grant is not given to an organisation that pays."),
			)
		}
		(Some("organization_not_found"), [slug, ..]) => (
			Some("organization"),
			format!("No organisation has the slug `{slug}`."),
		),
		(Some("plan_not_found"), [plan, ..]) => {
			(Some("plan"), format!("This cloud has no {plan} plan."))
		}
		(Some("unpriced"), _) => (
			Some("plan"),
			"This cloud has no price catalogue, so it has no plans to give.".to_owned(),
		),
		(Some("invalid_days"), _) => (
			Some("plan-days"),
			"Days are a whole number from 1 to 3,650.".to_owned(),
		),
		(Some("invalid_note"), _) => (Some("note"), plainly(&sentence)),
		(Some("invalid_email"), _) => (
			Some("email"),
			"That doesn't look like an email address.".to_owned(),
		),
		(Some("invalid_max_uses"), _) => (Some("uses"), uses_problem()),
		(Some("invalid_expiry"), _) => (Some("expires"), expiry_problem()),
		(Some("already_admitted"), _) => (None, "They're in already.".to_owned()),
		(Some("entry_not_found"), _) => (None, "They're no longer on the waitlist.".to_owned()),
		(Some("invite_not_found"), _) => (None, "That invite is gone.".to_owned()),
		(Some("grant_not_found"), _) => (
			None,
			"That grant has ended already, so there's nothing to revoke.".to_owned(),
		),
		_ => (None, plainly(&sentence)),
	};

	FormProblem { field, text }
}

fn uses_problem() -> String {
	format!(
		"Uses are a whole number from 1 to {}.",
		thousands(u64::from(MAX_INVITE_USES))
	)
}

fn expiry_problem() -> String {
	format!(
		"Days are a whole number from 1 to {}.",
		thousands(u64::from(MAX_INVITE_DAYS))
	)
}

/// What's wrong with a note: one is needed when `required`, and it fits in
/// `max` characters.
fn note_problem(note: &str, required: bool, max: usize) -> Option<String> {
	let note = note.trim();

	if required && note.is_empty() {
		return Some("Say who it's for.".to_owned());
	}

	(note.chars().count() > max).then(|| format!("A note can be at most {max} characters."))
}

/// The invite form as the server takes it, or the first thing wrong with it.
///
/// # Errors
///
/// The field that's wrong and what's wrong with it.
pub fn check_invite(form: &InviteForm) -> Result<IssueCloudInvite, FormProblem> {
	let wrong = |field: &'static str, text: String| FormProblem {
		field: Some(field),
		text,
	};

	if let Some(text) = note_problem(&form.note, true, MAX_INVITE_NOTE_LEN) {
		return Err(wrong("note", text));
	}

	let email = form.email.trim();

	if !email.is_empty() && (!email.contains('@') || email.contains(char::is_whitespace)) {
		return Err(wrong(
			"email",
			"That doesn't look like an email address.".to_owned(),
		));
	}

	let max_uses = form
		.uses
		.trim()
		.parse::<u32>()
		.ok()
		.filter(|uses| (1..=MAX_INVITE_USES).contains(uses))
		.ok_or_else(|| wrong("uses", uses_problem()))?;
	let expires_in_days = match form.expires.trim() {
		"" => None,
		typed => Some(
			typed
				.parse::<u32>()
				.ok()
				.filter(|days| (1..=MAX_INVITE_DAYS).contains(days))
				.ok_or_else(|| wrong("expires", expiry_problem()))?,
		),
	};
	let plan_days = match &form.plan {
		Some(_) => plan_days(&form.plan_days).map_err(|text| wrong("plan-days", text))?,
		None => None,
	};

	Ok(IssueCloudInvite {
		email: (!email.is_empty()).then(|| email.to_owned()),
		note: form.note.trim().to_owned(),
		max_uses: Some(max_uses),
		expires_in_days,
		plan: form.plan.clone(),
		plan_days,
	})
}

/// Where focus goes for a problem with the invite form's `field`.
fn invite_field(
	fields: &crate::console::OperatorFields,
	field: Option<&str>,
) -> Option<FocusRequest> {
	match field? {
		"note" => Some(fields.invite_note),
		"email" => Some(fields.invite_email),
		"uses" => Some(fields.invite_uses),
		"expires" => Some(fields.invite_expires),
		"plan" => Some(fields.invite_plan),
		"plan-days" => Some(fields.invite_days),
		_ => None,
	}
}

/// Where focus goes for a problem with the grant form's `field`.
fn grant_field(
	fields: &crate::console::OperatorFields,
	field: Option<&str>,
) -> Option<FocusRequest> {
	match field? {
		"organization" => Some(fields.grant_organization),
		"plan" => Some(fields.grant_plan),
		"plan-days" => Some(fields.grant_days),
		"note" => Some(fields.grant_note),
		_ => None,
	}
}

/// The grant form as the server takes it, or the first thing wrong with it.
///
/// # Errors
///
/// The field that's wrong and what's wrong with it.
pub fn check_grant(form: &GrantForm) -> Result<GrantPlan, FormProblem> {
	let wrong = |field: &'static str, text: &str| FormProblem {
		field: Some(field),
		text: text.to_owned(),
	};
	let organization = form.organization.trim();

	if organization.is_empty() {
		return Err(wrong(
			"organization",
			"Name the organisation by its slug, such as acme.",
		));
	}

	let Some(plan) = form.plan.clone() else {
		return Err(wrong("plan", "Choose the plan to give them."));
	};
	let days = plan_days(&form.days).map_err(|text| wrong("plan-days", &text))?;

	if let Some(text) = note_problem(&form.note, false, MAX_GRANT_NOTE_LEN) {
		return Err(wrong("note", &text));
	}

	Ok(GrantPlan {
		organization: organization.to_owned(),
		plan,
		days,
		note: form.note.trim().to_owned(),
	})
}

/// Moves the operator screen's rows to `edit`, clearing the last row's
/// problem, and moves keyboard focus into what it shows, or back to `back`
/// when it closes.
fn edit_rows(state: &OperatorState, edit: OperatorEdit, back: Option<OperatorControl>) {
	state.row_problem.set(None);

	if back.is_some() {
		state.back.set(back);
	}

	state.edit.set(edit);
	state.row_focus.request();
}

/// A same-page jump to `card`: focus lands on its heading, which brings
/// it into view.
fn jump(console: &Console, words: &'static str, card: &'static str) -> Element {
	let state = console.operator;
	focus_ring(
		console.focus,
		match card {
			"operator-waitlist" => "operator-jump-waitlist",
			"operator-limits" => "operator-jump-limits",
			"operator-catalogue" => "operator-jump-catalogue",
			_ => "operator-jump-grants",
		},
		plain_button(Kind::Quiet, words, None, move || {
			state.landing.set(Some(card));
			state.card_focus.request();
		}),
	)
}

/// Closes the rows after an action that removed the control that had
/// focus, and lands focus on `card`'s heading, where the card's status
/// says what was done.
fn done_rows(state: &OperatorState, card: &'static str) {
	state.row_problem.set(None);
	state.back.set(None);
	state.edit.set(OperatorEdit::Idle);
	state.landing.set(Some(card));
	state.card_focus.request();
}

/// Whether focus goes back to `control` once the rows are idle.
fn returns_to(
	state: &OperatorState,
	edit: &OperatorEdit,
	control: OperatorControl,
) -> Option<FocusRequest> {
	(*edit == OperatorEdit::Idle && state.back.get() == Some(control)).then_some(state.row_focus)
}

/// A row: its line, and under it what went wrong with what was done in it.
fn row(id: &str, line: Vec<Element>, problem_text: Option<String>) -> Element {
	View()
		.class("flex-col gap-2 w-full")
		.role(Role::ListItem)
		.test_id(id)
		.child(
			View()
				.class("flex-row flex-wrap items-center gap-3 min-h-11 w-full")
				.children(line),
		)
		.children(problem_text.map(problem))
}

/// Closes whatever a row is in the middle of, as its Cancel does, and says
/// whether there was anything to close.
fn close_rows(state: &OperatorState) -> bool {
	let back = match state.edit.get_untracked() {
		OperatorEdit::Idle => return false,
		OperatorEdit::RevokingInvite(id) => {
			state.revoke_invite.reset();
			OperatorControl::RevokeInvite(id)
		}
		OperatorEdit::Admitting { entry, .. } => {
			state.admit.reset();
			OperatorControl::LetIn(entry)
		}
		OperatorEdit::RevokingGrant(organization) => {
			state.revoke_grant.reset();
			OperatorControl::RevokeGrant(organization)
		}
	};
	edit_rows(state, OperatorEdit::Idle, Some(back));
	true
}

/// A list of rows, named for assistive technology. Escape anywhere in it
/// closes a row's question or editor. The list carries the key handler, and
/// reads what's open when the key comes, because it stays the same element
/// while its rows change.
fn list(state: &OperatorState, label: &str, rows: impl IntoIterator<Item = Element>) -> Element {
	let state = *state;

	View()
		.class("flex-col gap-3 w-full")
		.role(Role::List)
		.accessibility_label(label)
		.on_key(move |key| {
			if key.is("Escape", false, false, false) && close_rows(&state) {
				return EventOutcome::Handled;
			}

			EventOutcome::Unhandled
		})
		// A hairline between rows, a 1px view, so each invite, person or
		// grant reads as one thing.
		.children(rows.into_iter().enumerate().flat_map(|(index, row)| {
			[
				(index > 0).then(|| View().class(style::RULE_ACROSS).aria_hidden(true)),
				Some(row),
			]
			.into_iter()
			.flatten()
		}))
}

/// A one-line text field: Enter does `submit`, and typing does `change`.
fn text_input(
	console: &Console,
	value: &str,
	keyboard: Keyboard,
	enabled: bool,
	change: impl Fn(&str) + Send + Sync + 'static,
	submit: Action,
	next: Option<FocusRequest>,
) -> Element {
	let typing = console.typing;

	// Words are written as a sentence; an address or a count isn't.
	let words = keyboard == Keyboard::Text;
	// Enter moves on to the next field, as the key says, and sends the
	// form from the last.
	let enter: Action = match next {
		Some(next) => Arc::new(move || next.request()),
		None => submit,
	};
	TextInput()
		.submit_label(if next.is_some() {
			SubmitLabel::Next
		} else {
			SubmitLabel::Go
		})
		.value(value.to_owned())
		.keyboard(keyboard)
		.autocomplete("off")
		.capitalize(if words {
			Capitalize::Sentences
		} else {
			Capitalize::None
		})
		.autocorrect(words)
		.read_only(!enabled)
		.on_change(move |text: &str| change(text))
		.on_key(move |key| {
			if key.is("Enter", false, false, false) {
				enter();
				return EventOutcome::Handled;
			}

			EventOutcome::Unhandled
		})
		.on(NativeEventSlot::Focus, move |_| {
			typing.set(true);
			EventOutcome::Unhandled
		})
		.on(NativeEventSlot::Blur, move |_| {
			typing.set(false);
			EventOutcome::Unhandled
		})
}

/// `problem`'s sentence when it's about `field`.
fn about<'a>(problem: Option<&'a FormProblem>, field: &str) -> Option<&'a str> {
	problem
		.filter(|problem| problem.field == Some(field))
		.map(|problem| problem.text.as_str())
}

/// A stamp on a row, such as `REVOKED`.
fn line_stamp(words: &str, label: &str, seed: &str) -> Element {
	Stamp {
		words: words.to_owned(),
		label: label.to_owned(),
		tone: Tone::Info,
		seed: seed.to_owned(),
		size: StampSize::Line,
	}
	.build()
}

/// What a form shows in place of its plans while they load, when they
/// failed to, or when the cloud has none, `so` saying what that means.
fn plans_instead(console: &Console, so: &str) -> Option<Element> {
	let plans = console.operator.plans;

	match Load::of(&plans, rpc_problem) {
		Load::Loading => Some(super::loading("Loading the plans", &["h-11 w-full"])),
		Load::Failed(error) => Some(super::load_failed("the plans", &error, move || {
			drop(plans.refetch());
		})),
		Load::Ready(list) if list.plans.is_empty() => {
			Some(Text(format!("This cloud has no price catalogue, {so}.")).class(style::MUTED))
		}
		Load::Ready(_) => None,
	}
}

/// Loading, failed, or empty: what a list says in place of its rows.
fn list_state<T>(
	load: &Load<Vec<T>>,
	what: &str,
	refetch: impl Fn() + Send + Sync + 'static,
) -> Option<Element> {
	match load {
		Load::Loading => Some(super::loading(
			&format!("Loading {what}"),
			&["h-11 w-full", "h-11 w-full"],
		)),
		Load::Failed(error) => Some(super::load_failed(what, error, refetch)),
		Load::Ready(_) => None,
	}
}

// Invites.

/// Why an invite can't be used any more, if it can't, as its stamp says.
#[must_use]
pub fn invite_spent(
	invite: &CloudInviteSummary,
	now: Timestamp,
) -> Option<(&'static str, &'static str)> {
	if invite.revoked_at.is_some() {
		Some(("Revoked", "Revoked"))
	} else if invite.expires_at.is_some_and(|ends| ends <= now) {
		Some(("Expired", "Expired"))
	} else if invite.uses >= invite.max_uses {
		Some(("Used up", "Used up"))
	} else {
		None
	}
}

/// An invite's details as facts: uses, the plan it grants, its expiry.
#[must_use]
pub fn invite_details(
	invite: &CloudInviteSummary,
	catalogue: &Catalogue,
	now: Timestamp,
) -> Vec<String> {
	let mut parts = vec![format!("{} of {} used", invite.uses, invite.max_uses)];

	if let Some(plan) = &invite.plan {
		parts.push(match invite.plan_days {
			Some(1) => format!("grants {} for 1 day", named(catalogue, plan)),
			Some(days) => format!("grants {} for {days} days", named(catalogue, plan)),
			None => format!("grants {}", named(catalogue, plan)),
		});
	}

	parts.push(match &invite.expires_at {
		Some(ends) if *ends <= now => format!("expired {}", date(ends)),
		Some(ends) => format!("expires {}", date(ends)),
		None => "never expires".to_owned(),
	});

	parts
}

/// Facts in a row, their figures at the words' size in the mono face, as
/// an invite's or a grant's details.
fn details_row(facts: &[String]) -> Element {
	crate::components::facts_row(
		facts
			.iter()
			.map(|fact| crate::components::figured(fact, style::MUTED, style::FIGURE_MUTED))
			.collect(),
	)
}

/// What an invite is called in a sentence: its note, or its code's start.
fn invite_called(invite: &CloudInviteSummary) -> String {
	if invite.note.trim().is_empty() {
		format!("lki_{}…", invite.prefix)
	} else {
		invite.note.clone()
	}
}

fn invites(console: &Console, catalogue: &Catalogue, now: Timestamp) -> Vec<Element> {
	let state = console.operator;
	let mut body = Vec::new();

	if let Some(issued) = state.issued.get() {
		body.push(issued_code(console, &issued));
	}

	body.push(invite_form(console, catalogue));
	// The form's button sits on its block: the rule keeps clear of it.
	body.push(
		View()
			.class(style::RULE_ACROSS)
			.class("mt-2")
			.aria_hidden(true),
	);
	// There before it speaks, so what it says is announced.
	body.push(notice(state.invite_notice.get().unwrap_or_default()));

	let load = Load::of(&state.invites, rpc_problem);
	let invites = state.invites;
	body.extend(list_state(&load, "the invites", move || {
		drop(invites.refetch());
	}));

	if let Load::Ready(mut all) = load {
		if all.is_empty() {
			body.push(
				Text("No invites yet. Issue one above, or from the command line:")
					.class(style::SECONDARY),
			);
			body.push(
				crate::components::CommandLine {
					command: format!(
						"lk cloud operator invite issue --note \"<who it's for>\"{}",
						crate::commands::url_flag(&console.host())
					),
				}
				.build(console.copied),
			);
		} else {
			all.sort_by_key(|invite| std::cmp::Reverse(invite.created_at));
			let edit = state.edit.get();
			body.push(list(
				&state,
				"Invites",
				all.iter()
					.map(|invite| invite_row(console, invite, catalogue, now, &edit)),
			));
		}
	}

	body
}

/// The code just issued, shown this once.
fn issued_code(console: &Console, issued: &IssuedCloudInvite) -> Element {
	let state = console.operator;

	OnceValue {
		what: format!("Invite code for {}", invite_called(&issued.invite)),
		value: issued.code.clone(),
		why: "the cloud keeps only a hash of it.".to_owned(),
	}
	.build(
		console.focus,
		console.copied,
		Some(state.issued_focus),
		move || {
			state.issued.set(None);
			state.issue_focus.request();
		},
	)
}

#[expect(
	clippy::too_many_lines,
	reason = "one form, top to bottom: its fields, what went wrong, its button"
)]
fn invite_form(console: &Console, catalogue: &Catalogue) -> Element {
	let state = console.operator;
	let fields = state.fields;
	let form = state.invite_form.get();
	let issuing = state.issue.is_pending();
	let problem = state
		.invite_problem
		.get()
		.or_else(|| state.issue.error().map(|error| refusal(&error)));
	let submit: Action = Arc::new(move || issue(&state));
	let change = move |change: fn(&mut InviteForm, &str)| {
		move |text: &str| {
			state.invite_problem.set(None);
			state.issue.reset();
			state.invite_form.update(|form| change(form, text));
		}
	};
	let note = crate::components::field_focused_hinted(
		"operator-invite-note",
		"Note (optional)",
		text_input(
			console,
			&form.note,
			Keyboard::Text,
			!issuing,
			change(|form, text| text.clone_into(&mut form.note)),
			submit.clone(),
			Some(fields.invite_email),
		)
		.focus_on(fields.invite_note)
		.max_length(MAX_INVITE_NOTE_LEN),
		about(problem.as_ref(), "note"),
		Text("Who it's for, such as Beta group. Only operators see it, in this list.")
			.class(style::MUTED),
	);
	// What an empty field means is a hint, not a placeholder that goes
	// as soon as something is typed.
	let email = crate::components::field_focused_hinted(
		"operator-invite-email",
		"Only for this email (optional)",
		text_input(
			console,
			&form.email,
			Keyboard::Email,
			!issuing,
			change(|form, text| text.clone_into(&mut form.email)),
			submit.clone(),
			Some(fields.invite_uses),
		)
		.focus_on(fields.invite_email),
		about(problem.as_ref(), "email"),
		Text("Left empty, anyone with the code can use it.").class(style::MUTED),
	);
	let uses = field_focused(
		"operator-invite-uses",
		"Uses",
		text_input(
			console,
			&form.uses,
			Keyboard::Number,
			!issuing,
			change(|form, text| text.clone_into(&mut form.uses)),
			submit.clone(),
			Some(fields.invite_expires),
		)
		.focus_on(fields.invite_uses)
		.class(style::MONO)
		.class(style::NUMBER_INPUT),
		about(problem.as_ref(), "uses"),
	)
	.class("flex-1 min-w-[200px]");
	let expires = crate::components::field_focused_hinted(
		"operator-invite-expires",
		"Days until it expires (optional)",
		text_input(
			console,
			&form.expires,
			Keyboard::Number,
			!issuing,
			change(|form, text| text.clone_into(&mut form.expires)),
			submit.clone(),
			Some(fields.invite_plan),
		)
		.focus_on(fields.invite_expires)
		.class(style::MONO)
		.class(style::NUMBER_INPUT),
		about(problem.as_ref(), "expires"),
		Text("Left empty, it never expires.").class(style::MUTED),
	)
	.class("flex-1 min-w-[200px]");
	let plan = PlanChoice {
		id: "operator-invite".to_owned(),
		label: "Plan it grants".to_owned(),
		plans: catalogue.clone(),
		chosen: form.plan.clone(),
		none: Some("Usual plan".to_owned()),
		days: form.plan_days.clone(),
		days_label: "Days the plan lasts (optional)".to_owned(),
		days_problem: about(problem.as_ref(), "plan-days").map(str::to_owned),
		problem: about(problem.as_ref(), "plan").map(str::to_owned),
		note: form.plan.is_none().then(|| USUAL_PLAN.to_owned()),
		days_focus: Some(fields.invite_days),
		days_next: None,
		enabled: !issuing,
	}
	.build(
		console,
		move |plan| {
			state.invite_problem.set(None);
			state.issue.reset();
			state.invite_form.update(|form| form.plan = plan);
		},
		change(|form, text| text.clone_into(&mut form.plan_days)),
		submit.clone(),
		None,
		Some(fields.invite_plan),
	);
	let unplaced = problem.filter(|problem| {
		!matches!(
			problem.field,
			Some("note" | "email" | "uses" | "expires" | "plan" | "plan-days")
		)
	});

	View()
		.class("flex-col gap-4 w-full")
		.role(Role::Group)
		.accessibility_label("Issue an invite")
		.test_id("operator-invite-form")
		.child(note)
		.child(email)
		.child(
			View()
				.class("flex-row flex-wrap gap-3 w-full")
				.child(uses)
				.child(expires),
		)
		.child(plans_instead(console, "so an invite grants no plan").unwrap_or(plan))
		.child(View().class("flex-row").child(focus_ring(
			console.focus,
			"operator-issue",
			crate::components::raised({
				let button = plain_button(
					Kind::Primary,
					"Issue invite",
					issuing.then_some("Issuing…"),
					move || submit(),
				)
				.focus_on(state.issue_focus);
				// Refused as a whole, it's described by the refusal, which
				// focus comes back to it with, as every form's button is.
				if unplaced.is_some() {
					button.aria_described_by([ISSUE_PROBLEM])
				} else {
					button
				}
			}),
		)))
		// Kept in place after the button, so the button keeps its place.
		.child(crate::components::problem_kept(
			ISSUE_PROBLEM,
			unplaced.as_ref().map(|problem| problem.text.as_str()),
		))
}

/// Issues the invite the form describes, or says what's wrong with it.
fn issue(state: &OperatorState) {
	let state = *state;

	if state.issue.is_pending() {
		return;
	}

	match check_invite(&state.invite_form.get_untracked()) {
		Err(problem) => {
			state.issue.reset();
			// Focus goes to the field that's wrong, so its problem is read.
			if let Some(field) = invite_field(&state.fields, problem.field) {
				crate::focus::again(field);
			}
			state.invite_problem.set(Some(problem));
		}
		Ok(args) => {
			state.invite_problem.set(None);
			state.invite_notice.set(None);
			state.issue.mutate_with(
				args,
				MutateCallbacks::new()
					// A refusal about a field, such as an address the server
					// won't take, takes focus to it, where it's read.
					.on_error(move |error| {
						match invite_field(&state.fields, refusal(&error.error).field) {
							Some(field) => crate::focus::again(field),
							None => crate::focus::again(state.issue_focus),
						}
					})
					.on_success(
						move |args: SuccessArgs<IssuedCloudInvite, IssueCloudInvite, ()>| {
							state.invite_form.set(InviteForm::default());
							state.issued.set(Some(args.data));
							state.issued_focus.request();
						},
					),
			);
		}
	}
}

fn invite_row(
	console: &Console,
	invite: &CloudInviteSummary,
	catalogue: &Catalogue,
	now: Timestamp,
	edit: &OperatorEdit,
) -> Element {
	let state = console.operator;
	let id = invite.id;
	let called = invite_called(invite);
	let row_id = format!("operator-invite-{id}");

	if *edit == OperatorEdit::RevokingInvite(id) {
		let cancel: Action = Arc::new(move || {
			state.revoke_invite.reset();
			edit_rows(
				&state,
				OperatorEdit::Idle,
				Some(OperatorControl::RevokeInvite(id)),
			);
		});
		let busy = state.revoke_invite.is_pending();
		let problem_text = state.row_problem.get().or_else(|| {
			state
				.revoke_invite
				.error()
				.map(|error| refusal(&error).text)
		});
		let confirm = {
			let called = called.clone();
			move || {
				let called = called.clone();
				state.revoke_invite.mutate_with(
					RevokeCloudInvite { invite: id },
					MutateCallbacks::new().on_success(move |_| {
						state
							.invite_notice
							.set(Some(format!("Revoked the invite for {called}.")));
						done_rows(&state, "operator-invites");
					}),
				);
			}
		};

		let question = RowQuestion {
			id: &format!("operator-invite-revoke-{id}"),
			asked: format!("Revoke the invite for {called}?"),
			consequence: "Its code stops working now.",
			answer: "Revoke",
			busy_answer: "Revoking…",
			busy,
			cancel_focus: state.row_focus,
		};

		return row(
			&row_id,
			vec![question.build(console.focus, confirm, move || cancel())],
			problem_text,
		);
	}

	let spent = invite_spent(invite, now);
	let mut line = vec![
		View()
			.class("flex-1 flex-col gap-0.5 min-w-[200px]")
			.child(
				View()
					.class("flex-row flex-wrap items-center gap-2")
					.child(Text(format!("lki_{}…", invite.prefix)).class(style::FIGURE))
					.children(
						spent.map(|(words, label)| line_stamp(words, label, &id.to_string())),
					),
			)
			.children(
				(!invite.note.trim().is_empty())
					.then(|| Text(invite.note.clone()).class(style::BODY)),
			)
			.children(
				invite
					.email
					.clone()
					.map(|email| Text(email).class(style::MUTED)),
			)
			.child(details_row(&invite_details(invite, catalogue, now))),
	];

	if spent.is_none() {
		line.push(icon_button(
			console.focus,
			&format!("operator-invite-bin-{id}"),
			&format!("Revoke the invite for {called}"),
			ICON_BIN,
			IconTone::Danger,
			returns_to(&state, edit, OperatorControl::RevokeInvite(id)),
			move || {
				state.revoke_invite.reset();
				edit_rows(&state, OperatorEdit::RevokingInvite(id), None);
			},
		));
	}

	row(&row_id, line, None)
}

// The waitlist.

/// What letting someone in did, in a sentence.
#[must_use]
pub fn admitted_sentence(
	entry: &WaitlistEntrySummary,
	asked: &AdmitFromWaitlist,
	catalogue: &Catalogue,
) -> String {
	let email = &entry.email;

	match (&entry.skipped, &asked.plan, asked.days) {
		(Some(AdmissionSkipped::AlreadyIn), ..) => {
			format!("{email} was already in, so nothing changed.")
		}
		(Some(AdmissionSkipped::PlanKept { current_plan }), ..) => {
			format!(
				"Let {email} in and mailed them. They kept their {} plan.",
				named(catalogue, current_plan)
			)
		}
		(None, Some(plan), Some(1)) => {
			format!(
				"Let {email} in on {} for 1 day, and mailed them.",
				named(catalogue, plan)
			)
		}
		(None, Some(plan), Some(days)) => {
			format!(
				"Let {email} in on {} for {days} days, and mailed them.",
				named(catalogue, plan)
			)
		}
		(None, Some(plan), None) => {
			format!(
				"Let {email} in on {}, and mailed them.",
				named(catalogue, plan)
			)
		}
		(None, None, _) => format!("Let {email} in, and mailed them."),
	}
}

fn waitlist(console: &Console, catalogue: &Catalogue) -> Vec<Element> {
	let state = console.operator;
	let mut body = Vec::new();
	// There before it speaks, so what it says is announced.
	body.push(notice(state.waitlist_notice.get().unwrap_or_default()));

	let load = Load::of(&state.waitlist, rpc_problem);
	let waitlist = state.waitlist;
	body.extend(list_state(&load, "the waitlist", move || {
		drop(waitlist.refetch());
	}));

	let Load::Ready(entries) = load else {
		return body;
	};

	if entries.is_empty() {
		body.push(Text("Nobody has joined the waitlist yet.").class(style::SECONDARY));
		return body;
	}

	let (mut waiting, mut admitted): (Vec<_>, Vec<_>) = entries
		.into_iter()
		.partition(|entry| entry.admitted_at.is_none());
	waiting.sort_by_key(|entry| entry.joined_at);
	admitted.sort_by_key(|entry| std::cmp::Reverse(entry.admitted_at));
	let edit = state.edit.get();

	if waiting.is_empty() {
		body.push(Text("Nobody's waiting.").class(style::SECONDARY));
	} else {
		body.push(list(
			&state,
			"Waiting",
			waiting
				.iter()
				.map(|entry| waiting_row(console, entry, catalogue, &edit)),
		));
	}

	if !admitted.is_empty() {
		body.push(View().class(style::RULE_ACROSS).aria_hidden(true));
		body.push(Heading(3, "Let in").class(style::LABEL));
		body.push(list(
			&state,
			"Let in",
			admitted.iter().map(|entry| {
				let when = entry
					.admitted_at
					.as_ref()
					.map_or_else(String::new, |at| format!("Let in {}", date(at)));
				row(
					&format!("operator-admitted-{}", entry.id),
					vec![
						View()
							.class("flex-1 flex-col min-w-[200px]")
							.child(Text(entry.email.clone()).class(style::SECONDARY))
							.child(Text(when).class(style::MUTED)),
					],
					None,
				)
			}),
		));
	}

	body
}

fn waiting_row(
	console: &Console,
	entry: &WaitlistEntrySummary,
	catalogue: &Catalogue,
	edit: &OperatorEdit,
) -> Element {
	let state = console.operator;
	let id = entry.id;
	let row_id = format!("operator-waiting-{id}");
	let who = View()
		.class("flex-1 flex-col min-w-[200px]")
		.child(Text(entry.email.clone()).class(style::BODY))
		.child(Text(format!("Joined {}", date(&entry.joined_at))).class(style::MUTED));

	if let OperatorEdit::Admitting {
		entry: open,
		plan,
		days,
	} = edit
		&& *open == id
	{
		let cancel: Action = Arc::new(move || {
			state.admit.reset();
			edit_rows(&state, OperatorEdit::Idle, Some(OperatorControl::LetIn(id)));
		});
		let problem_text = state
			.row_problem
			.get()
			.or_else(|| state.admit.error().map(|error| refusal(&error).text));

		return row(
			&row_id,
			vec![
				who,
				admitting(
					console,
					entry,
					catalogue,
					plan.clone(),
					days,
					cancel.clone(),
				),
			],
			problem_text,
		);
	}

	let let_in = plain_button(Kind::Secondary, "Let in", None, move || {
		state.admit.reset();
		edit_rows(
			&state,
			OperatorEdit::Admitting {
				entry: id,
				plan: None,
				days: String::new(),
			},
			None,
		);
	})
	.accessibility_label(format!("Let {} in", entry.email));
	let let_in = match returns_to(&state, edit, OperatorControl::LetIn(id)) {
		Some(request) => let_in.focus_on(request),
		None => let_in,
	};

	row(
		&row_id,
		vec![
			who,
			focus_ring(console.focus, &format!("operator-let-in-{id}"), let_in),
		],
		None,
	)
}

/// Letting `entry` in: the plan they start on, if any, then Let in and
/// Cancel.
fn admitting(
	console: &Console,
	entry: &WaitlistEntrySummary,
	catalogue: &Catalogue,
	plan: Option<String>,
	days: &str,
	cancel: Action,
) -> Element {
	let state = console.operator;
	let id = entry.id;
	let busy = state.admit.is_pending();
	let confirm: Action = {
		let catalogue = catalogue.clone();
		Arc::new(move || {
			let OperatorEdit::Admitting { plan, days, .. } = state.edit.get_untracked() else {
				return;
			};
			let days = match plan {
				Some(_) => match plan_days(&days) {
					Ok(days) => days,
					Err(text) => {
						state.row_problem.set(Some(text));
						return;
					}
				},
				None => None,
			};
			let catalogue = catalogue.clone();
			state.row_problem.set(None);
			state.waitlist_notice.set(None);
			state.admit.mutate_with(
				AdmitFromWaitlist {
					entry: id,
					plan,
					days,
				},
				MutateCallbacks::new().on_success(
					move |args: SuccessArgs<WaitlistEntrySummary, AdmitFromWaitlist, ()>| {
						state.waitlist_notice.set(Some(admitted_sentence(
							&args.data,
							&args.variables,
							&catalogue,
						)));
						done_rows(&state, "operator-waitlist");
					},
				),
			);
		})
	};
	let no_plan = plan.is_none();
	let chooser = PlanChoice {
		id: format!("operator-admit-{id}"),
		label: format!("Plan {} starts on", entry.email),
		plans: catalogue.clone(),
		chosen: plan,
		none: Some("Usual plan".to_owned()),
		days: days.to_owned(),
		days_label: "Days the plan lasts (optional)".to_owned(),
		days_problem: None,
		problem: None,
		note: no_plan.then(|| USUAL_PLAN.to_owned()),
		days_focus: None,
		days_next: None,
		enabled: !busy,
	}
	.build(
		console,
		move |plan| {
			state.row_problem.set(None);
			state.admit.reset();
			state.edit.update(|edit| {
				if let OperatorEdit::Admitting { plan: chosen, .. } = edit {
					*chosen = plan;
				}
			});
		},
		move |text| {
			state.row_problem.set(None);
			state.edit.update(|edit| {
				if let OperatorEdit::Admitting { days, .. } = edit {
					text.clone_into(days);
				}
			});
		},
		confirm.clone(),
		Some(cancel.clone()),
		Some(state.row_focus),
	);

	View()
		.class("w-full")
		.test_id(format!("operator-admitting-{id}"))
		.child(field_with_buttons(
			chooser,
			[
				focus_ring(
					console.focus,
					&format!("operator-admit-{id}-confirm"),
					plain_button(
						Kind::Primary,
						"Let in",
						busy.then_some("Letting in…"),
						move || confirm(),
					)
					.accessibility_label(format!("Let {} in", entry.email)),
				),
				focus_ring(
					console.focus,
					&format!("operator-admit-{id}-cancel"),
					plain_button(Kind::Quiet, "Cancel", None, move || cancel()),
				),
			],
		))
}

// Plan grants.

/// How long a grant lasts, in a sentence's words: `until 3 Jan 2027`.
fn until(expires_at: Option<&Timestamp>) -> String {
	expires_at.map_or_else(
		|| "until it's revoked".to_owned(),
		|ends| format!("until {}", date(ends)),
	)
}

fn grants(console: &Console, catalogue: &Catalogue, now: Timestamp) -> Vec<Element> {
	let state = console.operator;
	let mut body = vec![
		grant_form(console, catalogue),
		View()
			.class(style::RULE_ACROSS)
			.class("mt-2")
			.aria_hidden(true),
	];
	// There before it speaks, so what it says is announced.
	body.push(notice(state.grant_notice.get().unwrap_or_default()));
	// After a grant someone was sent here for, the way back to where they
	// were.
	if let Some((words, href)) = state
		.grant_back
		.get()
		.filter(|_| state.grant_notice.get().is_some())
	{
		body.push(crate::components::link(format!("Back to {words} →"), href));
	}

	let load = Load::of(&state.grants, rpc_problem);
	let grants = state.grants;
	body.extend(list_state(&load, "the plan grants", move || {
		drop(grants.refetch());
	}));

	if let Load::Ready(mut live) = load {
		live.retain(|grant| grant.expires_at.is_none_or(|ends| ends > now));

		if live.is_empty() {
			// As the invites' empty list says it: none yet, and the two ways
			// to make one.
			body.push(
				Text("No plan grants yet. Grant one above, or from the command line:")
					.class(style::SECONDARY),
			);
			body.push(
				crate::components::CommandLine {
					command: format!(
						"lk cloud operator plan grant <organisation> --plan <plan>{}",
						crate::commands::url_flag(&console.host())
					),
				}
				.build(console.copied),
			);
		} else {
			// The soonest to end first, and those that don't end last.
			live.sort_by_key(|grant| (grant.expires_at.is_none(), grant.expires_at));
			let edit = state.edit.get();
			body.push(list(
				&state,
				"Plan grants",
				live.iter()
					.map(|grant| grant_row(console, grant, catalogue, &edit)),
			));
		}
	}

	body
}

fn grant_form(console: &Console, catalogue: &Catalogue) -> Element {
	let state = console.operator;
	let fields = state.fields;
	let form = state.grant_form.get();
	let granting = state.grant.is_pending();
	let problem = state
		.grant_problem
		.get()
		.or_else(|| state.grant.error().map(|error| refusal(&error)));
	let submit: Action = {
		let catalogue = catalogue.clone();
		Arc::new(move || grant(&state, &catalogue))
	};
	let change = move |change: fn(&mut GrantForm, &str)| {
		move |text: &str| {
			state.grant_problem.set(None);
			state.grant.reset();
			state.grant_form.update(|form| change(form, text));
		}
	};
	let organization = crate::components::field_focused_hinted(
		"operator-grant-organization",
		"Organisation",
		text_input(
			console,
			&form.organization,
			Keyboard::Text,
			!granting,
			change(|form, text| text.clone_into(&mut form.organization)),
			submit.clone(),
			Some(fields.grant_plan),
		)
		.focus_on(fields.grant_organization)
		.class(style::MONO)
		.capitalize(Capitalize::None)
		.autocorrect(false),
		about(problem.as_ref(), "organization"),
		crate::components::prose("The slug in its address, such as `acme`.", style::MUTED),
	);
	// Sent here for an organisation, the plan it's on is no choice: granting
	// it again changes nothing. The choice says so, and whose it is, to
	// whoever lands on it.
	let sent = form
		.from
		.as_ref()
		.filter(|from| from.slug == form.organization.trim());
	let offered: Catalogue = match sent {
		Some(from) => catalogue
			.iter()
			.filter(|(id, _)| *id != from.plan)
			.cloned()
			.collect(),
		None => catalogue.clone(),
	};
	let on_now = sent.map(|from| {
		format!(
			"{} isn't offered: {} is on it now.",
			named(catalogue, &from.plan),
			from.name
		)
	});
	let plan = PlanChoice {
		id: "operator-grant".to_owned(),
		label: "Plan".to_owned(),
		plans: offered,
		chosen: form.plan.clone(),
		none: None,
		days: form.days.clone(),
		days_label: "Days the plan lasts (optional)".to_owned(),
		days_problem: about(problem.as_ref(), "plan-days").map(str::to_owned),
		problem: about(problem.as_ref(), "plan").map(str::to_owned),
		note: on_now,
		days_focus: Some(fields.grant_days),
		days_next: Some(fields.grant_note),
		enabled: !granting,
	}
	.build(
		console,
		move |plan| {
			state.grant_problem.set(None);
			state.grant.reset();
			state.grant_form.update(|form| form.plan = plan);
		},
		change(|form, text| text.clone_into(&mut form.days)),
		submit.clone(),
		None,
		Some(fields.grant_plan),
	);
	let note = crate::components::field_focused_hinted(
		"operator-grant-note",
		"Note (optional)",
		text_input(
			console,
			&form.note,
			Keyboard::Text,
			!granting,
			change(|form, text| text.clone_into(&mut form.note)),
			submit.clone(),
			None,
		)
		.focus_on(fields.grant_note)
		.max_length(MAX_GRANT_NOTE_LEN),
		about(problem.as_ref(), "note"),
		Text("Why they have it, for the other operators.").class(style::MUTED),
	);
	let unplaced = problem.filter(|problem| {
		!matches!(
			problem.field,
			Some("organization" | "plan" | "plan-days" | "note")
		)
	});

	View()
		.class("flex-col gap-4 w-full")
		.role(Role::Group)
		.accessibility_label("Grant a plan")
		.test_id("operator-grant-form")
		.child(organization)
		.child(plans_instead(console, "so it has no plans to give").unwrap_or(plan))
		.child(note)
		.child(
			View()
				.class("flex-row")
				.child(focus_ring(console.focus, "operator-grant", {
					let button = button(
						Kind::Secondary,
						"Grant plan",
						granting.then_some("Granting…"),
						move || submit(),
					)
					.focus_on(state.grant_focus);
					// Refused as a whole, it's described by the refusal, which
					// focus comes back to it with, as every form's button is.
					if unplaced.is_some() {
						button.aria_described_by([GRANT_PROBLEM])
					} else {
						button
					}
				})),
		)
		// Kept in place after the button, so the button keeps its place.
		.child(crate::components::problem_kept(
			GRANT_PROBLEM,
			unplaced.as_ref().map(|problem| problem.text.as_str()),
		))
}

/// Grants the plan the form describes, or says what's wrong with it.
fn grant(state: &OperatorState, catalogue: &Catalogue) {
	let state = *state;

	if state.grant.is_pending() {
		return;
	}

	match check_grant(&state.grant_form.get_untracked()) {
		Err(problem) => {
			state.grant.reset();
			if let Some(field) = grant_field(&state.fields, problem.field) {
				crate::focus::again(field);
			}
			state.grant_problem.set(Some(problem));
		}
		Ok(args) => {
			let catalogue = catalogue.clone();
			// Who sent someone here, if the form is still theirs.
			let from = state
				.grant_form
				.get_untracked()
				.from
				.filter(|from| from.slug == args.organization);
			state.grant_problem.set(None);
			state.grant_notice.set(None);
			state.grant_back.set(None);
			state.grant.mutate_with(
				args,
				MutateCallbacks::new()
					// A refusal about a field, such as an organisation
					// that isn't there, takes focus to it too.
					.on_error(move |error| {
						match grant_field(&state.fields, refusal(&error.error).field) {
							Some(field) => crate::focus::again(field),
							None => crate::focus::again(state.grant_focus),
						}
					})
					.on_success(move |args: SuccessArgs<PlanGrantSummary, GrantPlan, ()>| {
						let grant = args.data;
						state.grant_form.set(GrantForm::default());
						// Named as the link that sent them named it, and what
						// the new plan does to what the old one stopped.
						let name = from
							.as_ref()
							.map_or_else(|| grant.organization.clone(), |from| from.name.clone());
						state.grant_notice.set(Some(format!(
							"Granted {name} the {} plan {}. Environments the plan allows start \
							 again.",
							named(&catalogue, &grant.plan),
							until(grant.expires_at.as_ref())
						)));
						state.grant_back.set(from.clone().map(|from| from.back));
					}),
			);
		}
	}
}

fn grant_row(
	console: &Console,
	grant: &PlanGrantSummary,
	catalogue: &Catalogue,
	edit: &OperatorEdit,
) -> Element {
	let state = console.operator;
	let organization = grant.organization.clone();
	let plan = named(catalogue, &grant.plan);
	let row_id = format!("operator-grant-{organization}");
	let control = OperatorControl::RevokeGrant(organization.clone());

	if *edit == OperatorEdit::RevokingGrant(organization.clone()) {
		let cancel: Action = {
			let control = control.clone();
			Arc::new(move || {
				state.revoke_grant.reset();
				edit_rows(&state, OperatorEdit::Idle, Some(control.clone()));
			})
		};
		let busy = state.revoke_grant.is_pending();
		let problem_text = state
			.row_problem
			.get()
			.or_else(|| state.revoke_grant.error().map(|error| refusal(&error).text));
		let confirm = {
			let organization = organization.clone();
			let plan = plan.clone();
			move || {
				let notice_text = format!("Revoked the {plan} plan granted to {organization}.");
				state.revoke_grant.mutate_with(
					RevokePlanGrant {
						organization: organization.clone(),
					},
					MutateCallbacks::new().on_success(move |_| {
						state.grant_notice.set(Some(notice_text.clone()));
						done_rows(&state, "operator-grants");
					}),
				);
			}
		};

		let consequence = format!(
			"They go back to the plan a subscription pays for, or to {}.",
			crate::data::free_plan(state.plans.data().as_ref())
		);
		let question = RowQuestion {
			id: &format!("operator-grant-revoke-{organization}"),
			asked: format!("Revoke the {plan} plan granted to {organization}?"),
			consequence: &consequence,
			answer: "Revoke",
			busy_answer: "Revoking…",
			busy,
			cancel_focus: state.row_focus,
		};

		return row(
			&row_id,
			vec![question.build(console.focus, confirm, move || cancel())],
			problem_text,
		);
	}

	let mut details = vec![until(grant.expires_at.as_ref())];

	if grant.invite.is_some() {
		details.push("from an invite".to_owned());
	}

	// The first fact starts the line, so it starts with a capital.
	if let Some(first) = details.first_mut() {
		*first = format!(
			"{}{}",
			first
				.chars()
				.next()
				.map(|letter| letter.to_uppercase().to_string())
				.unwrap_or_default(),
			first.chars().skip(1).collect::<String>()
		);
	}
	let line = vec![
		View()
			.class("flex-1 flex-col gap-0.5 min-w-[200px]")
			.child(
				View()
					// The slug a figure among words, at their size, as it is on
					// Your organisations; the pair shares a baseline.
					.class("flex-row flex-wrap items-center gap-2")
					.test_id("pair")
					.child(Text(organization.clone()).class(style::FIGURE))
					.child(Text(plan.clone()).class(style::BODY))
					.children(
						grant
							.trial
							.then(|| line_stamp("Trial", "Trial", &grant.id.to_string())),
					),
			)
			.child(details_row(&details))
			.children(
				(!grant.note.trim().is_empty())
					.then(|| Text(grant.note.clone()).class(style::MUTED)),
			),
		icon_button(
			console.focus,
			&format!("operator-grant-bin-{organization}"),
			&format!("Revoke the {plan} plan granted to {organization}"),
			ICON_BIN,
			IconTone::Danger,
			returns_to(&state, edit, control),
			{
				let organization = organization.clone();
				move || {
					state.revoke_grant.reset();
					edit_rows(
						&state,
						OperatorEdit::RevokingGrant(organization.clone()),
						None,
					);
				}
			},
		),
	];

	row(&row_id, line, None)
}

#[cfg(test)]
mod tests {
	use leptoskit::rpc::FnError;

	use super::*;

	fn server(message: &str) -> FnError {
		FnError::Server(message.to_owned())
	}

	#[test]
	fn refusals_are_plain_words() {
		let said = |message: &str| refusal(&server(message)).text;

		assert_eq!(
			said(
				"subscribed: `acme` already pays for the Pro plan, and a plan is granted only \
				 to an organisation nothing pays for"
			),
			"They pay for the Pro plan; a grant is not given to an organisation that pays."
		);
		assert_eq!(
			said(
				"subscribed: `acme` already pays for a subscription, and a plan is granted only \
				 to an organisation nothing pays for"
			),
			"They pay for a subscription; a grant is not given to an organisation that pays."
		);
		assert_eq!(
			said("organization_not_found: no organisation has the slug `acme`"),
			"No organisation has the slug `acme`."
		);
		assert_eq!(
			said("plan_not_found: this cloud has no `gold` plan"),
			"This cloud has no gold plan."
		);
		assert_eq!(
			said("something odd: `x` broke"),
			"Something odd: `x` broke."
		);
	}

	#[test]
	fn an_invite_needs_a_note_and_whole_numbers() {
		let form = InviteForm::default();
		assert_eq!(
			check_invite(&form).err().expect("a problem").field,
			Some("note")
		);

		let form = InviteForm {
			note: "Beta group".to_owned(),
			uses: "0".to_owned(),
			..InviteForm::default()
		};
		assert_eq!(
			check_invite(&form).err().expect("a problem").field,
			Some("uses")
		);

		let form = InviteForm {
			note: " Beta group ".to_owned(),
			email: "ana@example.com".to_owned(),
			expires: "14".to_owned(),
			plan: Some("pro".to_owned()),
			plan_days: "30".to_owned(),
			..InviteForm::default()
		};
		let args = check_invite(&form).expect("a good form");
		assert_eq!(args.note, "Beta group");
		assert_eq!(args.max_uses, Some(1));
		assert_eq!(args.expires_in_days, Some(14));
		assert_eq!(args.plan_days, Some(30));

		// Days for a plan count only with a plan.
		let form = InviteForm {
			plan: None,
			plan_days: "many".to_owned(),
			..form
		};
		assert_eq!(check_invite(&form).expect("no plan").plan_days, None);
	}

	#[test]
	fn a_grant_needs_an_organisation_and_a_plan() {
		let form = GrantForm::default();
		assert_eq!(
			check_grant(&form).err().expect("a problem").field,
			Some("organization")
		);

		let form = GrantForm {
			organization: "acme".to_owned(),
			..GrantForm::default()
		};
		assert_eq!(
			check_grant(&form).err().expect("a problem").field,
			Some("plan")
		);

		let form = GrantForm {
			plan: Some("pro".to_owned()),
			days: "30".to_owned(),
			..form
		};
		assert_eq!(check_grant(&form).expect("a good form").days, Some(30));
	}

	#[test]
	fn big_numbers_have_commas() {
		assert_eq!(thousands(10_000), "10,000");
		assert_eq!(thousands(3_650), "3,650");
		assert_eq!(thousands(1), "1");
	}
}
