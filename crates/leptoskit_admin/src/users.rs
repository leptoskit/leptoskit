//! Users: the main site's accounts, as its operators see them, and what
//! support can do to one.
//!
//! The admin has no reach into the main site's database. It calls the
//! main site's `/auth/operator/*` routes with the signed-in admin's own
//! access token from it, which carries the `operate` scope when the admin
//! asks for it ([`MainSite::operate`](crate::MainSite::operate)). So the
//! main site checks the person, not a secret the admin holds: they must be
//! one of its operators, and a change needs their sign-in there to be under
//! five minutes old. The admin asks for a fresh sign-in first, the way its
//! other dangerous actions do.

use axum::Extension;
use axum::Json;
use axum::Router;
use axum::extract::Path;
use axum::extract::Query;
use axum::http::HeaderMap;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::response::Response;
use axum::routing::get;
use axum::routing::post;
use leptoskit_admin_pages::components::Line;
use leptoskit_admin_pages::components::Tone;
use leptoskit_admin_pages::model::Page;
use leptoskit_admin_pages::model::users::Account;
use leptoskit_admin_pages::model::users::Action;
use leptoskit_admin_pages::model::users::ActivityRow;
use leptoskit_admin_pages::model::users::Reach;
use leptoskit_admin_pages::model::users::User;
use leptoskit_admin_pages::model::users::UserRow;
use leptoskit_admin_pages::model::users::Users;
use leptoskit_admin_pages::workings::Body;
use leptoskit_admin_pages::workings::Drawer;
use leptoskit_admin_pages::workings::Station;
use leptoskit_auth::AccountOverview;
use leptoskit_auth::AccountSummary;
use leptoskit_auth::Activity;
use leptoskit_auth::DeviceKind;
use leptoskit_auth::EventKind;
use leptoskit_auth::ProviderFuture;
use leptoskit_auth::ProviderHttp;
use leptoskit_auth::ProviderRequest;
use leptoskit_auth::ProviderResponse;
use leptoskit_auth::SignedIn;
use leptoskit_db::Timestamp;
use serde::Deserialize;
use serde_json::Value;
use serde_json::json;

use crate::Admin;
use crate::BASE;
use crate::access;
use crate::learn;
use crate::server;

/// How many accounts the list shows: the main site's own limit.
const SHOWN: usize = 50;

/// The longest a disable may last from the admin, in days.
const LONGEST_DISABLE: u32 = 366;

/// The answer that asks the page to send the browser for a fresh sign-in.
const FRESH_SIGN_IN: &str = "fresh_sign_in";

pub(crate) fn router() -> Router {
	let at = |path: &str| format!("{BASE}{path}");

	Router::new()
		.route(&at("/users"), get(list_page))
		.route(&at("/users/{id}"), get(user_page))
		.route(&at("/api/users/{id}/{action}"), post(act))
}

/// The network, for the main site's operator routes: ten seconds, no
/// redirects, and at most a megabyte back.
pub(crate) struct Network(reqwest::Client);

impl Network {
	pub(crate) fn new() -> Self {
		Self(
			reqwest::Client::builder()
				.timeout(std::time::Duration::from_secs(10))
				.redirect(reqwest::redirect::Policy::none())
				.user_agent(concat!("leptoskit-admin/", env!("CARGO_PKG_VERSION")))
				.build()
				.unwrap_or_default(),
		)
	}
}

impl ProviderHttp for Network {
	fn send(&self, request: ProviderRequest) -> ProviderFuture<'_> {
		const LARGEST: usize = 1024 * 1024;

		Box::pin(async move {
			let method = if request.method == "POST" {
				reqwest::Method::POST
			} else {
				reqwest::Method::GET
			};
			let mut builder = self.0.request(method, &request.url);

			for (name, value) in &request.headers {
				builder = builder.header(name, value);
			}

			if let Some(body) = request.body {
				builder = builder.body(body);
			}

			let mut response = builder.send().await.map_err(|error| error.to_string())?;
			let status = response.status().as_u16();
			let mut body = Vec::new();

			while let Some(chunk) = response.chunk().await.map_err(|error| error.to_string())? {
				body.extend_from_slice(&chunk);

				if body.len() > LARGEST {
					return Err("the main site's answer was too large".into());
				}
			}

			Ok(ProviderResponse { status, body })
		})
	}
}

