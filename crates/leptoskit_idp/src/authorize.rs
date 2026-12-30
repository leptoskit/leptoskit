//! The authorization code flow, up to the code: checking the request,
//! signing in, asking for consent, and sending the browser back.

use leptoskit_auth::EventKind;
use leptoskit_auth::RequestInfo;
use leptoskit_auth::SignedIn;
use leptoskit_db::Id;
use leptoskit_db::Json;
use leptoskit_db::Tx;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
use url::Url;

use crate::AppInfo;
use crate::Authorization;
use crate::Client;
use crate::ConsentRequest;
use crate::Grant;
use crate::GrantType;
use crate::Idp;
use crate::IdpError;
use crate::NewAuthorization;
use crate::NewGrant;
use crate::PushedRequest;
use crate::Result;
use crate::clients::redirect_matches;
use crate::par::REQUEST_URI_PREFIX;
use crate::secrets;

/// The longest `state` or `nonce` kept.
const MAX_ECHOED: usize = 2048;

/// The longest any other parameter of a request may be, in bytes: far past
/// any real scope list or prompt, and short enough that what a pushed request
/// stores stays small.
const MAX_PARAMETER: usize = 4096;

/// The longest `claims` parameter read.
const MAX_CLAIMS: usize = 4096;

/// The query of `GET /oauth/authorize`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthorizeRequest {
	/// Must be `code`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub response_type: Option<String>,
	/// The app asking.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub client_id: Option<String>,
	/// Where to send the answer: exactly one of the app's registered URIs.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub redirect_uri: Option<String>,
	/// The scopes asked for, space-separated.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub scope: Option<String>,
	/// Echoed back to the app unchanged.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub state: Option<String>,
	/// Echoed in the ID token.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub nonce: Option<String>,
	/// The PKCE challenge: required.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub code_challenge: Option<String>,
	/// Must be `S256`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub code_challenge_method: Option<String>,
	/// `none`, `login`, or `consent`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub prompt: Option<String>,
	/// The most seconds since the person last signed in.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub max_age: Option<String>,
	/// Only `query` is supported.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub response_mode: Option<String>,
	/// Claims to find in the ID token, as JSON (OpenID Connect Core §5.5),
	/// such as `{"id_token":{"email":null}}`. Only claims the scopes release
	/// appear.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub claims: Option<String>,
	/// The server the app wants tokens for (RFC 8707), such as
	/// `https://myapp.com/mcp`: the provider's audience or one it
	/// registered. Without it, tokens are for the audience.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub resource: Option<String>,
	/// Not supported: push the request to `/oauth/par` instead.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub request: Option<String>,
	/// A request pushed to `/oauth/par` (RFC 9126), which stands for every
	/// other parameter but `client_id`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub request_uri: Option<String>,
	/// Set by this server, never by an app, when it sends someone to sign
	/// in again for `prompt=login` or a `max_age`: the moment it asked,
	/// less a few seconds, sealed with its keys and bound to every other
	/// parameter of the request. A sign-in at or after that moment
	/// satisfies the request, however long it took, and one from before
	/// never does. Anything else here is ignored.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub login_after: Option<String>,
}

/// What a sealed `login_after` is bound to, besides the request itself.
const LOGIN_AFTER_PURPOSE: &[u8] = b"leptoskit idp login_after";

/// How long before someone is asked to sign in again a sign-in may have
/// happened and still count: clocks and timestamps that round.
const LOGIN_AFTER_LEEWAY: i64 = 5;

/// How long asking someone to sign in again waits for them: past it, a
/// sign-in is held to the request's `max_age` alone, and a stale one asks
/// again.
pub(crate) const LOGIN_AFTER_LIFETIME: i64 = 15 * 60;

/// What to do with the browser after `GET /oauth/authorize`.
#[derive(Debug)]
pub enum AuthorizeOutcome {
	/// Send it here: back to the app with a code or an error, or to your
	/// sign-in or consent page.
	Redirect(String),
	/// The request names no registered app, or no address of its: there's
	/// nowhere safe to send the browser, so show the error.
	Invalid(IdpError),
}

