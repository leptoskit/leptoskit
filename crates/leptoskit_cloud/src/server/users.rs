//! An app's users, for its project's team: the console's calls to
//! [`OPERATOR_PATH`] passed on to the environment's own `/auth/operator`
//! routes, with a token the control plane signs for that environment, that
//! one operation and the person. See [`crate::users`].
//!
//! The order of the checks is [`authorize`]'s: whether the caller can see
//! the project, then the environment, then whether their role allows the
//! operation there. Then a change needs a recent sign-in, and signing in as
//! someone in production a reason. An API token with the `users` scope
//! reads, and changes nothing, since it never signed in. Each change is in the audit log before
//! it is passed on, so none is ever without its entry; the app's own
//! activity says whether it was done. Nothing the app answers is kept or
//! logged here.

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use http::HeaderValue;
use http::Method;
use http::StatusCode;
use http::header;
use leptoskit_auth::Auth;
use leptoskit_auth::AuthError;
use leptoskit_auth::ErrorResponse;
use leptoskit_auth::ImpersonationLink;
use leptoskit_auth::PLATFORM_HEADER;
use leptoskit_auth::PLATFORM_TOKEN_TYPE;
use leptoskit_auth::PlatformClaims;
use leptoskit_auth::PlatformOperation;
use leptoskit_auth::SignedIn;
use leptoskit_axum::axum::Json;
use leptoskit_axum::axum::Router;
use leptoskit_axum::axum::body::Body;
use leptoskit_axum::axum::extract::Path;
use leptoskit_axum::axum::extract::Request;
use leptoskit_axum::axum::extract::State;
use leptoskit_axum::axum::response::IntoResponse;
use leptoskit_axum::axum::response::Response;
use leptoskit_axum::axum::routing::get;
use leptoskit_db::Timestamp;
use leptoskit_idp::Idp;
use leptoskit_rpc as rpc;
use leptoskit_rpc::server::Identify;
use serde::Deserialize;
use uuid::Uuid;

use super::Services;
use super::audit;
use super::audit::Actor;
use super::authorize;
use super::identity::CloudIdentify;
use super::identity::client;
use crate::access::Permission;
use crate::projects::EnvironmentKind;
use crate::tables::Placement;
use crate::users::ImpersonationReason;
pub use crate::users::OPERATOR_PATH;
use crate::users::REASON_LENGTH;

/// How recently someone must have proved who they are to change a user:
/// five minutes, as the app's own auth asks of its operators.
const PROOF_WINDOW: Duration = Duration::from_mins(5);

/// How long a token lives, in seconds: two minutes.
const TOKEN_LIFETIME: i64 = 2 * 60;

/// The longest name a token gives the person, in characters, as the app
/// keeps it.
const NAME_LENGTH: usize = 100;

/// The largest body a call may send: a setup link's request is the
/// largest, and small.
const BODY_LIMIT: usize = 64 * 1024;

/// The largest answer taken from an app: an account's overview is the
/// largest.
const ANSWER_LIMIT: usize = 4 * 1024 * 1024;

/// How long an app has to answer, including starting up when it sleeps.
const APP_TIMEOUT: Duration = Duration::from_secs(30);

/// What takes a call on an app's hostname, which says how its token is
/// sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppDoor {
	/// The app's operator routes: a token the control plane signed, in
	/// [`PLATFORM_HEADER`].
	Operator,
	/// A service of the app's: the token the app itself calls it with, as a
	/// bearer token.
	Service,
}

/// One call the control plane makes to an app's own routes, or to one of
/// its services.
pub struct AppCall {
	pub door: AppDoor,
	pub method: Method,
	/// Such as
	/// `https://notes-acme.apps.leptoskit.dev/auth/operator/accounts?q=ana`.
	pub url: String,
	/// The token `door` takes.
	pub token: String,
	/// A JSON body.
	pub body: Option<Vec<u8>>,
}

