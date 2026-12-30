//! The cloud's blocking HTTP boundary. Secrets never enter diagnostic chains.

use anyhow::Context as _;
use anyhow::Result;
use anyhow::ensure;
use serde::de::DeserializeOwned;

use crate::publish::secrets::Secret;

pub(super) fn origin(value: &str) -> Result<String> {
	let url = url::Url::parse(value).map_err(|_| anyhow::anyhow!("Invalid cloud URL."))?;
	ensure!(
		(url.scheme() == "https" || (url.scheme() == "http" && loopback(&url)))
			&& url.path() == "/"
			&& url.query().is_none()
			&& url.fragment().is_none()
			&& url.username().is_empty()
			&& url.password().is_none(),
		"Cloud URL needs an HTTPS origin, or HTTP on loopback, without a path or credentials."
	);
	Ok(url.origin().ascii_serialization())
}

fn loopback(url: &url::Url) -> bool {
	match url.host() {
		Some(url::Host::Domain("localhost")) => true,
		Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
		Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
		_ => false,
	}
}

pub(super) fn agent(origin: &str) -> ureq::Agent {
	agent_waiting(origin, std::time::Duration::from_secs(30))
}

/// An agent whose every request gives up after `timeout`.
pub(super) fn agent_waiting(origin: &str, timeout: std::time::Duration) -> ureq::Agent {
	let mut config = ureq::Agent::config_builder()
		.timeout_global(Some(timeout))
		.max_redirects(0)
		.http_status_as_error(false);

	if url::Url::parse(origin).is_ok_and(|url| loopback(&url)) {
		config = config.proxy(None);
	}

	config.build().into()
}

/// A rejected cloud operation, with the HTTP status and stable code.
#[derive(Debug)]
pub struct Rejected {
	/// The HTTP status returned by the control plane.
	pub status: u16,
	/// The stable machine-readable error code.
	pub code: String,
	message: String,
	/// The `--org` and `--project` the person typed, added to each
	/// `lk cloud` command the refusal quotes ([`Rejected::scoped`]).
	scope: String,
	/// The `--environment` the person typed, added to each command the
	/// refusal quotes about an environment ([`Rejected::in_environment`]).
	environment: String,
	/// The `--url` the person typed, added to every `lk cloud` command the
	/// refusal quotes ([`Rejected::at_url`]).
	url: String,
	/// Whether an operator's command was refused: it works on the whole
	/// cloud, so the lists of what the person may see aren't where to look
	/// ([`Rejected::by_operator`]).
	operator: bool,
}

impl std::fmt::Display for Rejected {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str(&url_commands(
			&scope_environment_commands(&self.text(), &self.scope, &self.environment),
			&self.url,
		))
	}
}

/// `text` with `scope` (` --org acme --project shop`) added to each
/// `lk cloud` command it quotes that names neither, and `environment`
/// (` --environment staging`) to each one about an environment that
/// doesn't name it, so a command copied from what's printed reaches what
/// the person was looking at. `lk cloud env …` names its environment
/// itself.
pub(super) fn scope_environment_commands(text: &str, scope: &str, environment: &str) -> String {
	const ABOUT_AN_ENVIRONMENT: [&str; 15] = [
		"deploy",
		"rollback",
		"cancel",
		"deployments",
		"logs",
		"status",
		"secret",
		"var",
		"domain",
		"db",
		"notifications",
		"open",
		"publish",
		"publications",
		"users",
	];
	let text = scope_commands(text, scope);

	if environment.is_empty() {
		return text;
	}

	let mut out = String::with_capacity(text.len() + environment.len());

	for (index, part) in text.split('`').enumerate() {
		if index > 0 {
			out.push('`');
		}

		let quoted = index % 2 == 1;
		let about = part
			.strip_prefix("lk cloud ")
			.and_then(|rest| rest.split(' ').next())
			.is_some_and(|command| ABOUT_AN_ENVIRONMENT.contains(&command));

		if quoted && about && !part.contains("--environment") && !part.contains(" -e ") {
			out.push_str(part);
			out.push_str(environment);
		} else {
			out.push_str(part);
		}
	}

	out
}

