//! `lk cloud users`: an environment's app's users, through the cloud
//! (`docs/agents/cloud-hosted-auth.md`).
//!
//! The users stay in the app's own database. Each command calls the cloud's
//! routes for the environment ([`leptoskit_cloud::users`]), which check the
//! person's role, write the cloud's audit log, and pass the call on to the
//! app's own `/auth/operator` routes. A user is named by their ID or their
//! address. A change needs a sign-in from the last five minutes: in a
//! terminal, the command asks the browser to confirm it's you and goes on.
//! An API token with the `users` scope reads, and changes nothing.

use std::fmt::Write as _;
use std::io::IsTerminal as _;

use anyhow::Result;
use anyhow::bail;
use clap::Subcommand;
use leptoskit_cloud::access::Permission;
use serde_json::Value;
use serde_json::json;

use super::CloudArgs;
use super::Context;
use super::client::Rejected;
use super::client::UsersCall;
use super::printable;
use super::value;

mod organisations;

/// How many users or events a page holds: the app's own page size.
const PAGE: usize = 50;

/// How many of a user's latest events `show` lists.
const SHOWN_ACTIVITY: usize = 10;

/// An environment's app's users. Owners, admins and developers see them;
/// developers change them only outside production; deleting a user, or
/// signing in as one in production, is for owners and admins.
#[derive(Debug, Subcommand)]
pub enum UsersCommand {
	/// How many users the app has, and the ways they sign in.
	Summary,
	/// Lists users, the newest first, 50 at a time.
	List {
		/// Part of an email address, or an ID. Without it, every user.
		search: Option<String>,
		/// The last user the previous page listed, for the next page.
		#[arg(long)]
		before: Option<uuid::Uuid>,
	},
	/// Shows a user: their addresses, how they sign in, their devices and
	/// organisations, and what happened lately.
	Show {
		/// The user's ID or email address.
		user: String,
	},
	/// Lists what happened to a user, the newest first, 50 at a time.
	Activity {
		/// The user's ID or email address.
		user: String,
		/// The last event the previous page listed, for the next page.
		#[arg(long)]
		before: Option<uuid::Uuid>,
	},
	/// Stops a user signing in, and signs them out everywhere. They're told
	/// their account is disabled, but not why.
	Disable {
		/// The user's ID or email address.
		user: String,
		/// Why, for the app's other operators.
		#[arg(long)]
		reason: String,
		/// When they may sign in again by themselves, such as 2027-01-31 or
		/// 2027-01-31T09:00:00Z. Without it, until someone enables them.
		#[arg(long, value_parser = until)]
		until: Option<String>,
	},
	/// Lets a disabled user sign in again.
	Enable {
		/// The user's ID or email address.
		user: String,
	},
	/// Lets a user locked out by too many failed attempts sign in again.
	Unlock {
		/// The user's ID or email address.
		user: String,
	},
	/// Turns off a user's two-step verification, for someone locked out of
	/// it. Check it's them another way first.
	ResetTwoStep {
		/// The user's ID or email address.
		user: String,
	},
	/// Signs a user out on every device. They can sign in again.
	SignOut {
		/// The user's ID or email address.
		user: String,
	},
	/// Deletes a user for good, as the app's own rules for deleting an
	/// account say; requires the user again as confirmation.
	Delete {
		/// The user's ID or email address.
		user: String,
		#[arg(long)]
		confirm: String,
	},
	/// Opens your browser signed in as a user, to see what they see. The
	/// link works once, within a minute; signing out there ends it.
	Impersonate {
		/// The user's ID or email address.
		user: String,
		/// Why: required in production, and kept in the app's activity and
		/// the cloud's audit log.
		#[arg(long)]
		reason: Option<String>,
		/// Prints the link instead of opening it.
		#[arg(long)]
		print: bool,
	},
	/// The app's organisations: their members, single sign-on, directory
	/// sync and setup links.
	Orgs {
		#[command(subcommand)]
		command: organisations::OrgsCommand,
	},
}

/// What `command` needs of the caller: reading needs `view_users`, which
/// an API token with the `users` scope has; a change needs a person, since
/// it needs a recent sign-in.
pub(super) const fn permission(command: &UsersCommand) -> Permission {
	match command {
		UsersCommand::Summary
		| UsersCommand::List { .. }
		| UsersCommand::Show { .. }
		| UsersCommand::Activity { .. } => Permission::ViewUsers,
		UsersCommand::Delete { .. } => Permission::DeleteUsers,
		UsersCommand::Orgs { command } => organisations::permission(command),
		_ => Permission::ManageUsers,
	}
}

