//! `lk cloud users orgs`: an environment's app's organisations, through
//! the cloud, as the console's Organisations pages show them.
//!
//! An organisation is named by its ID or its slug, and a member by their
//! account's ID or their address. The cloud checks the person's role and
//! keeps its audit log, as for users: changing members and setup links
//! needs a role that changes users, and deleting an organisation one that
//! deletes them.

use std::fmt::Write as _;

use anyhow::Result;
use anyhow::bail;
use clap::Subcommand;
use leptoskit_cloud::access::Permission;
use serde_json::Value;
use serde_json::json;

use super::super::CloudArgs;
use super::super::Context;
use super::super::printable;
use super::PAGE;
use super::Place;
use super::day;
use super::moment;
use super::none_or;
use super::send;

/// The app's organisations.
#[derive(Debug, Subcommand)]
pub enum OrgsCommand {
	/// Lists organisations, the newest first, 50 at a time.
	List {
		/// Part of a name or slug, or an ID. Without it, every organisation.
		search: Option<String>,
		/// The last organisation the previous page listed, for the next page.
		#[arg(long)]
		before: Option<uuid::Uuid>,
	},
	/// Shows an organisation: its members and invitations, its domains, its
	/// single sign-on and directory sync, how its members must sign in, and
	/// its setup link.
	Show {
		/// The organisation's ID or slug.
		organisation: String,
	},
	/// Gives a member a role, such as `admin`. An organisation keeps at least
	/// one owner.
	SetRole {
		/// The organisation's ID or slug.
		organisation: String,
		/// The member's ID or email address.
		member: String,
		/// The role, one the app knows, such as `owner`, `admin` or `member`.
		#[arg(long)]
		role: String,
	},
	/// Takes a member out of an organisation; requires the member again as
	/// confirmation. An invitation brings them back.
	RemoveMember {
		/// The organisation's ID or slug.
		organisation: String,
		/// The member's ID or email address.
		member: String,
		#[arg(long)]
		confirm: String,
	},
	/// Makes a link for an organisation's IT admin to set up its domains,
	/// single sign-on and directory sync themselves, replacing any older
	/// one. Without a part named, it covers every part the app has.
	SetupLink {
		/// The organisation's ID or slug.
		organisation: String,
		/// Emails the link to this address, and only someone with it
		/// confirmed may open it. Without it, the link is shown to send
		/// another way.
		#[arg(long)]
		email: Option<String>,
		/// Lets it add and prove the organisation's domains.
		#[arg(long)]
		domains: bool,
		/// Lets it set up single sign-on, over OpenID Connect or SAML.
		#[arg(long)]
		sso: bool,
		/// Lets it set up directory sync, over SCIM.
		#[arg(long)]
		directory: bool,
	},
	/// Stops an organisation's setup link working.
	RevokeSetupLink {
		/// The organisation's ID or slug.
		organisation: String,
	},
	/// Deletes an organisation for good, as the app's own rules say;
	/// requires the organisation again as confirmation. Its members keep
	/// their accounts.
	Delete {
		/// The organisation's ID or slug.
		organisation: String,
		#[arg(long)]
		confirm: String,
	},
}

/// What `command` needs of the caller, as for users.
pub(super) const fn permission(command: &OrgsCommand) -> Permission {
	match command {
		OrgsCommand::List { .. } | OrgsCommand::Show { .. } => Permission::ViewUsers,
		OrgsCommand::Delete { .. } => Permission::DeleteUsers,
		_ => Permission::ManageUsers,
	}
}