/// A checked request: the app, where to answer, and what it asked for.
struct Checked {
	client: Client,
	redirect_uri: String,
	scopes: Vec<String>,
	code_challenge: String,
	prompt: Prompt,
	max_age: Option<i64>,
	claims: RequestedClaims,
	/// The server its tokens are for, when not the audience.
	resource: Option<String>,
	/// The pushed request it came from, which it uses up.
	pushed: Option<Id<PushedRequest>>,
}

/// What the `claims` parameter asked for.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct RequestedClaims {
	/// Claims to put in the ID token.
	pub id_token: Vec<String>,
	/// The only `sub` the app will accept, if it named one.
	pub subject: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Prompt {
	Default,
	None,
	Login,
	Consent,
}

impl Idp {
	/// Answers `GET /oauth/authorize` for `signed_in`, or a signed-out
	/// browser.
	///
	/// A good request from someone signed in gets a code straight away if
	/// they already consented to every scope, or else goes to your consent
	/// page. Someone signed out goes to your sign-in page, which sends them
	/// back.
	///
	/// # Errors
	///
	/// When the database fails. Protocol errors are outcomes: sent back to
	/// the app, or [`AuthorizeOutcome::Invalid`].
	pub async fn authorize(
		&self,
		request: &AuthorizeRequest,
		signed_in: Option<&SignedIn>,
		info: &RequestInfo,
	) -> Result<AuthorizeOutcome> {
		let original = request;
		let client_id = request.client_id.as_deref().unwrap_or_default();
		// An app named by its document's URL that can't be fetched or used
		// isn't sent back to: where it may be sent is what's in doubt.
		let client = match self.requesting_client(client_id).await {
			Ok(client) => client,
			Err(error @ IdpError::OAuth { .. }) => return Ok(AuthorizeOutcome::Invalid(error)),
			Err(error) => return Err(error),
		};

		let Some(client) =
			client.filter(|client| client.grant_types.contains(&GrantType::AuthorizationCode))
		else {
			return Ok(AuthorizeOutcome::Invalid(IdpError::invalid_request(
				"no app is registered with that client_id",
			)));
		};

		// A pushed request stands for every parameter but the client's.
		let pushed = match request.request_uri.as_deref() {
			Some(uri) if uri.starts_with(REQUEST_URI_PREFIX) => {
				match self.pushed_request(&client, uri).await? {
					Some(pushed) => Some(pushed),
					None => {
						return Ok(AuthorizeOutcome::Invalid(IdpError::oauth(
							"invalid_request_uri",
							"that request_uri is unknown, used, expired, or another app's",
						)));
					}
				}
			}

			_ => None,
		};

		let request = match &pushed {
			Some((_, pushed)) => pushed,
			None => request,
		};

		let Some(redirect_uri) = request
			.redirect_uri
			.as_deref()
			.filter(|uri| redirect_matches(&client.redirect_uris, uri))
			.map(str::to_owned)
		else {
			return Ok(AuthorizeOutcome::Invalid(IdpError::invalid_request(
				"redirect_uri must be exactly one the app registered",
			)));
		};

		if self.check_redirect_uri(&redirect_uri).is_err() {
			return Ok(AuthorizeOutcome::Invalid(IdpError::invalid_request(
				"redirect_uri uses a scheme this server does not allow",
			)));
		}

		// From here on, errors go back to the app.
		let pushed_id = pushed.as_ref().map(|(id, _)| *id);

		let checked = match self.check(request, client, redirect_uri.clone(), pushed_id) {
			Ok(checked) => checked,
			Err(error) => {
				return Ok(AuthorizeOutcome::Redirect(self.error_redirect(
					&redirect_uri,
					&error,
					request.state.as_deref(),
				)));
			}
		};

		let error = |code: &'static str, description: &str| {
			Ok(AuthorizeOutcome::Redirect(self.error_redirect(
				&checked.redirect_uri,
				&IdpError::oauth(code, description),
				request.state.as_deref(),
			)))
		};

		let Some(me) = signed_in else {
			if checked.prompt == Prompt::None {
				return error("login_required", "the person isn't signed in");
			}

			let again = checked.prompt == Prompt::Login;

			return self.sign_in_redirect(original, &checked, again).await;
		};

		// When they were asked to sign in again, any sign-in since counts,
		// however long its second step took, and none from before does,
		// whatever the `max_age`.
		let stale = if let Some(after) = self.login_after(request) {
			me.authenticated_at < after
		} else {
			let elapsed = (leptoskit_db::now() - me.authenticated_at).num_seconds();
			checked.prompt == Prompt::Login
				|| checked.max_age.is_some_and(|max_age| elapsed > max_age)
		};

