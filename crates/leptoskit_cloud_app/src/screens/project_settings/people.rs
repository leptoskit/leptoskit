//! Who works on a project: the roles given on it alone, with the
//! invitations that bring one, a form that gives another, and who reaches
//! it through their role in the organisation.

use leptoskit::native::Keyboard;
use leptoskit::native::Role;
use leptoskit::prelude::*;
use leptoskit::query::MutateCallbacks;
use leptoskit::query::SuccessArgs;
use leptoskit_cloud::access::Permission;
use leptoskit_cloud::access::ProjectRole;
use leptoskit_cloud::access::Role as OrganizationRole;
use leptoskit_cloud::account::InviteMember;
use leptoskit_cloud::account::PendingInvitation;
use leptoskit_cloud::account::RevokeInvitation;
use leptoskit_cloud::project_access::ProjectGrant;
use leptoskit_cloud::project_access::ProjectInvitation;
use leptoskit_cloud::project_access::ProjectPeople;
use leptoskit_cloud::project_access::ProjectPerson;
use leptoskit_cloud::project_access::RemoveProjectAccess;
use leptoskit_cloud::project_access::SetProjectAccess;
use uuid::Uuid;

use super::Settings;
use crate::components::Choice;
use crate::components::Choosable;
use crate::components::ICON_BIN;
use crate::components::IconTone;
use crate::components::Kind;
use crate::components::RowQuestion;
use crate::components::field_with_buttons;
use crate::components::focus_ring;
use crate::components::icon_button;
use crate::components::notice;
use crate::components::plain_button;
use crate::components::problem;
use crate::console::Console;
use crate::console::Load;
use crate::console::project::PersonControl;
use crate::console::project::PersonEdit;
use crate::console::project::ProjectSettings;
use crate::console::project::people_changed;
use crate::console::rpc_code;
use crate::console::rpc_refusal;
use crate::screens::account::date;
use crate::screens::organizations::role_name;
use crate::style;

/// The id of the form's own refusal, which describes its button.
const GIVE_PROBLEM: &str = "project-person-give-problem";
/// The most people named one by one under what they are here through the
/// organisation: an organisation of hundreds stays a few lines.
const NAMED: usize = 12;

/// A project role as the console names it.
#[must_use]
pub const fn project_role_name(role: ProjectRole) -> &'static str {
	match role {
		ProjectRole::Admin => "Admin",
		ProjectRole::Developer => "Developer",
		ProjectRole::Viewer => "Viewer",
	}
}

/// What a role on a project gives, in a sentence.
#[must_use]
pub const fn role_gives(role: ProjectRole) -> &'static str {
	match role {
		ProjectRole::Admin => {
			"Everything a developer does here, and choosing who works on it and deleting it."
		}
		ProjectRole::Developer => {
			"Ships it, and changes its environments, variables, secrets and domains."
		}
		ProjectRole::Viewer => "Reads everything in it except secret values.",
	}
}

/// The roles that would add to what `role` in the organisation gives
/// someone on every project: the cloud refuses the others.
#[must_use]
pub fn roles_to_give(role: OrganizationRole) -> Vec<ProjectRole> {
	ProjectRole::ALL
		.into_iter()
		.filter(|given| {
			!role
				.in_projects()
				.is_some_and(|everywhere| everywhere.covers(*given))
		})
		.collect()
}

/// Someone as a row or a sentence names them: their address, and "you" for
/// the person themselves.
fn called(person: &ProjectPerson, me: Uuid) -> String {
	let address = person.email.as_deref().unwrap_or("No email address");

	if person.account == me {
		format!("{address} (you)")
	} else {
		address.to_owned()
	}
}

/// What someone given a role is in the organisation, which their role here
/// adds to, or adds nothing to.
#[must_use]
pub fn beside(person: &ProjectPerson, organization: &str) -> String {
	let role = role_name(person.organization_role);

	match (person.organization_role.in_projects(), person.given) {
		(None, _) => format!("{role} in {organization}, so sees only the projects they're given"),

		(Some(everywhere), Some(given)) if everywhere.covers(given) => {
			format!("{role} in {organization}, which gives them as much on every project")
		}

		_ => format!("{role} in {organization}"),
	}
}

