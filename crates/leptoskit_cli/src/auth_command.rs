//! `leptoskit auth`: checking sign-in's configuration, rotating its keys,
//! adding third-party providers, and registering the apps that may sign
//! people in with yours.

use std::fmt::Write as _;
use std::path::Path;

use anyhow::Context;
use anyhow::Result;
use anyhow::bail;
use leptoskit_config::LeptoskitConfig;
use leptoskit_config::Platform;

pub mod idp;

/// The `leptoskit auth` subcommands.
#[derive(Debug, clap::Subcommand)]
pub enum AuthCommand {
	/// Checks `[auth]`: that every secret's environment variable is set
	/// (never printing it), the origin and passkey relying party, where
	/// providers send people back, and how old each provider's definition
	/// is. Exits non-zero when something would fail.
	Doctor {
		/// Checks for a release build: `http` origins, including those a
		/// native app may reach, and the development mailbox are errors.
		#[arg(long)]
		release: bool,
	},
	/// Re-encrypts stored secrets under the newest key in the keys variable,
	/// so older keys can be retired.
	RotateKeys {
		/// The database URL; defaults to the variable `db.url_env` names.
		#[arg(long)]
		url: Option<String>,
	},
	/// Manages third-party sign-in providers.
	Provider {
		#[command(subcommand)]
		command: ProviderCommand,
	},
	/// Manages "Sign in with your app" (`leptoskit_idp`): `enable` turns it
	/// on, and `client` registers the apps that may sign people in with
	/// yours.
	Idp {
		#[command(subcommand)]
		command: idp::IdpCommand,
	},
}

/// The `leptoskit auth provider` subcommands.
#[derive(Debug, clap::Subcommand)]
pub enum ProviderCommand {
	/// Adds `[auth.providers.<id>]` to leptoskit.toml, naming the
	/// environment variables its secrets go in, and prints how to set the
	/// provider up.
	Add {
		/// A built-in provider, such as `google`, `github`, `discord`, or
		/// `slack`, or your own ID for an OpenID Connect issuer, such as
		/// `company`.
		id: String,
		/// For an OpenID Connect provider: its issuer, such as
		/// `https://sso.example.com`. For `gitlab`: a self-managed GitLab's
		/// address.
		#[arg(long, conflicts_with = "app")]
		issuer: Option<String>,
		/// Another leptoskit app, by its address, such as
		/// `https://myapp.com`, with nothing to register there.
		#[arg(long)]
		app: Option<String>,
	},
}

/// Runs a `leptoskit auth` subcommand.
pub fn run(command: AuthCommand) -> Result<()> {
	let (config, root) = LeptoskitConfig::load()?;

	match command {
		AuthCommand::Doctor { release } => {
			let findings = doctor(&config, |name| std::env::var(name).ok(), release);
			print!("{}", report(&findings));

			if findings.iter().any(|finding| finding.level == Level::Error) {
				bail!(
					"sign-in isn't ready{}",
					if release { " for release" } else { "" }
				);
			}

			Ok(())
		}
		AuthCommand::RotateKeys { url } => rotate_keys(&config, url),
		AuthCommand::Provider {
			command: ProviderCommand::Add { id, issuer, app },
		} => {
			let output = match app {
				Some(app) => add_app_provider(&root, &config, &id, &app)?,
				None => add_provider(&root, &config, &id, issuer.as_deref())?,
			};
			print!("{output}");
			Ok(())
		}
		AuthCommand::Idp { command } => idp::run(command, &config, root),
	}
}

/// How serious a [`Finding`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Level {
	Ok,
	Warning,
	Error,
}

/// One thing `doctor` found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Finding {
	pub level: Level,
	pub message: String,
}

fn ok(message: impl Into<String>) -> Finding {
	Finding {
		level: Level::Ok,
		message: message.into(),
	}
}

fn warning(message: impl Into<String>) -> Finding {
	Finding {
		level: Level::Warning,
		message: message.into(),
	}
}

fn error(message: impl Into<String>) -> Finding {
	Finding {
		level: Level::Error,
		message: message.into(),
	}
}

/// Checks sign-in's configuration, reading environment variables through
/// `env`. It only ever says whether a variable is set, never its value.
pub(crate) fn doctor(
	config: &LeptoskitConfig,
	env: impl Fn(&str) -> Option<String>,
	release: bool,
) -> Vec<Finding> {
	let Some(auth) = &config.auth else {
		return vec![error(
			"there's no [auth] table in leptoskit.toml; `leptoskit generate auth` adds one",
		)];
	};
	let mut findings = Vec::new();
	let serious = |message: String| {
		if release {
			error(message)
		} else {
			warning(message)
		}
	};

	match env(&auth.keys_env).map(|keys| leptoskit_auth::Keys::parse(&keys)) {
		None => findings.push(error(format!("{} isn't set", auth.keys_env))),
		Some(Err(problem)) => {
			findings.push(error(format!("{} is invalid: {problem}", auth.keys_env)));
		}
		Some(Ok(keys)) => {
			let ids = keys.ids();
			findings.push(ok(format!(
				"{} holds {} key{}; `{}` encrypts new secrets",
				auth.keys_env,
				ids.len(),
				if ids.len() == 1 { "" } else { "s" },
				keys.newest()
			)));

			if ids.len() > 1 {
				findings.push(ok(
					"after rotating, `leptoskit auth rotate-keys` re-encrypts what's stored",
				));
			}
		}
	}

	match &auth.origin {
		None => {
			findings.push(serious(
				"[auth] origin isn't set: passkeys and third-party sign-in need it, and a release \
				 should name its own"
					.into(),
			));
		}
		Some(origin) => {
			let host = url::Url::parse(origin)
				.ok()
				.and_then(|url| url.host_str().map(str::to_owned))
				.unwrap_or_default();
			findings.push(ok(format!(
				"the origin is {origin}; passkeys belong to `{host}`"
			)));

			if origin.starts_with("http://") {
				findings.push(serious(format!(
					"the origin {origin} is plain http, which only local development may use"
				)));
			}
		}
	}

	findings.extend(mail(&auth.mail, &env, release));
	findings.extend(native_origins(config, release));
	findings.extend(providers(config, &env));
	findings.extend(passwords(auth));
	findings.extend(human_check(config, &env));

	if !auth.required_for.is_empty() {
		findings.push(ok(format!(
			"two-step verification is required for {}; the server must read roles with \
			 `AuthBuilder::roles`",
			auth.required_for.join(", ")
		)));
	}

	findings
}

