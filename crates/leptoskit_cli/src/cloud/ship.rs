//! An environment's configuration and history: variables, secrets, domains,
//! deployments, rollback and the database (CLI 2).

use std::io::IsTerminal as _;
use std::io::Read as _;

use anyhow::Context as _;
use anyhow::Result;
use anyhow::bail;
use anyhow::ensure;
use clap::Subcommand;
use leptoskit_cloud::config;
use leptoskit_cloud::databases;
use leptoskit_cloud::deployments;
use leptoskit_cloud::domains;
use leptoskit_cloud::notifications;
use serde_json::Value;

use super::CloudArgs;
use super::Context;
use super::confirm;
use super::value;

/// Variables: plain values the app reads from its environment.
#[derive(Debug, Subcommand)]
pub enum VarCommand {
	/// Lists the environment's variables, with their values.
	List,
	/// Sets a variable. It applies at the environment's next deployment.
	Set { name: String, value: String },
	/// Removes a variable at the environment's next deployment.
	Unset { name: String },
}

/// Secrets: values the cloud keeps sealed and never shows again.
#[derive(Debug, Subcommand)]
pub enum SecretCommand {
	/// Lists the environment's secrets: names and versions, never values.
	List,
	/// Stores a secret, read from standard input or from a variable of
	/// this shell, never from the command line. It applies at the
	/// environment's next deployment.
	Set {
		name: String,
		/// Reads the value from this environment variable instead of
		/// standard input.
		#[arg(long, value_name = "VARIABLE")]
		from_env: Option<String>,
	},
	/// Removes a secret at the environment's next deployment.
	Unset { name: String },
}

/// Custom domains.
#[derive(Debug, Subcommand)]
pub enum DomainCommand {
	/// Lists the environment's domains and the DNS records each needs.
	List,
	/// Attaches a domain and shows the DNS records to publish.
	Add { hostname: String },
	/// Looks for the domain's challenge record and marks it verified.
	Verify { hostname: String },
	/// Detaches a domain; requires the hostname again as confirmation.
	Remove {
		hostname: String,
		#[arg(long)]
		confirm: String,
	},
}

/// The environment's managed Postgres database.
#[derive(Debug, Subcommand)]
pub enum DbCommand {
	/// Shows the environment's database, if it has one.
	Show,
	/// Lists the database's backups and its latest restore.
	Backups,
	/// Asks for a backup of the database now.
	Backup,
	/// Puts a backup back over the database, replacing everything written
	/// since; requires `<project>/<environment>` as confirmation.
	Restore {
		backup: uuid::Uuid,
		#[arg(long)]
		confirm: String,
	},
}

/// The environment `--environment` names, production without one.
pub(super) fn environment(args: &CloudArgs) -> String {
	args.environment
		.clone()
		.unwrap_or_else(|| leptoskit_cloud::projects::PRODUCTION.to_owned())
}

/// Organization, project and environment, as every command here needs.
struct Target {
	organization: String,
	project: String,
	environment: String,
}

impl Target {
	fn of(args: &CloudArgs, context: &Context) -> Result<Self> {
		Ok(Self {
			organization: context.organization(args)?,
			project: context.project(args)?,
			environment: environment(args),
		})
	}

	/// Says which environment a change is about to reach, on standard
	/// error, so production is never changed unawares.
	fn announce(&self, args: &CloudArgs, what: &str) {
		announce(
			args,
			&self.organization,
			&self.project,
			&self.environment,
			what,
		);
	}
}

/// Says which environment a change is about to reach, on standard error.
pub(super) fn announce(
	args: &CloudArgs,
	organization: &str,
	project: &str,
	environment: &str,
	what: &str,
) {
	if !args.json {
		anstream::eprintln!(
			"{what} in {}/{}/{}.",
			super::printable(organization),
			super::printable(project),
			super::printable(environment)
		);
	}
}

