//! `lk cloud`: accounts and projects (CLI 1), an environment's
//! configuration and history (CLI 2), store publishing and usage (CLI 3),
//! and the first-class shipping workflow (`launch`, `deploy`, `status`,
//! `logs`, `estimate`, and `open`).

pub(crate) mod access;
pub(crate) mod billing;
pub mod client;
mod credentials;
pub(crate) mod deploy;
mod external;
pub mod logo;
mod operator;

mod preview;
pub mod self_host;
pub(crate) mod ship;
mod stores;

pub(crate) mod test_mcp;
#[cfg(test)]
mod tests;
mod transfer;
mod transport;
mod users;

use std::ffi::OsString;
use std::fmt::Write as _;
use std::io::IsTerminal as _;
use std::path::Path;
use std::path::PathBuf;

use anyhow::Context as _;
use anyhow::Result;
use anyhow::ensure;
use clap::Args;
use clap::Subcommand;
use client::Client;
use leptoskit_cloud::access::Permission;
use leptoskit_cloud::access::ProjectRole;
use leptoskit_cloud::access::Requirement;
use leptoskit_cloud::access::Role;
use leptoskit_cloud::access::TokenScope;
use leptoskit_cloud::account;
use leptoskit_cloud::project_access;
use leptoskit_cloud::project_access::ProjectGrant;
use leptoskit_cloud::projects;
use leptoskit_cloud::tokens;
use serde::Serialize;
use serde_json::Value;
use serde_json::json;

use crate::publish::secrets::Secret;

/// The hosted cloud's default origin.
pub const DEFAULT_URL: &str = leptoskit_config::cloud::DEFAULT_CLOUD_URL;

/// Connects to a cloud and manages its accounts and projects.
#[derive(Debug, Args)]
#[command(
	after_help = "External subcommands:\n  Any `leptoskit-cloud-<name>` executable beside `lk` or \
	              on PATH (such as `platform`, `worker`, or `control`) can be invoked as `lk \
	              cloud <name> [ARGS]...`."
)]
pub struct CloudArgs {
	/// Cloud origin; overrides `LEPTOSKIT_CLOUD_URL` and [cloud].url and
	/// defaults to `https://cloud.leptoskit.dev`.
	#[arg(long, global = true)]
	pub url: Option<String>,
	/// Prints the documented JSON result.
	#[arg(long, global = true)]
	pub json: bool,
	/// Organization slug; defaults to [cloud].organization or your personal
	/// one.
	#[arg(long, global = true)]
	pub org: Option<String>,
	/// Project slug; defaults to [cloud].project.
	#[arg(long, global = true)]
	pub project: Option<String>,
	/// Environment name, for the commands about one; defaults to
	/// production.
	#[arg(long, short = 'e', alias = "env", global = true)]
	pub environment: Option<String>,
	#[command(subcommand)]
	pub command: CloudCommand,
}

/// The cloud's commands. Every one takes `--json`.
#[derive(Debug, Subcommand)]
pub enum CloudCommand {
	/// Creates & links a cloud project if needed, previews cost, and ships the
	/// first deployment. Pass `--template <blog|docs|changelog|landing|portfolio>`
	/// to launch an official CMS site directly with zero Rust compile time.
	Launch {
		/// Project display name (defaults to `[app].name` in leptoskit.toml).
		#[arg(long)]
		name: Option<String>,
		/// Region slug (defaults to `[cloud].region` or the cloud default).
		#[arg(long)]
		region: Option<String>,
		/// Launch a pre-built official CMS template (`blog`, `docs`, `changelog`,
		/// `landing`, or `portfolio`) directly onto LeptosKit Cloud.
		#[arg(long, value_parser = self_host::parse_official_template)]
		template: Option<String>,
		/// Custom domain to attach when launching a CMS template (for example
		/// `blog.example.com`).
		#[arg(long)]
		domain: Option<String>,
		/// Skip interactive confirmation after printing the release preview.
		#[arg(long, short = 'y')]
		yes: bool,
		/// Return as soon as the deployment is queued without following logs.
		#[arg(long)]
		detach: bool,
	},
	/// Generates and orchestrates your own self-hosted LeptosKit Cloud instance
	/// (`init` writes `cloud-platform.toml`; `up` plans or runs the rollout).
	SelfHost {
		#[command(subcommand)]
		command: self_host::SelfHostCommand,
	},
	/// Ejects a template-backed CMS site (`blog`, `docs`, `changelog`,
	/// `landing`, `portfolio`) into an editable local Rust + `leptoskit.toml`
	/// workspace while preserving your CMS space binding.
	Eject {
		/// Official template to eject (`blog`, `docs`, `changelog`, `landing`, `portfolio`).
		#[arg(value_parser = self_host::parse_official_template)]
		template: String,
		/// Output directory (defaults to `./<name>`).
		#[arg(long)]
		dir: Option<PathBuf>,
		/// Rust package name (defaults to `<template>_site`).
		#[arg(long)]
		name: Option<String>,
		/// Domain configured under `[cms.sites.<template>]`.
		#[arg(long)]
		domain: Option<String>,
		/// Existing CMS space slug to keep connected.
		#[arg(long)]
		space: Option<String>,
		/// Overwrite an existing `leptoskit.toml` in `--dir`.
		#[arg(long)]
		force: bool,
	},
	/// Packs, uploads, and deploys the current project.
	#[command(about = "Packs, uploads, and deploys the current project to LeptosKit Cloud")]
	Deploy {
		/// Return as soon as the deployment is queued without following logs.
		#[arg(long)]
		detach: bool,
	},
	/// Shows the observed status, hostname, and process readiness of an
	/// environment.
	Status,
	/// Reads recent runtime logs for an environment (pass `--follow` to
	/// stream).
	Logs {
		/// Continuously poll for new runtime log lines.
		#[arg(long, short = 'f')]
		follow: bool,
		/// Filter to a single process (e.g. `app` or a service name).
		#[arg(long)]
		process: Option<String>,
		/// Only include lines from the last N minutes.
		#[arg(long)]
		since_minutes: Option<u32>,
		/// Only include lines containing this substring.
		#[arg(long)]
		contains: Option<String>,
		/// Maximum lines per page.
		#[arg(long)]
		limit: Option<u32>,
	},
	/// Previews the resolved release plan and estimated monthly cost without
	/// deploying.
	Estimate,
	/// Opens the environment's live HTTPS URL in your browser.
	Open {
		/// Print the URL without launching a browser.
		#[arg(long)]
		print: bool,
	},
	/// Signs in through your browser with a short code.
	Login {
		/// Prints the URL and code without opening a browser.
		#[arg(long)]
		no_browser: bool,
		/// Confirms it's you in the browser first, with a passkey, your
		/// authenticator app, or a new sign-in. Changes that need a recent
		/// sign-in, such as changing an app's users, then work for five
		/// minutes.
		#[arg(long)]
		fresh: bool,
	},
	/// Revokes your login and removes the local credentials.
	Logout,
	/// Shows who is signed in and which organizations they can see.
	Whoami,
	/// Redeems an invite code for an invite-only cloud.
	Invite {
		#[command(subcommand)]
		command: InviteCommand,
	},
	/// Waits for a place on an invite-only cloud without an invite code.
	Waitlist {
		#[command(subcommand)]
		command: WaitlistCommand,
	},
	/// Manages organizations and membership.
	Org {
		#[command(subcommand)]
		command: OrgCommand,
	},
	/// Manages projects and their production environment.
	Project {
		#[command(subcommand)]
		command: ProjectCommand,
	},
	/// Manages a project's environments.
	Env {
		#[command(subcommand)]
		command: EnvCommand,
	},
	/// Runs a pull request's version of the app at an address of its own, and
	/// puts the address on the pull request.
	Preview {
		#[command(subcommand)]
		command: preview::PreviewCommand,
	},
	/// Manages an environment's variables.
	Var {
		#[command(subcommand)]
		command: ship::VarCommand,
	},
	/// Manages an environment's secrets.
	Secret {
		#[command(subcommand)]
		command: ship::SecretCommand,
	},
	/// Manages an environment's custom domains.
	Domain {
		#[command(subcommand)]
		command: ship::DomainCommand,
	},
	/// Lists an environment's deployments, newest first.
	Deployments {
		#[arg(long)]
		limit: Option<u32>,
	},
	/// Returns an environment to an earlier deployment that was live,
	/// reusing its image.
	Rollback {
		/// The deployment's number, from `lk cloud deployments`.
		to: u64,
	},
	/// Stops a deployment that is queued or building, before it changes
	/// what the environment runs.
	Cancel {
		/// The deployment's number, from `lk cloud deployments`.
		number: u64,
	},
	/// Manages an environment's database and its backups.
	Db {
		#[command(subcommand)]
		command: ship::DbCommand,
	},
	/// Shows an environment's hosted notifications: whether the cluster's
	/// shared service serves them, which push providers are set up, and
	/// the project's pushes this month. `test` sends one to your own
	/// devices, and `apple-key` keeps the Apple push key your projects
	/// share.
	Notifications {
		#[command(subcommand)]
		command: Option<ship::NotificationsCommand>,
	},
	/// Builds the project on a build worker and uploads it to stores, as
	/// `lk publish` does, with the environment's secrets as credentials.
	Publish {
		/// The stores to publish to.
		#[arg(required = true, value_parser = stores::store)]
		stores: Vec<String>,
		/// Also sends each upload for review or release, which reaches
		/// users.
		#[arg(long)]
		submit: bool,
		/// Answers once the publish is queued instead of following it.
		#[arg(long)]
		detach: bool,
	},
	/// Shows an environment's publishes and what they printed.
	Publications {
		#[command(subcommand)]
		command: stores::PublicationCommand,
	},
	/// Shows what the organization used in a month, and its cost.
	Usage {
		/// The month, such as 2026-11; defaults to this month.
		#[arg(long)]
		period: Option<String>,
	},
	/// Inspects billing status and manages Solana Subscriptions.
	Billing {
		#[command(subcommand)]
		command: billing::BillingCommand,
	},
	/// Manages scoped API tokens for CI.
	Token {
		#[command(subcommand)]
		command: TokenCommand,
	},
	/// Links leptoskit.toml to an existing cloud project.
	Link {
		#[arg(long)]
		force: bool,
	},
	/// Finds and helps an environment's app's users: lists them, shows
	/// one, disables, unlocks or signs them out, and signs in as them.
	Users {
		#[command(subcommand)]
		command: users::UsersCommand,
	},
	/// Configures an environment's Test & Seeding MCP, mints short-lived
	/// environment-bound test tokens, and prints MCP client config snippets.
	Test {
		#[command(subcommand)]
		command: test_mcp::TestCommand,
	},
	/// Operator-only cloud administration (invites and Solana collection).
	Operator {
		#[command(subcommand)]
		command: operator::OperatorCommand,
	},
	/// Cargo-style external subcommand: invokes `leptoskit-cloud-<name>` beside
	/// `lk` or on `PATH`.
	#[command(external_subcommand)]
	External(Vec<OsString>),
}