/// What taking back someone's role on `project` leaves them with.
#[must_use]
pub fn left_with(person: &ProjectPerson, organization: &str, project: &str, own: bool) -> String {
	match (person.organization_role.in_projects(), own) {
		(None, true) => format!("You stop seeing {project} now, and stay in {organization}."),
		(None, false) => format!("They stop seeing {project} now, and stay in {organization}."),
		(Some(role), true) => format!(
			"As {} in {organization}, you're still {} here.",
			person.organization_role.in_a_sentence(),
			role.in_a_sentence()
		),
		(Some(role), false) => format!(
			"As {} in {organization}, they're still {} here.",
			person.organization_role.in_a_sentence(),
			role.in_a_sentence()
		),
	}
}

/// The card: the roles given here, then the form that gives another.
pub fn card(console: &Console, settings: &Settings) -> Element {
	let state = console.project_settings;
	let organization = &settings.organization.name;
	let mut body = vec![
		View()
			.class(style::CARD_HEAD)
			.child(
				Heading(2, "People")
					.class(style::CARD_TITLE)
					.with_aria(|aria| aria.tab_index = Some(-1))
					.focus_on(state.heading_focus),
			)
			.child(
				Text(format!(
					"Give someone a role on {} alone. It adds to what they are in {organization}: \
					 the stronger of the two counts.",
					settings.project.name
				))
				.class(style::SECONDARY),
			),
		// There before it speaks, so what it says is announced.
		notice(state.notice.get().unwrap_or_default()),
	];

	match &settings.people {
		Load::Loading => body.push(crate::screens::loading(
			"Loading who works on it",
			&["h-11 w-full", "h-11 w-full"],
		)),
		Load::Failed(error) => {
			let people = state.people;
			body.push(crate::screens::load_failed(
				"who works on it",
				error,
				move || {
					drop(people.refetch());
				},
			));
		}
		Load::Ready(people) => body.push(given(console, settings, people)),
	}

	body.push(View().class(style::RULE_ACROSS).aria_hidden(true));
	body.push(form(console, settings));

	View()
		.class(style::CARD)
		.role(Role::Region)
		.accessibility_label(format!("People on {}", settings.project.name))
		.test_id("project-people")
		.children(body)
}

/// Everyone given a role here, and everyone invited with one.
fn given(console: &Console, settings: &Settings, people: &ProjectPeople) -> Element {
	let state = console.project_settings;
	let edit = state.edit.get();
	let given: Vec<&ProjectPerson> = people
		.people
		.iter()
		.filter(|person| person.given.is_some())
		.collect();

	if given.is_empty() && people.invited.is_empty() {
		return Text(format!(
			"Nobody has a role on {} alone yet.",
			settings.project.name
		))
		.class(style::SECONDARY)
		.test_id("project-people-none");
	}

	let rows = given
		.into_iter()
		.map(|person| person_row(console, settings, person, edit))
		.chain(
			people
				.invited
				.iter()
				.map(|invitation| invited_row(console, settings, invitation, edit)),
		);

	View()
		.class("flex-col gap-3 w-full")
		.role(Role::List)
		.accessibility_label(format!("Roles on {}", settings.project.name))
		// The list carries the key, because it stays the same element while
		// its rows change.
		.on_key(move |key| {
			if key.is("Escape", false, false, false) && close(&state) {
				return EventOutcome::Handled;
			}

			EventOutcome::Unhandled
		})
		.children(rows.enumerate().flat_map(|(index, row)| {
			[
				(index > 0).then(|| View().class(style::RULE_ACROSS).aria_hidden(true)),
				Some(row),
			]
			.into_iter()
			.flatten()
		}))
}

/// Opens `edit` in its row, or closes it, and moves focus with it.
fn turn_to(state: &ProjectSettings, edit: PersonEdit, back: Option<PersonControl>) {
	state.change.reset();
	state.remove.reset();
	state.revoke.reset();

	if back.is_some() {
		state.back.set(back);
	}

	state.edit.set(edit);
	state.row_focus.request();
}