pub(super) fn var(command: &VarCommand, args: &CloudArgs, context: &Context) -> Result<Value> {
	let target = Target::of(args, context)?;

	match command {
		VarCommand::List => {}
		VarCommand::Set { name, .. } => target.announce(args, &format!("Setting {name}")),
		VarCommand::Unset { name } => target.announce(args, &format!("Removing {name}")),
	}

	let Target {
		organization,
		project,
		environment,
	} = target;
	let client = &context.client;

	match command {
		VarCommand::List => value(client.variables(config::Variables {
			organization,
			project,
			environment,
		})?),
		VarCommand::Set { name, value: text } => {
			value(client.set_variable(config::SetVariable {
				organization,
				project,
				environment,
				name: name.clone(),
				value: text.clone(),
			})?)
		}
		VarCommand::Unset { name } => {
			client.unset_variable(config::UnsetVariable {
				organization,
				project,
				environment,
				name: name.clone(),
			})?;
			Ok(Value::Null)
		}
	}
}

pub(super) fn secret(
	command: &SecretCommand,
	args: &CloudArgs,
	context: &Context,
	stdin: &mut dyn FnMut() -> Result<SecretInput>,
) -> Result<Value> {
	let target = Target::of(args, context)?;

	match command {
		SecretCommand::List => {}
		SecretCommand::Set { name, .. } => target.announce(args, &format!("Storing {name}")),
		SecretCommand::Unset { name } => target.announce(args, &format!("Removing {name}")),
	}

	let Target {
		organization,
		project,
		environment,
	} = target;
	let client = &context.client;

	match command {
		SecretCommand::List => value(client.secrets(config::Secrets {
			organization,
			project,
			environment,
		})?),
		SecretCommand::Set { name, from_env } => {
			let text = secret_text(
				from_env.as_deref(),
				&format!("printf %s \"$VALUE\" | lk cloud secret set {name}"),
				stdin,
			)?;
			value(client.set_secret(&config::SetSecret {
				organization,
				project,
				environment,
				name: name.clone(),
				value: config::SecretValue::new(text),
			})?)
		}
		SecretCommand::Unset { name } => {
			client.unset_secret(config::UnsetSecret {
				organization,
				project,
				environment,
				name: name.clone(),
			})?;
			Ok(Value::Null)
		}
	}
}

/// A secret value from this shell's variable `from_env`, or else from
/// standard input: never from the command line. `example` is a command that
/// pipes one in.
fn secret_text(
	from_env: Option<&str>,
	example: &str,
	stdin: &mut dyn FnMut() -> Result<SecretInput>,
) -> Result<String> {
	let text = match from_env {
		// Never keep `VarError` as a cause: a value that isn't UTF-8 would
		// be printed in it.
		Some(variable) => std::env::var_os(variable)
			.with_context(|| format!("${variable} isn't set. Export it, then retry."))?
			.into_string()
			.map_err(|_| {
				anyhow::anyhow!("${variable} isn't UTF-8 text. Encode the value as base64 first.")
			})?,

		None => match stdin()? {
			SecretInput::Text(text) => text,
			SecretInput::Terminal => {
				bail!(
					"Pipe the value in, such as `{example}`, or pass --from-env <VARIABLE>. A \
					 value on the command line would stay in your shell's history."
				)
			}
		},
	};

	ensure!(
		!text.is_empty(),
		"The value is empty. Pipe in the value to store."
	);

	Ok(text)
}

/// What standard input holds for `secret set`.
pub(super) enum SecretInput {
	/// A terminal: nothing was piped in.
	Terminal,
	/// What was piped in, without one trailing line break.
	Text(String),
}

/// Reads a piped secret, at most 64 KiB, dropping one trailing line break
/// so `echo` works as well as `printf`.
pub(super) fn read_stdin() -> Result<SecretInput> {
	let stdin = std::io::stdin();

	if stdin.is_terminal() {
		return Ok(SecretInput::Terminal);
	}

	let mut bytes = Vec::new();
	stdin
		.lock()
		.take(64 * 1024 + 1)
		.read_to_end(&mut bytes)
		.context("Could not read the value from standard input.")?;
	ensure!(
		bytes.len() <= 64 * 1024,
		"The value is over 64 KiB. Store a smaller value."
	);
	let mut text = String::from_utf8(bytes)
		.map_err(|_| anyhow::anyhow!("The value isn't UTF-8 text. Encode it as base64 first."))?;

	if text.ends_with('\n') {
		text.pop();

		if text.ends_with('\r') {
			text.pop();
		}
	}

	Ok(SecretInput::Text(text))
}