/// Cloud invite operations. Requires a person signed in.
#[derive(Debug, Subcommand)]
pub enum InviteCommand {
	/// Redeems an invite code (`lki_...`) to admit your account and create
	/// your personal organization.
	Redeem { code: String },
}

/// Waitlist commands. Requires a person signed in.
#[derive(Debug, Subcommand)]
pub enum WaitlistCommand {
	/// Joins the waitlist with your verified email address. An operator lets
	/// people in oldest first, and you get a mail when they let you in.
	Join,
}

/// Organization operations. Membership changes require a person signed in.
#[derive(Debug, Subcommand)]
pub enum OrgCommand {
	/// Lists organizations you can see.
	List,
	/// Creates an organization with you as owner.
	Create {
		name: String,
		#[arg(long)]
		slug: Option<String>,
	},
	/// Renames an organization: a new slug, a new name, or both. Owners
	/// only; the old slug is anyone's at once.
	Rename {
		/// Its slug now.
		organization: String,
		/// The new slug: 3 to 40 lower-case letters, digits and hyphens.
		#[arg(long, required_unless_present = "name")]
		slug: Option<String>,
		/// The new display name.
		#[arg(long)]
		name: Option<String>,
	},
	/// Lists the members of an organization, with their roles: the one
	/// named, or else the selected one (`--org`, or `[cloud].organization`
	/// in `leptoskit.toml`).
	Members { organization: Option<String> },
	/// Emails an invitation to join.
	Invite {
		organization: String,
		email: String,
		/// What they'll be in the organization. A contributor sees only the
		/// projects they're given.
		#[arg(long, value_parser = role)]
		role: Role,
		/// A project they'll have a role of their own on, and which:
		/// `--on web:developer`. Repeat it, or separate them with commas.
		#[arg(long, value_name = "PROJECT:ROLE", value_delimiter = ',', value_parser = grant)]
		on: Vec<ProjectGrant>,
	},
	/// Lists the pending invitations of an organization: the one named, or
	/// else the selected one (`--org`, or `[cloud].organization` in
	/// `leptoskit.toml`).
	Invitations { organization: Option<String> },
	/// Revokes an invitation; requires its ID again as confirmation.
	RevokeInvitation {
		organization: String,
		invitation: uuid::Uuid,
		#[arg(long)]
		confirm: String,
	},
	/// Lists the roles people were given on single projects of an
	/// organization: the one named, or else the selected one.
	Access { organization: Option<String> },
	/// Changes a member's role.
	SetRole {
		organization: String,
		account: uuid::Uuid,
		#[arg(long, value_parser = role)]
		role: Role,
	},
	/// Removes a member; requires their ID again as confirmation.
	RemoveMember {
		organization: String,
		account: uuid::Uuid,
		#[arg(long)]
		confirm: String,
	},
}

/// Project operations.
#[derive(Debug, Subcommand)]
pub enum ProjectCommand {
	/// Applies [cloud.analytics] and [cloud.crashes] from leptoskit.toml.
	Collection {
		/// Confirm starting collection by naming the project slug.
		#[arg(long)]
		confirm: Option<String>,
	},
	/// Lists the selected organization's projects.
	List,
	/// Creates a project with a production environment.
	Create {
		name: String,
		#[arg(long)]
		region: Option<String>,
	},
	/// Shows the selected project and its environments.
	Show,
	/// Lists who can see the selected project and what they are on it, with
	/// anyone invited to it.
	Access,
	/// Gives someone in the organization a role on the selected project, or
	/// changes the one they have. It adds to their role in the organization,
	/// and the stronger of the two counts.
	Grant {
		/// Their email address or account ID.
		person: String,
		/// What they'll be on it: `admin`, `developer`, or `viewer`.
		#[arg(long, value_parser = project_role)]
		role: ProjectRole,
	},
	/// Takes back the role someone was given on the selected project. Their
	/// role in the organization stays.
	Revoke {
		/// Their email address or account ID.
		person: String,
	},
	/// Moves a project to another organization with everything in it. What it
	/// runs keeps running, at the same addresses.
	///
	/// The API tokens bound to it are revoked, and the roles people were given
	/// on it are taken back: the other organization's roles decide from then
	/// on. A leptoskit.toml that links to it is changed to match.
	Transfer {
		/// The project's slug.
		slug: String,
		/// The slug of the organization to move it to, where you may make
		/// projects.
		#[arg(long)]
		to: String,
		/// Another slug for it there, when its own is taken.
		#[arg(long = "slug", value_name = "SLUG")]
		new_slug: Option<String>,
		/// The project's slug, again.
		#[arg(long)]
		confirm: String,
	},
	/// Deletes a project and everything in it.
	Delete {
		slug: String,
		#[arg(long)]
		confirm: String,
	},
}