/// Closes whatever a row is in the middle of, as its Cancel does, and says
/// whether there was anything to close.
fn close(state: &ProjectSettings) -> bool {
	let back = match state.edit.get_untracked() {
		PersonEdit::Idle => return false,
		PersonEdit::Changing(account, _) => PersonControl::Change(account),
		PersonEdit::Removing(account) => PersonControl::Remove(account),
		PersonEdit::Revoking(invitation) => PersonControl::Revoke(invitation),
	};

	turn_to(state, PersonEdit::Idle, Some(back));
	true
}

/// Closes a row that has gone, and lands focus on the card's heading.
fn gone(state: &ProjectSettings, said: String) {
	state.notice.set(Some(said));
	state.back.set(None);
	state.edit.set(PersonEdit::Idle);
	state.heading_focus.request();
}

/// `control`, taking focus back when its row has just closed.
fn returning(
	state: &ProjectSettings,
	edit: PersonEdit,
	control: PersonControl,
) -> Option<FocusRequest> {
	(edit == PersonEdit::Idle && state.back.get() == Some(control)).then_some(state.row_focus)
}

/// A row: its line, and under it what went wrong with what was done in it.
fn row(id: &str, line: Vec<Element>, wrong: Option<String>) -> Element {
	View()
		.class("flex-col gap-2 w-full")
		.role(Role::ListItem)
		.test_id(id)
		.child(
			View()
				.class("flex-row flex-wrap items-center gap-3 min-h-11 w-full")
				.children(line),
		)
		.children(wrong.map(problem))
}

/// Who, and under it a quieter line about them.
fn who(name: String, about: String) -> Element {
	View()
		.class("flex-1 flex-col min-w-[200px]")
		.child(Text(name).class(style::BODY))
		.child(Text(about).class(style::MUTED))
}

/// A row's buttons, together: they wrap under the line as one, so the bin
/// never sits alone.
fn controls(buttons: Vec<Element>) -> Element {
	View()
		.class("flex-row items-center gap-3 shrink-0")
		.children(buttons)
}

fn person_row(
	console: &Console,
	settings: &Settings,
	person: &ProjectPerson,
	edit: PersonEdit,
) -> Element {
	let state = console.project_settings;
	let account = person.account;
	let row_id = format!("project-person-{account}");
	let name = called(person, settings.me);
	let given = person.given.unwrap_or(person.role);
	let whose = person.email.as_deref().unwrap_or("them").to_owned();

	match edit {
		PersonEdit::Changing(open, chosen) if open == account => {
			return row(
				&row_id,
				vec![
					who(name, beside(person, &settings.organization.name)),
					changing(console, settings, person, chosen),
				],
				state.change.error().map(|error| rpc_refusal(&error)),
			);
		}

		PersonEdit::Removing(open) if open == account => {
			return row(
				&row_id,
				vec![removing(console, settings, person)],
				state.remove.error().map(|error| rpc_refusal(&error)),
			);
		}

		_ => {}
	}

	let mut line = vec![
		who(name, beside(person, &settings.organization.name)),
		Text(project_role_name(given)).class(style::SECONDARY),
	];

	let mut buttons = Vec::new();

	// Only where another role would add something.
	if roles_to_give(person.organization_role)
		.iter()
		.any(|role| *role != given)
	{
		let change = plain_button(Kind::Secondary, "Change role", None, move || {
			turn_to(&state, PersonEdit::Changing(account, given), None);
		})
		.accessibility_label(format!("Change role: {whose}"));

		let change = match returning(&state, edit, PersonControl::Change(account)) {
			Some(request) => change.focus_on(request),
			None => change,
		};

		buttons.push(focus_ring(
			console.focus,
			&format!("project-person-change-{account}"),
			change,
		));
	}

	buttons.push(icon_button(
		console.focus,
		&format!("project-person-bin-{account}"),
		&format!("Take back the role of {whose}"),
		ICON_BIN,
		IconTone::Danger,
		returning(&state, edit, PersonControl::Remove(account)),
		move || turn_to(&state, PersonEdit::Removing(account), None),
	));
	line.push(controls(buttons));

	row(&row_id, line, None)
}