/// Why a call to the main site gave nothing to show.
#[derive(Debug)]
enum Failure {
	/// The admin doesn't ask for `operate`.
	NotConfigured,
	/// The admin holds no token that works: sign in there again.
	SignInAgain,
	/// The operator's sign-in at the main site is too old for a change.
	Fresh,
	/// The signed-in admin isn't an operator there.
	NotOperator,
	/// No such account.
	NotFound,
	/// The main site refused, and said why in a sentence.
	Refused(String),
	/// The main site didn't answer, or answered something else.
	Unreachable(String),
}

impl Failure {
	/// What a page shows instead, with `here` the page that a sign-in
	/// comes back to.
	fn reach<T>(self, here: &str) -> Reach<T> {
		match self {
			Self::NotConfigured => Reach::NotConfigured,
			Self::SignInAgain | Self::Fresh => {
				Reach::SignInAgain(crate::fresh::path(here).unwrap_or_else(|| here.to_owned()))
			}
			Self::NotOperator => Reach::NotOperator,
			Self::NotFound => Reach::Unreachable("The main site has no such account.".into()),
			Self::Refused(message) | Self::Unreachable(message) => Reach::Unreachable(message),
		}
	}
}

/// Calls the main site's `path` as the admin signed in as `me`, with their
/// own access token: what it answered, `Null` for nothing.
async fn call(
	admin: &Admin,
	me: &SignedIn,
	method: &'static str,
	path: &str,
	body: Option<&Value>,
) -> Result<Value, Failure> {
	let inner = admin.inner();

	if !inner.main_site.operate {
		return Err(Failure::NotConfigured);
	}

	let token = inner
		.auth
		.provider_access_token(me.account, access::PROVIDER)
		.await
		.map_err(|error| Failure::Unreachable(error.to_string()))?
		.ok_or(Failure::SignInAgain)?;
	let mut headers = vec![
		(
			"authorization".to_owned(),
			format!("Bearer {}", token.access_token),
		),
		("accept".to_owned(), "application/json".to_owned()),
	];

	if body.is_some() {
		headers.push(("content-type".to_owned(), "application/json".to_owned()));
	}

	let response = inner
		.main_site_http
		.send(ProviderRequest {
			method,
			url: format!("{}{path}", inner.main_site.issuer.trim_end_matches('/')),
			headers,
			body: body.map(Value::to_string),
		})
		.await
		.map_err(|error| Failure::Unreachable(format!("The main site didn't answer: {error}")))?;
	let data: Value = serde_json::from_slice(&response.body).unwrap_or(Value::Null);

	if (200..300).contains(&response.status) {
		return Ok(data);
	}

	let message = data["message"]
		.as_str()
		.map_or_else(|| format!("it answered {}", response.status), str::to_owned);

	Err(match (response.status, data["error"].as_str()) {
		(_, Some("reauthenticate" | "step_up_required")) => Failure::Fresh,
		(_, Some("operator_refused")) => Failure::Refused(message),
		(401, _) | (_, Some("signed_out")) => Failure::SignInAgain,
		(404, _) | (_, Some("not_found")) => Failure::NotFound,
		(403, _) => Failure::NotOperator,
		_ => Failure::Unreachable(format!("The main site refused: {message}")),
	})
}

/// `"x y"` as one part of a query string.
fn encode(value: &str) -> String {
	use std::fmt::Write as _;

	let mut encoded = String::with_capacity(value.len());

	for byte in value.bytes() {
		if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
			encoded.push(char::from(byte));
		} else {
			let _ = write!(encoded, "%{byte:02X}");
		}
	}

	encoded
}

fn user_href(id: &str) -> String {
	format!("{BASE}/users/{id}")
}

/// What the page calls an account: its address, or its id.
fn name_of(email: Option<&str>, id: &str) -> String {
	email.map_or_else(|| id.to_owned(), str::to_owned)
}

fn when(at: &Timestamp) -> String {
	use leptoskit_admin_pages::analytics::format;

	format!("{} {}", format::date(at), format::clock(at))
}