		if stale {
			if checked.prompt == Prompt::None {
				return error("login_required", "the person must sign in again");
			}

			return self.sign_in_redirect(original, &checked, true).await;
		}

		if checked
			.claims
			.subject
			.as_ref()
			.is_some_and(|wanted| *wanted != crate::tokens::subject(&checked.client, me.account))
		{
			return error(
				"login_required",
				"someone else is signed in than the app asked for",
			);
		}

		let granted = Grant::query()
			.filter(|grant| grant.account_id.eq(me.account) & grant.client_id.eq(checked.client.id))
			.first(&self.inner.db)
			.await?;
		let covered = granted.as_ref().is_some_and(|grant| {
			checked
				.scopes
				.iter()
				.all(|scope| grant.scopes.contains(scope))
		});
		let consented =
			checked.client.first_party || (covered && checked.prompt != Prompt::Consent);

		if !consented && checked.prompt == Prompt::None {
			return error(
				"consent_required",
				"the person hasn't let this app do all of that",
			);
		}

		let tx = self.inner.db.begin().await?;
		let result = self
			.start(&tx, &checked, request, me, consented, info)
			.await;
		let outcome = crate::tokens::finish(tx, result).await?;

		Ok(AuthorizeOutcome::Redirect(outcome))
	}

	/// Records the request: as a code, when consent is already given, or
	/// for the consent page.
	async fn start(
		&self,
		tx: &Tx,
		checked: &Checked,
		request: &AuthorizeRequest,
		me: &SignedIn,
		consented: bool,
		info: &RequestInfo,
	) -> Result<String> {
		let now = leptoskit_db::now();
		self.forget_expired(tx).await?;

		if let Some(pushed) = checked.pushed {
			// A pushed request works once.
			PushedRequest::query()
				.filter(|row| row.id.eq(pushed))
				.delete(tx)
				.await?;
		}

		if consented {
			self.grant(tx, me, &checked.client, &checked.scopes, info)
				.await?;
			let code = secrets::token()?;
			NewAuthorization {
				client_id: checked.client.id,
				account_id: me.account,
				redirect_uri: checked.redirect_uri.clone(),
				scopes: Json(checked.scopes.clone()),
				state: request.state.clone(),
				nonce: request.nonce.clone(),
				id_token_claims: Json(checked.claims.id_token.clone()),
				code_challenge: checked.code_challenge.clone(),
				resource: checked.resource.clone(),
				auth_time: me.authenticated_at,
				consent_hash: None,
				code_hash: Some(secrets::hash(&code)),
				expires_at: now + Self::lifetime(self.inner.lifetimes.code)?,
				used_at: None,
				family_id: None,
			}
			.insert(tx)
			.await?;

			return Ok(self.code_redirect(&checked.redirect_uri, &code, request.state.as_deref()));
		}

		let handle = secrets::token()?;
		NewAuthorization {
			client_id: checked.client.id,
			account_id: me.account,
			redirect_uri: checked.redirect_uri.clone(),
			scopes: Json(checked.scopes.clone()),
			state: request.state.clone(),
			nonce: request.nonce.clone(),
			id_token_claims: Json(checked.claims.id_token.clone()),
			code_challenge: checked.code_challenge.clone(),
			resource: checked.resource.clone(),
			auth_time: me.authenticated_at,
			consent_hash: Some(secrets::hash(&handle)),
			code_hash: None,
			expires_at: now + Self::lifetime(self.inner.lifetimes.consent)?,
			used_at: None,
			family_id: None,
		}
		.insert(tx)
		.await?;

		Ok(with_query(
			&self.inner.consent_page,
			&[("request", handle.as_str())],
		))
	}

	/// What the consent page shows for `request`.
	///
	/// # Errors
	///
	/// [`IdpError::NotFound`] when the request is unknown, answered, expired,
	/// or someone else's; or when the database fails.
	pub async fn consent_request(&self, me: &SignedIn, request: &str) -> Result<ConsentRequest> {
		let (authorization, client) = self.pending(me, request).await?;
		let redirect_host = Url::parse(&authorization.redirect_uri)
			.ok()
			.and_then(|url| url.host_str().map(str::to_owned))
			.unwrap_or_else(|| authorization.redirect_uri.clone());

		let site = Self::site_of(&client);
		let returns_to_device = site.is_some()
			&& Url::parse(&authorization.redirect_uri)
				.is_ok_and(|url| url.scheme() != "https" || crate::documents::is_on_device(&url));

		Ok(ConsentRequest {
			app: AppInfo {
				client_id: client.client_id,
				name: client.name,
				site,
			},
			scopes: self.describe(&authorization.scopes),
			redirect_host,
			returns_to_device,
		})
	}

	/// Answers a consent request, and returns where to send the browser:
	/// back to the app with a code, or with `access_denied`.
	///
	/// # Errors
	///
	/// As [`Idp::consent_request`].
	pub async fn decide(
		&self,
		me: &SignedIn,
		request: &str,
		approve: bool,
		info: &RequestInfo,
	) -> Result<String> {
		self.decide_with_scopes(me, request, approve, None, info)
			.await
	}

	/// Answers a consent request, optionally narrowing the approved scopes to a
	/// non-empty subset of what the app requested (for example, downgrading
	/// from write access to read-only on the consent screen).
	///
	/// # Errors
	///
	/// As [`Idp::consent_request`], and `invalid_scope` when `scopes` is empty
	/// or names a scope outside what the app requested.
	pub async fn decide_with_scopes(
		&self,
		me: &SignedIn,
		request: &str,
		approve: bool,
		scopes: Option<&[String]>,
		info: &RequestInfo,
	) -> Result<String> {
		let (authorization, client) = self.pending(me, request).await?;
		let granted_scopes = if approve {
			resolve_approved_scopes(&authorization.scopes.0, scopes)?
		} else {
			authorization.scopes.0.clone()
		};

		let tx = self.inner.db.begin().await?;
		let result = async {
			// The app may have lost a scope while this waited, so approving
			// never grants one it may no longer ask for.
			if approve
				&& authorization
					.scopes
					.iter()
					.any(|scope| !self.client_may_ask(&client, scope))
			{
				return Err(IdpError::invalid_scope(
					"this app may no longer ask for one or more of those scopes",
				));
			}

			let now = leptoskit_db::now();
			let code = secrets::token()?;
			let mut update = Authorization::update()
				// Only if it's still waiting: a second answer finds nothing.
				.filter(|row| row.id.eq(authorization.id) & row.consent_hash.is_not_null())
				.set(|row| row.consent_hash, None);

			update = if approve {
				update
					.set(|row| row.scopes, Json(granted_scopes.clone()))
					.set(|row| row.code_hash, Some(secrets::hash(&code)))
					.set(
						|row| row.expires_at,
						now + Self::lifetime(self.inner.lifetimes.code)?,
					)
			} else {
				update.set(|row| row.used_at, Some(now))
			};

			if update.run(&tx).await? == 0 {
				return Err(IdpError::NotFound);
			}

			if !approve {
				return Ok(self.error_redirect(
					&authorization.redirect_uri,
					&IdpError::oauth("access_denied", "the person said no"),
					authorization.state.as_deref(),
				));
			}

			self.grant(&tx, me, &client, &granted_scopes, info).await?;
			Ok(self.code_redirect(
				&authorization.redirect_uri,
				&code,
				authorization.state.as_deref(),
			))
		}
		.await;

		crate::tokens::finish(tx, result).await
	}

	/// The waiting request `handle` names, if it's `me`'s and still live.
	async fn pending(&self, me: &SignedIn, handle: &str) -> Result<(Authorization, Client)> {
		let now = leptoskit_db::now();
		let authorization = Authorization::query()
			.filter(|row| {
				row.consent_hash.eq(Some(secrets::hash(handle)))
					& row.account_id.eq(me.account)
					& row.used_at.is_null()
					& row.expires_at.gt(now)
			})
			.first(&self.inner.db)
			.await?
			.ok_or(IdpError::NotFound)?;
		let client = Client::find(&self.inner.db, authorization.client_id)
			.await?
			.ok_or(IdpError::NotFound)?;
		Ok((authorization, client))
	}

	/// Records that `me` let `client` have `scopes`, on top of whatever they
	/// let it have before, and says so in their audit trail when that's
	/// more than before.
	pub(crate) async fn grant(
		&self,
		tx: &Tx,
		me: &SignedIn,
		client: &Client,
		scopes: &[String],
		info: &RequestInfo,
	) -> Result<()> {
		let now = leptoskit_db::now();
		let existing = Grant::query()
			.filter(|grant| grant.account_id.eq(me.account) & grant.client_id.eq(client.id))
			.first(tx)
			.await?;

		match existing {
			Some(grant) => {
				let mut all = grant.scopes.0.clone();
				for scope in scopes {
					if !all.contains(scope) {
						all.push(scope.clone());
					}
				}
				if all == grant.scopes.0 {
					return Ok(());
				}

				Grant::update()
					.filter(|row| row.id.eq(grant.id))
					.set(|row| row.scopes, Json(all))
					.set(|row| row.updated_at, now)
					.run(tx)
					.await?;
			}
			None => {
				NewGrant {
					account_id: me.account,
					client_id: client.id,
					scopes: Json(scopes.to_vec()),
					updated_at: now,
					last_used_at: None,
				}
				.insert(tx)
				.await?;
			}
		}

		self.inner
			.auth
			.record(
				tx,
				Some(me.account),
				EventKind::AppConnected,
				Some(&client.name),
				info,
			)
			.await?;
		Ok(())
	}

	/// Clears requests and codes that expired a day ago: a used code is kept
	/// that long, so replaying it still ends the tokens it started.
	async fn forget_expired(&self, tx: &Tx) -> Result<()> {
		let cutoff = leptoskit_db::now() - chrono::TimeDelta::days(1);
		Authorization::query()
			.filter(|row| row.expires_at.lt(cutoff))
			.delete(tx)
			.await?;
		Ok(())
	}

	/// Checks a request as `/oauth/authorize` would, before anyone signs in.
	pub(crate) fn check_request(
		&self,
		request: &AuthorizeRequest,
		client: Client,
		redirect_uri: String,
	) -> Result<()> {
		self.check(request, client, redirect_uri, None).map(|_| ())
	}

	/// Checks everything but who's signed in.
	fn check(
		&self,
		request: &AuthorizeRequest,
		client: Client,
		redirect_uri: String,
		pushed: Option<Id<PushedRequest>>,
	) -> Result<Checked> {
		check_request_shape(request, pushed)?;
		let code_challenge = pkce(request)?;
		let scopes = self.checked_scopes(request, &client)?;
		let prompt = checked_prompt(request)?;
		let max_age = checked_max_age(request)?;
		let claims = requested_claims(request.claims.as_deref())?;
		let resource = self.target(request.resource.as_deref())?;

		Ok(Checked {
			client,
			redirect_uri,
			scopes,
			code_challenge,
			prompt,
			max_age,
			claims,
			resource,
			pushed,
		})
	}

	/// The scopes asked for, each one the app registered and this server
	/// knows.
	fn checked_scopes(&self, request: &AuthorizeRequest, client: &Client) -> Result<Vec<String>> {
		let scopes = crate::tokens::person_scopes(request.scope.as_deref().unwrap_or_default());

		if scopes.is_empty() {
			return Err(IdpError::invalid_scope("ask for at least one scope"));
		}

		if let Some(scope) = scopes
			.iter()
			.find(|scope| !self.client_may_ask(client, scope))
		{
			return Err(IdpError::invalid_scope(format!(
				"this app may not ask for `{scope}`"
			)));
		}

		Ok(scopes)
	}

	/// Your sign-in page, returning to this same request once signed in.
	///
	/// With `again`, for `prompt=login` or a sign-in older than the
	/// request's `max_age`, the person must sign in again: the way back
	/// carries `login_after`, the moment they were asked, and any sign-in
	/// since satisfies the request, so it comes back satisfied rather than
	/// asking forever, even with `max_age=0` or a slow second step.
	/// `prompt=login` also becomes a five-minute `max_age`, or the app's
	/// own when it asked for less, for the provider your sign-in page signs
	/// in with to be held to (see `leptoskit_auth`'s `ProviderOptions`).
	///
	/// A pushed request keeps travelling by its `request_uri`, changed the
	/// same way in its row, which is what counts; the way back repeats its
	/// `max_age` and `login_after` only for your sign-in page to read.
	async fn sign_in_redirect(
		&self,
		request: &AuthorizeRequest,
		checked: &Checked,
		again: bool,
	) -> Result<AuthorizeOutcome> {
		let login = checked.prompt == Prompt::Login;
		let mut retry = request.clone();

		if let Some(pushed) = checked.pushed {
			let settled = if again {
				self.settle_pushed_prompt(pushed, login).await?
			} else {
				None
			};

			retry = AuthorizeRequest {
				client_id: request.client_id.clone(),
				request_uri: request.request_uri.clone(),
				..AuthorizeRequest::default()
			};

			if let Some((max_age, login_after)) = settled {
				retry.max_age = max_age;
				retry.login_after = Some(login_after);
			}
		} else if again {
			if login {
				retry.prompt = None;
				retry.max_age = Some(settled_max_age(checked.max_age));
			}

			retry.login_after = Some(self.seal_login_after(&retry)?);
		}

		Ok(AuthorizeOutcome::Redirect(self.sign_in_url(&retry)))
	}

	/// A `login_after` for `request`, sealed now: a sign-in from a few
	/// seconds ago on counts, for the next while.
	pub(crate) fn seal_login_after(&self, request: &AuthorizeRequest) -> Result<String> {
		let now = leptoskit_db::now().timestamp();
		let anchor = format!(
			"{}:{}",
			now - LOGIN_AFTER_LEEWAY,
			now + LOGIN_AFTER_LIFETIME
		);
		let sealed = self.inner.auth.keys().seal(
			&[LOGIN_AFTER_PURPOSE, &bound_to(request)?],
			anchor.as_bytes(),
		)?;
		Ok(secrets::base64url(&sealed))
	}

	/// The moment a sign-in must be at or after for `request`, from its
	/// `login_after`: only one this server sealed for this very request,
	/// which hasn't run out.
	fn login_after(&self, request: &AuthorizeRequest) -> Option<leptoskit_db::Timestamp> {
		let sealed = secrets::from_base64url(request.login_after.as_deref()?)?;
		let opened = self
			.inner
			.auth
			.keys()
			.open(&[LOGIN_AFTER_PURPOSE, &bound_to(request).ok()?], &sealed)
			.ok()?;
		let (after, until) = std::str::from_utf8(&opened).ok()?.split_once(':')?;
		let (after, until) = (after.parse::<i64>().ok()?, until.parse::<i64>().ok()?);

		if leptoskit_db::now().timestamp() > until {
			return None;
		}

		leptoskit_db::Timestamp::from_timestamp(after, 0)
	}

	fn sign_in_url(&self, retry: &AuthorizeRequest) -> String {
		let query = url::form_urlencoded::Serializer::new(String::new())
			.extend_pairs(
				serde_json::to_value(retry)
					.ok()
					.and_then(|value| value.as_object().cloned())
					.unwrap_or_default()
					.iter()
					.filter_map(|(key, value)| {
						value.as_str().map(|value| (key.clone(), value.to_owned()))
					}),
			)
			.finish();
		let return_to = format!("/oauth/authorize?{query}");

		with_query(
			&self.inner.sign_in_page,
			&[("return_to", return_to.as_str())],
		)
	}

	/// The app's redirect URI with a code, `state`, and `iss` (RFC 9207).
	fn code_redirect(&self, redirect_uri: &str, code: &str, state: Option<&str>) -> String {
		let mut pairs = vec![("code", code)];

		if let Some(state) = state {
			pairs.push(("state", state));
		}

		pairs.push(("iss", self.inner.issuer.as_str()));
		with_query(redirect_uri, &pairs)
	}

	/// The app's redirect URI with an error, `state`, and `iss`.
	pub(crate) fn error_redirect(
		&self,
		redirect_uri: &str,
		error: &IdpError,
		state: Option<&str>,
	) -> String {
		let description = error.description();
		let mut pairs = vec![
			("error", error.code()),
			("error_description", description.as_str()),
		];

		if let Some(state) = state {
			pairs.push(("state", state));
		}

		pairs.push(("iss", self.inner.issuer.as_str()));
		with_query(redirect_uri, &pairs)
	}
}