/// `text` with `url` (` --url https://cloud.example.com`) added to every
/// `lk cloud` command it quotes that doesn't name one, an operator's and
/// one that names its organisation too: a cloud named by `--url` is named
/// again, or the command goes to the hosted cloud.
pub(super) fn url_commands(text: &str, url: &str) -> String {
	if url.is_empty() {
		return text.to_owned();
	}

	let mut out = String::with_capacity(text.len() + url.len());

	for (index, part) in text.split('`').enumerate() {
		if index > 0 {
			out.push('`');
		}

		out.push_str(part);

		if index % 2 == 1 && part.starts_with("lk cloud ") && !part.contains("--url") {
			out.push_str(url);
		}
	}

	out
}

/// `text` with `scope` (` --org acme --project shop`) added to each
/// `lk cloud` command it quotes that names neither.
fn scope_commands(text: &str, scope: &str) -> String {
	if scope.is_empty() {
		return text.to_owned();
	}

	let mut out = String::with_capacity(text.len() + scope.len());

	for (index, part) in text.split('`').enumerate() {
		if index > 0 {
			out.push('`');
		}

		out.push_str(part);
		let quoted = index % 2 == 1;

		// `lk cloud org members acme` names its organisation itself, an
		// operator's command (`lk cloud operator plan grant acme`) works on
		// the whole cloud, never in a project, and signing in, joining the
		// cloud and listing your organisations are about no organisation.
		let words: Vec<&str> = part.split(' ').collect();
		let of_no_organization = matches!(
			(words.get(2), words.get(3)),
			(Some(&("login" | "logout" | "waitlist")), _)
				| (Some(&"invite"), Some(&"redeem"))
				| (Some(&"org"), Some(&"list"))
		);
		let names_its_organization = of_no_organization
			|| part.starts_with("lk cloud operator ")
			|| part.strip_prefix("lk cloud org ").is_some_and(|rest| {
				rest.split(' ')
					.nth(1)
					.is_some_and(|word| !word.is_empty() && !word.starts_with('-'))
			});

		if quoted
			&& part.starts_with("lk cloud ")
			&& !names_its_organization
			&& !part.contains("--org")
			&& !part.contains("--project")
		{
			out.push_str(scope);
		} else if quoted && part.starts_with("lk cloud ") && !part.contains("--url") {
			// A command that names its own organisation or project still
			// needs the cloud the person named.
			out.push_str(scope.find(" --url ").map_or("", |at| &scope[at..]));
		}
	}

	out
}

impl Rejected {
	/// What the refusal says, before the scope is added to its commands.
	fn text(&self) -> String {
		let mut f = String::new();
		let _ = self.write_text(&mut f);
		f
	}

	fn write_text(&self, f: &mut String) -> std::fmt::Result {
		use std::fmt::Write as _;

		if self.code == "plan_not_applied" && !self.message.is_empty() {
			let server = super::printable(&self.message).replace('\n', " ");
			let server = server.trim_end_matches('.');

			return write!(f, "{server}. Check `lk cloud billing status`.");
		}

		// The server says the person's role, in which organisation (its
		// first quoted word) and which roles can; `org members` lists who
		// has them there, whichever organisation the command named. Not for
		// a role on one project, whose admins it doesn't tell apart, nor
		// for a contributor, who can't see who else is in it.
		if self.code == "insufficient_role" && !self.message.is_empty() {
			let server = sentence(&self.message);

			if self.message.contains(" on this project, ")
				|| self.message.starts_with("you're a contributor ")
			{
				return write!(f, "{server} Ask one of them.");
			}

			let members = self
				.message
				.split('`')
				.nth(1)
				.filter(|organization| !organization.is_empty())
				.map_or_else(
					|| "lk cloud org members".to_owned(),
					|organization| {
						format!("lk cloud org members {}", super::printable(organization))
					},
				);

			return write!(f, "{server} Ask one of them: `{members}` lists them.");
		}

		// The server says which rule a slug breaks, as the console does,
		// and here, as there, the nearest slug that keeps the rules follows
		// (made from the slug it quotes first).
		if self.code == "invalid_slug" && !self.message.is_empty() {
			let server = sentence(&self.message);
			let typed = self.message.split('`').nth(1).unwrap_or_default();

			return match leptoskit_cloud::slug::Slug::suggest(typed)
				.ok()
				.filter(|suggestion| suggestion.as_str() != typed)
			{
				Some(suggestion) => write!(f, "{server} Try `{}`.", suggestion.as_str()),
				None => f.write_str(&server),
			};
		}

		// An app's own auth answers in its own words, so the CLI's are
		// kept for those.
		if let Some(message) = users_message(&self.code) {
			return f.write_str(message);
		}

		// The cloud's own sentence, as the console shows it, with where to
		// look next where it names no command; the CLI's own words only
		// where the cloud sent none.
		if !self.message.is_empty() {
			let server = sentence(&self.message);
			return match next_step(&self.code).filter(|_| {
				!(server.contains("`lk cloud")
					|| self.operator && self.code.ends_with("_not_found"))
			}) {
				Some(step) => write!(f, "{server} {step}"),
				None => f.write_str(&server),
			};
		}

		match message(&self.code) {
			Some(message) => f.write_str(message),
			None => f.write_str(&sentence(&self.message)),
		}
	}