impl fmt::Debug for AppCall {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter
			.debug_struct("AppCall")
			.field("door", &self.door)
			.field("method", &self.method)
			.field("url", &self.url)
			.field("token", &"[redacted]")
			.finish_non_exhaustive()
	}
}

/// What an app answered: its status and body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppAnswer {
	pub status: u16,
	pub body: Vec<u8>,
}

/// What [`AppRoutes::send`] returns: the answer, or why there was none,
/// which only the server's own logs may see.
pub type AppFuture<'a> = Pin<Box<dyn Future<Output = Result<AppAnswer, String>> + Send + 'a>>;

/// Something that reaches apps' own routes.
pub trait AppRoutes: Send + Sync + fmt::Debug {
	/// Sends `call`, with its token as [`AppCall::door`] takes it.
	fn send(&self, call: AppCall) -> AppFuture<'_>;
}

/// An [`AppRoutes`] the control plane shares.
pub type SharedAppRoutes = Arc<dyn AppRoutes>;

/// Apps reached over the network, following no redirects, waiting
/// [`APP_TIMEOUT`] at most, and taking [`ANSWER_LIMIT`] bytes at most.
#[derive(Clone, Debug)]
pub struct AppRoutesOverHttps {
	client: reqwest::Client,
}

impl AppRoutesOverHttps {
	/// The network.
	///
	/// # Errors
	///
	/// When the HTTP client can't be made.
	pub fn new() -> Result<Self, String> {
		let client = reqwest::Client::builder()
			.timeout(APP_TIMEOUT)
			.redirect(reqwest::redirect::Policy::none())
			.build()
			.map_err(|_| "can't make an HTTP client".to_owned())?;
		Ok(Self { client })
	}
}

impl AppRoutes for AppRoutesOverHttps {
	fn send(&self, call: AppCall) -> AppFuture<'_> {
		Box::pin(async move {
			let mut request = self
				.client
				.request(call.method, &call.url)
				.header(header::ACCEPT, "application/json");
			request = match call.door {
				AppDoor::Operator => request.header(PLATFORM_HEADER, call.token),
				AppDoor::Service => request.bearer_auth(call.token),
			};

			if let Some(body) = call.body {
				request = request
					.header(header::CONTENT_TYPE, "application/json")
					.body(body);
			}

			let mut response = request
				.send()
				.await
				.map_err(|error| format!("the app didn't answer: {error}"))?;
			let status = response.status().as_u16();
			let mut body = Vec::new();

			while let Some(chunk) = response
				.chunk()
				.await
				.map_err(|error| format!("the app's answer broke off: {error}"))?
			{
				if body.len() + chunk.len() > ANSWER_LIMIT {
					return Err("the app's answer is too large".to_owned());
				}

				body.extend_from_slice(&chunk);
			}

			Ok(AppAnswer { status, body })
		})
	}
}

/// The routes, for the control plane's router, which layers sign-in
/// around them.
pub(crate) fn router(users: Users) -> Router {
	Router::new()
		.route(OPERATOR_PATH, get(pass).post(pass))
		.with_state(users)
}

/// What passing calls on needs.
#[derive(Clone)]
pub(crate) struct Users {
	inner: Arc<Inner>,
}

struct Inner {
	identify: CloudIdentify,
	services: Services,
	auth: Auth,
	idp: Idp,
	apps: SharedAppRoutes,
}

impl Users {
	pub(crate) fn new(
		identify: CloudIdentify,
		services: Services,
		auth: Auth,
		idp: Idp,
		apps: SharedAppRoutes,
	) -> Self {
		Self {
			inner: Arc::new(Inner {
				identify,
				services,
				auth,
				idp,
				apps,
			}),
		}
	}
}

/// The organisation, project and environment a call names, and the app's
/// route under `/auth/operator/`.
#[derive(Deserialize)]
struct At {
	organization: String,
	project: String,
	environment: String,
	path: String,
}

async fn pass(State(users): State<Users>, Path(at): Path<At>, request: Request) -> Response {
	let mut response = users
		.pass(at, request)
		.await
		.unwrap_or_else(|refusal| *refusal.0);
	// Nobody's users stay in a cache.
	response
		.headers_mut()
		.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
	response
}