/// Runs `command` in the environment at `place`.
pub(super) fn run(
	command: &OrgsCommand,
	args: &CloudArgs,
	context: &Context,
	place: &Place,
) -> Result<Value> {
	let client = &context.client;

	match command {
		OrgsCommand::List { search, before } => {
			let before = before.map(|id| id.to_string());
			let mut query = vec![("q", search.as_deref().unwrap_or_default().trim())];

			if let Some(before) = &before {
				query.push(("before", before));
			}

			client.users(&place.call(&["organizations"], &query))
		}
		OrgsCommand::Show { organisation } => {
			let id = organisation_id(place, context, organisation)?;
			client.users(&place.call(&["organizations", &id], &[]))
		}
		OrgsCommand::SetRole {
			organisation,
			member,
			role,
		} => {
			let id = organisation_id(place, context, organisation)?;
			let account = member_id(place, context, &id, member)?;
			send(
				args,
				context,
				place,
				&["organizations", &id, "members", &account, "role"],
				Some(&json!({ "role": role.trim() })),
				member,
			)
		}
		OrgsCommand::RemoveMember {
			organisation,
			member,
			confirm,
		} => {
			if member.trim() != confirm.trim() {
				bail!("Pass the member's exact address or ID with --confirm.");
			}

			let id = organisation_id(place, context, organisation)?;
			let account = member_id(place, context, &id, member)?;
			send(
				args,
				context,
				place,
				&["organizations", &id, "members", &account, "remove"],
				None,
				member,
			)
		}
		OrgsCommand::SetupLink {
			organisation,
			email,
			domains,
			sso,
			directory,
		} => {
			let id = organisation_id(place, context, organisation)?;
			let parts = if *domains || *sso || *directory {
				json!({ "domains": domains, "sso": sso, "directory": directory })
			} else {
				let overview = client.users(&place.call(&["organizations", &id], &[]))?;
				let offers = &overview["offers"];

				if !["domains", "sso", "directory"]
					.iter()
					.any(|part| offers[part].as_bool() == Some(true))
				{
					bail!(
						"This app has nothing a setup link sets up: no domains, single sign-on \
						 or directory sync."
					);
				}

				offers.clone()
			};

			let mut body = json!({ "parts": parts });

			if let Some(email) = email {
				body["email"] = json!(email.trim());
			}

			send(
				args,
				context,
				place,
				&["organizations", &id, "setup-link"],
				Some(&body),
				organisation,
			)
		}
		OrgsCommand::RevokeSetupLink { organisation } => {
			let id = organisation_id(place, context, organisation)?;
			send(
				args,
				context,
				place,
				&["organizations", &id, "setup-link", "revoke"],
				None,
				organisation,
			)
		}
		OrgsCommand::Delete {
			organisation,
			confirm,
		} => {
			super::super::confirm(
				organisation,
				confirm,
				"delete the organisation",
				"the same slug or ID",
			)?;
			let id = organisation_id(place, context, organisation)?;
			send(
				args,
				context,
				place,
				&["organizations", &id, "delete"],
				None,
				organisation,
			)
		}
	}
}

/// The organisation `organisation` names: an ID as it is, or the one whose
/// slug it is.
fn organisation_id(place: &Place, context: &Context, organisation: &str) -> Result<String> {
	if let Ok(id) = organisation.trim().parse::<uuid::Uuid>() {
		return Ok(id.to_string());
	}

	let slug = organisation.trim().to_lowercase();
	let found = context
		.client
		.users(&place.call(&["organizations"], &[("q", &slug)]))?;
	let found = found
		.as_array()
		.into_iter()
		.flatten()
		.find(|summary| {
			summary["slug"]
				.as_str()
				.is_some_and(|known| known.eq_ignore_ascii_case(&slug))
		})
		.and_then(|summary| summary["id"].as_str());

	match found {
		Some(id) => Ok(id.to_owned()),
		None => bail!(
			"No organisation here has the slug {}. Check `lk cloud users orgs list`.",
			printable(organisation)
		),
	}
}

/// The account `member` names in the organisation `id`: an ID as it is, or
/// the member whose address it is.
fn member_id(place: &Place, context: &Context, id: &str, member: &str) -> Result<String> {
	if let Ok(account) = member.trim().parse::<uuid::Uuid>() {
		return Ok(account.to_string());
	}

	let address = member.trim();
	let overview = context
		.client
		.users(&place.call(&["organizations", id], &[]))?;
	let found = overview["members"]
		.as_array()
		.into_iter()
		.flatten()
		.find(|known| {
			known["email"]
				.as_str()
				.is_some_and(|email| email.eq_ignore_ascii_case(address))
		})
		.and_then(|known| known["account_id"].as_str());

	let Some(account) = found else {
		let organisation = printable(overview["slug"].as_str().unwrap_or(id));
		bail!(
			"No member of {organisation} has the address {}. `lk cloud users orgs show \
			 {organisation}` lists them.",
			printable(member)
		)
	};
	Ok(account.to_owned())
}