fn mail(
	mail: &leptoskit_config::AuthMailConfig,
	env: &impl Fn(&str) -> Option<String>,
	release: bool,
) -> Vec<Finding> {
	let names = [
		&mail.smtp_url_env,
		&mail.webhook_url_env,
		&mail.webhook_secret_env,
	];
	let mut findings: Vec<Finding> = names
		.into_iter()
		.flatten()
		.map(|name| {
			if env(name).is_some() {
				ok(format!("{name} is set"))
			} else {
				error(format!("{name} isn't set"))
			}
		})
		.collect();

	if mail.smtp_url_env.is_none() && mail.webhook_url_env.is_none() {
		let message = "email goes to the development mailbox; a release build refuses to start \
		               without smtp_url_env or webhook_url_env in [auth.mail]";

		findings.push(if release { error(message) } else { ok(message) });
	}

	findings
}

/// The origins a native app's HTTP plugin may reach. A release that still
/// lists `http` ones sends tokens in the clear to whatever answers.
fn native_origins(config: &LeptoskitConfig, release: bool) -> Vec<Finding> {
	let origins = config
		.native
		.plugin_options
		.get("http")
		.and_then(|options| options.get("origins"))
		.and_then(|origins| origins.as_array())
		.map(|origins| {
			origins
				.iter()
				.filter_map(|origin| origin.as_str())
				.filter(|origin| origin.starts_with("http://"))
				.map(str::to_owned)
				.collect::<Vec<_>>()
		})
		.unwrap_or_default();

	if origins.is_empty() {
		return Vec::new();
	}

	let message = format!(
		"[native.plugin-options.http] origins lists plain http ({}); native apps would send \
		 tokens unencrypted. Keep them for development only",
		origins.join(", ")
	);
	vec![if release {
		error(message)
	} else {
		warning(message)
	}]
}