/// What an entry of an account's activity says happened, for support.
fn what(kind: EventKind, detail: Option<&str>) -> String {
	let detail = detail.filter(|detail| !detail.trim().is_empty());
	let named = |without: &str, with: &str| {
		detail.map_or_else(|| without.to_owned(), |detail| format!("{with} {detail}"))
	};

	match kind {
		EventKind::SignedUp => "Created the account".to_owned(),
		EventKind::SignedIn => "Signed in".to_owned(),
		EventKind::SignInFailed => "A sign-in failed".to_owned(),
		EventKind::SignedOut => "Signed out".to_owned(),
		EventKind::SessionRevoked => "Signed a device out".to_owned(),
		EventKind::RefreshReused => "A device's token was reused, so it was signed out".to_owned(),
		EventKind::CodeSent => "Was sent a sign-in code".to_owned(),
		EventKind::TotpEnabled => "Turned on an authenticator app".to_owned(),
		EventKind::TotpDisabled => "Turned off the authenticator app".to_owned(),
		EventKind::SecondFactorFailed => "A second step failed".to_owned(),
		EventKind::SteppedUp => "Confirmed it was them".to_owned(),
		EventKind::RecoveryCodeUsed => "Used a backup code".to_owned(),
		EventKind::RecoveryCodesRegenerated => "Made new backup codes".to_owned(),
		EventKind::PasskeyAdded => named("Added a passkey", "Added the passkey"),
		EventKind::PasskeyRemoved => named("Removed a passkey", "Removed the passkey"),
		EventKind::PasskeyFailed => "A passkey was refused".to_owned(),
		EventKind::Locked => "Locked after too many wrong second steps".to_owned(),
		EventKind::Unlocked => "Unlocked".to_owned(),
		EventKind::MfaReset => "Two-step verification was reset".to_owned(),
		EventKind::IdentityLinked => named("Connected an account", "Connected"),
		EventKind::IdentityUnlinked => named("Disconnected an account", "Disconnected"),
		EventKind::AccountMerged => "Merged another account into this one".to_owned(),
		EventKind::WalletLinked => "Linked a wallet".to_owned(),
		EventKind::WalletUnlinked => "Unlinked a wallet".to_owned(),
		EventKind::WalletProved => "Proved a wallet again".to_owned(),
		EventKind::WalletSignInChanged => "Changed which wallets can sign in".to_owned(),
		EventKind::WalletFailed => "A wallet's signature was refused".to_owned(),
		EventKind::AppConnected => named("Connected an app", "Connected"),
		EventKind::AppDisconnected => named("Disconnected an app", "Disconnected"),
		EventKind::AppTokenReused => named(
			"An app's token was reused, so it was signed out",
			"A token was reused, so this app was signed out:",
		),
		EventKind::AppRegistered => named("Registered an app", "Registered"),
		EventKind::AppChanged => named("Changed an app", "Changed"),
		EventKind::AppDeleted => named("Deleted an app", "Deleted"),
		EventKind::AccountDeleted => "Deleted the account".to_owned(),
		EventKind::PasswordSet => "Set a password".to_owned(),
		EventKind::PasswordChanged => "Changed the password".to_owned(),
		EventKind::PasswordRemoved => "Removed the password".to_owned(),
		EventKind::PasswordReset => "Reset the password by email".to_owned(),
		EventKind::PasswordPaused => "Password sign-in paused after too many tries".to_owned(),
		EventKind::EmailAdded => named("Added an address", "Added"),
		EventKind::EmailRemoved => named("Removed an address", "Removed"),
		EventKind::PrimaryEmailChanged => "Changed where its mail goes".to_owned(),
		EventKind::Disabled => "Disabled".to_owned(),
		EventKind::Enabled => "Enabled again".to_owned(),
		EventKind::Impersonated => "Support signed in as them".to_owned(),
		EventKind::OrganizationCreated => named("Made an organization", "Made"),
		EventKind::OrganizationDeleted => named("Deleted an organization", "Deleted"),
		EventKind::OrganizationJoined => named("Joined an organization", "Joined"),
		EventKind::OrganizationLeft => named("Left an organization", "Left"),
		EventKind::OrganizationRemoved => named("Removed from an organization", "Removed from"),
		EventKind::OrganizationRoleChanged => {
			named("Role changed in an organization", "Role changed in")
		}
		EventKind::OrganizationInvited => {
			named("Invited someone to an organization", "Invited someone to")
		}
		EventKind::OrganizationDomainVerified => {
			named("Verified an organization's domain", "Verified")
		}
		EventKind::OrganizationDomainRemoved => {
			named("Removed an organization's domain", "Removed")
		}
		EventKind::OrganizationJoinRequested => {
			named("Asked to join an organization", "Asked to join")
		}
		EventKind::SsoConnectionSaved => named(
			"Set up an organization's single sign-on",
			"Set up single sign-on for",
		),
		EventKind::SsoConnectionRemoved => named(
			"Removed an organization's single sign-on",
			"Removed single sign-on from",
		),
		EventKind::DirectoryTokenCreated => named(
			"Made an organization's directory sync token",
			"Made a directory sync token for",
		),
		EventKind::DirectoryRemoved => named(
			"Turned off an organization's directory sync",
			"Turned off directory sync for",
		),
		EventKind::Deprovisioned => named(
			"Turned off by an organization's directory",
			"Turned off by the directory of",
		),
		EventKind::Reprovisioned => named(
			"Turned back on by an organization's directory",
			"Turned back on by the directory of",
		),
		EventKind::SetupLinkCreated => named(
			"Made a setup link for an organization",
			"Made a setup link for",
		),
		EventKind::SetupLinkRevoked => named(
			"Ended an organization's setup link",
			"Ended the setup link for",
		),
		EventKind::SetupLinkClaimed => named(
			"Opened a setup link for an organization",
			"Opened the setup link for",
		),
		EventKind::SetupFinished => {
			named("Finished setting up an organization", "Finished setting up")
		}
		EventKind::SsoTested => named(
			"Tested an organization's single sign-on",
			"Tested single sign-on for",
		),
		EventKind::OrganizationPolicyChanged => named(
			"Changed how an organization's members sign in",
			"Changed how members sign in to",
		),
	}
}