/// `command`'s result, for a person.
pub(super) fn text(command: &OrgsCommand, result: &Value) -> String {
	match command {
		OrgsCommand::List { search, .. } => list_text(search.as_deref(), result),
		OrgsCommand::Show { .. } => show_text(result),
		OrgsCommand::SetRole {
			organisation,
			member,
			..
		} => format!(
			"{} is now {} in {}.",
			printable(member),
			printable(result["role"].as_str().unwrap_or_default()),
			printable(organisation)
		),
		OrgsCommand::RemoveMember {
			organisation,
			member,
			..
		} => format!(
			"Took {} out of {}.",
			printable(member),
			printable(organisation)
		),
		OrgsCommand::SetupLink { organisation, .. } => {
			let setup = &result["setup"];
			let parts = parts_text(&setup["parts"]);
			let until = day(setup["expires_at"].as_str().unwrap_or_default());
			let link = printable(result["link"].as_str().unwrap_or_default());

			match setup["email"].as_str() {
				Some(email) if result["emailed"].as_bool() == Some(true) => format!(
					"Emailed {} a link to set up {parts} for {}, until {until}. Only they can \
					 open it. The link, shown this once:\n{link}",
					printable(email),
					printable(organisation)
				),
				_ => format!(
					"This link lets {}'s IT admin set up {parts}, until {until}. Send it to \
					 them; it's shown this once:\n{link}",
					printable(organisation)
				),
			}
		}
		OrgsCommand::RevokeSetupLink { organisation } => {
			format!("{}'s setup link no longer works.", printable(organisation))
		}
		OrgsCommand::Delete { organisation, .. } => {
			format!(
				"Deleted {}. Its members keep their accounts.",
				printable(organisation)
			)
		}
	}
}

fn list_text(search: Option<&str>, organisations: &Value) -> String {
	let organisations = organisations
		.as_array()
		.map(Vec::as_slice)
		.unwrap_or_default();

	if organisations.is_empty() {
		return match search {
			Some(search) if !search.trim().is_empty() => {
				format!("No organisation matches {}.", printable(search))
			}

			_ => "No organisations yet.".to_owned(),
		};
	}

	let rows: Vec<[String; 5]> = organisations
		.iter()
		.map(|organisation| {
			[
				printable(organisation["id"].as_str().unwrap_or_default()),
				printable(organisation["slug"].as_str().unwrap_or_default()),
				printable(organisation["name"].as_str().unwrap_or_default()),
				organisation["members"]
					.as_u64()
					.unwrap_or_default()
					.to_string(),
				day(organisation["created_at"].as_str().unwrap_or_default()),
			]
		})
		.collect();
	let width = |column: usize| {
		rows.iter()
			.map(|row| row[column].chars().count())
			.max()
			.unwrap_or_default()
	};
	let (id, slug, name, members) = (width(0), width(1), width(2), width(3).max(7));
	let mut lines = vec![format!(
		"{:id$}  {:slug$}  {:name$}  {:members$}  MADE",
		"ID", "SLUG", "NAME", "MEMBERS"
	)];
	lines.extend(rows.iter().map(|row| {
		format!(
			"{:id$}  {:slug$}  {:name$}  {:members$}  {}",
			row[0], row[1], row[2], row[3], row[4]
		)
	}));

	if organisations.len() >= PAGE
		&& let Some(last) = organisations
			.last()
			.and_then(|organisation| organisation["id"].as_str())
	{
		let search = search
			.filter(|search| !search.trim().is_empty())
			.map(|search| format!(" {}", printable(search)))
			.unwrap_or_default();
		lines.push(format!(
			"\nMore: lk cloud users orgs list{search} --before {last}"
		));
	}

	lines.join("\n")
}

fn show_text(organisation: &Value) -> String {
	let list = |key: &str| {
		organisation[key]
			.as_array()
			.map(Vec::as_slice)
			.unwrap_or_default()
	};
	let mut lines = vec![
		format!(
			"{} ({})",
			printable(organisation["name"].as_str().unwrap_or_default()),
			printable(organisation["slug"].as_str().unwrap_or_default())
		),
		format!(
			"ID {}, made {}",
			printable(organisation["id"].as_str().unwrap_or_default()),
			day(organisation["created_at"].as_str().unwrap_or_default())
		),
	];

	let members = list("members");
	lines.push(format!("Members: {}", members.len()));
	lines.extend(members.iter().map(|member| {
		format!(
			"  {}  {}, joined {}",
			printable(member["email"].as_str().unwrap_or("(no address)")),
			printable(member["role"].as_str().unwrap_or_default()),
			day(member["joined_at"].as_str().unwrap_or_default())
		)
	}));

	let invitations = list("invitations");

	if !invitations.is_empty() {
		lines.push(format!("Invited: {}", invitations.len()));
		lines.extend(invitations.iter().map(|invitation| {
			format!(
				"  {}  {}, until {}",
				printable(invitation["email"].as_str().unwrap_or_default()),
				printable(invitation["role"].as_str().unwrap_or_default()),
				day(invitation["expires_at"].as_str().unwrap_or_default())
			)
		}));
	}

	let domains: Vec<String> = list("domains").iter().map(domain_text).collect();
	lines.push(format!("Domains: {}", none_or(&domains)));
	lines.push(format!(
		"Single sign-on: {}",
		sso_text(&organisation["sso"])
	));
	lines.push(format!(
		"Directory sync: {}",
		directory_text(&organisation["directory"])
	));
	lines.push(format!(
		"Members must: {}",
		policy_text(&organisation["policy"])
	));
	lines.push(format!(
		"Setup link: {}",
		setup_link_text(&organisation["setup_link"])
	));

	lines.join("\n")
}