impl Users {
	async fn pass(&self, at: At, request: Request) -> Result<Response, Refusal> {
		let Some(call) = Call::parse(request.method(), &at.path) else {
			return Err(refused(
				StatusCode::NOT_FOUND,
				"not_found",
				"there's no such operator route",
			)
			.into());
		};
		let (parts, body) = request.into_parts();
		let identity = self
			.inner
			.identify
			.identify(&parts)
			.await
			.map_err(|error| from_rpc(&error))?;
		let context = identity.context;
		let db = self.inner.services.db();
		let (access, project) = authorize::project(
			db,
			&context,
			&at.organization,
			&at.project,
			Permission::ViewUsers,
		)
		.await
		.map_err(|error| from_rpc(&error))?;
		let environment = super::projects::environment(db, &project, &at.environment)
			.await
			.map_err(|error| from_rpc(&error))?;
		access
			.require(call.permission(environment.kind))
			.map_err(|error| from_rpc(&error))?;

		let acting = match access.caller.token() {
			// The `users` scope reads and changes nothing: a change needs a
			// recent sign-in, which a token never has. Its role check above
			// already refused one.
			Some(_) if call.changes() => {
				return Err(from_rpc(&authorize::person_required("change an app's users")).into());
			}

			Some(token) => Acting {
				account: token.created_by,
				token: Some(token.name.clone()),
				// It proves nothing about a person, so it says nobody
				// signed in: the app's own check refuses any change.
				auth_time: 0,
			},
			None => {
				let me = context
					.get::<SignedIn>()
					.ok_or_else(|| AuthError::SignedOut.into_response())?;
				let proved_at = if call.changes() {
					self.fresh(me).await?
				} else {
					proved_at(me)
				};

				Acting {
					account: me.account,
					token: None,
					auth_time: proved_at.timestamp(),
				}
			}
		};

		let body = leptoskit_axum::axum::body::to_bytes(body, BODY_LIMIT)
			.await
			.map_err(|_| {
				refused(
					StatusCode::PAYLOAD_TOO_LARGE,
					"invalid",
					"the request is too large",
				)
			})?;
		let reason = call.reason(&body, environment.kind)?;
		let environment_id = environment.id;
		let placement = Placement::query()
			.filter(|row| row.environment_id.eq(environment_id) & row.removing.eq(false))
			.first(db)
			.await
			.map_err(|error| from_rpc(&error.into()))?
			.ok_or_else(|| {
				refused(
					StatusCode::CONFLICT,
					"not_shipped",
					format!(
						"nothing has shipped to `{}` yet, so its app has no users to show",
						environment.name
					),
				)
			})?;

		if call.changes() {
			let mut target = format!("{}: {}", environment.name, call.target);

			if let Some(reason) = &reason {
				target.push_str("; reason: ");
				target.push_str(reason);
			}

			audit::record(
				db,
				&Actor::from(&access.caller),
				call.action,
				Some(access.organization.id),
				Some(project.id),
				Some(target),
				&client(&context),
			)
			.await
			.map_err(|error| from_rpc(&error.into()))?;
		}

		let token = self
			.token(
				&acting,
				environment.id.to_string(),
				environment.kind,
				environment.name.clone(),
				&call,
				reason,
			)
			.await?;
		let query = parts
			.uri
			.query()
			.filter(|_| call.operation == PlatformOperation::Read)
			.map_or_else(String::new, |query| format!("?{query}"));
		let sends_body = parts.method == Method::POST
			&& call.operation != PlatformOperation::Impersonate
			&& !body.is_empty();
		let answer = self
			.inner
			.apps
			.send(AppCall {
				door: AppDoor::Operator,
				method: parts.method.clone(),
				url: format!(
					"https://{}/auth/operator/{}{query}",
					placement.hostname, call.path
				),
				token,
				body: sends_body.then(|| body.to_vec()),
			})
			.await
			.map_err(|_| unavailable(&environment.name))?;

		Ok(answered(
			answer,
			&placement.hostname,
			&environment.name,
			&call,
		))
	}