/// Resolves the scopes granted on consent: every requested scope when `chosen`
/// is `None`, or a validated non-empty subset of `requested` when the user
/// narrowed their consent (for example, downgrading from write to read-only).
fn resolve_approved_scopes(requested: &[String], chosen: Option<&[String]>) -> Result<Vec<String>> {
	let Some(chosen) = chosen else {
		return Ok(requested.to_vec());
	};

	let unique = crate::clients::dedupe(chosen.to_vec());

	if unique.is_empty() {
		return Err(IdpError::invalid_scope(
			"approve at least one scope, or deny the request",
		));
	}

	if let Some(extra) = unique.iter().find(|scope| !requested.contains(*scope)) {
		return Err(IdpError::invalid_scope(format!(
			"cannot grant `{extra}`: the app did not request it"
		)));
	}

	Ok(unique)
}

/// Reads the `claims` parameter: a JSON object whose `id_token` and
/// `userinfo` members name claims, each `null` or an object with
/// `essential`, `value` or `values` (OpenID Connect Core §5.5).
///
/// `userinfo` always returns every claim the scopes release, so only the
/// `id_token` names are kept, and a requested `sub` value.
pub(crate) fn requested_claims(claims: Option<&str>) -> Result<RequestedClaims> {
	let Some(claims) = claims.filter(|claims| !claims.is_empty()) else {
		return Ok(RequestedClaims::default());
	};
	let malformed = || IdpError::invalid_request("claims must be a JSON object of claim requests");

	if claims.len() > MAX_CLAIMS {
		return Err(IdpError::invalid_request("claims is too long"));
	}

	let value: Value = serde_json::from_str(claims).map_err(|_| malformed())?;
	let object = value.as_object().ok_or_else(malformed)?;
	let mut requested = RequestedClaims::default();

	for (target, members) in object {
		let members = members.as_object().ok_or_else(malformed)?;

		for (name, request) in members {
			let valid = match request {
				Value::Null => true,
				Value::Object(request) => {
					request.get("essential").is_none_or(Value::is_boolean)
						&& request.get("values").is_none_or(Value::is_array)
				}
				_ => false,
			};

			if !valid {
				return Err(malformed());
			}

			if target == "id_token" {
				if name == "sub" {
					requested.subject = request
						.get("value")
						.and_then(Value::as_str)
						.map(str::to_owned);
				}

				if !requested.id_token.contains(name) {
					requested.id_token.push(name.clone());
				}
			}
		}
	}

	Ok(requested)
}