/// `--until`: a day, as midnight UTC, or a moment in RFC 3339.
fn until(value: &str) -> Result<String, String> {
	if let Ok(moment) = chrono::DateTime::parse_from_rfc3339(value) {
		return Ok(moment.with_timezone(&chrono::Utc).to_rfc3339());
	}

	chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d")
		.map(|day| day.and_time(chrono::NaiveTime::MIN).and_utc().to_rfc3339())
		.map_err(|_| "Use a day such as 2027-01-31, or a time such as 2027-01-31T09:00:00Z.".into())
}

/// The environment the commands reach.
struct Place {
	organization: String,
	project: String,
	environment: String,
}

impl Place {
	fn call<'a>(
		&'a self,
		segments: &'a [&'a str],
		query: &'a [(&'a str, &'a str)],
	) -> UsersCall<'a> {
		UsersCall {
			organization: &self.organization,
			project: &self.project,
			environment: &self.environment,
			segments,
			query,
			change: false,
			body: None,
		}
	}
}

/// Runs `command`, returning what the app answered.
pub(super) fn run(command: &UsersCommand, args: &CloudArgs, context: &Context) -> Result<Value> {
	let place = Place {
		organization: context.organization(args)?,
		project: context.project(args)?,
		environment: super::ship::environment(args),
	};
	let client = &context.client;

	match command {
		UsersCommand::Summary => client.users(&place.call(&["summary"], &[])),
		UsersCommand::List { search, before } => {
			let before = before.map(|id| id.to_string());
			let mut query = vec![("q", search.as_deref().unwrap_or_default().trim())];

			if let Some(before) = &before {
				query.push(("before", before));
			}

			client.users(&place.call(&["accounts"], &query))
		}
		UsersCommand::Show { user } => {
			let account = account(&place, context, user)?;
			client.users(&place.call(&["accounts", &account], &[]))
		}
		UsersCommand::Activity { user, before } => {
			let account = account(&place, context, user)?;
			let before = before.map(|id| id.to_string());
			let query: Vec<(&str, &str)> = before
				.as_deref()
				.map(|id| ("before", id))
				.into_iter()
				.collect();
			client.users(&place.call(&["accounts", &account, "activity"], &query))
		}
		UsersCommand::Disable {
			user,
			reason,
			until,
		} => {
			let mut body = json!({ "reason": reason });

			if let Some(until) = until {
				body["until"] = json!(until);
			}

			change(args, context, &place, user, "disable", Some(&body))
		}
		UsersCommand::Enable { user } => change(args, context, &place, user, "enable", None),
		UsersCommand::Unlock { user } => change(args, context, &place, user, "unlock", None),
		UsersCommand::ResetTwoStep { user } => {
			change(args, context, &place, user, "reset-two-step", None)
		}
		UsersCommand::SignOut { user } => change(args, context, &place, user, "sign-out", None),
		UsersCommand::Delete { user, confirm } => {
			super::confirm(user, confirm, "delete the user", "the same address or ID")?;
			change(args, context, &place, user, "delete", None)
		}
		UsersCommand::Impersonate {
			user,
			reason,
			print,
		} => {
			let body = reason.as_ref().map(|reason| json!({ "reason": reason }));
			let link = change(args, context, &place, user, "impersonate", body.as_ref())?;

			if !print
				&& interactive(args)
				&& let Some(url) = link["url"].as_str()
			{
				super::open_browser(url);
			}

			value(link)
		}
		UsersCommand::Orgs { command } => organisations::run(command, args, context, &place),
	}
}

/// Runs a change to `user`, the action under their account's route, such
/// as `disable`.
fn change(
	args: &CloudArgs,
	context: &Context,
	place: &Place,
	user: &str,
	action: &str,
	body: Option<&Value>,
) -> Result<Value> {
	let account = account(place, context, user)?;
	send(
		args,
		context,
		place,
		&["accounts", account.as_str(), action],
		body,
		user,
	)
}