	/// When the person proved who they are, if that was recently enough to
	/// change someone's account: signed in within [`PROOF_WINDOW`], or
	/// stepped up within it. Otherwise what they must do first: step up
	/// with their second factor, or, with none, sign in again.
	async fn fresh(&self, me: &SignedIn) -> Result<Timestamp, Refusal> {
		if me.authenticated_within(PROOF_WINDOW) || me.stepped_up_within(PROOF_WINDOW) {
			return Ok(proved_at(me));
		}

		let status = self
			.inner
			.auth
			.mfa_status(me.account)
			.await
			.map_err(IntoResponse::into_response)?;

		Err(if status.totp || status.passkeys > 0 {
			AuthError::StepUpRequired.into_response().into()
		} else {
			AuthError::Reauthenticate.into_response().into()
		})
	}

	/// The token for `call`, for the environment `audience`, naming the
	/// person by their address.
	async fn token(
		&self,
		acting: &Acting,
		audience: String,
		environment_kind: EnvironmentKind,
		environment_name: String,
		call: &Call,
		reason: Option<String>,
	) -> Result<String, Refusal> {
		let db = self.inner.services.db();
		let person = super::primary_email(db, acting.account)
			.await
			.map_err(|error| from_rpc(&error.into()))?
			.map_or_else(|| format!("account {}", acting.account), String::from);

		let name = match &acting.token {
			Some(token) => format!("API token {token} of {person}"),
			None => person,
		}
		.chars()
		.take(NAME_LENGTH)
		.collect();
		let now = leptoskit_db::now().timestamp();
		let claims = PlatformClaims {
			iss: self.inner.idp.issuer().to_owned(),
			aud: audience,
			sub: acting.account.to_string(),
			name,
			iat: now,
			exp: now + TOKEN_LIFETIME,
			auth_time: acting.auth_time,
			jti: super::secret::random_hex(16).map_err(|_| server_error())?,
			operation: call.operation,
			reason,
			env_kind: Some(match environment_kind {
				EnvironmentKind::Production => leptoskit_auth::TestEnvironmentKind::Production,
				EnvironmentKind::Staging => leptoskit_auth::TestEnvironmentKind::Staging,
				EnvironmentKind::Preview => leptoskit_auth::TestEnvironmentKind::Preview,
			}),
			env_name: Some(environment_name),
			test_policy: None,
		};

		let claims = serde_json::to_value(&claims).map_err(|_| server_error())?;
		Ok(self
			.inner
			.idp
			.sign_jwt(PLATFORM_TOKEN_TYPE, &claims)
			.await
			.map_err(|_| server_error())?)
	}
}

/// Who a call acts for, as the app's token names them.
struct Acting {
	/// The person: the one signed in, or the one who made the API token.
	account: leptoskit_db::Id<leptoskit_auth::Account>,
	/// The API token's name, for a token's call.
	token: Option<String>,
	/// When the person last proved who they are, in seconds since the
	/// epoch: never (0) for a token.
	auth_time: i64,
}

/// When `me` last proved who they are: their sign-in, or their latest
/// step-up while it counts.
fn proved_at(me: &SignedIn) -> Timestamp {
	match me.mfa_at {
		Some(at) if me.stepped_up_within(PROOF_WINDOW) => at.max(me.authenticated_at),
		_ => me.authenticated_at,
	}
}

/// One call to the app's `/auth/operator` routes, as checked: its
/// operation, and its route rebuilt from IDs that parsed, so nothing else
/// reaches the app.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Call {
	operation: PlatformOperation,
	/// Under `/auth/operator/`, such as `accounts/<id>/disable`.
	path: String,
	/// What the audit log calls a change, such as `user.disable`.
	action: &'static str,
	/// What a change is done to, for the audit log, such as
	/// `account <id>`.
	target: String,
}