/// Another role for `person`: the ones that would add something, then Save
/// and Cancel.
fn changing(
	console: &Console,
	settings: &Settings,
	person: &ProjectPerson,
	chosen: ProjectRole,
) -> Element {
	let state = console.project_settings;
	let account = person.account;
	let own = account == settings.me;
	let busy = state.change.is_pending();
	let (organization, project) = (
		settings.organization.slug.clone(),
		settings.project.slug.clone(),
	);
	let project_name = settings.project.name.clone();
	let before = person.given;
	let whose = person.email.as_deref().unwrap_or("They").to_owned();
	let save = move || {
		let PersonEdit::Changing(_, role) = state.edit.get_untracked() else {
			return;
		};

		if before == Some(role) {
			close(&state);

			return;
		}

		let (project_name, whose) = (project_name.clone(), whose.clone());
		state.notice.set(None);
		state.change.mutate_with(
			SetProjectAccess {
				organization: organization.clone(),
				project: project.clone(),
				person: account.to_string(),
				role,
			},
			MutateCallbacks::new()
				.on_error(move |_| state.row_focus.request())
				.on_success(
					move |args: SuccessArgs<ProjectPerson, SetProjectAccess, ()>| {
						let person = args.data;
						state
							.notice
							.set(Some(now_is(&whose, own, role, &project_name)));
						people_changed(
							&args.client,
							&args.variables.organization,
							&args.variables.project,
							own,
							|people| put(people, person),
						);
						turn_to(
							&state,
							PersonEdit::Idle,
							Some(PersonControl::Change(account)),
						);
					},
				),
		);
	};
	let choice = Choice {
		id: format!("project-person-{account}-role"),
		label: "Role".to_owned(),
		options: options(&roles_to_give(person.organization_role)),
		chosen: Some(chosen),
		required: true,
		problem: None,
		note: Some(role_gives(chosen).to_owned()),
		enabled: !busy,
	}
	.build(
		console.focus,
		move |role| {
			state.change.reset();
			state.edit.set(PersonEdit::Changing(account, role));
		},
		None,
		state.row_focus,
	);

	View().class("w-full").child(field_with_buttons(
		choice,
		[
			focus_ring(
				console.focus,
				&format!("project-person-save-{account}"),
				plain_button(Kind::Primary, "Save", busy.then_some("Saving…"), save),
			),
			focus_ring(
				console.focus,
				&format!("project-person-cancel-{account}"),
				plain_button(Kind::Quiet, "Cancel", None, move || {
					close(&state);
				}),
			),
		],
	))
}

/// Whether to take back `person`'s role.
fn removing(console: &Console, settings: &Settings, person: &ProjectPerson) -> Element {
	let state = console.project_settings;
	let account = person.account;
	let own = account == settings.me;
	let whose = person.email.as_deref().unwrap_or("them").to_owned();
	let consequence = left_with(
		person,
		&settings.organization.name,
		&settings.project.name,
		own,
	);
	let args = RemoveProjectAccess {
		organization: settings.organization.slug.clone(),
		project: settings.project.slug.clone(),
		person: account.to_string(),
	};
	let said = format!("Took back the role of {whose}. {consequence}");

	RowQuestion {
		id: &format!("project-person-remove-{account}"),

		asked: if own {
			format!("Give up your role on {}?", settings.project.name)
		} else {
			format!("Take back the role of {whose}?")
		},

		consequence: &consequence,
		kind: Kind::Danger,

		answer: if own { "Give up" } else { "Take back" },

		busy_answer: if own {
			"Giving up…"
		} else {
			"Taking back…"
		},

		busy: state.remove.is_pending(),
		cancel_focus: state.row_focus,
	}
	.build(
		console.focus,
		move || {
			let said = said.clone();
			state.notice.set(None);
			state.remove.mutate_with(
				args.clone(),
				MutateCallbacks::new().on_success(
					move |args: SuccessArgs<(), RemoveProjectAccess, ()>| {
						people_changed(
							&args.client,
							&args.variables.organization,
							&args.variables.project,
							own,
							|people| take_back(people, account),
						);
						gone(&state, said);
					},
				),
			);
		},
		move || {
			close(&state);
		},
	)
}