/// Environment operations.
#[derive(Debug, Subcommand)]
pub enum EnvCommand {
	/// Lists the selected project's environments.
	List,
	/// Creates a staging or preview environment.
	Create {
		name: String,
		#[arg(long, default_value = "staging", value_parser = kind)]
		kind: projects::EnvironmentKind,
	},
	/// Reads the current revision and changes a process's scale: the app's,
	/// or with `--process`, a service's.
	Update {
		name: String,
		/// The process to change: `app` (the default) or a service's name,
		/// as `lk cloud status` lists them.
		#[arg(long)]
		process: Option<String>,
		#[arg(long, value_parser = size)]
		size: Option<leptoskit_cloud::size::Size>,
		#[arg(long)]
		min: Option<u32>,
		#[arg(long)]
		max: Option<u32>,
		#[arg(long, value_parser = sleep)]
		sleep: Option<leptoskit_cloud::size::Sleep>,
	},
	/// Restarts an environment the cloud stopped: one hibernating, or one
	/// stopped over the plan's limits once every process fits.
	Wake {
		/// Environment name; defaults to `--environment` or `production`.
		name: Option<String>,
	},
	/// Deletes an environment other than production.
	Delete {
		name: String,
		#[arg(long)]
		confirm: String,
	},
}

/// Token operations. Values appear only at creation.
#[derive(Debug, Subcommand)]
pub enum TokenCommand {
	/// Lists live token metadata, never values.
	List,
	/// Creates a scoped token and shows its value once.
	Create {
		name: String,
		#[arg(long = "scope", required = true, value_delimiter = ',', value_parser = scope)]
		scopes: Vec<TokenScope>,
		#[arg(long, default_value = "90", value_parser = expiry)]
		expires: u32,
	},
	/// Revokes a token; requires its ID again as confirmation.
	Revoke {
		token: uuid::Uuid,
		#[arg(long)]
		confirm: String,
	},
}

fn role(value: &str) -> Result<Role, String> {
	Role::ALL
		.into_iter()
		.find(|role| role.as_str() == value)
		.ok_or_else(|| "Use owner, admin, developer, billing, viewer or contributor.".into())
}
fn project_role(value: &str) -> Result<ProjectRole, String> {
	ProjectRole::ALL
		.into_iter()
		.find(|role| role.as_str() == value)
		.ok_or_else(|| "Use admin, developer or viewer.".into())
}
fn grant(value: &str) -> Result<ProjectGrant, String> {
	let (project, role) = value
		.split_once(':')
		.filter(|(project, _)| !project.is_empty())
		.ok_or("Name a project and a role on it, such as `web:developer`.")?;
	Ok(ProjectGrant {
		project: project.to_owned(),
		role: project_role(role)?,
	})
}
fn scope(value: &str) -> Result<TokenScope, String> {
	TokenScope::ALL
		.into_iter()
		.find(|scope| scope.name() == value)
		.ok_or_else(|| {
			"Use read, deploy, manage, publish, billing, admin, shared_keys, users, cms_read, \
			 cms_draft or cms_publish."
				.into()
		})
}
fn kind(value: &str) -> Result<projects::EnvironmentKind, String> {
	match value {
		"staging" => Ok(projects::EnvironmentKind::Staging),
		"preview" => Ok(projects::EnvironmentKind::Preview),
		_ => Err("Use staging or preview.".into()),
	}
}
fn size(value: &str) -> Result<leptoskit_cloud::size::Size, String> {
	serde_json::from_value(json!(value)).map_err(|_| "Use xs, s, m, l or xl.".into())
}
fn sleep(value: &str) -> Result<leptoskit_cloud::size::Sleep, String> {
	serde_json::from_value(json!(value)).map_err(|_| "Use never or when-idle.".into())
}
fn expiry(value: &str) -> Result<u32, String> {
	value
		.parse()
		.ok()
		.filter(|value| tokens::LIFETIMES_DAYS.contains(value))
		.ok_or_else(|| "Use 30, 90 or 365 days.".into())
}

fn slug(name: &str) -> String {
	name.to_lowercase()
		.split(|character: char| !character.is_ascii_alphanumeric())
		.filter(|part| !part.is_empty())
		.collect::<Vec<_>>()
		.join("-")
}

struct Context {
	client: Client,
	url: String,
	config: leptoskit_config::cloud::CloudConfig,
	file: Option<PathBuf>,
}

/// The origin `lk cloud` talks to: `flag`, then `environment`, then
/// `configured`, then the hosted default, normalized and validated before any
/// request or credential work.
fn resolve_url(
	flag: Option<&str>,
	environment: Option<&str>,
	configured: Option<&str>,
) -> Result<String> {
	transport::origin(flag.or(environment).or(configured).unwrap_or(DEFAULT_URL))
}

impl Context {
	fn load(args: &CloudArgs) -> Result<Self> {
		Self::at(args.url.as_deref())
	}

	/// The cloud `flag` names, or else the environment, or the project.
	fn at(flag: Option<&str>) -> Result<Self> {
		let file = std::env::current_dir()?
			.ancestors()
			.map(|dir| dir.join("leptoskit.toml"))
			.find(|path| path.is_file());
		let config: leptoskit_config::cloud::CloudConfig = if let Some(file) = &file {
			let document: toml::Value = toml::from_str(&std::fs::read_to_string(file)?)?;
			document
				.get("cloud")
				.cloned()
				.map(toml::Value::try_into)
				.transpose()?
				.unwrap_or_default()
		} else {
			leptoskit_config::cloud::CloudConfig::default()
		};

		let environment_url = std::env::var("LEPTOSKIT_CLOUD_URL").ok();
		let explicit = flag.or(environment_url.as_deref());
		let url = resolve_url(flag, environment_url.as_deref(), config.url.as_deref())?;
		let token = std::env::var("LEPTOSKIT_CLOUD_TOKEN").ok().map(Secret::new);
		check_token_origin(token.is_some(), explicit, &url)?;
		let client = Client::new(&url, &credentials::Store::default_root()?, token)?;
		Ok(Self {
			client,
			url,
			config,
			file,
		})
	}

	fn organization(&self, args: &CloudArgs) -> Result<String> {
		match &args.org {
			Some(organization) => Ok(organization.clone()),
			None => self.linked_organization(),
		}
	}

	/// The organization `leptoskit.toml` names, or else their personal one.
	fn linked_organization(&self) -> Result<String> {
		if let Some(organization) = &self.config.organization {
			return Ok(organization.to_string());
		}

		self.client
			.organizations(account::Organizations {})?
			.into_iter()
			.find(|org| org.personal)
			.map(|org| org.slug)
			.context("Choose an organization with --org.")
	}

	fn project(&self, args: &CloudArgs) -> Result<String> {
		args.project
			.clone()
			.or_else(|| self.config.project.as_ref().map(ToString::to_string))
			.context("Choose a project with --project, or run `lk cloud link`.")
	}
}

/// Resolved LeptosKit Cloud connection for `CodePush` and native auto-updater CLI commands.
pub(crate) struct CloudUpdateTarget {
	pub(crate) client: Client,
	pub(crate) origin: String,
	pub(crate) organization: String,
	pub(crate) project: String,
	pub(crate) environment: String,
}

/// Resolves the Cloud origin, organization, project, and environment from CLI
/// flags, environment variables, and `[cloud]` in `leptoskit.toml`.
pub(crate) fn resolve_update_target(
	url: Option<&str>,
	org: Option<&str>,
	project: Option<&str>,
	environment: Option<&str>,
) -> Result<CloudUpdateTarget> {
	let context = Context::at(url)?;

	let organization = match org {
		Some(value) => value.to_owned(),
		None => context.linked_organization()?,
	};

	let project = project
		.map(str::to_owned)
		.or_else(|| context.config.project.as_ref().map(ToString::to_string))
		.context(
			"Choose a project with --project, or configure [cloud].project in leptoskit.toml.",
		)?;
	let environment = environment.unwrap_or("production").to_owned();
	Ok(CloudUpdateTarget {
		client: context.client,
		origin: context.url,
		organization,
		project,
		environment,
	})
}

/// Uploads raw object bytes to a presigned LeptosKit Cloud update upload ticket.
pub(crate) fn upload_update_ticket(
	ticket: &leptoskit_cloud::deployments::UploadTicket,
	bytes: &[u8],
	client: &Client,
) -> Result<()> {
	transport::put(ticket, bytes, client.is_loopback())
}