/// Sends a change to the operator route at `segments`, done to `what`.
/// When the cloud asks for a recent sign-in and there's a person at the
/// terminal, it asks the browser to confirm it's them, then sends the
/// change again.
fn send(
	args: &CloudArgs,
	context: &Context,
	place: &Place,
	segments: &[&str],
	body: Option<&Value>,
	what: &str,
) -> Result<Value> {
	let call = UsersCall {
		change: true,
		body,
		..place.call(segments, &[])
	};
	super::ship::announce(
		args,
		&place.organization,
		&place.project,
		&place.environment,
		&format!("Changing {}", printable(what)),
	);

	match context.client.users(&call) {
		Err(error) if asks_for_proof(&error) && interactive(args) => {
			crate::ui::warning(
				"Changing an app's users needs a sign-in from the last five minutes. Confirm it's \
				 you in your browser.",
			);
			super::sign_in(args, &context.client, true, false)?;
			context.client.users(&call)
		}

		answer => answer,
	}
}

/// Whether the cloud refused for want of a recent sign-in.
fn asks_for_proof(error: &anyhow::Error) -> bool {
	error.downcast_ref::<Rejected>().is_some_and(|rejected| {
		matches!(
			rejected.code.as_str(),
			"step_up_required" | "reauthenticate"
		)
	})
}

/// Whether there's a person at the terminal to ask.
fn interactive(args: &CloudArgs) -> bool {
	!args.json && std::io::stdin().is_terminal() && std::io::stdout().is_terminal()
}

/// The account `user` names: an ID as it is, or the one user whose address
/// it is.
fn account(place: &Place, context: &Context, user: &str) -> Result<String> {
	if let Ok(id) = user.trim().parse::<uuid::Uuid>() {
		return Ok(id.to_string());
	}

	let address = user.trim().to_lowercase();
	let found = context
		.client
		.users(&place.call(&["accounts"], &[("q", &address)]))?;
	let ids: Vec<&str> = found
		.as_array()
		.into_iter()
		.flatten()
		.filter(|account| {
			account["email"]
				.as_str()
				.is_some_and(|email| email.eq_ignore_ascii_case(&address))
		})
		.filter_map(|account| account["id"].as_str())
		.collect();

	match ids.as_slice() {
		[id] => Ok((*id).to_owned()),
		[] => bail!(
			"No user here has the address {}. Check `lk cloud users list`.",
			printable(user)
		),
		_ => bail!(
			"More than one user has the address {}. Use an ID from `lk cloud users list`.",
			printable(user)
		),
	}
}

/// `command`'s result, for a person.
pub(super) fn text(command: &UsersCommand, result: &Value) -> String {
	match command {
		UsersCommand::Summary => summary_text(result),
		UsersCommand::List { search, .. } => list_text(search.as_deref(), result),
		UsersCommand::Show { .. } => show_text(result),
		UsersCommand::Activity { user, .. } => {
			let events = result.as_array().map(Vec::as_slice).unwrap_or_default();

			if events.is_empty() {
				return "Nothing yet.".to_owned();
			}

			let mut lines: Vec<String> = events.iter().map(event_line).collect();

			if events.len() >= PAGE
				&& let Some(last) = events.last().and_then(|event| event["id"].as_str())
			{
				lines.push(format!(
					"\nMore: lk cloud users activity {} --before {last}",
					printable(user)
				));
			}

			lines.join("\n")
		}

		UsersCommand::Disable { user, until, .. } => match until {
			Some(until) => format!(
				"Disabled {} until {}. They're signed out everywhere.",
				printable(user),
				day(until)
			),
			None => format!(
				"Disabled {}. They're signed out everywhere until someone enables them.",
				printable(user)
			),
		},

		UsersCommand::Enable { user } => format!("{} can sign in again.", printable(user)),
		UsersCommand::Unlock { user } => format!("Unlocked {}.", printable(user)),
		UsersCommand::ResetTwoStep { user } => format!(
			"Turned off two-step verification for {}. They can set it up again.",
			printable(user)
		),
		UsersCommand::SignOut { user } => {
			format!("Signed {} out on every device.", printable(user))
		}
		UsersCommand::Delete { user, .. } => format!("Deleted {}.", printable(user)),
		UsersCommand::Impersonate { user, print, .. } => {
			if !print && std::io::stdin().is_terminal() && std::io::stdout().is_terminal() {
				return format!(
					"Opened your browser signed in as {}. Signing out there ends it.",
					printable(user)
				);
			}

			format!(
				"This link signs a browser in as {}, once, within a minute:\n{}",
				printable(user),
				printable(result["url"].as_str().unwrap_or_default())
			)
		}
		UsersCommand::Orgs { command } => organisations::text(command, result),
	}
}