fn invited_row(
	console: &Console,
	settings: &Settings,
	invitation: &ProjectInvitation,
	edit: PersonEdit,
) -> Element {
	let state = console.project_settings;
	let id = invitation.invitation;
	let row_id = format!("project-invited-{id}");
	let email = invitation.email.clone();

	if edit == PersonEdit::Revoking(id) {
		let args = RevokeInvitation {
			organization: settings.organization.slug.clone(),
			invitation: id,
		};
		let project = settings.project.slug.clone();
		let asked = format!("Revoke the invitation for {email}?");
		let question = RowQuestion {
			id: &format!("project-invited-revoke-{id}"),
			asked,
			consequence: "Its link stops working now.",
			kind: Kind::Danger,
			answer: "Revoke",
			busy_answer: "Revoking…",
			busy: state.revoke.is_pending(),
			cancel_focus: state.row_focus,
		}
		.build(
			console.focus,
			move || {
				let (project, email) = (project.clone(), email.clone());
				state.notice.set(None);
				state.revoke.mutate_with(
					args.clone(),
					MutateCallbacks::new().on_success(
						move |args: SuccessArgs<(), RevokeInvitation, ()>| {
							people_changed(
								&args.client,
								&args.variables.organization,
								&project,
								false,
								|people| people.invited.retain(|open| open.invitation != id),
							);
							gone(&state, format!("Revoked the invitation for {email}."));
						},
					),
				);
			},
			move || {
				close(&state);
			},
		);

		return row(
			&row_id,
			vec![question],
			state.revoke.error().map(|error| rpc_refusal(&error)),
		);
	}

	let mut line = vec![
		who(
			invitation.email.clone(),
			format!(
				"Invited to {} as {}, until {}",
				settings.organization.name,
				invitation.organization_role.in_a_sentence(),
				date(&invitation.expires_at)
			),
		),
		Text(project_role_name(invitation.role)).class(style::SECONDARY),
	];

	if settings.invites {
		line.push(controls(vec![icon_button(
			console.focus,
			&format!("project-invited-bin-{id}"),
			&format!("Revoke the invitation for {}", invitation.email),
			ICON_BIN,
			IconTone::Danger,
			returning(&state, edit, PersonControl::Revoke(id)),
			move || turn_to(&state, PersonEdit::Revoking(id), None),
		)]));
	}

	row(&row_id, line, None)
}

/// The roles as a choice's options.
fn options(roles: &[ProjectRole]) -> Vec<Choosable<ProjectRole>> {
	roles
		.iter()
		.map(|role| Choosable {
			value: *role,
			key: role.to_string(),
			name: project_role_name(*role).to_owned(),
		})
		.collect()
}

/// "ada@example.com is a developer on Storefront now."
fn now_is(whose: &str, own: bool, role: ProjectRole, project: &str) -> String {
	let subject = if own {
		"You're".to_owned()
	} else {
		format!("{whose} is")
	};

	format!("{subject} {} on {project} now.", role.in_a_sentence())
}

/// `person` in the list, in the server's order.
fn put(people: &mut ProjectPeople, person: ProjectPerson) {
	people
		.people
		.retain(|other| other.account != person.account);
	people.people.push(person);
	people.people.sort_by(|one, other| {
		(one.role, &one.email, one.account).cmp(&(other.role, &other.email, other.account))
	});
}

/// The list once `account`'s role has been taken back: they keep what the
/// organisation gives them, or are gone from it.
fn take_back(people: &mut ProjectPeople, account: Uuid) {
	let Some(at) = people
		.people
		.iter()
		.position(|person| person.account == account)
	else {
		return;
	};
	let mut person = people.people.remove(at);

	if let Some(role) = person.organization_role.in_projects() {
		person.given = None;
		person.role = role;
		put(people, person);
	}
}