/// A token from the environment goes only to the hosted cloud, or to an
/// origin named outside the project: by `--url` or `LEPTOSKIT_CLOUD_URL`.
/// A `[cloud].url` in a cloned repository must not be able to collect a
/// CI token, the secrets set with it, or the source archive.
fn check_token_origin(token: bool, explicit: Option<&str>, url: &str) -> Result<()> {
	let named = explicit
		.map(transport::origin)
		.transpose()?
		.is_some_and(|origin| origin == url);
	ensure!(
		!token || named || url == DEFAULT_URL,
		"leptoskit.toml points [cloud].url at {}, and LEPTOSKIT_CLOUD_TOKEN only goes to an \
		 origin you name. Pass --url or set LEPTOSKIT_CLOUD_URL to send it there.",
		printable(url)
	);
	Ok(())
}

fn value(value: impl Serialize) -> Result<Value> {
	Ok(serde_json::to_value(value)?)
}
/// Refuses unless `confirmation` is `actual` again, in the cloud's words
/// for a confirmation that doesn't match ("To delete the project, confirm
/// with its slug, `notes`"), checked here so nothing is sent first.
fn confirm(actual: &impl ToString, confirmation: &str, doing: &str, what: &str) -> Result<()> {
	let actual = actual.to_string();
	ensure!(
		actual == confirmation,
		"To {doing}, confirm with {what}, `{}`. `--confirm` takes it.",
		printable(&actual)
	);
	Ok(())
}

/// Returns true when the nearest `leptoskit.toml` configures `[cloud]` with a
/// linked `project` slug (meaning `lk deploy` should ship to `LeptosKit`
/// Cloud).
pub(crate) fn has_cloud_project() -> Result<bool> {
	let Some(file) = std::env::current_dir()?
		.ancestors()
		.map(|dir| dir.join("leptoskit.toml"))
		.find(|path| path.is_file())
	else {
		return Ok(false);
	};
	let document: toml::Value = toml::from_str(&std::fs::read_to_string(file)?)?;
	Ok(document
		.get("cloud")
		.and_then(|cloud| cloud.get("project"))
		.and_then(toml::Value::as_str)
		.is_some_and(|slug| !slug.trim().is_empty()))
}

/// Dispatches `lk deploy` to `lk cloud deploy` when `[cloud].project` is set.
pub(crate) fn deploy_from_cli(environment: Option<String>, detach: bool) -> Result<()> {
	let args = CloudArgs {
		url: None,
		json: false,
		org: None,
		project: None,
		environment,
		command: CloudCommand::Deploy { detach },
	};
	run(&args)
}

/// Which relay to share a review through, and a ticket for it, from the cloud
/// this project or the environment names.
pub(crate) fn share_review() -> Result<leptoskit_cloud::reviews::RelayTicket> {
	Context::at(None)?
		.client
		.share_review(leptoskit_cloud::reviews::ShareReview {})
}

/// The cloud a shared review sends people to, and the project it is about.
#[derive(Clone, Debug)]
pub(crate) struct Door {
	/// The cloud's origin.
	cloud: String,
	/// The organisation and the project, by their slugs.
	project: Option<(String, String)>,
}

impl Door {
	/// The door of the cloud at `cloud`, for the project with these slugs.
	pub(crate) const fn new(cloud: String, project: Option<(String, String)>) -> Self {
		Self { cloud, project }
	}

	/// The door of the cloud this project or the environment names.
	pub(crate) fn find() -> Result<Self> {
		let context = Context::at(None)?;

		let project = match &context.config.project {
			Some(project) => Some((context.linked_organization()?, project.to_string())),
			None => None,
		};

		Ok(Self::new(context.url, project))
	}

	/// Where someone signs in to get to the review at the label `review`, and
	/// to one version of it by itself.
	pub(crate) fn address(&self, review: &str, version: Option<&str>) -> Result<String> {
		let mut url = url::Url::parse(&self.cloud)?.join("/review")?;
		let mut query = url.query_pairs_mut();
		query.append_pair("at", review);

		if let Some((organization, project)) = &self.project {
			query
				.append_pair("organization", organization)
				.append_pair("project", project);
		}

		if let Some(version) = version {
			query.append_pair("version", version);
		}

		drop(query);
		Ok(url.into())
	}

	/// Who `entry` is from, when the cloud lets them in at `review`.
	pub(crate) fn admit(
		&self,
		review: &str,
		entry: String,
	) -> Result<leptoskit_cloud::reviews::Reviewer> {
		let (organization, project) = self.project.clone().unzip();
		Context::at(None)?
			.client
			.admit_reviewer(leptoskit_cloud::reviews::AdmitReviewer {
				review: review.to_owned(),
				organization,
				project,
				entry,
			})
	}

	/// The project as `organization/project`. Whoever may deploy it gets in,
	/// beside the person who shares the review.
	pub(crate) fn project(&self) -> Option<String> {
		self.project
			.as_ref()
			.map(|(organization, project)| format!("{organization}/{project}"))
	}
}

/// Runs one cloud command and returns its structured JSON value (used by MCP
/// tools).
pub(crate) fn execute_json(args: &CloudArgs) -> Result<Value> {
	let context = Context::load(args)?;
	execute(args, &context)
}

/// `error` with every `lk cloud` command it quotes reaching what the
/// person typed: their `--org`, `--project`, `--environment` and `--url`
/// carried by a command that doesn't name its own, in a refusal of the
/// cloud's and in the command line's own failures alike, each line of
/// the failure's chain.
fn named_again(error: anyhow::Error, args: &CloudArgs) -> anyhow::Error {
	let scope = scope_flags(args);
	let environment = environment_flag(args);
	let url = url_flag(args);

	let error = match error.downcast::<transport::Rejected>() {
		Ok(rejected) => {
			return anyhow::Error::new(
				rejected
					.scoped(&scope)
					.in_environment(&environment)
					.at_url(&url)
					.by_operator(matches!(args.command, CloudCommand::Operator { .. })),
			);
		}
		Err(error) => error,
	};

	if error.downcast_ref::<crate::ui::Declined>().is_some() {
		return error;
	}

	let said: Vec<String> = error
		.chain()
		.map(|cause| {
			transport::url_commands(
				&transport::scope_environment_commands(&cause.to_string(), &scope, &environment),
				&url,
			)
		})
		.collect();

	if said
		.iter()
		.zip(error.chain())
		.all(|(said, cause)| *said == cause.to_string())
	{
		return error;
	}
	let mut said = said.into_iter().rev();
	let mut named = anyhow::anyhow!(said.next().unwrap_or_default());

	for line in said {
		named = named.context(line);
	}

	named
}

/// Executes one cloud command.
///
/// # Errors
/// Invalid configuration, authentication, permissions, network or server
/// errors.
pub fn run(args: &CloudArgs) -> Result<()> {
	if let CloudCommand::External(argv) = &args.command {
		return external::run_external(args, argv);
	}
	if let CloudCommand::SelfHost { command } = &args.command {
		return self_host::run_self_host(command, args.json);
	}
	if let CloudCommand::Eject {
		template,
		dir,
		name,
		domain,
		space,
		force,
	} = &args.command
	{
		let target_dir = dir.clone().unwrap_or_else(|| {
			PathBuf::from(name.clone().unwrap_or_else(|| format!("{template}_site")))
		});
		let report = self_host::scaffold_cms_template_project(
			template,
			&target_dir,
			name.as_deref(),
			domain.as_deref(),
			space.as_deref(),
			*force,
		)?;
		if args.json {
			anstream::println!("{}", serde_json::to_string_pretty(&report)?);
		} else {
			anstream::println!(
				"Ejected official `{}` template into {} (space: {}, domain: {})",
				report.template,
				report.target_dir,
				report.space,
				report.domain
			);
			anstream::println!(
				"Next: cd {} && lk cms audit --deny-warnings && lk cloud deploy",
				report.target_dir
			);
		}
		return Ok(());
	}

	let context = Context::load(args).map_err(|error| named_again(error, args))?;
	let result = execute(args, &context).map_err(|error| named_again(error, args))?;

	if args.json {
		anstream::println!("{}", serde_json::to_string_pretty(&result)?);

		return ship::notification_test_outcome(args, &result);
	}

	if matches!(args.command, CloudCommand::Logout) {
		crate::ui::success("Local cloud credentials removed.");

		if result["revoked"] == false {
			crate::ui::warning(
				"The cloud could not revoke this session. It may still be live on the server.",
			);
		}

		return Ok(());
	}

	// What ships, wakes or rolls back is offered only to someone who may
	// do it, and a rollback only while the cloud would take it.
	let offers = match &args.command {
		CloudCommand::Status | CloudCommand::Deployments { .. } => deploy::offers(args, &context),
		_ => deploy::Offers::EVERY,
	};

	anstream::println!("{}", format_human_with(args, &result, offers));
	ship::notification_test_outcome(args, &result)
}