fn providers(config: &LeptoskitConfig, env: &impl Fn(&str) -> Option<String>) -> Vec<Finding> {
	let Some(auth) = &config.auth else {
		return Vec::new();
	};
	let mut findings = Vec::new();
	let origin = auth.origin.as_deref().unwrap_or("http://localhost:3000");
	let today = chrono::Utc::now().date_naive();
	let app_name = auth
		.app_name
		.clone()
		.unwrap_or_else(|| config.app.name.clone());

	for (id, provider) in &auth.providers {
		let kind = provider.kind(id);
		findings.push(ok(format!(
			"{id} ({kind}) sends people back to {origin}/auth/callback/{id}"
		)));

		for (setting, name) in provider.env_names() {
			if env(name).is_none() {
				findings.push(error(format!("{id}: {name} ({setting}) isn't set")));
			}
		}

		findings.extend(provider_notes(id, provider, &kind, &app_name));

		if kind == "leptoskit" {
			findings.push(app_document(id, provider, auth.origin.as_deref()));
		}
		let verified = leptoskit_auth::PROVIDERS_VERIFIED
			.iter()
			.find(|(provider, _)| *provider == kind)
			.and_then(|(_, date)| chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").ok());

		if let Some(date) = verified
			&& (today - date).num_days() > 365
		{
			findings.push(warning(format!(
				"{id}: the built-in {kind} definition was last checked on {date}; check its setup \
				 page for changes"
			)));
		}
	}

	let third_party = auth
		.providers
		.iter()
		.any(|(id, provider)| provider.kind(id) != "apple");
	let apple = auth
		.providers
		.iter()
		.any(|(id, provider)| provider.kind(id) == "apple");
	let ios = config.app.platforms.contains(&Platform::Ios);

	if ios && third_party && !apple {
		findings.push(warning(
			"the App Store expects an app with third-party sign-in to offer an equivalent \
			 privacy-focused option (App Review guideline 4.8); consider `leptoskit auth provider \
			 add apple`",
		));
	}

	findings
}

/// What `doctor` says about the bot check, when there's one.
fn human_check(config: &LeptoskitConfig, env: &impl Fn(&str) -> Option<String>) -> Vec<Finding> {
	let Some(check) = config
		.auth
		.as_ref()
		.and_then(|auth| auth.human_check.as_ref())
	else {
		return Vec::new();
	};
	let mut findings = vec![ok(
		"emailed codes and password sign-ins ask Cloudflare Turnstile first; the server needs \
		 leptoskit_auth's `turnstile` feature (`auth-turnstile`), and the page's Content Security \
		 Policy must allow https://challenges.cloudflare.com",
	)];

	findings.push(if env(&check.secret_env).is_some() {
		ok(format!("{} is set", check.secret_env))
	} else {
		error(format!("{} isn't set", check.secret_env))
	});

	if check.native_apps {
		findings.push(warning(
			"native_apps = true lets any request that says it's a native app's past the bot \
			 check, including a bot's that says so",
		));
	} else if !config.native.package_id.is_empty() {
		findings.push(warning(
			"the native apps can't run Turnstile, so their emailed codes and passwords are \
			 refused; they sign in with passkeys and providers, unless native_apps = true",
		));
	}

	findings
}

/// What `doctor` says about passwords, when they're on.
fn passwords(auth: &leptoskit_config::AuthConfig) -> Vec<Finding> {
	let passwords = &auth.passwords;

	if !passwords.enabled {
		return Vec::new();
	}

	let mut findings = vec![ok(format!(
		"passwords are on: at least {} characters, Argon2id; the server needs leptoskit_auth's \
		 `password` feature (`auth-passwords`)",
		passwords.min_length
	))];

	if passwords.min_length < 15 && auth.mfa != leptoskit_config::AuthMfa::Required {
		findings.push(warning(format!(
			"passwords of {} characters are only enough when everyone has two-step verification \
			 (mfa = \"required\"); NIST SP 800-63B asks for 15 when a password is the only factor",
			passwords.min_length
		)));
	}

	if passwords.breach_check {
		findings.push(ok("new passwords are checked against Have I Been Pwned, \
		                  which the server must reach at \
		                  api.pwnedpasswords.com; only 5 characters of each \
		                  password's SHA-1 hash are sent"));
	}

	findings
}

/// Providers that never say whether they checked an address, so no
/// `email_trust` makes them vouch for one.
const NO_EMAIL_FLAG: &[&str] = &[
	"facebook", "x", "spotify", "reddit", "amazon", "notion", "tiktok",
];

/// What `doctor` says about which of a provider's addresses count.
fn email_trust(
	id: &str,
	provider: &leptoskit_config::AuthProviderConfig,
	kind: &str,
) -> Vec<Finding> {
	use leptoskit_config::AuthEmailTrust;

	let trust = provider.email_trust.unwrap_or(match kind {
		"google" | "apple" => AuthEmailTrust::Authoritative,
		_ => AuthEmailTrust::Never,
	});

	if NO_EMAIL_FLAG.contains(&kind) {
		let mut findings = vec![ok(format!(
			"{id}: {kind} never vouches for email addresses, so its address waits for the \
			 person to confirm it with a code, and never matches another account"
		))];

		if trust == AuthEmailTrust::Verified {
			findings.push(warning(format!(
				"{id}: email_trust = \"verified\" changes nothing: {kind} never says whether it \
				 checked an address"
			)));
		}

		return findings;
	}

	vec![ok(match trust {
		AuthEmailTrust::Authoritative => {
			format!("{id}: {kind} vouches only for the addresses it hosts and says it checked")
		}
		AuthEmailTrust::Verified if kind == "microsoft" => format!(
			"{id}: addresses count when the token's xms_edov says so, which the app \
			 registration must ask for as an optional claim"
		),
		AuthEmailTrust::Verified => {
			format!("{id}: every address {kind} says it checked joins accounts confirmed")
		}
		AuthEmailTrust::Never => format!(
			"{id}: {kind}'s addresses wait for the person to confirm them with a code; \
			 email_trust = \"verified\" believes its flag"
		),
	})]
}

/// What `doctor` says about one provider beyond its variables and age.
fn provider_notes(
	id: &str,
	provider: &leptoskit_config::AuthProviderConfig,
	kind: &str,
	app_name: &str,
) -> Vec<Finding> {
	let mut findings = Vec::new();

	findings.extend(email_trust(id, provider, kind));

	if kind == "facebook" {
		let pinned = leptoskit_auth::FACEBOOK_GRAPH_VERSION;
		let configured = provider.api_version.as_deref().unwrap_or(pinned);

		if graph_version(configured) < graph_version(pinned) {
			findings.push(warning(format!(
				"{id}: Graph API {configured} is older than {pinned}, which the facebook \
				 definition was checked against; Facebook retires each version about two years \
				 after the next ships"
			)));
		}
	}

	if kind == "reddit" {
		findings.push(ok(format!(
			"{id}: requests to Reddit name the app, \"{app_name}\", in User-Agent, as Reddit \
			 asks; set [auth] app_name to change it"
		)));
	}

	findings
}

/// What `doctor` says about a `leptoskit` provider: where it reads this
/// app's metadata document, and whether it can.
fn app_document(
	id: &str,
	provider: &leptoskit_config::AuthProviderConfig,
	origin: Option<&str>,
) -> Finding {
	let issuer = provider.issuer.as_deref().unwrap_or_default();
	let on_this_machine = |url: &str| {
		url::Url::parse(url).is_ok_and(|url| match url.host() {
			Some(url::Host::Domain(host)) => host == "localhost",
			Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
			Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
			None => false,
		})
	};

	match origin {
		None => error(format!(
			"{id}: names this app by the URL of its metadata document, which needs [auth] origin"
		)),
		Some(origin)
			if !(origin.starts_with("https://")
				|| (on_this_machine(origin) && on_this_machine(issuer))) =>
		{
			error(format!(
				"{id}: {issuer} fetches this app's metadata document only over https; set an \
				 https [auth] origin"
			))
		}
		Some(origin) => ok(format!(
			"{id}: {issuer} reads this app's metadata document at {origin}/auth/client/{id}, \
			 with nothing registered there; it needs client_documents = true in its [auth.idp]"
		)),
	}
}

/// A Graph API version, such as `v26.0`, as numbers to compare.
fn graph_version(version: &str) -> (u32, u32) {
	let (major, minor) = version
		.trim_start_matches('v')
		.split_once('.')
		.unwrap_or_default();
	(major.parse().unwrap_or(0), minor.parse().unwrap_or(0))
}

/// The findings, one per line.
pub(crate) fn report(findings: &[Finding]) -> String {
	let mut out = String::new();

	for finding in findings {
		let mark = match finding.level {
			Level::Ok => "ok",
			Level::Warning => "warning",
			Level::Error => "error",
		};

		let _ = writeln!(out, "{mark:>7}  {}", finding.message);
	}

	out
}

/// Re-encrypts stored secrets under the newest key.
fn rotate_keys(config: &LeptoskitConfig, url: Option<String>) -> Result<()> {
	let auth = config
		.auth
		.as_ref()
		.context("there's no [auth] table in leptoskit.toml")?;
	let db = config
		.db
		.as_ref()
		.context("sign-in keeps its secrets in the database; add a [db] table")?;

	let url = match url {
		Some(url) => url,
		None => std::env::var(&db.url_env)
			.with_context(|| format!("set {} to the database URL, or pass --url", db.url_env))?,
	};

	let keys = leptoskit_auth::Keys::from_env(&auth.keys_env)?;
	let newest = keys.newest().to_owned();
	let runtime = tokio::runtime::Builder::new_multi_thread()
		.enable_all()
		.build()
		.context("could not start the async runtime")?;
	let rotated = runtime.block_on(async {
		let db = leptoskit_db::Db::connect(&url).await?;
		rotate_in(&db, keys).await
	})?;
	print!("{}", rotation_report(&newest, rotated));

	Ok(())
}

/// Re-encrypts what `db` stores under `keys`' newest.
async fn rotate_in(
	db: &leptoskit_db::Db,
	keys: leptoskit_auth::Keys,
) -> Result<leptoskit_auth::Rotated> {
	let auth = leptoskit_auth::Auth::builder(db, keys)
		.mailer(leptoskit_auth::Mailbox::new())
		.build()?;
	Ok(auth.rotate_keys().await?)
}

pub(crate) fn rotation_report(newest: &str, rotated: leptoskit_auth::Rotated) -> String {
	format!(
		"Re-encrypted under `{newest}`: {} authenticator secret(s), {} sign-in(s) in progress, \
		 and {} provider token(s); {} already were.\n\nRecovery codes and emailed codes are \
		 hashes, which can't be re-keyed: keep the older keys listed until people with recovery \
		 codes have made new ones, or accept that their old codes stop working.\n",
		rotated.totp, rotated.ceremonies, rotated.provider_tokens, rotated.current
	)
}

/// What a built-in provider needs: its variables, its kind's extra
/// settings, and how to set it up.
struct Recipe {
	settings: Vec<(&'static str, String)>,
	steps: Vec<String>,
}

fn recipe(id: &str, issuer: Option<&str>, redirects: &str) -> Result<Recipe> {
	let upper = id.to_ascii_uppercase().replace('-', "_");
	let pair = || {
		vec![
			("client_id_env", format!("{upper}_CLIENT_ID")),
			("client_secret_env", format!("{upper}_CLIENT_SECRET")),
		]
	};
	let set = |names: &[(&str, String)]| {
		let names: Vec<&str> = names
			.iter()
			.filter(|(setting, _)| setting.ends_with("_env"))
			.map(|(_, name)| name.as_str())
			.collect();
		format!(
			"Declare these names in monosecret.toml and store their values with Monosecret: {}",
			names.join(", ")
		)
	};

	Ok(match id {
		"google" => {
			let settings = pair();
			Recipe {
				steps: vec![
					"Open https://console.cloud.google.com/apis/credentials and create an \"OAuth \
					 client ID\" of type \"Web application\"."
						.into(),
					format!("Add these Authorized redirect URIs:\n{redirects}"),
					set(&settings),
				],
				settings,
			}
		}
		"github" => {
			let settings = pair();
			Recipe {
				steps: vec![
					"Open https://github.com/settings/developers and create a \"New OAuth App\"."
						.into(),
					format!("Set its Authorization callback URL to one of:\n{redirects}"),
					"Generate a client secret.".into(),
					set(&settings),
				],
				settings,
			}
		}
		"microsoft" => {
			let mut settings = pair();
			settings.push(("tenant", "common".into()));
			Recipe {
				steps: vec![
					"Open https://entra.microsoft.com, go to App registrations, and create a \
					 registration of type \"Web\"."
						.into(),
					format!("Add these redirect URIs:\n{redirects}"),
					"Under Certificates & secrets, create a client secret. `tenant` is `common`; \
					 use `consumers`, `organizations`, or your tenant's ID to narrow it."
						.into(),
					set(&settings),
				],
				settings,
			}
		}
		"apple" => {
			let settings = vec![
				("client_id_env", "APPLE_SERVICES_ID".to_owned()),
				("team_id_env", "APPLE_TEAM_ID".to_owned()),
				("key_id_env", "APPLE_KEY_ID".to_owned()),
				("private_key_env", "APPLE_PRIVATE_KEY".to_owned()),
			];
			Recipe {
				steps: vec![
					"In https://developer.apple.com/account/resources, create a Services ID and \
					 turn on Sign in with Apple for it."
						.into(),
					format!("Add the site's domain and these Return URLs:\n{redirects}"),
					"Create a key with Sign in with Apple, and download its .p8 file once. \
					 APPLE_PRIVATE_KEY holds its contents."
						.into(),
					set(&settings),
				],
				settings,
			}
		}
		"gitlab" => {
			let base = issuer
				.unwrap_or(leptoskit_auth::GITLAB_COM)
				.trim_end_matches('/');
			let mut settings = pair();

			if issuer.is_some() {
				settings.insert(0, ("issuer", base.to_owned()));
			}

			Recipe {
				steps: vec![
					format!(
						"Open {base}/-/user_settings/applications (or a group's Applications \
						 page) and add a confidential application with the scopes `openid`, \
						 `profile`, and `email`."
					),
					format!("Set its Redirect URIs to:\n{redirects}"),
					set(&settings),
				],
				settings,
			}
		}
		_ => {
			if let Some((register, redirect, note)) = setup(id) {
				let mut settings = pair();

				if id == "facebook" {
					settings.push((
						"api_version",
						leptoskit_auth::FACEBOOK_GRAPH_VERSION.to_owned(),
					));
				}

				let mut steps = vec![register.to_owned(), format!("{redirect}\n{redirects}")];
				steps.extend(note.map(str::to_owned));
				steps.push(set(&settings));
				return Ok(Recipe { settings, steps });
			}

			let Some(issuer) = issuer else {
				bail!(
					"`{id}` isn't a built-in provider; pass --issuer with its OpenID Connect \
					 issuer, such as https://sso.example.com"
				);
			};
			let mut settings = vec![("issuer", issuer.trim_end_matches('/').to_owned())];
			settings.extend(pair());
			Recipe {
				steps: vec![
					format!("Register a web application with {issuer}."),
					format!("Allow these redirect URIs:\n{redirects}"),
					set(&settings),
				],
				settings,
			}
		}
	})
}

/// Where to register an app with a built-in provider, how it names the
/// redirect URIs, and anything else its setup needs.
fn setup(kind: &str) -> Option<(&'static str, &'static str, Option<&'static str>)> {
	Some(match kind {
		"facebook" => (
			"Open https://developers.facebook.com/apps and create an app with the \
				 \"Authenticate and request data from users with Facebook Login\" use case.",
			"Under Facebook Login's settings, add these Valid OAuth Redirect URIs:",
			Some(
				"`api_version` pins the Graph API version the app was set up with; Facebook \
					 retires each version about two years after the next ships.",
			),
		),
		"x" => (
			"Open https://developer.x.com/en/portal/dashboard, and in the app's User \
				 authentication settings choose OAuth 2.0 with the type \"Web App, Automated App \
				 or Bot\".",
			"Add these Callback URIs:",
			Some(
				"Use the OAuth 2.0 Client ID and Client Secret, not the API key. X never \
					 shares a verified email address, so accounts made with it start without one.",
			),
		),
		"discord" => (
			"Open https://discord.com/developers/applications, create an application, and \
				 open its OAuth2 page.",
			"Add these Redirects:",
			None,
		),
		"linkedin" => (
			"Open https://www.linkedin.com/developers/apps, create an app, and add the \"Sign \
				 In with LinkedIn using OpenID Connect\" product.",
			"On its Auth tab, add these Authorized redirect URLs:",
			None,
		),
		"slack" => (
			"Open https://api.slack.com/apps, create an app, and under OAuth & Permissions \
				 add the user scopes `openid`, `email`, and `profile`.",
			"Add these Redirect URLs:",
			Some(
				"A Slack user belongs to one workspace: the same person in two workspaces \
					 signs in as two connected accounts.",
			),
		),
		"twitch" => (
			"Open https://dev.twitch.tv/console/apps and register an application with the \
				 category \"Website Integration\" and the client type \"Confidential\".",
			"Add these OAuth Redirect URLs:",
			None,
		),
		"spotify" => (
			"Open https://developer.spotify.com/dashboard, create an app, and tick Web API.",
			"Add these Redirect URIs:",
			Some(
				"Spotify doesn't check email addresses, so accounts made with it start \
					 without one.",
			),
		),
		"reddit" => (
			"Open https://www.reddit.com/prefs/apps and create an app of type \"web app\".",
			"Set its redirect uri to one of these (Reddit takes one per app, so make a second \
				 app for development):",
			Some(
				"Reddit shares no email address, and asks each app to name itself: requests \
					 carry `User-Agent: web:<your app's name>:leptoskit-auth/…`.",
			),
		),
		"amazon" => (
			"Open https://developer.amazon.com/loginwithamazon/console/site/lwa/overview.html, \
			 create a security profile, and open its Web Settings.",
			"Add these Allowed Return URLs:",
			Some(
				"Amazon doesn't say whether it checked an address, so accounts made with it start \
				 without one.",
			),
		),
		"dropbox" => (
			"Open https://www.dropbox.com/developers/apps, create an app with scoped access, \
				 and on its Permissions tab turn on `openid`, `email`, and `profile`.",
			"On its Settings tab, add these Redirect URIs:",
			None,
		),
		"bitbucket" => (
			"Open your Bitbucket workspace's settings, then OAuth consumers, and add a \
				 consumer with the Account: Email and Account: Read permissions.",
			"Set its Callback URL to one of these (Bitbucket takes one per consumer, so add a \
				 second consumer for development):",
			None,
		),
		"notion" => (
			"Open https://www.notion.so/profile/integrations, create a public integration, \
				 and fill in its OAuth domain and URIs.",
			"Add these Redirect URIs:",
			Some(
				"Notion's grants are per workspace; the person who connects one is the one \
					 who signs in. Notion doesn't vouch for addresses, so accounts made with it \
					 start without one.",
			),
		),
		"zoom" => (
			"Open https://marketplace.zoom.us/develop/create, create a General App with \
				 user-managed OAuth, and add the scope `user:read:user`.",
			"Add these OAuth Redirect URLs, and the same addresses to the OAuth Allow List:",
			None,
		),
		"tiktok" => (
			"Open https://developers.tiktok.com/apps, create an app, and add Login Kit for \
				 the web with the `user.info.basic` scope.",
			"Add these Redirect URIs (TikTok accepts only https, so test with a tunnel or \
				 your deployed site):",
			Some(
				"TIKTOK_CLIENT_ID holds the app's client key. TikTok shares no email address, \
					 so accounts made with it start without one.",
			),
		),
		"yahoo" => (
			"Open https://developer.yahoo.com/apps/create, create an app with OpenID Connect \
				 permissions for Email and Profile.",
			"Set its Redirect URI(s) to:",
			None,
		),
		_ => return None,
	})
}

/// Adds `[auth.providers.<id>]` to the project's leptoskit.toml, keeping
/// its formatting, and returns what to tell the developer.
pub(crate) fn add_provider(
	root: &Path,
	config: &LeptoskitConfig,
	id: &str,
	issuer: Option<&str>,
) -> Result<String> {
	add_with(root, config, id, |redirects, _| {
		recipe(id, issuer, redirects)
	})
}

/// Adds another leptoskit app at `app` as `[auth.providers.<id>]`, which
/// needs nothing registered there, and returns what to tell the developer.
pub(crate) fn add_app_provider(
	root: &Path,
	config: &LeptoskitConfig,
	id: &str,
	app: &str,
) -> Result<String> {
	add_with(root, config, id, |_, origin| app_recipe(id, app, origin))
}

/// What another leptoskit app needs: its address, and `client_documents`
/// on there.
fn app_recipe(id: &str, app: &str, origin: Option<&str>) -> Result<Recipe> {
	let app = app.trim_end_matches('/');
	let local = ["http://localhost", "http://127.0.0.1"]
		.iter()
		.any(|prefix| app.starts_with(prefix));

	if !app.starts_with("https://") && !local {
		bail!("--app is the other app's address, such as https://myapp.com");
	}

	let mut documents = format!(
		"      http://localhost:3000/auth/client/{id}   (development, with {app} on this \
		 machine too)"
	);

	if let Some(origin) = origin {
		let _ = write!(
			documents,
			"\n      {origin}/auth/client/{id}   (from [auth] origin)"
		);
	}

	Ok(Recipe {
		settings: vec![("kind", "leptoskit".to_owned()), ("issuer", app.to_owned())],
		steps: vec![
			format!(
				"Nothing to register at {app}: this app names itself by the URL of the metadata \
				 document it serves, and {app} asks each person once whether to let it in. Turn \
				 that on there, with client_documents = true under [auth.idp]. The document is \
				 at:\n{documents}"
			),
			"Add name = \"…\" for its button. If you run both apps, email_trust = \"verified\" \
			 lets the addresses it checked join accounts already confirmed."
				.to_owned(),
		],
	})
}

/// Adds `[auth.providers.<id>]` as `recipe` says, given where providers
/// send people back and the site's origin.
fn add_with(
	root: &Path,
	config: &LeptoskitConfig,
	id: &str,
	recipe: impl FnOnce(&str, Option<&str>) -> Result<Recipe>,
) -> Result<String> {
	let valid = !id.is_empty()
		&& id
			.bytes()
			.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');

	if !valid {
		bail!("provider IDs are lowercase letters, digits, and dashes, such as `company-sso`");
	}

	let Some(auth) = &config.auth else {
		bail!("there's no [auth] table yet; run `leptoskit generate auth` first");
	};
	let mut redirects = format!("      http://localhost:3000/auth/callback/{id}   (development)");

	if let Some(origin) = &auth.origin {
		let _ = write!(
			redirects,
			"\n      {origin}/auth/callback/{id}   (from [auth] origin)"
		);
	}

	let recipe = recipe(&redirects, auth.origin.as_deref())?;
	let path = root.join(leptoskit_config::CONFIG_FILE);
	let text = std::fs::read_to_string(&path)
		.with_context(|| format!("couldn't read {}", path.display()))?;
	let mut document: toml_edit::DocumentMut = text
		.parse()
		.with_context(|| format!("couldn't parse {}", path.display()))?;
	let mut out = String::new();

	if auth.providers.contains_key(id) {
		let _ = writeln!(out, "[auth.providers.{id}] is already in leptoskit.toml.");
	} else {
		let providers = document["auth"]
			.as_table_mut()
			.context("[auth] must be a table")?
			.entry("providers")
			.or_insert_with(|| {
				let mut table = toml_edit::Table::new();
				table.set_implicit(true);
				toml_edit::Item::Table(table)
			})
			.as_table_mut()
			.context("[auth.providers] must be a table")?;
		let mut table = toml_edit::Table::new();

		for (setting, value) in &recipe.settings {
			table.insert(setting, toml_edit::value(value.as_str()));
		}

		providers.insert(id, toml_edit::Item::Table(table));
		let updated = document.to_string();
		LeptoskitConfig::from_toml(&updated, root).with_context(|| {
			format!("adding [auth.providers.{id}] would make leptoskit.toml invalid")
		})?;
		std::fs::write(&path, updated)
			.with_context(|| format!("couldn't write {}", path.display()))?;
		let _ = writeln!(out, "Added [auth.providers.{id}] to leptoskit.toml.");
	}

	let _ = writeln!(out, "\n{id} sign-in: {} steps\n", recipe.steps.len() + 1);

	for (number, step) in recipe.steps.iter().enumerate() {
		let _ = writeln!(out, " {}. {step}", number + 1);
	}

	let _ = writeln!(
		out,
		" {}. Run `leptoskit auth doctor` to check the configuration.",
		recipe.steps.len() + 1
	);
	Ok(out)
}

#[cfg(test)]
mod tests {
	use std::collections::HashMap;

	use super::*;

	fn load(text: &str) -> LeptoskitConfig {
		LeptoskitConfig::from_toml(text, Path::new("notes")).unwrap()
	}

	fn env(set: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
		let set: HashMap<String, String> = set
			.iter()
			.map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
			.collect();
		move |name| set.get(name).cloned()
	}

	const KEYS: &str = "2026-10:BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc";

	#[test]
	fn doctor_names_what_is_missing_without_printing_secrets() {
		let config = load(
			"[app]\nplatforms = [\"web\", \"ios\"]\n\n[auth]\norigin = \
			 \"https://notes.example\"\n\n[auth.mail]\nfrom = \"a@b.c\"\nsmtp_url_env = \
			 \"SMTP_URL\"\n\n[auth.providers.google]\nclient_id_env = \"G_ID\"\nclient_secret_env \
			 = \"G_SECRET\"\n",
		);
		let findings = doctor(
			&config,
			env(&[
				("AUTH_ENCRYPTION_KEYS", KEYS),
				("SMTP_URL", "smtps://user:hunter2@smtp.example"),
				("G_ID", "id"),
			]),
			true,
		);
		let report = report(&findings);
		assert!(!report.contains("hunter2"), "{report}");
		assert!(
			report.contains("holds 1 key; `2026-10` encrypts"),
			"{report}"
		);
		assert!(
			report.contains("passkeys belong to `notes.example`"),
			"{report}"
		);
		assert!(report.contains("SMTP_URL is set"), "{report}");
		assert!(
			report.contains("error  google: G_SECRET (client_secret_env) isn't set"),
			"{report}"
		);

		assert!(
			report.contains("https://notes.example/auth/callback/google"),
			"{report}"
		);
		assert!(report.contains("guideline 4.8"), "{report}");
	}

	#[test]
	fn release_builds_refuse_plain_http_and_the_dev_mailbox() {
		let config = load(
			"[auth]\norigin = \"http://localhost:3000\"\n\n[native]\nplugins = [\"http\"]\n\n\
			 [native.plugin-options.http]\norigins = [\"http://10.0.2.2:3000\", \
			 \"https://notes.example\"]\n",
		);
		let keys = env(&[("AUTH_ENCRYPTION_KEYS", KEYS)]);
		let development = doctor(&config, &keys, false);
		assert!(
			development
				.iter()
				.all(|finding| finding.level != Level::Error),
			"{}",
			report(&development)
		);
		let release = doctor(&config, &keys, true);
		let errors: Vec<&str> = release
			.iter()
			.filter(|finding| finding.level == Level::Error)
			.map(|finding| finding.message.as_str())
			.collect();
		assert_eq!(errors.len(), 3, "{errors:?}");
		assert!(errors[0].contains("plain http"));

		assert!(errors[1].contains("development mailbox"));
		assert!(errors[2].contains("http://10.0.2.2:3000"));
		assert!(!errors[2].contains("https://notes.example"));
	}

	#[test]
	fn doctor_checks_keys_and_the_table() {
		assert_eq!(doctor(&load(""), env(&[]), false)[0].level, Level::Error);
		let config = load("[auth]\nrequired_for = [\"Admin\"]\n");
		let missing = report(&doctor(&config, env(&[]), false));
		assert!(
			missing.contains("error  AUTH_ENCRYPTION_KEYS isn't set"),
			"{missing}"
		);
		assert!(missing.contains("origin isn't set"), "{missing}");
		assert!(missing.contains("required for Admin"), "{missing}");
		let invalid = report(&doctor(
			&config,
			env(&[("AUTH_ENCRYPTION_KEYS", "nope")]),
			false,
		));
		assert!(
			invalid.contains("AUTH_ENCRYPTION_KEYS is invalid"),
			"{invalid}"
		);

		let rotated = report(&doctor(
			&config,
			env(&[(
				"AUTH_ENCRYPTION_KEYS",
				&format!("2027-04:AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE,{KEYS}"),
			)]),
			false,
		));
		assert!(rotated.contains("holds 2 keys"), "{rotated}");
		assert!(rotated.contains("rotate-keys"), "{rotated}");
	}

	#[test]
	fn adding_a_provider_writes_its_table_and_says_how() {
		let root = tempfile::tempdir().unwrap();
		let original = "# My app\n[app]\nname = \"notes\"\n\n[auth]\norigin = \"https://notes.example\" # \
			 the site\n";
		std::fs::write(root.path().join("leptoskit.toml"), original).unwrap();
		let config = LeptoskitConfig::from_toml(original, root.path()).unwrap();

		let output = add_provider(root.path(), &config, "google", None).unwrap();
		let written = std::fs::read_to_string(root.path().join("leptoskit.toml")).unwrap();
		assert!(written.starts_with(original), "{written}");
		assert!(written.contains("[auth.providers.google]"), "{written}");
		assert!(written.contains("client_secret_env = \"GOOGLE_CLIENT_SECRET\""));
		assert!(output.contains("http://localhost:3000/auth/callback/google"));
		assert!(output.contains("https://notes.example/auth/callback/google"));
		assert!(
			output.contains("4. Run `leptoskit auth doctor`"),
			"{output}"
		);

		// Again: it's already there, and the file doesn't change.
		let config = LeptoskitConfig::from_toml(&written, root.path()).unwrap();
		let again = add_provider(root.path(), &config, "google", None).unwrap();
		assert!(
			again.starts_with("[auth.providers.google] is already"),
			"{again}"
		);
		assert_eq!(
			std::fs::read_to_string(root.path().join("leptoskit.toml")).unwrap(),
			written
		);

		for id in ["github", "microsoft", "apple"] {
			add_provider(root.path(), &config, id, None).unwrap();
		}

		let facebook = add_provider(root.path(), &config, "facebook", None).unwrap();
		assert!(facebook.contains("Valid OAuth Redirect URIs"), "{facebook}");
		assert!(
			facebook.contains("5. Run `leptoskit auth doctor`"),
			"{facebook}"
		);

		for id in [
			"x",
			"discord",
			"linkedin",
			"slack",
			"twitch",
			"spotify",
			"reddit",
			"amazon",
			"dropbox",
			"bitbucket",
			"notion",
			"zoom",
			"tiktok",
			"yahoo",
		] {
			let output = add_provider(root.path(), &config, id, None).unwrap();
			assert!(
				output.contains(&format!("https://notes.example/auth/callback/{id}")),
				"{output}"
			);
		}

		let gitlab = add_provider(
			root.path(),
			&config,
			"gitlab",
			Some("https://gitlab.example/"),
		)
		.unwrap();
		assert!(
			gitlab.contains("https://gitlab.example/-/user_settings/applications"),
			"{gitlab}"
		);
		let company = add_provider(
			root.path(),
			&config,
			"company-sso",
			Some("https://sso.example/"),
		)
		.unwrap();
		assert!(company.contains("COMPANY_SSO_CLIENT_ID"), "{company}");
		let written = std::fs::read_to_string(root.path().join("leptoskit.toml")).unwrap();
		let reloaded = LeptoskitConfig::from_toml(&written, root.path()).unwrap();
		let providers = reloaded.auth.unwrap().providers;
		assert_eq!(providers.len(), 21);

		assert_eq!(
			providers["facebook"].api_version.as_deref(),
			Some(leptoskit_auth::FACEBOOK_GRAPH_VERSION)
		);
		assert_eq!(
			providers["gitlab"].issuer.as_deref(),
			Some("https://gitlab.example")
		);
		assert_eq!(providers["x"].kind("x"), "x");
		assert_eq!(
			providers["company-sso"].issuer.as_deref(),
			Some("https://sso.example")
		);
		assert_eq!(providers["microsoft"].tenant.as_deref(), Some("common"));

		assert!(add_provider(root.path(), &config, "company", None).is_err());
		assert!(add_provider(root.path(), &config, "Bad ID", None).is_err());
		let no_auth = LeptoskitConfig::from_toml("", root.path()).unwrap();
		assert!(add_provider(root.path(), &no_auth, "google", None).is_err());
	}

	#[test]
	fn another_leptoskit_app_is_added_by_its_address() {
		let root = tempfile::tempdir().unwrap();
		let original = "[app]\nname = \"docs\"\n\n[auth]\norigin = \"https://docs.example\"\n";
		std::fs::write(root.path().join("leptoskit.toml"), original).unwrap();
		let config = LeptoskitConfig::from_toml(original, root.path()).unwrap();

		let output =
			add_app_provider(root.path(), &config, "notes", "https://notes.example/").unwrap();
		let written = std::fs::read_to_string(root.path().join("leptoskit.toml")).unwrap();
		assert!(
			written.ends_with(
				"[auth.providers.notes]\nkind = \"leptoskit\"\nissuer = \"https://notes.example\"\n"
			),
			"{written}"
		);
		assert!(output.contains("client_documents = true"), "{output}");
		assert!(
			output.contains("https://docs.example/auth/client/notes"),
			"{output}"
		);
		assert!(
			!output.contains("CLIENT_ID"),
			"nothing to register: {output}"
		);

		let reloaded = LeptoskitConfig::from_toml(&written, root.path()).unwrap();
		let said = report(&doctor(&reloaded, env(&[]), false));
		assert!(
			said.contains(
				"notes: https://notes.example reads this app's metadata document at \
				 https://docs.example/auth/client/notes"
			),
			"{said}"
		);
		assert!(
			add_app_provider(root.path(), &config, "other", "http://other.example").is_err(),
			"an address it can't fetch from"
		);

		// Over http on this machine, the provider must be there too.
		let local = load(
			"[auth]\norigin = \"http://localhost:3001\"\n\n[auth.providers.notes]\nkind = \
			 \"leptoskit\"\nissuer = \"https://notes.example\"\n",
		);
		let report = report(&doctor(&local, env(&[]), false));
		assert!(
			report.contains(
				"error  notes: https://notes.example fetches this app's metadata document only over https"
			),
			"{report}"
		);
	}

	#[test]
	fn doctor_says_what_each_provider_does_differently() {
		let config = load(
			"[auth]\norigin = \"https://notes.example\"\n\n[auth.providers.facebook]\nclient_id_env \
			 = \"F_ID\"\nclient_secret_env = \"F_SECRET\"\napi_version = \"v19.0\"\n\n[auth.\
			 providers.slack]\nclient_id_env = \"S_ID\"\nclient_secret_env = \"S_SECRET\"\n",
		);
		let report = report(&doctor(&config, env(&[]), false));
		assert!(
			report.contains("warning  facebook: Graph API v19.0 is older than"),
			"{report}"
		);
		assert!(
			report.contains("facebook: facebook never vouches for email addresses"),
			"{report}"
		);
		assert!(!report.contains("slack: slack never vouches"), "{report}");
		assert!(
			report.contains("slack: slack's addresses wait for the person to confirm them"),
			"{report}"
		);
		let trusting = load(
			"[auth]\n\n[auth.providers.google]\nclient_id_env = \"G_ID\"\nclient_secret_env = \
			 \"G_SECRET\"\n\n[auth.providers.github]\nclient_id_env = \
			 \"H_ID\"\nclient_secret_env = \"H_SECRET\"\nemail_trust = \"verified\"\n\n[auth.\
			 providers.x]\nclient_id_env = \"X_ID\"\nclient_secret_env = \"X_SECRET\"\nemail_trust \
			 = \"verified\"\n",
		);
		let trust = super::report(&doctor(&trusting, env(&[]), false));
		assert!(
			trust.contains("google: google vouches only for the addresses it hosts"),
			"{trust}"
		);
		assert!(
			trust.contains("github: every address github says it checked"),
			"{trust}"
		);
		assert!(
			trust.contains("warning  x: email_trust = \"verified\" changes nothing"),
			"{trust}"
		);
		let reddit = load(
			"[app]\nname = \"notes\"\n\n[auth]\n\n[auth.providers.reddit]\nclient_id_env = \
			 \"R_ID\"\nclient_secret_env = \"R_SECRET\"\n",
		);
		let notes = super::report(&doctor(&reddit, env(&[]), false));
		assert!(
			notes.contains("reddit: requests to Reddit name the app, \"notes\""),
			"{notes}"
		);

		assert!(graph_version("v26.0") > graph_version("v9.9"));
		assert_eq!(graph_version("nonsense"), (0, 0));
	}

	#[test]
	fn doctor_checks_how_long_passwords_must_be() {
		let short = load(
			"[auth]\n\n[auth.passwords]\nenabled = true\nmin_length = 8\nbreach_check = true\n",
		);
		let report = report(&doctor(&short, env(&[]), false));
		assert!(
			report.contains("passwords are on: at least 8 characters"),
			"{report}"
		);
		assert!(
			report.contains("warning  passwords of 8 characters"),
			"{report}"
		);
		assert!(report.contains("Have I Been Pwned"), "{report}");
		let required = load(
			"[auth]\nmfa = \"required\"\n\n[auth.passwords]\nenabled = true\nmin_length = 8\n",
		);
		let report = super::report(&doctor(&required, env(&[]), false));
		assert!(!report.contains("warning  passwords"), "{report}");

		let off = super::report(&doctor(&load("[auth]\n"), env(&[]), false));
		assert!(!off.contains("passwords are on"), "{off}");
	}

	#[test]
	fn doctor_checks_the_bot_check() {
		let turnstile = "[auth]\n\n[auth.human_check]\nkind = \"turnstile\"\nsite_key = \"k\"\n";
		let report = super::report(&doctor(&load(turnstile), env(&[]), false));
		assert!(
			report.contains("ask Cloudflare Turnstile first"),
			"{report}"
		);
		assert!(
			report.contains("error  TURNSTILE_SECRET_KEY isn't set"),
			"{report}"
		);
		let report = super::report(&doctor(
			&load(turnstile),
			env(&[("TURNSTILE_SECRET_KEY", "x")]),
			false,
		));
		assert!(report.contains("TURNSTILE_SECRET_KEY is set"), "{report}");

		let lenient = load(&format!("{turnstile}native_apps = true\n"));
		let report = super::report(&doctor(&lenient, env(&[]), false));
		assert!(report.contains("warning  native_apps = true"), "{report}");

		let off = super::report(&doctor(&load("[auth]\n"), env(&[]), false));
		assert!(!off.contains("Turnstile"), "{off}");
	}

	#[tokio::test]
	async fn rotating_an_empty_database_moves_nothing() {
		let db = leptoskit_db::testing::sqlite().await;
		let keys = leptoskit_auth::Keys::parse(KEYS).unwrap();
		assert_eq!(
			rotate_in(&db, keys).await.unwrap(),
			leptoskit_auth::Rotated::default()
		);
	}

	#[test]
	fn rotation_says_what_moved_and_what_cannot() {
		let report = rotation_report(
			"2027-04",
			leptoskit_auth::Rotated {
				totp: 3,
				ceremonies: 1,
				provider_tokens: 4,
				current: 2,
			},
		);
		assert!(report.starts_with("Re-encrypted under `2027-04`: 3 authenticator secret(s)"));
		assert!(report.contains("and 4 provider token(s); 2 already were"));
		assert!(report.contains("can't be re-keyed"));
	}
}
