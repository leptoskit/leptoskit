//! A test notification, to the caller's own devices and nobody else's.
//!
//! The control plane decides who it goes to: the app's account that has
//! confirmed one of the addresses the caller has confirmed here. It asks
//! the app for that account as the console's user pages do
//! ([`super::users`]), then asks the environment's notifications service
//! for a test send to it, signed with the tenant's token. The caller names
//! an environment and nothing else, so there is no one else to name.
//!
//! What it finds on the way is the answer: the first step that failed, and
//! what to do about it. No address, token or device credential is logged.

use http::Method;
use http::StatusCode;
use leptoskit_auth::Account;
use leptoskit_auth::AccountOverview;
use leptoskit_auth::AccountSummary;
use leptoskit_auth::ErrorResponse;
use leptoskit_auth::PlatformOperation;
use leptoskit_db::Id;
use leptoskit_rpc as rpc;
use serde::Deserialize;
use uuid::Uuid;

use super::audit;
use super::audit::Actor;
use super::authorize;
use super::identity::client;
use super::notifications;
use super::projects::environment;
use super::services;
use super::test_mcp::actor_display_name;
use super::test_mcp::sign_platform_token;
use super::users::AppAnswer;
use super::users::AppCall;
use super::users::AppDoor;
use super::users::SharedAppRoutes;
use crate::access::Permission;
use crate::notifications::FailedTestStep;
use crate::notifications::ProviderProblem;
use crate::notifications::SERVICE;
use crate::notifications::TenantState;
use crate::notifications::TestStep;
use crate::notifications::TestedDevice;
use crate::notifications::TestedNotification;
use crate::notifications::test_send;
use crate::release::service_prefix;
use crate::tables::Environment;
use crate::tables::Placement;

/// The most of the caller's own addresses the app is asked about.
const MAX_ADDRESSES: usize = 5;

/// The longest text taken from a service's refusal, in characters.
const MAX_REFUSAL_LEN: usize = 300;

/// A step that failed, or an error of the control plane's own.
enum Stop {
	Failed(FailedTestStep),
	Error(rpc::Error),
}

impl From<rpc::Error> for Stop {
	fn from(error: rpc::Error) -> Self {
		Self::Error(error)
	}
}

impl From<leptoskit_db::DbError> for Stop {
	fn from(error: leptoskit_db::DbError) -> Self {
		Self::Error(error.into())
	}
}

fn failed(step: TestStep, reason: impl Into<String>) -> Stop {
	Stop::Failed(FailedTestStep {
		step,
		reason: reason.into(),
	})
}

/// The body of [`test_notification`](crate::notifications::test_notification).
pub(crate) async fn test(
	cx: &rpc::ActionCx,
	organization: &str,
	project: &str,
	environment_name: &str,
) -> rpc::Result<TestedNotification> {
	let db = services(cx.context())?.db();
	let (access, project) = authorize::project(
		db,
		cx.context(),
		organization,
		project,
		Permission::ManageUsers,
	)
	.await?;
	let environment = environment(db, &project, environment_name).await?;
	audit::record(
		db,
		&Actor::from(&access.caller),
		"notifications.test",
		Some(access.organization.id),
		Some(project.id),
		Some(environment.name.clone()),
		&client(cx.context()),
	)
	.await?;

	match send(cx, &access.caller, &environment).await {
		Ok(devices) => Ok(TestedNotification {
			failed: none_accepted(&devices),
			devices,
		}),
		Err(Stop::Failed(step)) => Ok(TestedNotification {
			failed: Some(step),
			devices: Vec::new(),
		}),
		Err(Stop::Error(error)) => Err(error),
	}
}