#[cfg(test)]
fn format_human(args: &CloudArgs, result: &Value) -> String {
	format_human_with(args, result, deploy::Offers::EVERY)
}

/// `result` in words; `offers` says what `lk cloud status` and
/// `deployments` offer the caller ([`deploy::offers`]).
fn format_human_with(args: &CloudArgs, result: &Value, offers: deploy::Offers) -> String {
	match &args.command {
		CloudCommand::Env {
			command: EnvCommand::Wake { .. },
		} => ship::wake_text(result),
		CloudCommand::Env {
			command: EnvCommand::Update { name, process, .. },
		} => scale_text(name, process.as_deref(), &scope_flags(args), result),
		CloudCommand::Notifications { command: None } => ship::notifications_text(result),
		CloudCommand::Notifications {
			command: Some(ship::NotificationsCommand::Test),
		} => ship::notification_test_text(result),
		CloudCommand::Notifications {
			command: Some(ship::NotificationsCommand::AppleKey { command }),
		} => ship::apple_key_text(command.as_ref(), result),
		CloudCommand::Status => {
			deploy::status_text(result, &scope_flags(args), &environment_flag(args), offers)
		}
		CloudCommand::Deployments { .. } => {
			ship::deployments_text(result, &scope_flags(args), &environment_flag(args), offers)
		}
		CloudCommand::Logs { since_minutes, .. } => deploy::logs_text(result, *since_minutes),
		CloudCommand::Billing {
			command: billing::BillingCommand::Status,
		} => billing::status_text(result),
		CloudCommand::Operator { command } => operator::format_output(command, result),
		CloudCommand::Users { command } => users::text(command, result),
		CloudCommand::Test { command } => test_mcp::text(command, result),
		CloudCommand::Preview { command } => preview::text(command, result),
		CloudCommand::Org {
			command: OrgCommand::Rename { organization, .. },
		} => rename_text(organization, result),
		CloudCommand::Org {
			command: OrgCommand::Invite { .. } | OrgCommand::Invitations { .. },
		} => human(&access::with_projects_on_one_line(result)),
		CloudCommand::Project {
			command: ProjectCommand::Access,
		} => access::people_text(result),
		CloudCommand::Project {
			command: ProjectCommand::Transfer { slug, .. },
		} => transfer::text(slug, result),
		CloudCommand::Cancel { .. } => ship::cancel_text(result),
		CloudCommand::Waitlist {
			command: WaitlistCommand::Join,
		} => waitlist_text(result),
		_ => human(result),
	}
}

/// `a`, `a and b`, `a, b and c`.
pub(super) fn and_list(items: &[String]) -> String {
	match items {
		[] => String::new(),
		[one] => one.clone(),
		[head @ .., last] => format!("{} and {last}", head.join(", ")),
	}
}

/// ` --environment <name>` when it was given, or named as an `env`
/// command's argument (`lk cloud env wake staging`), for the commands
/// printed about an environment ([`transport::scope_environment_commands`]).
fn environment_flag(args: &CloudArgs) -> String {
	let named = match &args.command {
		CloudCommand::Env {
			command:
				EnvCommand::Create { name, .. }
				| EnvCommand::Update { name, .. }
				| EnvCommand::Delete { name, .. }
				| EnvCommand::Wake { name: Some(name) },
		} => Some(name),
		_ => None,
	};

	args.environment
		.as_ref()
		.or(named)
		.map(|environment| format!(" --environment {}", printable(environment)))
		.unwrap_or_default()
}

/// The `--org`, `--project` and `--url` flags the person typed, each with
/// a space before it, so a command the text suggests reaches the same
/// environment.
fn scope_flags(args: &CloudArgs) -> String {
	let mut flags = String::new();

	if let Some(organization) = &args.org {
		let _ = write!(flags, " --org {}", printable(organization));
	}

	if let Some(project) = &args.project {
		let _ = write!(flags, " --project {}", printable(project));
	}

	flags.push_str(&url_flag(args));
	flags
}

/// The `--url` the person typed, with a space before it, so a command the
/// text suggests reaches the same cloud from any folder, as the console's
/// commands do on a cloud that isn't the hosted one.
fn url_flag(args: &CloudArgs) -> String {
	args.url
		.as_deref()
		.map(|url| format!(" --url {}", printable(url)))
		.unwrap_or_default()
}

/// What `lk cloud env update` did, in words: the process's new scale, then
/// what the cloud did with it. It restarts at it now (waking it from
/// hibernation) only when the cloud says it queued that release
/// (`restarts`); otherwise it waits for the first or next deployment,
/// changed nothing, or stays stopped because another of its processes is
/// still over the plan. `scope` is [`scope_flags`].
fn scale_text(name: &str, process: Option<&str>, scope: &str, result: &Value) -> String {
	let name = printable(name);
	let which = process.unwrap_or("app");
	let scale = if which == "app" {
		&result["scale"]["app"]
	} else {
		&result["scale"]["services"][which]
	};

	let size = scale["size"].as_str().unwrap_or("?");
	let min = scale["min"].as_u64().unwrap_or(0);
	let max = scale["max"].as_u64().unwrap_or(1);

	let instances = match (min, max) {
		(_, 1) if min <= 1 => "one instance".to_owned(),

		(min, max) if min == max => format!("{max} instances"),
		(min, max) => format!("{min} to {max} instances"),
	};

	let sleeps = if scale["sleep"].as_str() == Some("when-idle") && min == 0 {
		", sleeping when idle"
	} else {
		""
	};

	let saved = format!(
		"Saved {name}'s scale: `{}` at `{size}`, {instances}{sleeps}.",
		printable(which)
	);
	// The cloud refuses a scale edit while an environment is stopped at its
	// cap, so a saved edit is never stopped for that.
	let changed = result["changed"].as_bool() != Some(false);
	let restarts = result["restarts"].as_bool() == Some(true);
	let shipped = result["shipped"].as_bool();
	// Still stopped over the plan's limits: the processes the cloud says
	// are still over them, each with a scale the plan allows.
	let still_over: Vec<projects::ProcessOver> =
		serde_json::from_value(result["still_over"].clone()).unwrap_or_default();

	let then = match result["suspended"].as_str() {
		Some("plan_limit_exceeded") if still_over.is_empty() => format!(
			"Every process fits the organization's plan now, and {name} is still stopped: `lk cloud \
			 env wake {name}{scope}` starts it."
		),
		Some("plan_limit_exceeded") => {
			let names = still_over
				.iter()
				.map(|over| format!("`{}`", printable(&over.process)))
				.collect::<Vec<_>>();
			let commands = still_over
				.iter()
				.map(|over| {
					let which = if over.process == "app" {
						String::new()
					} else {
						format!(" --process {}", printable(&over.process))
					};

					format!(
						"`lk cloud env update {name}{which} {}{scope}`",
						over.fits.flags()
					)
				})
				.collect::<Vec<_>>();
			let (is, it) = if names.len() == 1 {
				("is", "it")
			} else {
				("are", "them")
			};

			format!(
				"{name} stays stopped: {} {is} still over the organization's plan limits. Change \
				 {it} too: {}.",
				and_list(&names),
				commands.join("; ")
			)
		}
		// The release the edit queued ends the hibernation.
		Some("idle_hibernation") if restarts => {
			format!("{name} was hibernating: it restarts at that scale now, which wakes it.")
		}
		Some("idle_hibernation") if !changed => format!(
			"{name} is hibernating, and that's the scale it already had: `lk cloud env wake \
			 {name}{scope}` starts it."
		),

		_ if restarts => format!("{name} restarts at that scale now."),

		_ if shipped == Some(false) => format!("It takes effect when {name} first ships."),

		_ if shipped == Some(true) && !changed => {
			format!("That's the scale {name} already runs at, so nothing restarts.")
		}

		// Saved, and not applied now: the caller may not deploy, or an
		// operation holds the environment.
		_ if shipped == Some(true) => {
			format!("{name} keeps its current scale until its next deployment.")
		}

		_ => String::new(),
	};

	// A saved scale lasts one deployment, as the console's Scale card says.
	let lasts = if changed {
		let table = if which == "app" {
			format!("[cloud.environments.{name}]")
		} else {
			format!("[cloud.environments.{name}.services.{}]", printable(which))
		};

		format!(
			"The next deployment keeps this scale; after that `leptoskit.toml` sets the scale \
			 again, so set it under `{table}` there to keep it."
		)
	} else {
		String::new()
	};

	[saved, then, lasts]
		.into_iter()
		.filter(|line| !line.is_empty())
		.collect::<Vec<_>>()
		.join("\n")
}