impl Call {
	/// The call `method` and `path` make, if they name one of the app's
	/// operator routes.
	fn parse(method: &Method, path: &str) -> Option<Self> {
		let id = |segment: &str| segment.parse::<Uuid>().ok().map(|id| id.to_string());
		let read = |path: String| Self {
			operation: PlatformOperation::Read,
			path,
			action: "",
			target: String::new(),
		};
		let segments: Vec<&str> = path.split('/').collect();

		if *method == Method::GET {
			return match segments.as_slice() {
				["summary"] => Some(read("summary".to_owned())),
				["accounts"] => Some(read("accounts".to_owned())),
				["accounts", account] => Some(read(format!("accounts/{}", id(account)?))),
				["accounts", account, "activity"] => {
					Some(read(format!("accounts/{}/activity", id(account)?)))
				}
				["organizations"] => Some(read("organizations".to_owned())),
				["organizations", organization] => {
					Some(read(format!("organizations/{}", id(organization)?)))
				}
				_ => None,
			};
		}

		if *method != Method::POST {
			return None;
		}

		match segments.as_slice() {
			["accounts", account, action] => {
				let account = id(account)?;
				let (operation, audit) = match *action {
					"disable" => (PlatformOperation::Disable, "user.disable"),
					"enable" => (PlatformOperation::Enable, "user.enable"),
					"unlock" => (PlatformOperation::Unlock, "user.unlock"),
					"reset-two-step" => (PlatformOperation::ResetTwoStep, "user.reset_two_step"),
					"sign-out" => (PlatformOperation::SignOut, "user.sign_out"),
					"delete" => (PlatformOperation::Delete, "user.delete"),
					"impersonate" => (PlatformOperation::Impersonate, "user.impersonate"),
					_ => return None,
				};

				Some(Self {
					operation,
					path: format!("accounts/{account}/{action}"),
					action: audit,
					target: format!("account {account}"),
				})
			}
			[
				"organizations",
				organization,
				"members",
				account,
				action @ ("role" | "remove"),
			] => {
				let organization = id(organization)?;
				let account = id(account)?;
				Some(Self {
					operation: PlatformOperation::ManageMembers,
					path: format!("organizations/{organization}/members/{account}/{action}"),
					action: if *action == "role" {
						"user_organization.set_role"
					} else {
						"user_organization.remove_member"
					},

					target: format!("organization {organization} member {account}"),
				})
			}
			["organizations", organization, "setup-link"] => {
				let organization = id(organization)?;
				Some(Self {
					operation: PlatformOperation::ManageSetupLinks,
					path: format!("organizations/{organization}/setup-link"),
					action: "user_organization.setup_link",
					target: format!("organization {organization}"),
				})
			}
			["organizations", organization, "setup-link", "revoke"] => {
				let organization = id(organization)?;
				Some(Self {
					operation: PlatformOperation::ManageSetupLinks,
					path: format!("organizations/{organization}/setup-link/revoke"),
					action: "user_organization.revoke_setup_link",
					target: format!("organization {organization}"),
				})
			}
			["organizations", organization, "delete"] => {
				let organization = id(organization)?;
				Some(Self {
					operation: PlatformOperation::DeleteOrganization,
					path: format!("organizations/{organization}/delete"),
					action: "user_organization.delete",
					target: format!("organization {organization}"),
				})
			}
			_ => None,
		}
	}

	/// Whether the call changes anything.
	fn changes(&self) -> bool {
		self.operation != PlatformOperation::Read
	}

	/// What the person's role must allow for this call in an environment
	/// of `kind`.
	fn permission(&self, kind: EnvironmentKind) -> Permission {
		match self.operation {
			PlatformOperation::Read => Permission::ViewUsers,
			PlatformOperation::Delete | PlatformOperation::DeleteOrganization => {
				Permission::DeleteUsers
			}

			_ if kind == EnvironmentKind::Production => Permission::ManageProductionUsers,
			_ => Permission::ManageUsers,
		}
	}