/// Every device's outcome, once each step before the providers has passed.
async fn send(
	cx: &rpc::ActionCx,
	caller: &super::identity::Caller,
	environment: &Environment,
) -> Result<Vec<TestedDevice>, Stop> {
	let services = services(cx.context())?;
	let db = services.db();
	let environment_id = environment.id;
	let tenant = notifications::for_environment(db, environment_id)
		.await?
		.ok_or_else(|| {
			failed(
				TestStep::Service,
				"this environment has no hosted notifications: add [services.notifications] with \
				 crate = \"leptoskit_notifications\" to leptoskit.toml, and deploy",
			)
		})?;

	if let Some(reason) = not_serving(&notifications::state(&tenant)) {
		return Err(failed(TestStep::Service, reason));
	}

	let placement = Placement::query()
		.filter(|row| row.environment_id.eq(environment_id) & row.removing.eq(false))
		.first(db)
		.await?
		.ok_or_else(|| {
			failed(
				TestStep::Service,
				"nothing has shipped to this environment yet",
			)
		})?;
	let (idp, apps) = services.app_bridge().ok_or_else(|| {
		rpc::Error::conflict("platform_unavailable: this cloud can't reach its apps")
	})?;
	let token = sign_platform_token(
		idp,
		environment,
		caller.account(),
		&actor_display_name(db, caller).await,
		PlatformOperation::Read,
		None,
		None,
	)
	.await
	.map_err(rpc::Error::server)?;
	let app = App {
		apps,
		origin: format!("https://{}", placement.hostname),
		token,
	};
	let person = account_of(&app, &confirmed_addresses(db, caller.account()).await?).await?;
	let answer = apps
		.send(AppCall {
			door: AppDoor::Service,
			method: Method::POST,
			url: format!("{}{}rpc/send_test", app.origin, service_prefix(SERVICE)),
			token: notifications::app_token(db, &services.shipping().vault, &tenant).await?,
			body: Some(test_send(person).to_string().into_bytes()),
		})
		.await
		.map_err(|_| {
			failed(
				TestStep::Send,
				"the notifications service didn't answer; try again in a minute",
			)
		})?;

	devices_of(&answer, &notifications::problems(&tenant))
}

/// Why a tenant in `state` can't send, or `None` when it's served.
fn not_serving(state: &TenantState) -> Option<String> {
	match state {
		TenantState::Serving => None,
		TenantState::Pending => {
			Some("no deployment that uses notifications has been applied yet".to_owned())
		}
		TenantState::Unused => Some(
			"the live deployment doesn't declare [services.notifications]: add it and deploy"
				.to_owned(),
		),
		TenantState::Waiting => Some(
			"the notifications service is still picking up the latest settings; try again in a \
			 minute"
				.to_owned(),
		),
		TenantState::Failed { reason } => {
			Some(format!("the notifications service can't start: {reason}"))
		}
		TenantState::Removing => Some("the environment is being deleted".to_owned()),
	}
}

/// The addresses `account` has confirmed here, its main one first.
async fn confirmed_addresses(
	db: &impl leptoskit_db::Read,
	account: Id<Account>,
) -> leptoskit_db::Result<Vec<String>> {
	let mut rows = leptoskit_auth::EmailAddress::query()
		.filter(|row| row.account_id.eq(account) & row.verified_at.is_not_null())
		.all(db)
		.await?;
	rows.sort_by_key(|row| !row.is_primary);
	Ok(rows
		.iter()
		.take(MAX_ADDRESSES)
		.map(|row| row.address.to_string())
		.collect())
}

/// The app's own operator routes, read with one signed token.
struct App<'a> {
	apps: &'a SharedAppRoutes,
	origin: String,
	token: String,
}

impl App<'_> {
	async fn read<T: for<'de> Deserialize<'de>>(&self, url: reqwest::Url) -> Result<T, Stop> {
		let silent = || {
			failed(
				TestStep::Account,
				"the app didn't answer when asked for your account; try again in a minute",
			)
		};
		let answer = self
			.apps
			.send(AppCall {
				door: AppDoor::Operator,
				method: Method::GET,
				url: url.into(),
				token: self.token.clone(),
				body: None,
			})
			.await
			.map_err(|_| silent())?;

		if (200..300).contains(&answer.status) {
			return serde_json::from_slice(&answer.body).map_err(|_| silent());
		}

		// As `users::answered` tells them apart: no such route, or one that
		// saw no session, is an app without the platform's routes.
		let refusal = serde_json::from_slice::<ErrorResponse>(&answer.body).ok();
		let closed = match &refusal {
			None => answer.status == 404,
			Some(refusal) => answer.status == 401 && refusal.error == "signed_out",
		};

		Err(if closed {
			failed(
				TestStep::Account,
				"the live release can't say which account is yours: it needs `[auth]` and the \
				 `auth-platform` feature of `leptoskit`, so ship it again with them",
			)
		} else {
			silent()
		})
	}

	fn url(&self, path: &str) -> Result<reqwest::Url, Stop> {
		reqwest::Url::parse(&format!("{}/auth/operator/{path}", self.origin))
			.map_err(|error| Stop::Error(rpc::Error::server(error.to_string())))
	}
}