pub(super) fn domain(
	command: &DomainCommand,
	args: &CloudArgs,
	context: &Context,
) -> Result<Value> {
	let target = Target::of(args, context)?;

	match command {
		DomainCommand::List | DomainCommand::Verify { .. } => {}
		DomainCommand::Add { hostname } => target.announce(args, &format!("Attaching {hostname}")),
		DomainCommand::Remove { hostname, .. } => {
			target.announce(args, &format!("Detaching {hostname}"));
		}
	}

	let Target {
		organization,
		project,
		environment,
	} = target;
	let client = &context.client;

	match command {
		DomainCommand::List => value(client.domains(domains::Domains {
			organization,
			project,
			environment,
		})?),
		DomainCommand::Add { hostname } => value(client.attach_domain(domains::AttachDomain {
			organization,
			project,
			environment,
			hostname: hostname.clone(),
		})?),
		DomainCommand::Verify { hostname } => {
			value(client.verify_domain(domains::VerifyDomain {
				organization,
				project,
				environment,
				hostname: hostname.clone(),
			})?)
		}
		DomainCommand::Remove {
			hostname,
			confirm: confirmation,
		} => {
			confirm(hostname, confirmation, "remove the domain", "its hostname")?;
			client.detach_domain(domains::DetachDomain {
				organization,
				project,
				environment,
				hostname: hostname.clone(),
			})?;
			Ok(Value::Null)
		}
	}
}

pub(super) fn deployments(
	args: &CloudArgs,
	context: &Context,
	limit: Option<u32>,
) -> Result<Value> {
	value(context.client.deployments(deployments::Deployments {
		organization: context.organization(args)?,
		project: context.project(args)?,
		environment: Some(environment(args)),
		before: None,
		limit,
	})?)
}