/// `base` with `pairs` added to its query, keeping any it has.
pub(crate) fn with_query(base: &str, pairs: &[(&str, &str)]) -> String {
	let query = url::form_urlencoded::Serializer::new(String::new())
		.extend_pairs(pairs)
		.finish();
	let separator = if base.contains('?') { '&' } else { '?' };
	format!("{base}{separator}{query}")
}

/// Rejects request objects, and response types other than the code flow.
fn check_request_shape(
	request: &AuthorizeRequest,
	pushed: Option<Id<PushedRequest>>,
) -> Result<()> {
	if request.request.is_some() {
		return Err(IdpError::oauth(
			"request_not_supported",
			"request objects aren't supported; push the request to /oauth/par",
		));
	}

	if pushed.is_none() && request.request_uri.is_some() {
		return Err(IdpError::oauth(
			"request_uri_not_supported",
			"only request_uri values from /oauth/par are supported",
		));
	}

	if request.response_type.as_deref() != Some("code") {
		return Err(IdpError::oauth(
			"unsupported_response_type",
			"only the authorization code flow is supported: response_type=code",
		));
	}

	if request
		.response_mode
		.as_deref()
		.is_some_and(|mode| mode != "query")
	{
		return Err(IdpError::invalid_request(
			"only response_mode=query is supported",
		));
	}

	if [&request.state, &request.nonce]
		.into_iter()
		.flatten()
		.any(|value| value.len() > MAX_ECHOED)
	{
		return Err(IdpError::invalid_request("state and nonce are too long"));
	}

	// `claims` has its own limit; `request` is refused above.
	if [
		&request.response_type,
		&request.client_id,
		&request.redirect_uri,
		&request.scope,
		&request.code_challenge,
		&request.code_challenge_method,
		&request.prompt,
		&request.max_age,
		&request.response_mode,
		&request.request_uri,
		&request.resource,
	]
	.into_iter()
	.flatten()
	.any(|value| value.len() > MAX_PARAMETER)
	{
		return Err(IdpError::invalid_request(format!(
			"a parameter is longer than {MAX_PARAMETER} bytes"
		)));
	}

	Ok(())
}