/// Giving someone a role: their address and the role, then whether to
/// invite them when they aren't in the organisation yet.
fn form(console: &Console, settings: &Settings) -> Element {
	let console = *console;
	let state = console.project_settings;
	let role = state.role.get();
	let giving = state.give.is_pending();
	let inviting = state.invite.is_pending();
	let stranger = state.stranger.get();
	let refused = state
		.give
		.error()
		.filter(|error| !is_about_the_address(rpc_code(error).as_deref()))
		.map(|error| rpc_refusal(&error));
	let submit = {
		let settings = settings.clone();
		std::sync::Arc::new(move || give(&state, &settings))
	};

	// Whatever's typed or chosen next, what was said about the last try is
	// about something else.
	let start_again = move || {
		state.email_problem.set(None);
		state.stranger.set(None);

		if !state.give.is_pending() {
			state.give.reset();
		}

		if !state.invite.is_pending() {
			state.invite.reset();
		}
	};
	let email = crate::components::text_input(
		&console,
		&state.email.get(),
		Keyboard::Email,
		!giving && !inviting,
		move |text| {
			start_again();
			state.email.set(text.to_owned());
		},
		submit.clone(),
		None,
	)
	.focus_on(state.email_focus);
	let choice = Choice {
		id: "project-person-role".to_owned(),
		label: "Role".to_owned(),
		options: options(&ProjectRole::ALL),
		chosen: Some(role),
		required: true,
		problem: None,
		note: Some(role_gives(role).to_owned()),
		enabled: !giving && !inviting,
	}
	.build(
		console.focus,
		move |role| {
			start_again();
			state.role.set(role);
		},
		None,
		state.role_focus,
	);

	let answer = match &stranger {
		Some(email) => vec![invite_question(&console, settings, email, role)],
		None => vec![
			crate::components::problem_kept(GIVE_PROBLEM, refused.as_deref()),
			focus_ring(console.focus, "project-person-give", {
				let button = plain_button(
					Kind::Primary,
					"Give role",
					giving.then_some("Giving…"),
					move || submit(),
				)
				.focus_on(state.give_focus);
				let button = if refused.is_some() {
					button.aria_described_by([GIVE_PROBLEM])
				} else {
					button
				};

				crate::components::raised(button)
			}),
		],
	};

	View()
		.class("flex-col gap-4 w-full")
		.role(Role::Form)
		.accessibility_label("Give someone a role")
		.test_id("project-person-form")
		.child(crate::components::field_focused(
			"project-person-email",
			"Their email address",
			email,
			state.email_problem.get().as_deref(),
		))
		.child(choice)
		.children(answer)
}

/// Whether a refusal is about the address, which its field says.
fn is_about_the_address(code: Option<&str>) -> bool {
	matches!(
		code,
		Some("member_not_found" | "already_reaches" | "invalid_email")
	)
}