	/// Why the person signs in as someone, from the call's `body`: needed
	/// in production, kept anywhere.
	fn reason(&self, body: &[u8], kind: EnvironmentKind) -> Result<Option<String>, Refusal> {
		if self.operation != PlatformOperation::Impersonate {
			return Ok(None);
		}

		let reason = serde_json::from_slice::<ImpersonationReason>(body)
			.ok()
			.map(|body| body.reason.trim().to_owned())
			.filter(|reason| !reason.is_empty());

		match reason {
			Some(reason) if reason.chars().count() > REASON_LENGTH => Err(refused(
				StatusCode::BAD_REQUEST,
				"invalid_reason",
				format!("a reason is {REASON_LENGTH} characters at most"),
			)
			.into()),
			None if kind == EnvironmentKind::Production => Err(refused(
				StatusCode::BAD_REQUEST,
				"reason_required",
				"say why you're signing in as them: in production, their activity and the cloud's \
				 audit log keep the reason",
			)
			.into()),
			reason => Ok(reason),
		}
	}
}

/// A refusal, boxed, since a response is large.
#[derive(Debug)]
struct Refusal(Box<Response>);

impl From<Response> for Refusal {
	fn from(response: Response) -> Self {
		Self(Box::new(response))
	}
}

/// What the person gets for `answer`: the app's own answer, or, when the
/// app didn't take the call, why. A link to sign in as someone goes to the
/// app at `hostname`.
fn answered(answer: AppAnswer, hostname: &str, environment: &str, call: &Call) -> Response {
	let status = StatusCode::from_u16(answer.status).unwrap_or(StatusCode::BAD_GATEWAY);
	let refusal = serde_json::from_slice::<ErrorResponse>(&answer.body).ok();

	if status.is_success() {
		if call.operation == PlatformOperation::Impersonate {
			let Ok(mut link) = serde_json::from_slice::<ImpersonationLink>(&answer.body) else {
				return unavailable(environment);
			};

			if link.url.starts_with('/') {
				link.url = format!("https://{hostname}{}", link.url);
			}

			return (status, Json(link)).into_response();
		}

		return json(status, answer.body);
	}

	match (status, refusal) {
		// The app took the call and refused it with a structured error of
		// its own: pass the reason on as a conflict for a 401, so the
		// console doesn't take it for its own sign-in ending. A platform
		// token refused, or any other authorization failure, stays visible.
		(StatusCode::UNAUTHORIZED, Some(refusal)) if refusal.error != "signed_out" => {
			(StatusCode::CONFLICT, Json(refusal)).into_response()
		}

		// No session on an operator route, or no such route: a release from
		// before the platform, or without `[auth]` and `auth-platform`.
		(StatusCode::UNAUTHORIZED, Some(refusal)) if refusal.error == "signed_out" => {
			platform_unavailable(environment)
		}
		(StatusCode::UNAUTHORIZED, None) => refused(
			StatusCode::CONFLICT,
			"unauthorized",
			"the app refused the cloud's call; try again",
		),
		(StatusCode::NOT_FOUND, None) => platform_unavailable(environment),

		(_, Some(refusal)) if status.is_client_error() => (status, Json(refusal)).into_response(),
		(StatusCode::NOT_IMPLEMENTED, Some(refusal)) if refusal.error == "unsupported" => {
			(status, Json(refusal)).into_response()
		}
		_ => unavailable(environment),
	}
}

/// `body`, which the app answered as JSON, with `status`.
fn json(status: StatusCode, body: Vec<u8>) -> Response {
	let mut response = Response::new(Body::from(body));
	*response.status_mut() = status;

	if status != StatusCode::NO_CONTENT {
		response.headers_mut().insert(
			header::CONTENT_TYPE,
			HeaderValue::from_static("application/json"),
		);
	}

	response
}

/// The app at `environment` didn't answer, or not as it should.
fn unavailable(environment: &str) -> Response {
	refused(
		StatusCode::BAD_GATEWAY,
		"app_unavailable",
		format!("the app at `{environment}` didn't answer; try again in a moment"),
	)
}