fn execute(args: &CloudArgs, context: &Context) -> Result<Value> {
	let client = &context.client;

	let requirement = match &args.command {
		CloudCommand::Invite { .. } | CloudCommand::Waitlist { .. } => Requirement::Person,
		CloudCommand::Operator { .. } => Requirement::Operator,
		CloudCommand::Token { .. } => Requirement::Organization(Permission::ManageTokens),
		CloudCommand::Usage { .. } => Requirement::Organization(Permission::ViewBilling),
		CloudCommand::Users { command } => Requirement::Project(users::permission(command)),
		CloudCommand::Test { command } => Requirement::Project(test_mcp::permission(command)),

		CloudCommand::Billing { command } => match command {
			billing::BillingCommand::Status => Requirement::Organization(Permission::ViewBilling),
			billing::BillingCommand::Solana { .. } => {
				Requirement::Organization(Permission::ManageCryptoBilling)
			}
		},

		CloudCommand::Org { command } => match command {
			OrgCommand::List => Requirement::SignedIn,
			OrgCommand::Create { .. } => Requirement::Person,
			OrgCommand::Rename { .. } => Requirement::Organization(Permission::ManageOwners),
			OrgCommand::Members { .. } => Requirement::Organization(Permission::ViewMembers),
			_ => Requirement::Organization(Permission::ManageMembers),
		},

		CloudCommand::Project {
			command:
				ProjectCommand::Access | ProjectCommand::Grant { .. } | ProjectCommand::Revoke { .. },
		} => Requirement::Project(Permission::ManageProjectAccess),
		CloudCommand::Project {
			command: ProjectCommand::Collection { .. },
		} => Requirement::Project(Permission::ManageCollection),
		CloudCommand::Project {
			command: ProjectCommand::Transfer { .. },
		} => Requirement::Project(Permission::TransferProject),

		_ => Requirement::SignedIn,
	};

	let person_only = match requirement {
		Requirement::Person | Requirement::Operator => true,
		Requirement::Organization(permission) | Requirement::Project(permission) => {
			permission.requires_person()
		}
		_ => false,
	};

	ensure!(
		!person_only || !client.uses_api_token(),
		"This needs `lk cloud login`. Unset LEPTOSKIT_CLOUD_TOKEN first."
	);

	match &args.command {
		CloudCommand::Launch {
			name,
			region,
			template,
			domain,
			yes,
			detach,
		} => {
			if let Some(tpl) = template {
				return self_host::resolve_template_launch_plan(
					tpl,
					name.as_deref(),
					domain.as_deref(),
				);
			}
			deploy::launch(
				args,
				context,
				name.as_deref(),
				region.as_deref(),
				*yes,
				*detach,
			)
		}
		CloudCommand::Deploy { detach } => deploy::deploy(args, context, *detach),
		CloudCommand::Status => deploy::status(args, context),
		CloudCommand::Logs {
			follow,
			process,
			since_minutes,
			contains,
			limit,
		} => deploy::logs(
			args,
			context,
			*follow,
			process.as_deref(),
			*since_minutes,
			contains.as_deref(),
			*limit,
		),
		CloudCommand::Estimate => deploy::estimate(args, context),
		CloudCommand::Open { print } => deploy::open(args, context, *print),
		CloudCommand::Login { no_browser, fresh } => {
			sign_in(args, client, *fresh, *no_browser)?;
			Ok(json!({ "signed_in": true }))
		}
		CloudCommand::Logout => {
			Ok(json!({ "local_credentials_removed": true, "revoked": client.logout()? }))
		}
		CloudCommand::Whoami => value(client.whoami(account::Whoami {})?),
		CloudCommand::Invite { command } => invite(command, client),
		CloudCommand::Waitlist {
			command: WaitlistCommand::Join,
		} => value(client.join_waitlist(account::JoinWaitlist {})?),
		// With no organization named, the selected one's members.
		CloudCommand::Org {
			command: OrgCommand::Members { organization: None },
		} => value(client.members(account::Members {
			organization: context.organization(args)?,
		})?),
		CloudCommand::Org {
			command: OrgCommand::Invitations { organization: None },
		} => value(client.invitations(account::Invitations {
			organization: context.organization(args)?,
		})?),
		CloudCommand::Org {
			command: OrgCommand::Access { organization: None },
		} => value(
			client.organization_access(project_access::OrganizationAccess {
				organization: context.organization(args)?,
			})?,
		),
		CloudCommand::Org { command } => organization(command, client),
		CloudCommand::Project { command } => project(command, args, context),
		CloudCommand::Env { command } => environment(command, args, context),
		CloudCommand::Preview { command } => preview::run(command, args, context),
		CloudCommand::Token { command } => token(command, args, context),
		CloudCommand::Link { force } => link(args, context, *force),
		CloudCommand::Var { command } => ship::var(command, args, context),
		CloudCommand::Secret { command } => {
			ship::secret(command, args, context, &mut ship::read_stdin)
		}
		CloudCommand::Domain { command } => ship::domain(command, args, context),
		CloudCommand::Deployments { limit } => ship::deployments(args, context, *limit),
		CloudCommand::Rollback { to } => ship::rollback(args, context, *to),
		CloudCommand::Cancel { number } => ship::cancel(args, context, *number),
		CloudCommand::Db { command } => ship::db(command, args, context),
		CloudCommand::Notifications { command } => {
			ship::notifications(command.as_ref(), args, context, &mut ship::read_stdin)
		}
		CloudCommand::Publish {
			stores,
			submit,
			detach,
		} => stores::publish(args, context, stores, *submit, *detach),
		CloudCommand::Publications { command } => stores::publications(command, args, context),
		CloudCommand::Usage { period } => stores::usage(args, context, period.clone()),
		CloudCommand::Billing { command } => billing::run(command, args, context),
		CloudCommand::Operator { command } => operator::run(command, args, context),
		CloudCommand::Users { command } => users::run(command, args, context),
		CloudCommand::Test { command } => test_mcp::run(command, args, context),
		CloudCommand::External(_) | CloudCommand::SelfHost { .. } | CloudCommand::Eject { .. } => {
			anyhow::bail!("Local/external cloud subcommands cannot run through JSON RPC execution.")
		}
	}
}

/// Signs in through the browser with a short code, `fresh` asking it to
/// confirm it's the person first.
fn sign_in(args: &CloudArgs, client: &Client, fresh: bool, no_browser: bool) -> Result<()> {
	client.login(fresh, |verification| {
		if args.json {
			anstream::eprintln!("Open {} and enter {}", verification.url, verification.code);
		} else {
			anstream::println!("Open {} and enter {}", verification.url, verification.code);
		}
		if !no_browser && std::io::stdin().is_terminal() && std::io::stdout().is_terminal() {
			open_browser(&verification.url);
		}

		Ok(())
	})
}