/// `Chrome 131 on macOS`, or the kind of device when it didn't say.
fn device_name(
	browser: Option<&str>,
	version: Option<&str>,
	os: Option<&str>,
	kind: DeviceKind,
) -> String {
	let browser = match (browser, version) {
		(Some(browser), Some(version)) => Some(format!("{browser} {version}")),
		(Some(browser), None) => Some(browser.to_owned()),
		_ => None,
	};

	match (browser, os) {
		(Some(browser), Some(os)) => format!("{browser} on {os}"),
		(Some(browser), None) => browser,
		(None, Some(os)) => os.to_owned(),
		(None, None) => match kind {
			DeviceKind::Desktop => "A computer".to_owned(),
			DeviceKind::Phone => "A phone".to_owned(),
			DeviceKind::Tablet => "A tablet".to_owned(),
			DeviceKind::App => "The app".to_owned(),
			DeviceKind::Unknown => "A device".to_owned(),
		},
	}
}

/// `Berlin, DE`, from a place's parts.
fn place(place: Option<&leptoskit_auth::Place>) -> Option<String> {
	let place = place?;
	let parts: Vec<&str> = [place.city.as_deref(), place.country.as_deref()]
		.into_iter()
		.flatten()
		.collect();

	(!parts.is_empty()).then(|| parts.join(", "))
}

fn activity_row(entry: &Activity) -> ActivityRow {
	let device = (entry.browser.is_some() || entry.os.is_some()).then(|| {
		device_name(
			entry.browser.as_deref(),
			entry.browser_version.as_deref(),
			entry.os.as_deref(),
			DeviceKind::Unknown,
		)
	});
	// Someone acting for the platform hosting the app is named as it names
	// them.
	let detail = [
		entry.actor_name.clone(),
		device,
		place(entry.place.as_ref()),
		entry.ip_address.clone(),
	]
	.into_iter()
	.flatten()
	.collect::<Vec<_>>()
	.join(" · ");

	ActivityRow {
		when: when(&entry.at),
		what: what(entry.kind, entry.detail.as_deref()),
		detail,
		by_support: entry.by_operator,
	}
}

fn row(summary: &AccountSummary) -> UserRow {
	let id = summary.id.to_string();
	let mut flags = Vec::new();

	if summary.disabled {
		flags.push((Tone::Bad, "Disabled".to_owned()));
	}

	if summary.locked {
		flags.push((Tone::Warn, "Locked".to_owned()));
	}

	UserRow {
		name: name_of(summary.email.as_ref().map(AsRef::as_ref), &id),
		since: format!(
			"joined {}",
			leptoskit_admin_pages::analytics::format::date(&summary.created_at)
		),
		flags,
		href: user_href(&id),
	}
}

fn plural(count: usize, one: &str, many: &str) -> String {
	if count == 1 {
		format!("1 {one}")
	} else {
		format!("{count} {many}")
	}
}