	/// This refusal with `scope` (` --org acme --project shop`) added to
	/// each `lk cloud` command it quotes that names neither, the server's
	/// and the CLI's own alike, so the command reaches what the person
	/// typed.
	#[must_use]
	pub fn scoped(mut self, scope: &str) -> Self {
		scope.clone_into(&mut self.scope);
		self
	}

	/// This refusal with `environment` (` --environment staging`) added to
	/// each `lk cloud` command it quotes about an environment that doesn't
	/// name one ([`scope_environment_commands`]).
	#[must_use]
	pub fn in_environment(mut self, environment: &str) -> Self {
		environment.clone_into(&mut self.environment);
		self
	}

	/// This refusal with `url` (` --url https://cloud.example.com`) added
	/// to every `lk cloud` command it quotes ([`url_commands`]).
	#[must_use]
	pub fn at_url(mut self, url: &str) -> Self {
		url.clone_into(&mut self.url);
		self
	}

	/// This refusal of an operator's command, which works on the whole
	/// cloud: no list of what the person may see is offered after its
	/// `*_not_found` refusals (a flag's hint still is).
	#[must_use]
	pub fn by_operator(mut self, operator: bool) -> Self {
		self.operator = operator;
		self
	}
}

impl std::error::Error for Rejected {}

/// The server's words for a refusal, printable and on one line, as a
/// sentence: a capital first and a full stop last.
pub(super) fn sentence(server: &str) -> String {
	let server = super::printable(server).replace('\n', " ");
	let server = server.trim().trim_end_matches('.');
	let mut letters = server.chars();
	let Some(first) = letters.next() else {
		return String::new();
	};
	let mut sentence: String = first.to_uppercase().chain(letters).collect();

	if !sentence.ends_with(['?', '!']) {
		sentence.push('.');
	}

	sentence
}

/// Where to look after the cloud's sentence for a refusal `code`, where
/// that sentence names no command: the list of what can be named.
fn next_step(code: &str) -> Option<&'static str> {
	Some(match code {
		"organization_not_found" => "`lk cloud org list` lists the ones you can.",
		"project_not_found" => "`lk cloud project list` lists the ones you can.",
		"environment_not_found" => "`lk cloud env list` lists its environments.",
		"invitation_not_found" => "`lk cloud org invitations` lists them.",
		"member_not_found" => "`lk cloud org members` lists them.",
		"access_not_found" => "`lk cloud project access` lists who has one.",
		"token_not_found" => "`lk cloud token list` lists them.",
		"variable_not_found" => "`lk cloud var list` lists them.",
		"secret_not_found" => "`lk cloud secret list` lists them.",
		"domain_not_found" => "`lk cloud domain list` lists them.",
		"deployment_not_found" => "`lk cloud deployments` lists them.",
		"backup_not_found" => "`lk cloud db backups` lists them.",
		"publication_not_found" => "`lk cloud publications list` lists them.",
		// Where the cloud's sentence names a setting, the flag that sets it.
		"invalid_lifetime" => "`--expires` takes one of them.",
		"invalid_max_uses" => "`--max-uses` sets it.",
		"invalid_expiry" => "`--expires-in-days` sets it.",
		"reason_required" => "`--reason` gives it.",
		"not_shipped" => "`lk cloud deploy`, in the app's folder, ships it.",
		"confirmation_mismatch" => "`--confirm` takes it.",
		_ => return None,
	})
}