/// `lk cloud deployments` in words, a line each, the newest first: its
/// number and state in the console's words (one that was live and was
/// replaced "ran", and can be rolled back to), what it shipped, who sent
/// it, and when. Every command it prints names what was asked about:
/// `scope` and `environment` as given; the rollback only where
/// `may_roll_back`. The `--json` result keeps every field.
pub(super) fn deployments_text(
	result: &Value,
	scope: &str,
	environment: &str,
	offers: super::deploy::Offers,
) -> String {
	use leptoskit_cloud::deployment::DeploymentState;
	use leptoskit_cloud::deployment::Source;
	use leptoskit_cloud::deployments::DeploymentSummary;
	use leptoskit_cloud::deployments::SignedBy;

	let Ok(deployments) = serde_json::from_value::<Vec<DeploymentSummary>>(result.clone()) else {
		return super::human(result);
	};
	let scoped =
		|text: &str| super::transport::scope_environment_commands(text, scope, environment);

	if deployments.is_empty() {
		if !offers.deploy {
			// As `lk cloud status` names who ships it, for someone who may not.
			let who = leptoskit_cloud::access::who_may(leptoskit_cloud::access::Permission::Deploy);
			let mut letters = who.chars();
			let who: String = letters
				.next()
				.map(|first| first.to_uppercase().chain(letters).collect())
				.unwrap_or_default();
			return scoped(&format!(
				"No deployments yet. {who} ship the first: `lk cloud org members` lists them."
			));
		}
		return scoped(
			"No deployments yet. `lk cloud deploy`, in the app's folder, ships the first.",
		);
	}

	let mut lines: Vec<String> = deployments
		.iter()
		.zip(result.as_array().into_iter().flatten())
		.map(|(deployment, raw)| {
			let state = match deployment.state {
				DeploymentState::Queued => "queued".to_owned(),
				DeploymentState::Building => "building".to_owned(),
				DeploymentState::Migrating => "migrating".to_owned(),
				DeploymentState::RollingOut => "rolling out".to_owned(),
				DeploymentState::Live => "live".to_owned(),
				DeploymentState::Superseded => "ran".to_owned(),
				DeploymentState::Failed { stage, .. } => format!("failed {}", stage.words()),
				DeploymentState::Cancelled => "cancelled".to_owned(),
			};

			// What it shipped, where that's more than the app's folder.
			let what = match (&deployment.source, deployment.rollback_of) {
				(Source::Rollback { .. }, Some(of)) => Some(format!("a rollback to #{of}")),
				(Source::Rollback { .. }, None) => Some("a rollback".to_owned()),
				(Source::Git { commit, .. }, _) => {
					let commit = commit.to_string();
					Some(format!(
						"commit {}",
						super::printable(commit.get(..7).unwrap_or(&commit))
					))
				}
				(Source::Template { name }, _) => {
					Some(format!("the `{}` starter", super::printable(name.as_str())))
				}
				(Source::Upload { .. }, _) => None,
			};
			let who = match &deployment.signer.by {
				SignedBy::Person {
					email: Some(email), ..
				} => super::printable(email),
				SignedBy::Person { email: None, .. } => "a person".to_owned(),
				SignedBy::Token { name, .. } => format!("the `{}` token", super::printable(name)),
			};

			let from = deployment
				.signer
				.host
				.as_deref()
				.map(|host| format!(" from {}", super::printable(host)))
				.unwrap_or_default();
			let quiet = if deployment.unknown {
				" (its cluster went quiet: waiting to hear what it runs)"
			} else {
				""
			};

			[
				Some(format!("#{} {state}{quiet}", deployment.number)),
				what,
				Some(format!("sent by {who}{from}")),
				Some(super::deploy::when(
					raw["created_at"].as_str().unwrap_or_default(),
				)),
			]
			.into_iter()
			.flatten()
			.collect::<Vec<_>>()
			.join(" · ")
		})
		.collect();
	let mut ways = Vec::new();
	// One still queued or building can be stopped, by whoever may ship;
	// where there's one, the command names it.
	let stoppable: Vec<_> = deployments
		.iter()
		.filter(|deployment| {
			matches!(
				deployment.state,
				DeploymentState::Queued | DeploymentState::Building
			)
		})
		.collect();

	match stoppable.as_slice() {
		_ if !offers.deploy => {}
		[] => {}
		[one] => ways.push(format!(
			"`lk cloud cancel {}` stops #{}, which is {}.",
			one.number,
			one.number,
			if one.state == DeploymentState::Queued {
				"queued"
			} else {
				"building"
			}
		)),
		_ => {
			ways.push("`lk cloud cancel <number>` stops one that's queued or building.".to_owned());
		}
	}

	if offers.roll_back
		&& deployments
			.iter()
			.any(|deployment| deployment.state == DeploymentState::Superseded)
	{
		ways.push("`lk cloud rollback <number>` goes back to one that ran.".to_owned());
	}

	if !ways.is_empty() {
		lines.push(String::new());
		lines.extend(ways);
	}

	scoped(&lines.join("\n"))
}

/// What `lk cloud cancel` did, in words: the deployment stopped before it
/// changed what the environment runs.
pub(super) fn cancel_text(result: &Value) -> String {
	use leptoskit_cloud::deployments::DeploymentSummary;

	let Ok(deployment) = serde_json::from_value::<DeploymentSummary>(result.clone()) else {
		return super::human(result);
	};
	format!(
		"Deployment #{} of `{}` is cancelled: nothing it built ships.",
		deployment.number,
		super::printable(&deployment.environment)
	)
}

pub(super) fn rollback(args: &CloudArgs, context: &Context, to: u64) -> Result<Value> {
	let target = Target::of(args, context)?;
	target.announce(args, &format!("Rolling back to #{to}"));
	let Target {
		organization,
		project,
		environment,
	} = target;
	value(context.client.rollback(deployments::Rollback {
		organization,
		project,
		environment,
		to,
	})?)
}