/// How the account signs in: each address, password, linked account,
/// passkey, authenticator and wallet, and what the page says of it.
fn methods(overview: &AccountOverview, now: &Timestamp) -> Vec<(String, String)> {
	use leptoskit_admin_pages::analytics::format;

	let mfa = &overview.mfa;
	let mut methods: Vec<(String, String)> = overview
		.emails
		.iter()
		.map(|email| {
			let mut words = vec![if email.verified_at.is_some() {
				"confirmed"
			} else {
				"not confirmed"
			}];

			if email.primary {
				words.insert(0, "where its mail goes");
			}

			(email.email.clone(), words.join(" · "))
		})
		.collect();

	if mfa.password {
		methods.push(("Password".to_owned(), "set".to_owned()));
	}

	for identity in &overview.identities {
		let who = identity
			.email
			.clone()
			.or_else(|| identity.name.clone())
			.unwrap_or_default();
		let used = identity.last_used_at.map_or_else(
			|| "never used".to_owned(),
			|at| format!("used {}", format::ago(&at, now)),
		);
		methods.push((
			identity.provider_name.clone(),
			[who, used]
				.into_iter()
				.filter(|part| !part.is_empty())
				.collect::<Vec<_>>()
				.join(" · "),
		));
	}

	for passkey in &overview.passkeys {
		let used = passkey.last_used_at.map_or_else(
			|| "never used".to_owned(),
			|at| format!("used {}", format::ago(&at, now)),
		);
		methods.push((format!("Passkey: {}", passkey.name), used));
	}

	if mfa.totp {
		methods.push((
			"Authenticator app".to_owned(),
			format!(
				"{} left",
				plural(mfa.recovery_codes as usize, "backup code", "backup codes")
			),
		));
	}

	for wallet in &overview.wallets {
		let address = wallet.address.to_string();
		let short = if address.len() > 12 {
			format!("{}…{}", &address[..4], &address[address.len() - 4..])
		} else {
			address
		};
		methods.push((
			wallet
				.label
				.clone()
				.unwrap_or_else(|| format!("{} wallet", wallet.chain)),
			if wallet.can_sign_in {
				format!("{short} · signs in")
			} else {
				short
			},
		));
	}

	methods
}

/// The page's account, from what the main site said.
fn account(overview: &AccountOverview) -> Account {
	use leptoskit_admin_pages::analytics::format;

	let now = leptoskit_db::now();
	let mut status = Vec::new();

	if let Some(disabled) = &overview.disabled {
		let until = disabled
			.until
			.map_or_else(String::new, |until| format!(" until {}", when(&until)));
		let why = disabled
			.reason
			.as_deref()
			.map_or_else(String::new, |reason| format!(": {reason}"));
		status.push((Tone::Bad, format!("Disabled{until}{why}")));
	}

	let locked = overview.locked_until.filter(|until| *until > now);

	if let Some(until) = locked {
		status.push((Tone::Warn, format!("Locked until {}", when(&until))));
	}

	if overview.operator {
		status.push((Tone::Info, "Operator".to_owned()));
	}

	let mfa = &overview.mfa;
	let two_step = mfa.totp || mfa.passkeys > 0;
	let methods = methods(overview, &now);
	let devices = overview
		.devices
		.iter()
		.map(|device| {
			let name = device_name(
				device.browser.as_deref(),
				device.browser_version.as_deref(),
				device.os.as_deref(),
				device.kind,
			);
			let line = [
				place(device.place.as_ref()),
				device.ip_address.clone(),
				Some(format!(
					"used {}",
					format::ago(&device.session.last_seen_at, &now)
				)),
			]
			.into_iter()
			.flatten()
			.collect::<Vec<_>>()
			.join(" · ");
			(name, line)
		})
		.collect();
	let summary = [
		format!("joined {}", format::date(&overview.created_at)),
		plural(overview.emails.len(), "address", "addresses"),
		if two_step {
			"two-step on".to_owned()
		} else {
			"no second step".to_owned()
		},
	]
	.join(" · ");

	// Operators manage their own accounts; support acts on everyone else's.
	let actions = if overview.operator {
		Vec::new()
	} else {
		let disabled = overview.disabled.is_some();
		[
			(disabled, Action::Enable),
			(!disabled, Action::Disable),
			(locked.is_some(), Action::Unlock),
			(two_step, Action::ResetTwoStep),
			(!disabled, Action::SignInAs),
			(true, Action::Delete),
		]
		.into_iter()
		.filter_map(|(offered, action)| offered.then_some(action))
		.collect()
	};

	Account {
		summary,
		status,
		operator: overview.operator,
		actions,
		methods,
		devices,
		activity: overview.activity.iter().map(activity_row).collect(),
	}
}