/// The CLI's own words for a refusal `code`, for a cloud that sent none.
fn message(code: &str) -> Option<&'static str> {
	Some(match code {
		"sign_in_required" => "You're not signed in. Run `lk cloud login`.",
		"person_required" => {
			"This needs a person signed in with `lk cloud login`; unset LEPTOSKIT_CLOUD_TOKEN."
		}
		"organization_not_found" => "Organization not found. Check `lk cloud org list`.",
		"project_not_found" => "Project not found. Check `lk cloud project list`.",
		"environment_not_found" => "Environment not found. Check `lk cloud env list`.",
		"not_deployed" => {
			"Nothing has shipped to this environment yet, so there's nothing to wake. Run `lk cloud \
			 deploy` in the app's folder."
		}
		"insufficient_role" => {
			"Your role doesn't allow this. `lk cloud org members` lists each member's role: ask an \
			 owner or an admin to change yours."
		}
		"insufficient_scope" => {
			"This token doesn't allow this. Use a token with the required scope."
		}
		"stale_revision" => {
			"Someone else changed this environment. Retry to read its current revision."
		}
		"confirmation_mismatch" => {
			"That confirmation didn't match. `--confirm` takes what the command names, again."
		}
		"production" => "Production cannot be deleted. Delete the project to remove it.",
		"slug_taken" => "That slug is in use. Choose another slug.",
		"same_organization" => "The project is in that organization already.",
		"name_taken" => "That name is in use. Choose another name.",
		"already_member" => {
			"That person is already a member. `lk cloud org set-role <organisation> <account> \
			 --role <role>` changes their role."
		}
		"last_owner" => "This is the last owner. Make another member an owner first.",
		"token_too_strong" => {
			"Your role cannot grant those scopes. Choose narrower scopes or ask an owner."
		}
		"project_token" => {
			"This token is bound to one project. Use an organization token for this operation."
		}
		"invalid_email" => "That email address isn't valid. Check the address and retry.",
		"invalid_name" => "That name isn't valid. Choose a nonempty name and retry.",
		"invalid_slug" => {
			"That slug isn't valid. A slug is 3 to 40 lower-case letters, digits and hyphens, \
			 starting with a letter."
		}
		"invalid_detected" => {
			"Detected targets or variable names aren't valid. Send names only and retry."
		}
		"invalid_environment" => {
			"That environment isn't valid. Use a staging or preview name and retry."
		}
		"invalid_region" => {
			"That region isn't valid. Check the cloud's available regions and retry."
		}
		"invalid_scale" => {
			"That scale isn't valid. Check minimum, maximum and sleep settings and retry."
		}
		"invalid_lifetime" => "That token lifetime isn't valid. Use --expires 30, 90 or 365.",
		"invalid_scopes" => {
			"A token needs a scope. Pass --scope read, deploy, manage, publish, billing, admin or users."
		}
		"invite_required" => {
			"This cloud is invite-only. Redeem an invite code with `lk cloud invite redeem <code>`."
		}
		"invite_invalid" => "That invite code isn't valid, has expired, or has already been used.",
		"plan_not_applied" => {
			"This invite's plan wasn't applied because your personal organization already has a \
			 grant or active subscription. Check `lk cloud billing status`."
		}
		"invitation_invalid" => {
			"That invitation is no longer valid. Ask an owner or an admin of the organization for a new \
			 invitation."
		}
		"invitation_not_found" => "Invitation not found. Check `lk cloud org invitations`.",
		"member_not_found" => "Member not found. Check `lk cloud org members`.",
		"token_not_found" => "Token not found. Check `lk cloud token list`.",
		"wrong_email" => "Sign in with the invitation's verified email address and retry.",
		"too_many_invitations" => {
			"This organization has too many pending invitations. Revoke an invitation and retry."
		}
		"too_many_projects" => {
			"This organization has reached its project limit. Delete an unused project and retry."
		}
		"too_many_environments" => {
			"This project has reached its environment limit. Delete an unused environment and \
			 retry."
		}
		"variable_not_found" => "Variable not found. Check `lk cloud var list`.",
		"secret_not_found" => "Secret not found. Check `lk cloud secret list`.",
		"name_is_secret" => {
			"A secret has that name. Unset it with `lk cloud secret unset <NAME>` first, or \
			 choose another name."
		}
		"name_is_variable" => {
			"A variable has that name. Unset it with `lk cloud var unset <NAME>` first, or \
			 choose another name."
		}
		"too_many_variables" => "This environment has too many variables. Unset one and retry.",
		"too_many_secrets" => "This environment has too many secrets. Unset one and retry.",
		"value_empty" => "The value is empty. Pipe in the value to store.",
		"value_too_long" => "The value is too long. Store a shorter value.",
		"value_not_text" => "The value isn't text. Encode it as base64 first.",
		"invalid_domain" => {
			"That hostname isn't valid here. Use a domain you own, such as app.example.com."
		}
		"domain_not_found" => "Domain not found. Check `lk cloud domain list`.",
		"domain_not_verified" => {
			"The challenge record isn't there yet. Publish the TXT record from `lk cloud domain \
			 list`, wait for DNS, and retry."
		}
		"domain_taken" => "Another environment holds that hostname. Detach it there first.",
		"dns_unavailable" => "The DNS lookup failed. Retry in a minute.",
		"too_many_domains" => "This environment has too many domains. Remove one and retry.",
		"invalid_period" => "Use a month such as 2026-11.",
		_ => {
			return deployment_message(code)
				.or_else(|| users_message(code))
				.or_else(|| users_route_message(code))
				.or_else(|| billing_message(code));
		}
	})
}