/// The app's account whose main address is one of `addresses`, and has
/// confirmed it. An address it only claims is nobody's proof, and a search
/// also answers other people's accounts whose address contains it.
async fn account_of(app: &App<'_>, addresses: &[String]) -> Result<Uuid, Stop> {
	for address in addresses {
		let mut search = app.url("accounts")?;
		search.query_pairs_mut().append_pair("q", address);
		let found: Vec<AccountSummary> = app.read(search).await?;
		let Some(account) = found.into_iter().find(|account| {
			account
				.email
				.as_ref()
				.is_some_and(|email| email.to_string() == *address)
		}) else {
			continue;
		};
		let overview: AccountOverview = app
			.read(app.url(&format!("accounts/{}", account.id))?)
			.await?;

		if overview.id == account.id
			&& overview
				.emails
				.iter()
				.any(|email| email.email == *address && email.verified_at.is_some())
		{
			return Ok(account.id.uuid());
		}
	}

	Err(failed(
		TestStep::Account,
		match addresses {
			[] => "your LeptosKit Cloud account has no confirmed email address to find your \
			       account in the app by"
				.to_owned(),
			_ => format!(
				"the app has no account with your confirmed address ({}): sign up in the app with \
				 it, or add the address you use there to your LeptosKit Cloud account",
				addresses.join(", ")
			),
		},
	))
}

/// One device's outcome, as the service's `TestSendOutcome` has it.
#[derive(Deserialize)]
struct Outcome {
	platform: String,
	state: String,
	#[serde(default)]
	reason: Option<String>,
}

fn devices_of(answer: &AppAnswer, problems: &[ProviderProblem]) -> Result<Vec<TestedDevice>, Stop> {
	if answer.status != StatusCode::OK.as_u16() {
		return Err(refusal(answer));
	}

	let outcomes: Vec<Outcome> = serde_json::from_slice(&answer.body).map_err(|_| {
		failed(
			TestStep::Send,
			"the notifications service gave an answer the cloud can't read",
		)
	})?;

	if outcomes.is_empty() {
		return Err(failed(
			TestStep::Device,
			"you have no device with notifications on in this app: open it on the device, sign \
			 in, turn notifications on there, and run this again",
		));
	}

	Ok(outcomes
		.into_iter()
		.map(|outcome| {
			let accepted = outcome.state == "accepted";

			TestedDevice {
				reason: (!accepted)
					.then(|| why(&outcome.platform, outcome.reason.as_deref(), problems)),
				accepted,
				platform: outcome.platform,
			}
		})
		.collect())
}

/// What the service's refusal says went wrong.
fn refusal(answer: &AppAnswer) -> Stop {
	let text = String::from_utf8_lossy(&answer.body);

	match answer.status {
		// Its own words: pushes are paused, or none of its providers works.
		400 => failed(
			TestStep::Provider,
			rpc::FnError::from_wire(&text)
				.message()
				.chars()
				.take(MAX_REFUSAL_LEN)
				.collect::<String>(),
		),
		401 | 403 => failed(
			TestStep::Send,
			"the notifications service refused the app's token: deploy again, which gives both \
			 the same one",
		),
		404 => failed(
			TestStep::Send,
			"the notifications service has no address on this environment's hostname: set public = \
			 true under [services.notifications], and deploy",
		),
		status => failed(
			TestStep::Send,
			format!(
				"the notifications service answered with an error ({status}); try again in a minute"
			),
		),
	}
}

/// Why a device got nothing, and what to do about it.
fn why(platform: &str, reason: Option<&str>, problems: &[ProviderProblem]) -> String {
	match reason {
		None => "the provider didn't take it just now; try again in a minute".to_owned(),
		Some("transport_unavailable") => problems
			.iter()
			.find(|problem| problem.provider == platform)
			.map_or_else(
				|| {
					format!(
						"{platform} isn't set up for this environment: `lk cloud notifications` \
						 lists what is"
					)
				},
				|problem| problem.reason.clone(),
			),
		// A browser, or an Android phone in an app without Firebase.
		Some("operator_configuration") if platform == "web_push" => {
			"the push service refused the app's web push key: this device may have enrolled with an \
			 older one, so turn notifications off and on again on it"
				.to_owned()
		}
		Some("operator_configuration") => format!(
			"{platform} refused the app's own credentials: check that its settings are for this \
			 app, and for the same Firebase project or Apple environment as this build"
		),
		Some(
			"unregistered" | "endpoint_unavailable" | "endpoint_revoked" | "subscription_unusable",
		) => "its registration has ended: open the app on it and turn notifications on again"
			.to_owned(),
		Some(other) => format!("the provider didn't take it ({other})"),
	}
}

/// The step to name when no device's provider took the push.
fn none_accepted(devices: &[TestedDevice]) -> Option<FailedTestStep> {
	if devices.iter().any(|device| device.accepted) {
		return None;
	}

	Some(FailedTestStep {
		step: TestStep::Provider,
		reason: "no provider took the push for any of your devices".to_owned(),
	})
}