/// The PKCE challenge, which every authorization request must carry.
fn pkce(request: &AuthorizeRequest) -> Result<String> {
	let code_challenge = request
		.code_challenge
		.clone()
		.filter(|challenge| secrets::is_pkce_value(challenge))
		.ok_or_else(|| IdpError::invalid_request("PKCE is required: send a code_challenge"))?;

	if request.code_challenge_method.as_deref() != Some("S256") {
		return Err(IdpError::invalid_request(
			"code_challenge_method must be S256",
		));
	}

	Ok(code_challenge)
}

/// The prompt the request asks for.
fn checked_prompt(request: &AuthorizeRequest) -> Result<Prompt> {
	let prompts: Vec<&str> = request
		.prompt
		.as_deref()
		.unwrap_or_default()
		.split(' ')
		.filter(|prompt| !prompt.is_empty())
		.collect();

	match prompts.as_slice() {
		[] => Ok(Prompt::Default),
		["none"] => Ok(Prompt::None),

		prompts if prompts.contains(&"none") => Err(IdpError::invalid_request(
			"prompt=none can't be combined with another prompt",
		)),

		prompts if prompts.contains(&"login") => Ok(Prompt::Login),

		prompts if prompts.contains(&"consent") => Ok(Prompt::Consent),
		_ => Ok(Prompt::Default),
	}
}