/// The CLI's own words for what stops a deployment, a backup, an upload or
/// a publish, for a cloud that sent none.
fn deployment_message(code: &str) -> Option<&'static str> {
	Some(match code {
		"deployment_in_flight" => {
			"A deployment of this environment is under way. Wait for it to finish, then retry."
		}
		"rollback_unavailable" => {
			"That deployment can't be returned to: it never went live, its image is gone, or the \
			 database has migrations it doesn't know."
		}
		"deployment_not_found" => "Deployment not found. Check `lk cloud deployments`.",
		"no_database" => "This environment has no database.",
		"database_not_ready" => "The database isn't ready until a release that uses it is live.",
		"backup_in_progress" => "A backup or restore is under way. Wait for it, then retry.",
		"too_many_backups" => {
			"This environment keeps the most backups it can. Wait for one to expire."
		}
		"backup_not_found" => "Backup not found. Check `lk cloud db backups`.",
		"backup_unavailable" => "That backup isn't complete, or has expired. Choose another.",
		"restore_unavailable" => {
			"That backup holds migrations the live deployment doesn't know, or the database's \
			 migrations are uncertain."
		}
		"invalid_stores" => {
			"Name each store once: chrome, edge, firefox, app_store, play or solana, each \
			 configured in leptoskit.toml."
		}
		"archive_not_found" => "The cloud doesn't have that archive. Retry to upload it again.",
		"archive_too_large" => {
			"The project is too large to upload. Add what the build doesn't need to \
			 .leptoskitignore."
		}
		"archive_empty" => "The archive is empty. Run this in the project's directory.",
		"storage_full" => {
			"The organization's archive storage is full. Retry once older archives expire."
		}
		"upload_not_found" => "The upload wasn't found. Retry to upload again.",
		"upload_mismatch" => "The uploaded bytes didn't match. Retry to upload again.",
		"publish_in_flight" => {
			"A publish of this environment is queued or running. Follow it with `lk cloud \
			 publications list`."
		}
		"publication_not_found" => "Publish not found. Check `lk cloud publications list`.",
		_ => return None,
	})
}

/// What an app's own auth refuses with, through the cloud's routes for its
/// users: its sentence is the app's, so the CLI says it in the cloud's
/// words.
fn users_message(code: &str) -> Option<&'static str> {
	Some(match code {
		"step_up_required" | "reauthenticate" => {
			"Changing an app's users needs a sign-in from the last five minutes. Run `lk cloud \
			 login --fresh`, then try again."
		}
		_ => return None,
	})
}

/// The CLI's own words for what the cloud's routes for an app's users
/// ([`leptoskit_cloud::users`]) refuse with, for a cloud that sent none.
fn users_route_message(code: &str) -> Option<&'static str> {
	Some(match code {
		"not_shipped" => {
			"Nothing has shipped to this environment yet, so its app has no users: `lk cloud \
			 deploy`, in the app's folder, ships it."
		}
		"platform_unavailable" => {
			"The live release doesn't take the cloud's calls: it needs `[auth]` and the \
			 `auth-platform` feature of `leptoskit`, so ship it again with them."
		}
		"app_unavailable" => "The app didn't answer. Try again in a moment.",
		"reason_required" => {
			"Say why you're signing in as them: in production, their activity and the cloud's \
			 audit log keep the reason. `--reason` gives it."
		}
		"invalid_reason" => "A reason is 200 characters at most.",
		_ => return None,
	})
}