/// The Workings of the list: what the admin asked the main site.
fn list_drawer(path: &str) -> Drawer {
	Drawer {
		id: "users".to_owned(),
		title: "Accounts · operators".to_owned(),
		stations: vec![
			Station::new(
				"Ask",
				"the main site's operator routes",
				"The admin has no copy of your accounts. It asks your main site, with your own \
				 access token from it, which carries the `operate` scope.",
				Body::Code(
					vec![
						Line::plain(format!("GET {path}")),
						Line::plain("Authorization: Bearer <your token, scope openid … operate>"),
					],
					"http".to_owned(),
				),
			),
			Station::new(
				"Check",
				"leptoskit_auth",
				"The main site lets the token through only with `operate`, then checks you're \
				 one of its operators: someone its Roles hook gives an `[auth] operator_roles` \
				 role.",
				Body::Checks(vec![
					(
						Tone::Good,
						"scope `operate`, asked only by your own apps".to_owned(),
					),
					(Tone::Good, "an operator role at the main site".to_owned()),
				]),
			),
			Station::new(
				"Rust",
				"on the main site",
				"The same search from your own server code, as the operator who's signed in.",
				Body::Code(
					vec![
						Line::plain("let operator = auth.operator(&me).await?;"),
						Line::plain("let found = operator.search(\"ada@\").await?;"),
					],
					"rust".to_owned(),
				),
			),
		],
	}
}

/// The Workings of an account's page: what each action calls.
fn user_drawer(id: &str) -> Drawer {
	let route = |action: &str| format!("POST /auth/operator/accounts/{id}/{action}");

	Drawer {
		id: "user".to_owned(),
		title: "An account · operators".to_owned(),
		stations: vec![
			Station::new(
				"Ask",
				"the main site's operator routes",
				"The page is one call; each button is another, made with your own access token.",
				Body::Code(
					vec![
						Line::plain(format!("GET /auth/operator/accounts/{id}")),
						Line::plain(route("disable")),
						Line::plain(route("enable")),
						Line::plain(route("unlock")),
						Line::plain(route("reset-two-step")),
						Line::plain(route("delete")),
						Line::plain(route("impersonate")),
					],
					"http".to_owned(),
				),
			),
			Station::new(
				"Check",
				"leptoskit_auth",
				"Before any change, the main site checks that your sign-in there is under five \
				 minutes old, and that the account isn't another operator's. It records the \
				 change in the account's activity, with you as the one who did it.",
				Body::Checks(vec![
					(
						Tone::Good,
						"signed in at the main site in the last five minutes".to_owned(),
					),
					(Tone::Good, "not an operator's account".to_owned()),
					(Tone::Good, "recorded as done by support".to_owned()),
				]),
			),
			Station::new(
				"Rust",
				"on the main site",
				"The same actions from your own server code.",
				Body::Code(
					vec![
						Line::plain("let operator = auth.operator(&me).await?;"),
						Line::plain(
							"operator.disable(account, \"chargeback\", None, &request).await?;",
						),
						Line::plain("operator.unlock(account, &request).await?;"),
						Line::plain("operator.reset_two_step(account, &request).await?;"),
						Line::plain("let link = operator.impersonate(account, &request).await?;"),
					],
					"rust".to_owned(),
				),
			),
		],
	}
}

#[derive(Deserialize)]
struct ListQuery {
	q: Option<String>,
	workings: Option<String>,
}

#[derive(Deserialize)]
struct PageQuery {
	workings: Option<String>,
}

/// Renders `page` for the admin `gate` let in.
async fn render(
	admin: &Admin,
	gate: &server::Gate,
	headers: &HeaderMap,
	page: Page,
	open: Option<String>,
) -> Response {
	let states = match server::states(admin).await {
		Ok(states) => states,
		Err(error) => {
			return server::failure(&format!("the control service didn't answer: {error}"));
		}
	};
	let facts = server::analytics_facts(admin).await;
	let messaging = server::messaging(admin, gate).await;
	let proof = learn::Proof {
		states: &states,
		now: server::now(),
		facts: facts.as_ref(),
		preferences: &gate.preferences,
		simulated: admin.inner().simulated_infrastructure,
		notifications: &messaging,
	};

	server::render_page(admin, gate, headers, &proof, page, open).await
}