fn open_browser(url: &str) {
	let program = if cfg!(target_os = "macos") {
		"open"
	} else if cfg!(windows) {
		"explorer"
	} else {
		"xdg-open"
	};

	match std::process::Command::new(program).arg(url).status() {
		Ok(status) if status.success() => {}
		_ => crate::ui::warning("Could not open a browser. Open the URL above manually."),
	}
}

fn invite(command: &InviteCommand, client: &Client) -> Result<Value> {
	match command {
		InviteCommand::Redeem { code } => {
			value(client.redeem_cloud_invite(&account::RedeemCloudInvite { code: code.clone() })?)
		}
	}
}

/// A plan by name, as the console and the server's sentences write it:
/// `pro` is "Pro".
pub(super) fn plan_word(slug: &str) -> String {
	let mut letters = slug.chars();
	letters.next().map_or_else(String::new, |first| {
		first.to_uppercase().chain(letters).collect()
	})
}

/// What `lk cloud waitlist join` says: in already, or waiting since when.
fn waitlist_text(result: &Value) -> String {
	if result["admitted"].as_bool().unwrap_or(false) {
		return "You're in already: there is nothing to wait for.".to_owned();
	}

	let since = result["joined_at"].as_str().unwrap_or("?");
	format!(
		"You're on the waitlist: you joined on {}. An email goes to your verified address when \
		 you're let in.",
		deploy::when(since)
	)
}

fn organization(command: &OrgCommand, client: &Client) -> Result<Value> {
	match command {
		OrgCommand::List => value(client.organizations(account::Organizations {})?),
		OrgCommand::Create {
			name,
			slug: requested,
		} => value(client.create_organization(account::CreateOrganization {
			name: name.clone(),
			slug: requested.clone().unwrap_or_else(|| slug(name)),
		})?),
		OrgCommand::Rename {
			organization,
			slug,
			name,
		} => value(client.rename_organization(account::RenameOrganization {
			organization: organization.clone(),
			slug: slug.clone(),
			name: name.clone(),
		})?),
		OrgCommand::Members { organization } => value(
			client.members(account::Members {
				organization: organization
					.clone()
					.context("Name the organization: `lk cloud org members <org>`.")?,
			})?,
		),
		OrgCommand::Invite {
			organization,
			email,
			role,
			on,
		} => value(client.invite_member(account::InviteMember {
			organization: organization.clone(),
			email: email.clone(),
			role: *role,
			projects: on.clone(),
		})?),
		OrgCommand::Invitations { organization } => value(
			client.invitations(account::Invitations {
				organization: organization
					.clone()
					.context("Name the organization: `lk cloud org invitations <org>`.")?,
			})?,
		),
		OrgCommand::RevokeInvitation {
			organization,
			invitation,
			confirm: confirmation,
		} => {
			confirm(invitation, confirmation, "revoke the invitation", "its ID")?;
			client.revoke_invitation(account::RevokeInvitation {
				organization: organization.clone(),
				invitation: *invitation,
			})?;
			Ok(Value::Null)
		}
		OrgCommand::Access { organization } => value(
			client.organization_access(project_access::OrganizationAccess {
				organization: organization
					.clone()
					.context("Name the organization: `lk cloud org access <org>`.")?,
			})?,
		),
		OrgCommand::SetRole {
			organization,
			account,
			role,
		} => {
			client.set_member_role(account::SetMemberRole {
				organization: organization.clone(),
				account: *account,
				role: *role,
			})?;
			Ok(Value::Null)
		}
		OrgCommand::RemoveMember {
			organization,
			account,
			confirm: confirmation,
		} => {
			confirm(account, confirmation, "remove the member", "their ID")?;
			client.remove_member(account::RemoveMember {
				organization: organization.clone(),
				account: *account,
			})?;
			Ok(Value::Null)
		}
	}
}

fn project(command: &ProjectCommand, args: &CloudArgs, context: &Context) -> Result<Value> {
	let organization = context.organization(args)?;
	let client = &context.client;

	match command {
		ProjectCommand::Collection { confirm } => {
			let change = collection_change(&context.config)?;
			let project = context.project(args)?;
			let detail = client.project(projects::Project {
				organization: organization.clone(),
				slug: project.clone(),
			})?;
			value(
				client.set_project_collection(projects::SetProjectCollection {
					organization,
					project,
					project_id: detail.project.id,
					revision: detail.collection.revision,
					change,
					confirm: confirm.clone(),
				})?,
			)
		}
		ProjectCommand::List => value(client.projects(projects::Projects { organization })?),
		ProjectCommand::Create { name, region } => {
			value(client.create_project(projects::CreateProject {
				organization,
				slug: slug(name),
				name: name.clone(),
				region: region.clone(),
				detected: projects::Detected::default(),
			})?)
		}
		ProjectCommand::Show => value(client.project(projects::Project {
			organization,
			slug: context.project(args)?,
		})?),
		ProjectCommand::Access => value(client.project_access(project_access::ProjectAccess {
			organization,
			project: context.project(args)?,
		})?),
		ProjectCommand::Grant { person, role } => {
			value(client.set_project_access(project_access::SetProjectAccess {
				organization,
				project: context.project(args)?,
				person: person.clone(),
				role: *role,
			})?)
		}
		ProjectCommand::Revoke { person } => {
			client.remove_project_access(project_access::RemoveProjectAccess {
				organization,
				project: context.project(args)?,
				person: person.clone(),
			})?;
			Ok(Value::Null)
		}
		ProjectCommand::Transfer {
			slug,
			to,
			new_slug,
			confirm,
		} => transfer::run(
			&transfer::Transfer {
				project: slug,
				to,
				slug: new_slug.as_deref(),
				confirm,
			},
			args,
			context,
		),
		ProjectCommand::Delete {
			slug,
			confirm: confirmation,
		} => {
			confirm(slug, confirmation, "delete the project", "its slug")?;
			client.delete_project(projects::DeleteProject {
				organization,
				project: slug.clone(),
				confirm: confirmation.clone(),
			})?;
			Ok(Value::Null)
		}
	}
}

fn environment(command: &EnvCommand, args: &CloudArgs, context: &Context) -> Result<Value> {
	let organization = context.organization(args)?;
	let project = context.project(args)?;
	let client = &context.client;

	match command {
		EnvCommand::List => value(client.environments(projects::Environments {
			organization,
			project,
		})?),
		EnvCommand::Create { name, kind } => {
			value(client.create_environment(projects::CreateEnvironment {
				organization,
				project,
				name: name.clone(),
				kind: *kind,
			})?)
		}
		EnvCommand::Update {
			name,
			process,
			size,
			min,
			max,
			sleep,
		} => {
			let current = client
				.environments(projects::Environments {
					organization: organization.clone(),
					project: project.clone(),
				})?
				.into_iter()
				.find(|env| &env.name == name)
				.with_context(|| {
					// The cloud's own words for an environment it can't find.
					format!(
						"`{}` has no environment `{}`. `lk cloud env list{}` lists its environments.",
						printable(&project),
						printable(name),
						scope_flags(args)
					)
				})?;
			let before = serde_json::to_value(&current.scale).ok();
			let mut scale = current.scale;
			let target = match process.as_deref() {
				None | Some("app") => &mut scale.app,
				Some(service) => scale.services.get_mut(service).with_context(|| {
					format!(
						"`{}` has no process `{}`: its processes are `app` and its services, which \
						 `lk cloud status{}{}` lists.",
						printable(name),
						printable(service),
						scope_flags(args),
						environment_flag(args)
					)
				})?,
			};
			if let Some(size) = size {
				target.size = *size;
			}
			if let Some(min) = min {
				target.min = *min;
			}
			if let Some(max) = max {
				target.max = *max;
			}
			if let Some(sleep) = sleep {
				target.sleep = *sleep;
			}

			scale.check().map_err(anyhow::Error::msg)?;
			// Whether the edit changes anything: the same scale again starts
			// nothing, so a hibernating environment stays so.
			let changed = before != serde_json::to_value(&scale).ok();
			let mut updated = value(client.update_environment(projects::UpdateEnvironment {
				organization: organization.clone(),
				project: project.clone(),
				environment: name.clone(),
				revision: current.revision,
				scale,
			})?)?;
			// What the change did: whether it runs at it now, or the cloud
			// still has it stopped (another process over its plan's limits),
			// so the text can say so. Best effort: the change is made either
			// way.
			if let Value::Object(fields) = &mut updated {
				fields.insert("changed".to_owned(), Value::Bool(changed));
			}
			if let (Ok(status), Value::Object(fields)) = (
				client.environment_status(projects::EnvironmentStatus {
					organization,
					project,
					environment: name.clone(),
				}),
				&mut updated,
			) {
				fields.insert("shipped".to_owned(), Value::Bool(status.cluster.is_some()));

				if let Some(reason) = status.suspended {
					fields.insert("suspended".to_owned(), Value::from(reason.as_str()));
				}
			}
			Ok(updated)
		}
		EnvCommand::Wake { name } => {
			let environment = name.clone().unwrap_or_else(|| ship::environment(args));
			ship::announce(
				args,
				&organization,
				&project,
				&environment,
				"Waking environment",
			);
			value(
				client.wake_environment(leptoskit_cloud::deployments::WakeEnvironment {
					organization,
					project,
					environment,
				})?,
			)
		}
		EnvCommand::Delete {
			name,
			confirm: confirmation,
		} => {
			confirm(name, confirmation, "delete the environment", "its name")?;
			client.delete_environment(projects::DeleteEnvironment {
				organization,
				project,
				environment: name.clone(),
				confirm: confirmation.clone(),
			})?;
			Ok(Value::Null)
		}
	}
}