fn billing_message(code: &str) -> Option<&'static str> {
	Some(match code {
		"payments_unavailable" => "Payments are not enabled or could not be reached just now.",
		"plan_not_found" => "Plan not found on this cloud.",
		"plan_not_sold" => "That plan cannot be subscribed to here.",
		"already_subscribed" => "This organization already has an active subscription.",
		"no_solana_subscription" => "This organization does not have a Solana subscription.",
		"solana_subscription_already_bound" => {
			"That on-chain Solana subscription is already attached to another organization."
		}
		"solana_subscription_not_found" => {
			"No on-chain Solana subscription delegation was found for that wallet and plan."
		}
		"solana_subscription_expired" => "That on-chain Solana subscription has expired.",
		"solana_token_not_approved" => {
			"The subscriber's SPL token account does not delegate enough allowance to the \
			 subscription."
		}
		"solana_subscription_invalid" => {
			"The on-chain Solana subscription does not match the expected plan or token mint."
		}
		"solana_authority_stale" => {
			"The wallet's Solana subscription authority was closed or re-initialized."
		}
		"invalid_solana_address" => "That Solana public key isn't valid base58.",
		"invalid_tx_signature" => "That Solana transaction signature isn't valid base58.",
		"already_cancelled" => "This Solana subscription is already scheduled to end.",
		"not_cancelled" => "This Solana subscription is not cancelled.",
		_ => return None,
	})
}

pub(super) struct Reply {
	pub status: u16,
	pub body: String,
}

impl Reply {
	pub fn json<T: DeserializeOwned>(&self) -> Result<T> {
		serde_json::from_str(&self.body).map_err(|_| anyhow::anyhow!("Invalid cloud response."))
	}

	pub fn result<T: DeserializeOwned>(&self, secrets: &[&Secret]) -> Result<T> {
		if (200..300).contains(&self.status) {
			return self.json();
		}

		let mut body = self.body.clone();

		for secret in secrets {
			body = redact(&body, secret);
		}

		let wire = body.split_once('|').map_or(body.as_str(), |(_, text)| text);
		let (code, text) = wire.split_once(':').unwrap_or(("request_rejected", wire));
		let mut message = text.trim().to_owned();

		for secret in secrets {
			message = redact(&message, secret);
		}

		Err(Rejected {
			status: self.status,
			code: code.to_owned(),
			message,
			scope: String::new(),
			environment: String::new(),
			url: String::new(),
			operator: false,
		}
		.into())
	}
}

impl Reply {
	/// What an app's `/auth/operator` routes answered through the cloud:
	/// their JSON, `null` for no content, or their refusal, a JSON
	/// `{ "error", "message" }`, as a [`Rejected`] without `secrets`.
	pub fn answer(&self, secrets: &[&Secret]) -> Result<serde_json::Value> {
		if (200..300).contains(&self.status) {
			if self.body.trim().is_empty() {
				return Ok(serde_json::Value::Null);
			}

			return self.json();
		}

		#[derive(serde::Deserialize)]
		struct Refusal {
			error: String,
			#[serde(default)]
			message: String,
		}

		let (code, message) = serde_json::from_str::<Refusal>(&self.body).map_or_else(
			|_| ("request_rejected".to_owned(), String::new()),
			|refusal| (refusal.error, refusal.message),
		);
		let mut message = message;

		for secret in secrets {
			message = redact(&message, secret);
		}

		Err(Rejected {
			status: self.status,
			code,
			message,
			scope: String::new(),
			environment: String::new(),
			url: String::new(),
			operator: false,
		}
		.into())
	}
}

/// `text` without `secret`, as is and as JSON would escape it.
fn redact(text: &str, secret: &Secret) -> String {
	let value = secret.expose();

	if value.is_empty() {
		return text.to_owned();
	}

	let mut text = text.replace(value, "[redacted]");

	if let Ok(quoted) = serde_json::to_string(value) {
		let escaped = &quoted[1..quoted.len() - 1];

		if escaped != value {
			text = text.replace(escaped, "[redacted]");
		}
	}

	text
}

pub(super) fn read(
	response: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
) -> Result<Reply> {
	let mut response = response.map_err(|_| {
		anyhow::anyhow!("Cloud request failed. Check your connection and cloud URL.")
	})?;
	let status = response.status().as_u16();
	let body = response
		.body_mut()
		.with_config()
		.limit(2 * 1024 * 1024)
		.read_to_string()
		.context("Could not read cloud response.")?;
	Ok(Reply { status, body })
}