/// Gives the role the form describes, or says what's wrong with it.
fn give(state: &ProjectSettings, settings: &Settings) {
	let state = *state;

	if state.give.is_pending() || state.stranger.get_untracked().is_some() {
		return;
	}

	let email = state.email.get_untracked().trim().to_owned();
	let wrong = move |said: String| {
		state.email_problem.set(Some(said));
		crate::focus::again(state.email_focus);
	};

	if email.is_empty() {
		return wrong("Enter their email address.".to_owned());
	}

	if !email.contains('@') || email.contains(char::is_whitespace) {
		return wrong("That doesn't look like an email address.".to_owned());
	}

	let role = state.role.get_untracked();
	let invites = settings.invites;
	let (organization, project) = (
		settings.organization.name.clone(),
		settings.project.name.clone(),
	);
	let me = settings.me;
	state.email_problem.set(None);
	state.notice.set(None);
	state.give.mutate_with(
		SetProjectAccess {
			organization: settings.organization.slug.clone(),
			project: settings.project.slug.clone(),
			person: email.clone(),
			role,
		},
		MutateCallbacks::new()
			.on_error({
				let email = email.clone();
				move |error| match rpc_code(&error.error).as_deref() {
					// They can be let in from here, by those who let people
					// into the organisation.
					Some("member_not_found") if invites => {
						state.stranger.set(Some(email));
						state.invite_focus.request();
					}

					Some("member_not_found") => wrong(format!(
						"Nobody in {organization} has that address. Its {} can invite them.",
						leptoskit_cloud::access::who_may(Permission::ManageMembers)
					)),
					code if is_about_the_address(code) => wrong(rpc_refusal(&error.error)),
					_ => crate::focus::again(state.give_focus),
				}
			})
			.on_success(
				move |args: SuccessArgs<ProjectPerson, SetProjectAccess, ()>| {
					let person = args.data;
					let own = person.account == me;
					state.email.set(String::new());
					state.notice.set(Some(now_is(&email, own, role, &project)));
					people_changed(
						&args.client,
						&args.variables.organization,
						&args.variables.project,
						own,
						|people| put(people, person),
					);
				},
			),
	);
}

/// Whether to invite `email`, who isn't in the organisation yet, to this
/// project alone.
fn invite_question(
	console: &Console,
	settings: &Settings,
	email: &str,
	role: ProjectRole,
) -> Element {
	let state = console.project_settings;
	let organization = &settings.organization.name;
	let args = InviteMember {
		organization: settings.organization.slug.clone(),
		email: email.to_owned(),
		role: OrganizationRole::Contributor,
		projects: vec![ProjectGrant {
			project: settings.project.slug.clone(),
			role,
		}],
	};
	let project = (settings.project.slug.clone(), settings.project.name.clone());
	let consequence = format!(
		"They get a link by email, and join {organization} as a contributor: {} on {}, who sees \
		 no other project. It replaces any link they were sent before.",
		role.in_a_sentence(),
		settings.project.name
	);
	let question = RowQuestion {
		id: "project-person-invite",
		asked: format!("Nobody in {organization} has the address {email}. Invite them?"),
		consequence: &consequence,
		kind: Kind::Primary,
		answer: "Send invitation",
		busy_answer: "Sending…",
		busy: state.invite.is_pending(),
		cancel_focus: state.invite_focus,
	}
	.build(
		console.focus,
		move || {
			let (slug, name) = project.clone();
			state.notice.set(None);
			state.invite.mutate_with(
				args.clone(),
				MutateCallbacks::new().on_success(
					move |args: SuccessArgs<PendingInvitation, InviteMember, ()>| {
						let sent = args.data;
						state.notice.set(Some(format!(
							"Sent {} an invitation. Once they accept, they're {} on {name}.",
							sent.email,
							role.in_a_sentence()
						)));
						state.email.set(String::new());
						state.stranger.set(None);
						state.email_focus.request();
						people_changed(
							&args.client,
							&args.variables.organization,
							&slug,
							false,
							|people| {
								people.invited.retain(|open| open.email != sent.email);
								people.invited.push(ProjectInvitation {
									invitation: sent.id,
									email: sent.email,
									organization_role: sent.role,
									role,
									expires_at: sent.expires_at,
								});
							},
						);
					},
				),
			);
		},
		move || {
			state.stranger.set(None);
			state.give.reset();
			state.invite.reset();
			state.email_focus.request();
		},
	);

	View()
		.class("flex-col gap-2 w-full")
		.test_id("project-person-invite")
		.child(question)
		.children(
			state
				.invite
				.error()
				.map(|error| problem(rpc_refusal(&error))),
		)
}