fn summary_text(summary: &Value) -> String {
	let count = |key: &str| summary[key].as_u64().unwrap_or_default();
	let mut ways: Vec<String> = summary["methods"]
		.as_array()
		.into_iter()
		.flatten()
		.filter_map(Value::as_str)
		.map(|method| {
			match method {
				"email" => "emailed codes",
				"password" => "passwords",
				"passkey" => "passkeys",
				"wallet" => "wallets",
				other => other,
			}
			.to_owned()
		})
		.collect();
	ways.extend(
		summary["providers"]
			.as_array()
			.into_iter()
			.flatten()
			.filter_map(|provider| provider["name"].as_str())
			.map(str::to_owned),
	);
	let roles: Vec<&str> = summary["second_step_roles"]
		.as_array()
		.into_iter()
		.flatten()
		.filter_map(Value::as_str)
		.collect();
	let second_step = if summary["second_step_required"].as_bool() == Some(true) {
		"required for everyone".to_owned()
	} else if roles.is_empty() {
		"optional".to_owned()
	} else {
		format!("required for these roles: {}", printable(&roles.join(", ")))
	};

	format!(
		"{} users. In the last {} days, {} signed up and {} were active.\nWays in: {}.\nSecond \
		 step: {second_step}.\nOrganisations: {}.",
		thousands(count("accounts")),
		count("days"),
		thousands(count("signed_up")),
		thousands(count("active")),
		printable(&if ways.is_empty() {
			"none".to_owned()
		} else {
			ways.join(", ")
		}),
		if summary["organizations"].as_bool() == Some(true) {
			"on"
		} else {
			"off"
		}
	)
}

fn list_text(search: Option<&str>, users: &Value) -> String {
	let users = users.as_array().map(Vec::as_slice).unwrap_or_default();

	if users.is_empty() {
		return match search {
			Some(search) if !search.trim().is_empty() => {
				format!("No user matches {}.", printable(search))
			}

			_ => "No users yet.".to_owned(),
		};
	}

	let rows: Vec<[String; 4]> = users
		.iter()
		.map(|user| {
			let state = if user["disabled"].as_bool() == Some(true) {
				"disabled"
			} else if user["locked"].as_bool() == Some(true) {
				"locked"
			} else {
				"active"
			};

			[
				printable(user["id"].as_str().unwrap_or_default()),
				printable(user["email"].as_str().unwrap_or("(no address)")),
				day(user["created_at"].as_str().unwrap_or_default()),
				state.to_owned(),
			]
		})
		.collect();
	let width = |column: usize| {
		rows.iter()
			.map(|row| row[column].chars().count())
			.max()
			.unwrap_or_default()
	};
	let (id, email, joined) = (width(0), width(1), width(2));
	let mut lines = vec![format!(
		"{:id$}  {:email$}  {:joined$}  STATE",
		"ID", "EMAIL", "JOINED"
	)];
	lines.extend(rows.iter().map(|row| {
		format!(
			"{:id$}  {:email$}  {:joined$}  {}",
			row[0], row[1], row[2], row[3]
		)
	}));

	if users.len() >= PAGE
		&& let Some(last) = users.last().and_then(|user| user["id"].as_str())
	{
		let search = search
			.filter(|search| !search.trim().is_empty())
			.map(|search| format!(" {}", printable(search)))
			.unwrap_or_default();
		lines.push(format!(
			"\nMore: lk cloud users list{search} --before {last}"
		));
	}

	lines.join("\n")
}