/// The live release at `environment` has no operator routes the cloud can
/// call: it needs `[auth]` and `leptoskit`'s `auth-platform` feature.
fn platform_unavailable(environment: &str) -> Response {
	refused(
		StatusCode::CONFLICT,
		"platform_unavailable",
		format!(
			"the live release of `{environment}` doesn't take the cloud's calls: it needs \
			 `[auth]` and the `auth-platform` feature of `leptoskit`, so ship it again with them"
		),
	)
}

fn server_error() -> Response {
	refused(
		StatusCode::INTERNAL_SERVER_ERROR,
		"server",
		"something went wrong; try again",
	)
}

/// A refusal, as `leptoskit_auth` words its own.
fn refused(status: StatusCode, code: &str, message: impl Into<String>) -> Response {
	(
		status,
		Json(ErrorResponse {
			error: code.to_owned(),
			message: message.into(),
			retry_after: None,
		}),
	)
		.into_response()
}

/// A refusal from the control plane's own checks, which word their code
/// first, as in `project_not_found: …`.
fn from_rpc(error: &rpc::Error) -> Response {
	let status = StatusCode::from_u16(error.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);

	if status.is_server_error() {
		return server_error();
	}

	if let rpc::Error::RateLimited { retry_after } = error {
		return (
			status,
			Json(ErrorResponse {
				error: rpc::RATE_LIMITED.to_owned(),
				message: "too many requests; try again later".to_owned(),
				retry_after: Some(retry_after.as_secs().max(1)),
			}),
		)
			.into_response();
	}

	let message = error.message();

	let fallback = match status {
		StatusCode::UNAUTHORIZED => "signed_out",
		StatusCode::FORBIDDEN => "forbidden",
		StatusCode::NOT_FOUND => "not_found",
		StatusCode::CONFLICT => "conflict",
		StatusCode::TOO_MANY_REQUESTS => rpc::RATE_LIMITED,
		_ => "invalid",
	};

	let (code, message) = match message.split_once(": ") {
		Some((code, rest))
			if status != StatusCode::UNAUTHORIZED
				&& !code.is_empty()
				&& code
					.bytes()
					.all(|byte| byte.is_ascii_lowercase() || byte == b'_') =>
		{
			(code, rest)
		}
		_ => (error.code().unwrap_or(fallback), message),
	};
	let code = if status == StatusCode::UNAUTHORIZED {
		"signed_out"
	} else {
		code
	};

	refused(status, code, message)
}

#[cfg(test)]
mod tests {
	use super::*;

	const ACCOUNT: &str = "0193c4a2-7e1f-7b3c-9a55-1f2e3d4c5b6a";
	const ORGANIZATION: &str = "0193c4a2-7e1f-7b3c-9a55-6a5b4c3d2e1f";

	#[test]
	fn reads_are_gets_of_the_app_routes() {
		for path in [
			"summary".to_owned(),
			"accounts".to_owned(),
			format!("accounts/{ACCOUNT}"),
			format!("accounts/{ACCOUNT}/activity"),
			"organizations".to_owned(),
			format!("organizations/{ORGANIZATION}"),
		] {
			let call = Call::parse(&Method::GET, &path).expect(&path);
			assert_eq!(call.operation, PlatformOperation::Read, "{path}");
			assert_eq!(call.path, path);
			assert!(!call.changes());
			assert!(Call::parse(&Method::POST, &path).is_none(), "{path}");
		}
	}