/// Who reaches the project through their role in the organisation, by what
/// that makes them here, or `None` until the list is in.
pub fn through_the_organization(settings: &Settings) -> Option<Element> {
	let Load::Ready(people) = &settings.people else {
		return None;
	};
	let organization = &settings.organization;
	let groups = ProjectRole::ALL.into_iter().filter_map(|role| {
		let there: Vec<&ProjectPerson> = people
			.people
			.iter()
			.filter(|person| person.given.is_none() && person.role == role)
			.collect();

		if there.is_empty() {
			return None;
		}

		let mut names: Vec<String> = there
			.iter()
			.take(NAMED)
			.map(|person| {
				format!(
					"{}, {}",
					called(person, settings.me),
					role_name(person.organization_role).to_lowercase()
				)
			})
			.collect();

		if there.len() > NAMED {
			names.push(format!("and {} more", there.len() - NAMED));
		}

		Some(
			View()
				.class("flex-col gap-1")
				.role(Role::Group)
				.accessibility_label(format!(
					"{} here",
					crate::screens::capitalised(role.plural())
				))
				.child(
					Text(format!(
						"{} here",
						crate::screens::capitalised(role.plural())
					))
					.class(style::LABEL)
					.aria_hidden(true),
				)
				.children(
					names
						.into_iter()
						.map(|name| Text(name).class(style::SECONDARY)),
				),
		)
	});

	Some(
		View()
			.class(style::CARD)
			.role(Role::Region)
			.accessibility_label(format!("Through {}", organization.name))
			.test_id("project-people-through")
			.child(
				View()
					.class(style::CARD_HEAD)
					.child(
						Heading(2, format!("Through {}", organization.name))
							.class(style::CARD_TITLE),
					)
					.child(
						Text(
							"What someone is in the organisation counts on every project: owners \
							 and admins are admins, developers are developers, and billing members \
							 and viewers are viewers.",
						)
						.class(style::SECONDARY),
					),
			)
			.children(groups)
			.children(
				crate::screens::members_link(organization).map(|(words, href)| {
					crate::components::link(
						if settings.invites {
							"Change their roles in Organisation settings →".to_owned()
						} else {
							words
						},
						href,
					)
				}),
			),
	)
}

#[cfg(test)]
mod tests {
	use super::*;

	fn person(organization_role: OrganizationRole, given: Option<ProjectRole>) -> ProjectPerson {
		ProjectPerson {
			account: Uuid::from_u128(1),
			email: Some("ada@example.com".to_owned()),
			organization_role,
			given,
			role: ProjectRole::stronger(organization_role.in_projects(), given)
				.expect("they see the project"),
		}
	}

	#[test]
	fn only_roles_that_add_something_are_offered() {
		assert_eq!(
			roles_to_give(OrganizationRole::Contributor),
			ProjectRole::ALL
		);
		assert_eq!(
			roles_to_give(OrganizationRole::Viewer),
			[ProjectRole::Admin, ProjectRole::Developer]
		);
		assert_eq!(
			roles_to_give(OrganizationRole::Developer),
			[ProjectRole::Admin]
		);
		assert_eq!(roles_to_give(OrganizationRole::Owner), []);
	}

	#[test]
	fn a_role_taken_back_leaves_what_the_organisation_gives() {
		let mut people = ProjectPeople {
			people: vec![person(OrganizationRole::Viewer, Some(ProjectRole::Admin))],
			invited: Vec::new(),
		};
		take_back(&mut people, Uuid::from_u128(1));
		assert_eq!(people.people, [person(OrganizationRole::Viewer, None)]);

		let mut people = ProjectPeople {
			people: vec![person(
				OrganizationRole::Contributor,
				Some(ProjectRole::Admin),
			)],
			invited: Vec::new(),
		};
		take_back(&mut people, Uuid::from_u128(1));
		assert_eq!(people.people, []);
	}

	#[test]
	fn what_is_left_is_said_before_a_role_is_taken_back() {
		assert_eq!(
			left_with(
				&person(OrganizationRole::Contributor, Some(ProjectRole::Viewer)),
				"Acme",
				"Storefront",
				false
			),
			"They stop seeing Storefront now, and stay in Acme."
		);
		assert_eq!(
			left_with(
				&person(OrganizationRole::Billing, Some(ProjectRole::Admin)),
				"Acme",
				"Storefront",
				true
			),
			"As a billing member in Acme, you're still a viewer here."
		);
	}
}