/// What a `login_after` is bound to: every other parameter of `request`,
/// so it holds for that request alone.
fn bound_to(request: &AuthorizeRequest) -> Result<Vec<u8>> {
	serde_json::to_vec(&AuthorizeRequest {
		login_after: None,
		..request.clone()
	})
	.map_err(|_| IdpError::invalid_request("the request can't be kept"))
}

/// How long `prompt=login` accepts a sign-in for once the person has
/// signed in again: five minutes.
const PROMPT_LOGIN_MAX_AGE: i64 = 300;

/// The `max_age` a request that asked for `prompt=login` comes back from
/// signing in with: five minutes, or the app's own `max_age` when it's
/// shorter, so settling the prompt never loosens what the app asked for.
pub(crate) fn settled_max_age(asked: Option<i64>) -> String {
	asked
		.map_or(PROMPT_LOGIN_MAX_AGE, |asked| {
			asked.min(PROMPT_LOGIN_MAX_AGE)
		})
		.to_string()
}

/// `max_age`, in seconds, when the request asks for one.
fn checked_max_age(request: &AuthorizeRequest) -> Result<Option<i64>> {
	max_age(request.max_age.as_deref())
}

/// A `max_age` as a request spells it: a whole number of seconds, zero or
/// more.
pub(crate) fn max_age(value: Option<&str>) -> Result<Option<i64>> {
	let Some(value) = value else {
		return Ok(None);
	};

	let seconds = value
		.parse::<i64>()
		.ok()
		.filter(|seconds| *seconds >= 0)
		.ok_or_else(|| IdpError::invalid_request("max_age must be a number of seconds"))?;
	Ok(Some(seconds))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_claims_parameter_names_id_token_claims() {
		assert_eq!(requested_claims(None).unwrap(), RequestedClaims::default());
		let claims = requested_claims(Some(
			r#"{"id_token":{"email":{"essential":true},"name":null,"sub":{"value":"abc"}},"userinfo":{"picture":null}}"#,
		))
		.unwrap();
		assert_eq!(claims.id_token, ["email", "name", "sub"]);
		assert_eq!(claims.subject.as_deref(), Some("abc"));

		for malformed in [
			"[]",
			"not json",
			r#"{"id_token":[]}"#,
			r#"{"id_token":{"email":true}}"#,
			r#"{"id_token":{"email":{"essential":"yes"}}}"#,
			r#"{"userinfo":{"email":{"values":"a"}}}"#,
		] {
			assert!(requested_claims(Some(malformed)).is_err(), "{malformed}");
		}
		assert!(requested_claims(Some(&"x".repeat(MAX_CLAIMS + 1))).is_err());
	}

	#[test]
	fn queries_are_added_to_what_is_there() {
		assert_eq!(
			with_query("https://a.example/cb", &[("code", "x y"), ("state", "s&t")]),
			"https://a.example/cb?code=x+y&state=s%26t"
		);
		assert_eq!(
			with_query("https://a.example/cb?app=1", &[("code", "c")]),
			"https://a.example/cb?app=1&code=c"
		);
	}
}