	#[test]
	fn each_change_is_one_operation() {
		let cases = [
			("disable", PlatformOperation::Disable),
			("enable", PlatformOperation::Enable),
			("unlock", PlatformOperation::Unlock),
			("reset-two-step", PlatformOperation::ResetTwoStep),
			("sign-out", PlatformOperation::SignOut),
			("delete", PlatformOperation::Delete),
			("impersonate", PlatformOperation::Impersonate),
		];

		for (action, operation) in cases {
			let path = format!("accounts/{ACCOUNT}/{action}");
			let call = Call::parse(&Method::POST, &path).expect(&path);
			assert_eq!(call.operation, operation);
			assert_eq!(call.target, format!("account {ACCOUNT}"));
			assert!(Call::parse(&Method::GET, &path).is_none());
		}

		let organization = [
			(
				format!("organizations/{ORGANIZATION}/members/{ACCOUNT}/role"),
				PlatformOperation::ManageMembers,
			),
			(
				format!("organizations/{ORGANIZATION}/members/{ACCOUNT}/remove"),
				PlatformOperation::ManageMembers,
			),
			(
				format!("organizations/{ORGANIZATION}/setup-link"),
				PlatformOperation::ManageSetupLinks,
			),
			(
				format!("organizations/{ORGANIZATION}/setup-link/revoke"),
				PlatformOperation::ManageSetupLinks,
			),
			(
				format!("organizations/{ORGANIZATION}/delete"),
				PlatformOperation::DeleteOrganization,
			),
		];

		for (path, operation) in organization {
			let call = Call::parse(&Method::POST, &path).expect(&path);
			assert_eq!(call.operation, operation, "{path}");
			assert_eq!(call.path, path);
		}
	}

	#[test]
	fn nothing_else_reaches_the_app() {
		for (method, path) in [
			(Method::GET, String::new()),
			(Method::GET, "accounts/ana".to_owned()),
			(Method::GET, format!("accounts/{ACCOUNT}/../../admin")),
			(Method::GET, format!("accounts/{ACCOUNT}/")),
			(Method::POST, format!("accounts/{ACCOUNT}/promote")),
			(
				Method::POST,
				format!("organizations/{ORGANIZATION}/members/me/role"),
			),
			(Method::DELETE, format!("accounts/{ACCOUNT}")),
			(Method::GET, "../impersonate".to_owned()),
		] {
			assert!(Call::parse(&method, &path).is_none(), "{method} {path}");
		}

		// IDs come back as the parser writes them.
		let shouting = ACCOUNT.to_uppercase();
		let call = Call::parse(&Method::GET, &format!("accounts/{shouting}")).unwrap();
		assert_eq!(call.path, format!("accounts/{ACCOUNT}"));
	}

	#[test]
	fn production_asks_more_of_the_role() {
		let call = |path: &str| Call::parse(&Method::POST, path).unwrap();
		let disable = call(&format!("accounts/{ACCOUNT}/disable"));
		assert_eq!(
			disable.permission(EnvironmentKind::Preview),
			Permission::ManageUsers
		);
		assert_eq!(
			disable.permission(EnvironmentKind::Production),
			Permission::ManageProductionUsers
		);

		for path in [
			format!("accounts/{ACCOUNT}/delete"),
			format!("organizations/{ORGANIZATION}/delete"),
		] {
			for kind in [EnvironmentKind::Staging, EnvironmentKind::Production] {
				assert_eq!(call(&path).permission(kind), Permission::DeleteUsers);
			}
		}

		let read = Call::parse(&Method::GET, "accounts").unwrap();
		assert_eq!(
			read.permission(EnvironmentKind::Production),
			Permission::ViewUsers
		);
	}

	#[test]
	fn signing_in_as_someone_in_production_needs_a_reason() {
		let call = Call::parse(&Method::POST, &format!("accounts/{ACCOUNT}/impersonate")).unwrap();
		assert!(call.reason(b"", EnvironmentKind::Production).is_err());
		assert!(
			call.reason(br#"{"reason": "  "}"#, EnvironmentKind::Production)
				.is_err()
		);
		assert_eq!(
			call.reason(br#"{"reason": " ticket 42 "}"#, EnvironmentKind::Production)
				.unwrap(),
			Some("ticket 42".to_owned())
		);
		assert_eq!(call.reason(b"", EnvironmentKind::Preview).unwrap(), None);
		let long = format!(r#"{{"reason": "{}"}}"#, "x".repeat(REASON_LENGTH + 1));
		assert!(
			call.reason(long.as_bytes(), EnvironmentKind::Preview)
				.is_err()
		);
	}
}