async fn list_page(
	Extension(admin): Extension<Admin>,
	me: Option<SignedIn>,
	headers: HeaderMap,
	Query(query): Query<ListQuery>,
) -> Response {
	let gate = match server::gate(&admin, me.clone(), &headers).await {
		Ok(gate) => gate,
		Err(response) => return response,
	};
	let Some(me) = me else {
		return server::failure("the gate let someone signed out through");
	};
	let search = query
		.q
		.as_deref()
		.map(str::trim)
		.unwrap_or_default()
		.chars()
		.take(200)
		.collect::<String>();
	let path = format!("/auth/operator/accounts?q={}", encode(&search));
	let here = if search.is_empty() {
		format!("{BASE}/users")
	} else {
		format!("{BASE}/users?q={}", encode(&search))
	};
	let rows = match call(&admin, &me, "GET", &path, None).await {
		Ok(data) => match serde_json::from_value::<Vec<AccountSummary>>(data) {
			Ok(found) => Reach::Read(found.iter().take(SHOWN).map(row).collect()),
			Err(error) => Reach::Unreachable(format!(
				"The main site answered with something that isn't a list of accounts: {error}"
			)),
		},
		// A main site without operators has no such route.
		Err(Failure::NotFound) => Reach::NotOperator,
		Err(failure) => failure.reach(&here),
	};
	let page = Page::Users(Box::new(Users {
		search,
		rows,
		note: gate.preferences.note("users-support"),
		drawer: list_drawer(&path),
	}));

	render(&admin, &gate, &headers, page, query.workings).await
}

async fn user_page(
	Extension(admin): Extension<Admin>,
	me: Option<SignedIn>,
	headers: HeaderMap,
	Path(id): Path<String>,
	Query(query): Query<PageQuery>,
) -> Response {
	let gate = match server::gate(&admin, me.clone(), &headers).await {
		Ok(gate) => gate,
		Err(response) => return response,
	};
	let Some(me) = me else {
		return server::failure("the gate let someone signed out through");
	};
	let Ok(account_id) = leptoskit_db::Id::<leptoskit_auth::Account>::parse(&id) else {
		return server::not_found();
	};
	let id = account_id.to_string();
	let here = user_href(&id);
	let (name, account) = match call(
		&admin,
		&me,
		"GET",
		&format!("/auth/operator/accounts/{id}"),
		None,
	)
	.await
	{
		Ok(data) => match serde_json::from_value::<AccountOverview>(data) {
			Ok(overview) => {
				let email = overview.emails.first().map(|email| email.email.as_str());
				(
					name_of(email, &id),
					Reach::Read(Box::new(account(&overview))),
				)
			}
			Err(error) => (
				id.clone(),
				Reach::Unreachable(format!(
					"The main site answered with something that isn't an account: {error}"
				)),
			),
		},
		Err(Failure::NotFound) => return server::not_found(),
		Err(failure) => (id.clone(), failure.reach(&here)),
	};
	let page = Page::User(Box::new(User {
		drawer: user_drawer(&id),
		id,
		name,
		account,
	}));

	render(&admin, &gate, &headers, page, query.workings).await
}

/// What a page sends with an action.
#[derive(Debug, Default, Deserialize)]
struct ActRequest {
	/// Why, for `disable`.
	#[serde(default)]
	reason: String,
	/// For how many days, for `disable`; until enabled without.
	#[serde(default)]
	days: Option<u32>,
	/// The account's name as typed, for `delete`.
	#[serde(default)]
	confirm: String,
}