pub(super) fn cancel(args: &CloudArgs, context: &Context, number: u64) -> Result<Value> {
	let target = Target::of(args, context)?;
	target.announce(args, &format!("Cancelling #{number}"));
	let Target {
		organization,
		project,
		environment,
	} = target;
	value(
		context
			.client
			.cancel_deployment(deployments::CancelDeployment {
				organization,
				project,
				environment,
				number,
			})?,
	)
}

pub(super) fn db(command: &DbCommand, args: &CloudArgs, context: &Context) -> Result<Value> {
	let target = Target::of(args, context)?;

	match command {
		DbCommand::Show | DbCommand::Backups => {}
		DbCommand::Backup => target.announce(args, "Backing up the database"),
		DbCommand::Restore { backup, .. } => {
			target.announce(args, &format!("Restoring backup {backup}"));
		}
	}

	let Target {
		organization,
		project,
		environment,
	} = target;
	let client = &context.client;

	match command {
		DbCommand::Show => value(client.database(databases::Database {
			organization,
			project,
			environment,
		})?),
		DbCommand::Backups => value(client.database_backups(databases::DatabaseBackups {
			organization,
			project,
			environment,
		})?),
		DbCommand::Backup => value(client.create_backup(databases::CreateBackup {
			organization,
			project,
			environment,
		})?),
		DbCommand::Restore {
			backup,
			confirm: confirmation,
		} => {
			confirm(
				&format!("{project}/{environment}"),
				confirmation,
				"replace the environment's database with the backup",
				"its path",
			)?;
			value(client.restore_backup(databases::RestoreBackup {
				organization,
				project,
				environment,
				backup: *backup,
				confirm: confirmation.clone(),
			})?)
		}
	}
}

#[derive(Debug, Clone, Subcommand)]
pub enum NotificationsCommand {
	/// Sends a test notification to your own devices, and says which step
	/// failed if none got it. It goes to the account in the app that has
	/// your confirmed LeptosKit Cloud address, and to nobody else.
	Test,
	/// The Apple push key every project in the organization may use. An
	/// environment is pushed with it when it sets
	/// `LEPTOSKIT_NOTIFICATIONS_APNS_TOPIC` and no key of its own. Shows
	/// which key it is.
	AppleKey {
		#[command(subcommand)]
		command: Option<AppleKeyCommand>,
	},
}

/// An organization's Apple push key.
#[derive(Debug, Clone, Subcommand)]
pub enum AppleKeyCommand {
	/// Stores the key, read from standard input or from a variable of this
	/// shell, never from the command line. It replaces the one before, and
	/// applies within a minute.
	Set {
		/// The Apple team the key belongs to: ten letters and digits.
		#[arg(long)]
		team_id: String,
		/// What Apple calls the key: ten letters and digits.
		#[arg(long)]
		key_id: String,
		/// Reads the `.p8` file's contents from this environment variable
		/// instead of standard input.
		#[arg(long, value_name = "VARIABLE")]
		from_env: Option<String>,
	},
	/// Removes the key. Environments without one of their own stop pushing
	/// to Apple devices, within a minute.
	Remove,
}

/// `lk cloud notifications apple-key`. It is the organization's, so it needs
/// no project.
fn apple_key(
	command: Option<&AppleKeyCommand>,
	args: &CloudArgs,
	context: &Context,
	stdin: &mut dyn FnMut() -> Result<SecretInput>,
) -> Result<Value> {
	let organization = context.organization(args)?;
	let client = &context.client;

	match command {
		None => value(client.apple_push_key(notifications::ApplePushKey { organization })?),
		Some(AppleKeyCommand::Set {
			team_id,
			key_id,
			from_env,
		}) => {
			let key = secret_text(
				from_env.as_deref(),
				"lk cloud notifications apple-key set … < AuthKey_ABC123DEFG.p8",
				stdin,
			)?;

			value(client.set_apple_push_key(&notifications::SetApplePushKey {
				organization,
				team_id: team_id.clone(),
				key_id: key_id.clone(),
				key: config::SecretValue::new(key),
			})?)
		}
		Some(AppleKeyCommand::Remove) => {
			value(client.remove_apple_push_key(notifications::RemoveApplePushKey { organization })?)
		}
	}
}