/// A domain, and whether and how it's proven.
fn domain_text(domain: &Value) -> String {
	let mut words = printable(domain["domain"].as_str().unwrap_or_default());

	if domain["owned_at"].is_string() {
		words.push_str(" (proven by DNS");
	} else if domain["affiliated_at"].is_string() {
		words.push_str(" (proven by email");
	} else {
		words.push_str(" (not proven yet");
	}

	match domain["enrollment"].as_str() {
		Some("automatic_invitation") => words.push_str(", people there are invited)"),
		Some("automatic_suggestion") => words.push_str(", people there may ask to join)"),
		_ => words.push(')'),
	}

	if domain["owned_elsewhere"].as_bool() == Some(true) {
		words.push_str(", owned by another organisation");
	}

	words
}

fn sso_text(sso: &Value) -> String {
	if !sso.is_object() {
		return "none".to_owned();
	}

	let mut words = format!(
		"{} ({}), {}",
		printable(sso["name"].as_str().unwrap_or_default()),
		if sso["protocol"].as_str() == Some("saml") {
			"SAML"
		} else {
			"OpenID Connect"
		},
		if sso["enabled"].as_bool() == Some(true) {
			"on"
		} else {
			"off"
		}
	);
	let test = &sso["last_test"];

	if test.is_object() {
		let at = day(test["tested_at"].as_str().unwrap_or_default());

		match test["error"].as_str() {
			Some(error) => {
				let _ = write!(words, "; last test {at} failed: {}", printable(error));
			}
			None => {
				let _ = write!(words, "; last test {at} worked");
			}
		}
	} else {
		words.push_str("; not tested yet");
	}

	words
}

fn directory_text(directory: &Value) -> String {
	if !directory.is_object() {
		return "none".to_owned();
	}

	let mut words = format!(
		"{} people, {} active",
		directory["users"].as_u64().unwrap_or_default(),
		directory["active_users"].as_u64().unwrap_or_default()
	);

	match directory["last_used_at"].as_str() {
		Some(at) => {
			let _ = write!(words, "; last synced {}", moment(at));
		}
		None => words.push_str("; not synced yet"),
	}

	words
}

/// What an organisation's sign-in policy asks of its members.
fn policy_text(policy: &Value) -> String {
	let mut asks = Vec::new();

	if policy["require_sso"].as_bool() == Some(true) {
		asks.push("sign in through single sign-on".to_owned());
	}

	if policy["require_second_step"].as_bool() == Some(true) {
		asks.push("use a second step".to_owned());
	}

	if let Some(hours) = policy["session_hours"].as_u64() {
		asks.push(format!("sign in again every {hours} hours"));
	}

	if asks.is_empty() {
		"sign in any way the app offers".to_owned()
	} else {
		asks.join(", ")
	}
}

fn setup_link_text(link: &Value) -> String {
	if !link.is_object() {
		return "none".to_owned();
	}

	let mut words = format!(
		"sets up {}, until {}",
		parts_text(&link["parts"]),
		day(link["expires_at"].as_str().unwrap_or_default())
	);

	if let Some(email) = link["email"].as_str() {
		let _ = write!(words, ", sent to {}", printable(email));
	}

	if let Some(by) = link["claimed_by"].as_str() {
		let _ = write!(words, ", opened by {}", printable(by));
	}

	words
}

/// What a setup link sets up, such as "domains and single sign-on".
fn parts_text(parts: &Value) -> String {
	let named: Vec<&str> = [
		("domains", "domains"),
		("sso", "single sign-on"),
		("directory", "directory sync"),
	]
	.into_iter()
	.filter(|(key, _)| parts[key].as_bool() == Some(true))
	.map(|(_, name)| name)
	.collect();

	match named.as_slice() {
		[] => "nothing".to_owned(),
		[one] => (*one).to_owned(),
		[rest @ .., last] => format!("{} and {last}", rest.join(", ")),
	}
}