fn show_text(user: &Value) -> String {
	let list = |key: &str| user[key].as_array().map(Vec::as_slice).unwrap_or_default();
	let addresses: Vec<String> = list("emails")
		.iter()
		.map(|email| {
			let mut words = printable(email["email"].as_str().unwrap_or_default());

			if email["primary"].as_bool() == Some(true) {
				words.push_str(" (primary)");
			} else if email["verified_at"].is_null() {
				words.push_str(" (unconfirmed)");
			}

			words
		})
		.collect();
	let name = addresses
		.first()
		.map_or("(no address)", |address| {
			address.trim_end_matches(" (primary)")
		})
		.to_owned();
	let mut lines = vec![
		name,
		format!(
			"ID {}, joined {}",
			printable(user["id"].as_str().unwrap_or_default()),
			day(user["created_at"].as_str().unwrap_or_default())
		),
	];

	let disabled = &user["disabled"];
	lines.push(if disabled.is_object() {
		let mut words = format!(
			"Disabled since {}",
			day(disabled["at"].as_str().unwrap_or_default())
		);

		if let Some(reason) = disabled["reason"].as_str() {
			let _ = write!(words, ": {}", printable(reason));
		}

		if let Some(until) = disabled["until"].as_str() {
			let _ = write!(words, ", until {}", day(until));
		}

		words
	} else if let Some(until) = user["locked_until"].as_str() {
		format!("Locked until {}", moment(until))
	} else {
		"Active".to_owned()
	});

	if user["operator"].as_bool() == Some(true) {
		lines.push("An operator of the app: it can't be changed from here.".to_owned());
	}

	lines.push(format!("Addresses: {}", none_or(&addresses)));

	let mfa = &user["mfa"];
	let mut factors = Vec::new();

	if mfa["totp"].as_bool() == Some(true) {
		factors.push("authenticator app".to_owned());
	}

	match mfa["passkeys"].as_u64().unwrap_or_default() {
		0 => {}
		1 => factors.push("1 passkey".to_owned()),
		passkeys => factors.push(format!("{passkeys} passkeys")),
	}

	match mfa["recovery_codes"].as_u64().unwrap_or_default() {
		0 => {}
		codes => factors.push(format!("{codes} backup codes")),
	}

	lines.push(format!("Second step: {}", none_or(&factors)));
	lines.push(format!(
		"Password: {}",
		if mfa["password"].as_bool() == Some(true) {
			"yes"
		} else {
			"no"
		}
	));

	let connected: Vec<String> = list("identities")
		.iter()
		.map(|identity| {
			let provider = printable(identity["provider_name"].as_str().unwrap_or_default());

			match identity["email"].as_str() {
				Some(email) => format!("{provider} ({})", printable(email)),
				None => provider,
			}
		})
		.collect();
	lines.push(format!("Connected: {}", none_or(&connected)));

	let wallets = list("wallets").len();

	if wallets > 0 {
		lines.push(format!("Wallets: {wallets}"));
	}

	lines.push(format!("Signed in on: {} devices", list("devices").len()));

	let organizations: Vec<String> = list("organizations")
		.iter()
		.map(|organization| {
			format!(
				"{} ({})",
				printable(organization["name"].as_str().unwrap_or_default()),
				printable(organization["role"].as_str().unwrap_or_default())
			)
		})
		.collect();

	if !organizations.is_empty() {
		lines.push(format!("Organisations: {}", organizations.join(", ")));
	}

	let activity = list("activity");

	if !activity.is_empty() {
		lines.push("Lately:".to_owned());
		lines.extend(
			activity
				.iter()
				.take(SHOWN_ACTIVITY)
				.map(|event| format!("  {}", event_line(event))),
		);
	}

	lines.join("\n")
}

/// One event: when, what, what it concerns, and who did it when it wasn't
/// the user.
fn event_line(event: &Value) -> String {
	let mut words = format!(
		"{}  {}",
		moment(event["at"].as_str().unwrap_or_default()),
		printable(&event["kind"].as_str().unwrap_or_default().replace('_', " "))
	);

	if let Some(detail) = event["detail"].as_str() {
		let _ = write!(words, ": {}", printable(detail));
	}

	if let Some(actor) = event["actor_name"].as_str() {
		let _ = write!(words, " (by {})", printable(actor));
	} else if event["by_operator"].as_bool() == Some(true) {
		words.push_str(" (by an operator)");
	}

	words
}

/// `number` with its thousands marked, such as 1,204.
fn thousands(number: u64) -> String {
	let digits = number.to_string();
	let mut marked = String::new();

	for (index, digit) in digits.chars().enumerate() {
		if index > 0 && (digits.len() - index).is_multiple_of(3) {
			marked.push(',');
		}

		marked.push(digit);
	}

	marked
}

/// `items`, or "none".
fn none_or(items: &[String]) -> String {
	if items.is_empty() {
		"none".to_owned()
	} else {
		items.join(", ")
	}
}

/// The day of an RFC 3339 time, such as 2026-11-18.
fn day(time: &str) -> String {
	printable(time.get(..10).unwrap_or(time))
}

/// An RFC 3339 time to the minute, as every command writes one: 2026-11-18
/// 09:30 UTC.
fn moment(time: &str) -> String {
	super::deploy::when(time)
}