/// `lk cloud notifications apple-key` for a person.
pub(super) fn apple_key_text(command: Option<&AppleKeyCommand>, result: &Value) -> String {
	let field = |name: &str| super::printable(result[name].as_str().unwrap_or_default());

	match command {
		None if result.is_null() => {
			"No Apple push key. Pipe the `.p8` file into `lk cloud notifications apple-key set \
			 --team-id <team> --key-id <key>` to store one."
				.to_owned()
		}
		None => format!(
			"Key {} of Apple team {}, set {}",
			field("key_id"),
			field("team_id"),
			field("set_at")
		),
		Some(AppleKeyCommand::Set { .. }) => format!(
			"Stored. Every project in the organization that sets \
			 LEPTOSKIT_NOTIFICATIONS_APNS_TOPIC and no key of its own is pushed with key {} of \
			 Apple team {}, within a minute.",
			field("key_id"),
			field("team_id")
		),
		Some(AppleKeyCommand::Remove) if result == false => {
			"There was no Apple push key to remove.".to_owned()
		}
		Some(AppleKeyCommand::Remove) => "Removed. Environments without a key of their own stop \
		                                  pushing to Apple devices, within a minute."
			.to_owned(),
	}
}

pub(super) fn notifications(
	command: Option<&NotificationsCommand>,
	args: &CloudArgs,
	context: &Context,
	stdin: &mut dyn FnMut() -> Result<SecretInput>,
) -> Result<Value> {
	if let Some(NotificationsCommand::AppleKey { command }) = command {
		return apple_key(command.as_ref(), args, context, stdin);
	}

	let Target {
		organization,
		project,
		environment,
	} = Target::of(args, context)?;

	if let Some(NotificationsCommand::Test) = command {
		return value(
			context
				.client
				.test_notification(notifications::TestNotification {
					organization,
					project,
					environment,
				})?,
		);
	}

	value(context.client.notifications(notifications::Notifications {
		organization,
		project,
		environment,
	})?)
}

/// `lk cloud notifications` for a person: what the state means, and what
/// to do about it, rather than the summary's fields.
pub(super) fn notifications_text(summary: &Value) -> String {
	if summary.is_null() {
		return "This environment has no hosted notifications. Add [services.notifications] with \
		        crate = \"leptoskit_notifications\" to leptoskit.toml and deploy, and the \
		        cloud's shared notifications service serves them."
			.to_owned();
	}

	let text = |field: &str| super::printable(summary[field].as_str().unwrap_or_default());

	let state = match summary["state"]["state"].as_str().unwrap_or_default() {
		"pending" => "pending: no deployment that uses them has been applied yet".to_owned(),
		"unused" => {
			"unused: the live deployment doesn't declare them; their inbox is kept".to_owned()
		}
		"waiting" => "starting: the shared service picks them up within a minute".to_owned(),
		"serving" => "serving".to_owned(),
		"failed" => {
			format!(
				"failed: {}",
				super::printable(summary["state"]["reason"].as_str().unwrap_or_default())
			)
		}
		"removing" => "removing: the environment is being deleted".to_owned(),
		other => super::printable(other),
	};

	let providers = summary["providers"]
		.as_array()
		.map(|providers| {
			providers
				.iter()
				.filter_map(Value::as_str)
				.map(|provider| {
					let name = super::printable(provider);

					if provider == "web_push" && summary["managed_web_push"] == true {
						format!("{name} (with the key LeptosKit Cloud made)")
					} else if provider == "apns" && summary["shared_apple_team"].is_string() {
						format!("{name} (with the organization's Apple push key)")
					} else {
						name
					}
				})
				.collect::<Vec<_>>()
		})
		.unwrap_or_default();
	let providers = if providers.is_empty() {
		"none (set LEPTOSKIT_NOTIFICATIONS_* with `lk cloud secret set <NAME>`)".to_owned()
	} else {
		providers.join(", ")
	};

	let mut lines = vec![
		format!("Notifications: {state}"),
		format!("Push providers: {providers}"),
	];

	for problem in summary["problems"].as_array().into_iter().flatten() {
		let part = |field: &str| super::printable(problem[field].as_str().unwrap_or_default());
		lines.push(format!(
			"  {} is off: {}. The inbox and the other providers work.",
			part("provider"),
			part("reason").trim_end_matches('.')
		));
	}

	lines.extend([
		format!(
			"Pushes this month (whole project): {}",
			summary["project_pushes_this_month"]
				.as_u64()
				.unwrap_or_default()
		),
		format!("Database: {}", text("database")),
	]);

	if let Some(reported) = summary["reported_at"].as_str() {
		lines.push(format!("Last report: {}", super::deploy::when(reported)));
	}

	if summary["pushes_paused"] == true {
		lines.push(
			"Pushes are paused: the organisation's free plan has used this month's push \
			 allowance. They resume next month or on a paid plan, and the inbox keeps working."
				.to_owned(),
		);
	}

	if summary["rotating"] == true {
		lines.push(
			"Its credentials are being replaced because a worker that held them was revoked. \
			 Deploy to finish. The shared service held your push provider keys too: rotate them \
			 with each provider if the audit log says the notifications hub was revoked."
				.to_owned(),
		);
	}

	lines.join("\n")
}