fn token(command: &TokenCommand, args: &CloudArgs, context: &Context) -> Result<Value> {
	let organization = context.organization(args)?;
	let client = &context.client;

	match command {
		TokenCommand::List => value(client.tokens(tokens::Tokens { organization })?),
		TokenCommand::Create {
			name,
			scopes,
			expires,
		} => {
			let created = client.create_token(tokens::CreateToken {
				organization,
				name: name.clone(),
				scopes: scopes.clone(),
				project: args
					.project
					.clone()
					.or_else(|| context.config.project.as_ref().map(ToString::to_string)),
				environment: None,
				expires_in_days: Some(*expires),
				expires_in_hours: None,
			})?;
			crate::ui::warning("Save this token now. Its value is shown only once.");
			value(created)
		}
		TokenCommand::Revoke {
			token,
			confirm: confirmation,
		} => {
			confirm(token, confirmation, "revoke the token", "its ID")?;
			client.revoke_token(tokens::RevokeToken {
				organization,
				token: *token,
			})?;
			Ok(Value::Null)
		}
	}
}

fn link(args: &CloudArgs, context: &Context, force: bool) -> Result<Value> {
	let organization = context.organization(args)?;
	let project = context.project(args)?;
	context.client.project(projects::Project {
		organization: organization.clone(),
		slug: project.clone(),
	})?;
	let personal = context
		.client
		.organizations(account::Organizations {})?
		.iter()
		.any(|org| org.slug == organization && org.personal);
	let file = context
		.file
		.as_ref()
		.context("Run `lk cloud link` in the app's folder, the one with leptoskit.toml.")?;
	write_link(file, &organization, &project, &context.url, personal, force)?;
	Ok(json!({ "organization": organization, "project": project, "url": context.url }))
}

fn write_link(
	file: &Path,
	organization: &str,
	project: &str,
	url: &str,
	personal: bool,
	force: bool,
) -> Result<()> {
	let mut document = std::fs::read_to_string(file)?.parse::<toml_edit::DocumentMut>()?;
	let existing_project = document
		.get("cloud")
		.and_then(|cloud| cloud.get("project"))
		.and_then(toml_edit::Item::as_str);
	let existing_org = document
		.get("cloud")
		.and_then(|cloud| cloud.get("organization"))
		.and_then(toml_edit::Item::as_str);
	let existing_url = document
		.get("cloud")
		.and_then(|cloud| cloud.get("url"))
		.and_then(toml_edit::Item::as_str)
		.unwrap_or(DEFAULT_URL);
	ensure!(
		force
			|| existing_project.is_none()
			|| (existing_project == Some(project)
				&& existing_org == (!personal).then_some(organization)
				&& existing_url == url),
		"This project is linked to a different cloud project. Use --force to replace the link."
	);
	set_link_value(&mut document, "project", project);

	if personal {
		document["cloud"]
			.as_table_mut()
			.context("[cloud] must be a table.")?
			.remove("organization");
	} else {
		set_link_value(&mut document, "organization", organization);
	}

	if url == DEFAULT_URL {
		document["cloud"]
			.as_table_mut()
			.context("[cloud] must be a table.")?
			.remove("url");
	} else {
		set_link_value(&mut document, "url", url);
	}

	std::fs::write(file, document.to_string())?;
	Ok(())
}

fn set_link_value(document: &mut toml_edit::DocumentMut, key: &str, value: &str) {
	let decor = document
		.get("cloud")
		.and_then(|table| table.get(key))
		.and_then(toml_edit::Item::as_value)
		.map(|value| value.decor().clone());
	let mut replacement = toml_edit::Value::from(value);

	if let Some(decor) = decor {
		*replacement.decor_mut() = decor;
	}

	document["cloud"][key] = toml_edit::Item::Value(replacement);
}

/// Text from the cloud or the organization's own program, safe for a
/// terminal: control characters other than a line break, and the format
/// characters that reorder or hide text (bidi overrides and isolates,
/// zero-width characters, line and paragraph separators), become spaces.
/// A value can't move the cursor, write the clipboard, retitle the window,
/// or show itself reversed.
pub(super) fn printable(text: &str) -> String {
	text.chars()
		.map(|c| {
			let hidden = (c.is_control() && c != '\n')
				|| matches!(
					c,
					'\u{061C}'
						| '\u{180E}' | '\u{200B}'..='\u{200F}'
						| '\u{2028}'..='\u{202E}'
						| '\u{2060}'..='\u{206F}'
						| '\u{FEFF}' | '\u{FFF9}'..='\u{FFFB}'
				);
			if hidden { ' ' } else { c }
		})
		.collect()
}

/// What `lk cloud org rename` says: what changed and, when the slug did,
/// where the old one is still written down.
fn rename_text(old: &str, result: &Value) -> String {
	let old = printable(old);
	let slug = printable(result["slug"].as_str().unwrap_or_default());
	let name = printable(result["name"].as_str().unwrap_or_default());

	if slug == old {
		return format!("`{old}` is now called {name}.");
	}

	format!(
		"Renamed `{old}` to `{slug}` ({name}).\n\nUpdate `[cloud].organization` to `{slug}` in \
		 any project that names `{old}`, and use `--org {slug}` from now on: nothing answers to \
		 `{old}` any more, and anyone may take it. Environments you've shipped keep their \
		 addresses."
	)
}

fn human(value: &Value) -> String {
	match value {
		Value::Null => "Done.".into(),

		Value::Array(values) if values.is_empty() => "None.".into(),
		Value::Array(values) => values.iter().map(human).collect::<Vec<_>>().join("\n\n"),
		// A field with no value is left out, not printed as "Done.".
		Value::Object(fields) => fields
			.iter()
			.filter(|(_, value)| !value.is_null())
			.map(|(key, value)| format!("{}: {}", printable(key), human(value)))
			.collect::<Vec<_>>()
			.join("\n"),
		Value::String(value) => printable(value),
		other => printable(&other.to_string()),
	}
}

fn collection_change(
	config: &leptoskit_config::cloud::CloudConfig,
) -> Result<projects::CollectionChange> {
	let analytics = config.analytics.unwrap_or_default();
	let change = projects::CollectionChange {
		analytics: analytics.enabled,
		crashes: config.crashes.and_then(|crashes| crashes.enabled),
		retention_days: analytics.retention_days.map(std::num::NonZeroU16::get),
	};

	if change == projects::CollectionChange::default() {
		anyhow::bail!("set [cloud.analytics] or [cloud.crashes] in leptoskit.toml first");
	}

	Ok(change)
}