/// Puts an archive's bytes where an upload ticket says: `PUT` with exactly
/// its headers, to an `https://` address or `http://` on loopback, never
/// following a redirect. The address is the credential, so no error
/// repeats it.
pub(super) fn put(
	ticket: &leptoskit_cloud::deployments::UploadTicket,
	bytes: &[u8],
	cloud_is_loopback: bool,
) -> Result<()> {
	let url =
		url::Url::parse(&ticket.url).map_err(|_| anyhow::anyhow!("Invalid upload address."))?;
	ensure!(
		ticket.method.eq_ignore_ascii_case("PUT")
			&& (url.scheme() == "https" || (url.scheme() == "http" && loopback(&url)))
			&& url.username().is_empty()
			&& url.password().is_none()
			&& (cloud_is_loopback || !loopback(&url)),
		"The cloud gave an upload address this CLI won't send to."
	);
	let mut config = ureq::Agent::config_builder()
		.timeout_global(Some(std::time::Duration::from_mins(30)))
		.max_redirects(0)
		.http_status_as_error(false);

	if loopback(&url) {
		config = config.proxy(None);
	}

	let agent: ureq::Agent = config.build().into();
	// Send to the address that was checked, as `url` serializes it, never
	// the raw string another parser might read differently.
	let mut request = agent.put(url.as_str());

	for (name, value) in &ticket.headers {
		request = request.header(name.as_str(), value.as_str());
	}

	let status = request
		.send(bytes)
		.map_err(|_| {
			anyhow::anyhow!("Uploading the archive failed. Check your connection and retry.")
		})?
		.status()
		.as_u16();
	ensure!(
		(200..300).contains(&status),
		"The archive's store refused the upload (HTTP {status}). Retry; the cloud will ask for it \
		 again."
	);
	Ok(())
}

#[cfg(test)]
mod scope_tests {
	use super::Rejected;

	#[test]
	fn a_refusal_s_commands_keep_the_scope_typed() {
		let rejected = Rejected {
			status: 409,
			code: "plan_limit_exceeded".to_owned(),
			message:
				"`production` is over: change it with `lk cloud env update production --max 1`, \
			          or see `lk cloud usage --org acme`"
					.to_owned(),
			scope: String::new(),
			environment: String::new(),
			url: String::new(),
			operator: false,
		};
		assert_eq!(
			rejected.scoped(" --org acme --project shop").to_string(),
			"`production` is over: change it with `lk cloud env update production --max 1 --org \
			 acme --project shop`, or see `lk cloud usage --org acme`."
		);
	}

	#[test]
	fn a_refusal_s_commands_name_the_cloud_typed_every_time() {
		let rejected = Rejected {
			status: 409,
			code: "spend_cap_reached".to_owned(),
			message: "see the usage with `lk cloud usage`, and grant `acme` another plan with `lk \
			          cloud operator plan grant acme --plan <plan>`; `lk cloud org members acme` \
			          lists who"
				.to_owned(),
			scope: String::new(),
			environment: String::new(),
			url: String::new(),
			operator: false,
		};
		assert_eq!(
			rejected
				.scoped(" --org acme --url https://cloud.example.com")
				.at_url(" --url https://cloud.example.com")
				.to_string(),
			"See the usage with `lk cloud usage --org acme --url https://cloud.example.com`, and \
			 grant `acme` another plan with `lk cloud operator plan grant acme --plan <plan> --url \
			 https://cloud.example.com`; `lk cloud org members acme --url \
			 https://cloud.example.com` lists who."
		);
	}

	#[test]
	fn a_refusal_s_commands_reach_the_environment_typed_and_name_an_organisation_once() {
		let rejected = Rejected {
			status: 409,
			code: "deployment_in_flight".to_owned(),
			message:
				"deployment #7 of `staging` is building; wait for it (`lk cloud deployments` lists \
				 it), or stop it with `lk cloud cancel 7`; `lk cloud org members acme` lists who"
					.to_owned(),
			scope: String::new(),
			environment: String::new(),
			url: String::new(),
			operator: false,
		};
		assert_eq!(
			rejected
				.scoped(" --org acme")
				.in_environment(" --environment staging")
				.to_string(),
			"Deployment #7 of `staging` is building; wait for it (`lk cloud deployments --org acme \
			 --environment staging` lists it), or stop it with `lk cloud cancel 7 --org acme \
			 --environment staging`; `lk cloud org members acme` lists who."
		);
	}
}