/// `POST {BASE}/api/users/{id}/{action}`: one of the operator's actions,
/// sent to the main site once the admin's own sign-in is fresh. Answers
/// `{href}` where the page goes next, `{error: "fresh_sign_in", sign_in}`
/// when the operator must sign in again first, or `{error, message}`.
async fn act(
	Extension(admin): Extension<Admin>,
	me: Option<SignedIn>,
	Path((id, action)): Path<(String, String)>,
	Json(request): Json<ActRequest>,
) -> Response {
	let me = match server::api_gate(&admin, me).await {
		Ok((me, _)) => me,
		Err(response) => return response,
	};
	let Ok(account_id) = leptoskit_db::Id::<leptoskit_auth::Account>::parse(&id) else {
		return server::problem(
			StatusCode::NOT_FOUND,
			"not_found",
			"There's no such account.",
		);
	};
	let id = account_id.to_string();
	let here = user_href(&id);

	if !matches!(
		action.as_str(),
		"disable" | "enable" | "unlock" | "reset-two-step" | "delete" | "impersonate"
	) {
		return server::problem(
			StatusCode::NOT_FOUND,
			"unknown_action",
			"Support can't do that to an account.",
		);
	}

	if !admin.signed_in_within(&me, crate::FRESH_SIGN_IN) {
		return fresh_sign_in(&here);
	}

	let route = format!("/auth/operator/accounts/{id}");
	let body = match action.as_str() {
		"disable" => {
			let reason = request.reason.trim();

			if reason.is_empty() {
				return server::problem(
					StatusCode::BAD_REQUEST,
					"reason",
					"Say why, for other operators. Nothing changed.",
				);
			}

			let until = request
				.days
				.filter(|days| (1..=LONGEST_DISABLE).contains(days))
				.map(|days| leptoskit_db::now() + chrono::TimeDelta::days(i64::from(days)));
			Some(json!({ "reason": reason, "until": until }))
		}
		"delete" => {
			let overview = match call(&admin, &me, "GET", &route, None).await {
				Ok(data) => serde_json::from_value::<AccountOverview>(data).ok(),
				Err(failure) => return refused(failure, &here),
			};
			let expected = overview
				.and_then(|overview| overview.emails.first().map(|email| email.email.clone()))
				.unwrap_or_else(|| id.clone());

			if request.confirm.trim() != expected {
				return server::problem(
					StatusCode::BAD_REQUEST,
					"confirmation",
					&format!("Type {expected} exactly to delete it. Nothing was deleted."),
				);
			}

			None
		}
		_ => None,
	};
	let answer = call(
		&admin,
		&me,
		"POST",
		&format!("{route}/{action}"),
		Some(&body.unwrap_or_else(|| json!({}))),
	)
	.await;

	match answer {
		Ok(data) if action == "impersonate" => match data["url"].as_str() {
			Some(url) if url.starts_with(&admin.inner().main_site.issuer) => {
				server::no_store(Json(json!({ "href": url })).into_response())
			}
			_ => server::problem(
				StatusCode::BAD_GATEWAY,
				"main_site",
				"The main site didn't give a link to its own pages. Nothing changed.",
			),
		},
		Ok(_) if action == "delete" => {
			server::no_store(Json(json!({ "href": format!("{BASE}/users") })).into_response())
		}
		Ok(_) => server::no_store(Json(json!({ "href": here })).into_response()),
		Err(failure) => refused(failure, &here),
	}
}

/// The answer that sends the page for a fresh sign-in, back to `here`.
fn fresh_sign_in(here: &str) -> Response {
	let sign_in = crate::fresh::path(here).unwrap_or_else(|| format!("{BASE}/"));
	server::no_store(
		(
			StatusCode::FORBIDDEN,
			Json(json!({
				"error": FRESH_SIGN_IN,
				"sign_in": sign_in,
				"message": "Sign in again at the main site first: changes need a sign-in from \
							the last five minutes.",
			})),
		)
			.into_response(),
	)
}

/// What an action answers when the main site didn't do it.
fn refused(failure: Failure, here: &str) -> Response {
	match failure {
		Failure::Fresh | Failure::SignInAgain => fresh_sign_in(here),
		Failure::NotConfigured => server::problem(
			StatusCode::FORBIDDEN,
			"not_configured",
			"The admin doesn't ask the main site for `operate`, so it can't act on accounts.",
		),
		Failure::NotOperator => server::problem(
			StatusCode::FORBIDDEN,
			"not_operator",
			"The main site says your account isn't one of its operators. Nothing changed.",
		),
		Failure::NotFound => server::problem(
			StatusCode::NOT_FOUND,
			"not_found",
			"There's no such account.",
		),
		Failure::Refused(message) => server::problem(
			StatusCode::CONFLICT,
			"refused",
			&format!("{message} Nothing changed."),
		),
		Failure::Unreachable(message) => {
			server::problem(StatusCode::BAD_GATEWAY, "main_site", &message)
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn every_kind_of_activity_reads_as_a_sentence() {
		assert_eq!(what(EventKind::SignedIn, None), "Signed in");
		assert_eq!(
			what(EventKind::PasskeyAdded, Some("1Password")),
			"Added the passkey 1Password"
		);
		assert_eq!(what(EventKind::PasskeyAdded, Some(" ")), "Added a passkey");
		assert_eq!(
			what(EventKind::Impersonated, None),
			"Support signed in as them"
		);
	}

	#[test]
	fn a_device_says_what_it_can() {
		assert_eq!(
			device_name(
				Some("Chrome"),
				Some("131"),
				Some("macOS"),
				DeviceKind::Desktop
			),
			"Chrome 131 on macOS"
		);
		assert_eq!(device_name(None, None, None, DeviceKind::Phone), "A phone");
		assert_eq!(device_name(None, None, Some("iOS"), DeviceKind::App), "iOS");
	}

	#[test]
	fn a_search_goes_into_the_address_whole() {
		assert_eq!(encode("ada@example.com"), "ada%40example.com");
		assert_eq!(encode("a b&c"), "a%20b%26c");
	}
}