/// The steps of a test notification in the order they happen, as the cloud
/// names each and as a person reads it.
const TEST_STEPS: [(&str, &str); 5] = [
	("service", "LeptosKit Cloud serves this app's notifications"),
	("account", "You have an account in the app"),
	("send", "The notifications service took the test"),
	("device", "You have a device with notifications on"),
	("provider", "A push provider took the push"),
];

/// `lk cloud notifications test` for a person: each step it passed, the one
/// that failed and what to do about it, and each device.
pub(super) fn notification_test_text(result: &Value) -> String {
	let failed = result["failed"]["step"].as_str();
	let mut lines = Vec::new();

	for (step, text) in TEST_STEPS {
		if failed != Some(step) {
			lines.push(format!("ok      {text}"));
			continue;
		}

		lines.push(format!("failed  {text}"));
		lines.push(format!(
			"        {}",
			super::printable(result["failed"]["reason"].as_str().unwrap_or_default())
		));
		break;
	}

	for device in result["devices"].as_array().into_iter().flatten() {
		let platform = match device["platform"].as_str().unwrap_or_default() {
			"apns" => "Apple device".to_owned(),
			"fcm" => "Android device".to_owned(),
			// An app without Firebase enrolls its Android phones as browsers do,
			// and the service keeps nothing that tells them apart.
			"web_push" => "Browser or Android phone".to_owned(),
			other => super::printable(other),
		};
		let outcome = if device["accepted"] == true {
			"sent".to_owned()
		} else {
			format!(
				"not sent: {}",
				super::printable(device["reason"].as_str().unwrap_or_default())
			)
		};
		lines.push(format!("  {platform}: {outcome}"));
	}

	if failed.is_none() {
		lines.push(
			"If nothing shows on the device, look at its own settings: notifications for the app \
			 or the browser, and Do Not Disturb or Focus."
				.to_owned(),
		);
	}

	lines.join("\n")
}

/// An error for a test notification that reached no device, so a script
/// sees it; what failed is printed already.
pub(super) fn notification_test_outcome(args: &CloudArgs, result: &Value) -> Result<()> {
	let tested = matches!(
		args.command,
		super::CloudCommand::Notifications {
			command: Some(NotificationsCommand::Test)
		}
	);
	anyhow::ensure!(
		!tested || result["failed"].is_null(),
		"The test notification reached none of your devices."
	);
	Ok(())
}

/// Human-readable formatting for `lk cloud env wake`.
pub(super) fn wake_text(result: &Value) -> String {
	let environment = super::printable(result["environment"].as_str().unwrap_or("environment"));

	if result["queued"].as_bool() == Some(true) {
		format!("Waking {environment}: it starts again in a moment.")
	} else {
		format!(
			"{environment} isn't hibernating, so there's nothing to wake: a process asleep when \
			 idle wakes at its next request."
		)
	}
}
