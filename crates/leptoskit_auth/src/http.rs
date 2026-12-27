//! Sign-in over HTTP, for axum servers: a layer that resolves each
//! request's session, and the `/auth` routes.
//!
//! ```ignore
//! let app = Router::new()
//! 	.merge(my_app_backend::router())     // handlers take `Extension<Db>`, already scoped to the request
//! 	.merge(auth.router())                // /auth/*
//! 	.layer(auth.layer());                // resolves the session first
//! ```

use std::fmt::Write;
use std::future::Future;
use std::marker::PhantomData;
use std::net::SocketAddr;
use std::pin::Pin;
use std::task::Context as TaskContext;
use std::task::Poll;

use axum::Extension;
use axum::Json;
use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::extract::FromRequestParts;
use axum::extract::OptionalFromRequestParts;
use axum::extract::Path;
use axum::extract::Query;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::http::HeaderValue;
use axum::http::Method;
use axum::http::Request;
use axum::http::StatusCode;
use axum::http::header;
use axum::http::request::Parts;
use axum::response::Html;
use axum::response::IntoResponse;
use axum::response::Response;
use axum::routing::get;
use axum::routing::post;
use leptoskit_db::Id;

use crate::Account;
use crate::Activity;
use crate::ActivityQuery;
use crate::AddEmail;
use crate::AddPasskey;
use crate::Auth;
use crate::AuthError;
use crate::ConfirmEmail;
use crate::ContinueProvider;
use crate::Device;
use crate::EmailConfirmed;
use crate::EmailInfo;
use crate::ErrorResponse;
use crate::FactorCode;
use crate::FinishProvider;
use crate::IdentityInfo;
use crate::LinkWallet;
use crate::MakeEmailPrimary;
use crate::MergeAccounts;
use crate::MergeOffer;
use crate::MfaStatus;
use crate::Operator;
use crate::PasskeyAddedResponse;
use crate::PasskeyAssertion;
use crate::PasskeyInfo;
use crate::PasskeyOptions;
use crate::PasskeySignals;
use crate::PasskeyStep;
use crate::ProveWallet;
use crate::ProviderFinished;
use crate::ProviderInfo;
use crate::ProviderOutcome;
use crate::PublicSession;
use crate::RecoveryCodes;
use crate::RefreshTokens;
use crate::RemoveEmail;
use crate::RemovePasskey;
use crate::RenamePasskey;
use crate::RequestInfo;
use crate::RevokeSession;
use crate::SecondFactor;
use crate::SecondFactorChallenge;
use crate::SecondFactorCode;
use crate::SecondFactorResponse;
use crate::SendCode;
use crate::Session;
use crate::SessionResponse;
use crate::SessionToken;
use crate::SetDefaultFactor;
use crate::SignIn;
use crate::SignInStep;
use crate::SignedIn;
use crate::SignedInResponse;
use crate::StartProviderRequest;
use crate::Tokens;
use crate::TotpConfirmed;
use crate::TotpConfirmedResponse;
use crate::TotpSetup;
use crate::Transport;
use crate::UnlinkIdentity;
use crate::UnlinkWallet;
use crate::UpdateWallet;
use crate::VerifyCode;
use crate::WalletChallenge;
use crate::WalletInfo;
use crate::WalletLinked;
use crate::WalletProof;
use crate::WalletSettings;
use crate::WalletSignIn;
use crate::WalletSignInStart;

/// How long a browser keeps its device cookie, in seconds: 400 days, the
/// longest browsers keep any cookie.
const DEVICE_COOKIE_AGE: u64 = 400 * 24 * 60 * 60;

/// What the session layer learned about a request, as a request
/// extension.
#[derive(Clone, Debug)]
pub struct CurrentSession {
	/// Who the request is from, if its session is live.
	pub signed_in: Option<SignedIn>,
	/// A live session whose account must have two-step verification, which
	/// it hasn't used yet. Policies see no one; the `/auth` routes that set
	/// up or use a second factor, and signing out, are all it may reach.
	pub enrolling: Option<SignedIn>,
	/// Where the request came from.
	pub request: RequestInfo,
	/// When another app made the request for [`signed_in`](Self::signed_in),
	/// with their consent, what it may do.
	pub delegation: Option<Delegation>,
	pub(crate) token: Option<SessionToken>,
}

/// A request another app makes on someone's behalf, with their consent,
/// such as a third-party access token that `leptoskit_idp` checked.
///
/// Only a layer outside [`Auth::layer`] inserts it, as a request extension,
/// once it has verified the token and decided the route may take it. The
/// session layer then treats the request as [`signed_in`](Self::signed_in)'s,
/// so policies apply unchanged, and puts the delegation on
/// [`CurrentSession`]. A delegated request carries no cookie the app reads,
/// so it skips the same-site check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Delegation {
	/// The person who granted access, or `None` when the app acts as itself,
	/// as a machine-to-machine token does: then the request is signed out,
	/// and policies see no one. A delegated request has no session of its
	/// own, so `signed_in.session` is the nil ID.
	pub signed_in: Option<SignedIn>,
	/// The app acting for them: its OAuth client ID.
	pub client_id: String,
	/// What they let it do.
	pub scopes: Vec<String>,
	/// Stable identifier for this delegated grant or credential (such as an
	/// OAuth token family ID or a Personal Access Token ID), used to keep
	/// RPC rate limits and mutation idempotency receipts isolated per grant
	/// instead of colliding on the nil session ID.
	pub grant_id: Option<String>,
}

impl Auth {
	/// The layer that resolves each request's session before any handler
	/// runs. It adds a [`CurrentSession`], and a [`Db`](leptoskit_db::Db) whose
	/// policies see the signed-in person, as request extensions. It also
	/// refuses state-changing requests from other sites.
	///
	/// Add it last, so it wraps every route, including [`Auth::router`]'s.
	pub fn layer(&self) -> SessionLayer {
		SessionLayer { auth: self.clone() }
	}

	/// The `/auth` routes:
	///
	/// | Route                                | Does                                               |
	/// | ------------------------------------ | -------------------------------------------------- |
	/// | `POST /auth/email/send`              | emails a code ([`SendCode`])                        |
	/// | `POST /auth/email/verify`            | signs in with it ([`VerifyCode`])                   |
	/// | `GET /auth/session`                  | the request's session ([`SessionResponse`])         |
	/// | `POST /auth/refresh`                 | trades a native app's tokens ([`RefreshTokens`])    |
	/// | `POST /auth/sign-out`                | ends it                                            |
	/// | `GET /auth/sessions`                 | the person's signed-in devices ([`Device`])         |
	/// | `POST /auth/sessions/revoke`         | ends one of them ([`RevokeSession`])                |
	/// | `POST /auth/sessions/revoke-others`  | ends all but the current one                       |
	/// | `POST /auth/sessions/revoke-all`     | ends every one, the current one included           |
	/// | `GET /auth/emails`                   | the account's addresses ([`EmailInfo`])             |
	/// | `POST /auth/emails`                  | emails a code to add one ([`AddEmail`])             |
	/// | `POST /auth/emails/confirm`          | adds it with the code ([`ConfirmEmail`])            |
	/// | `POST /auth/emails/primary`          | sends the mail to another ([`MakeEmailPrimary`])    |
	/// | `POST /auth/emails/remove`           | removes one ([`RemoveEmail`])                       |
	/// | `GET /auth/activity`                 | what happened lately ([`Activity`])                 |
	/// | `POST /auth/account/delete`          | deletes the account, after step-up                 |
	/// | `POST /auth/second-factor`           | finishes signing in ([`SecondFactorCode`])          |
	/// | `GET /auth/mfa`                      | the account's second factors ([`MfaStatus`])        |
	/// | `POST /auth/mfa/default`             | which is asked first ([`SetDefaultFactor`])         |
	/// | `POST /auth/step-up`                 | confirms it's still them ([`FactorCode`])           |
	/// | `POST /auth/totp`                    | starts an authenticator app ([`TotpSetup`])         |
	/// | `POST /auth/totp/confirm`            | turns it on ([`FactorCode`])                        |
	/// | `POST /auth/totp/disable`            | turns it off, after step-up                        |
	/// | `POST /auth/recovery-codes`          | new recovery codes, after step-up                  |
	/// | `POST /auth/passkey/sign-in/options` | starts a passkey sign-in ([`PasskeyOptions`])       |
	/// | `POST /auth/passkey/sign-in`         | signs in with a passkey ([`PasskeyAssertion`])      |
	/// | `POST /auth/passkey/second-factor/…` | the second step with a passkey: `options`, then it |
	/// | `POST /auth/passkey/step-up/…`       | step-up with a passkey: `options`, then it         |
	/// | `POST /auth/passkey/register/…`      | adds a passkey: `options`, then it ([`AddPasskey`]) |
	/// | `POST /auth/passkey/upgrade/…`       | the password manager saves one: `options`, then it |
	/// | `GET /auth/passkeys`                 | the account's passkeys ([`PasskeyInfo`])            |
	/// | `POST /auth/passkeys/rename`         | renames one ([`RenamePasskey`])                     |
	/// | `POST /auth/passkeys/remove`         | removes one, after step-up ([`RemovePasskey`])      |
	/// | `GET /auth/passkeys/signals`         | for the passkey manager ([`PasskeySignals`])        |
	/// | `GET /auth/providers`                | third-party providers ([`ProviderInfo`])            |
	/// | `POST /auth/oauth/start`             | signs in with one ([`StartProviderRequest`])        |
	/// | `POST /auth/oauth/link`              | connects one to the account, likewise              |
	/// | `GET`/`POST /auth/callback/{id}`     | where the provider sends people back               |
	/// | `GET /auth/client/{id}`              | this app, for a `leptoskit` provider to read       |
	/// | `POST /auth/oauth/finish`            | a native app finishes ([`FinishProvider`])          |
	/// | `POST /auth/oauth/continue`          | a separate account, when the address is taken      |
	/// | `GET /auth/identities`               | connected accounts ([`IdentityInfo`])               |
	/// | `POST /auth/identities/unlink`       | disconnects one ([`UnlinkIdentity`])                |
	/// | `GET`/`POST /auth/merge`             | the merge offer ([`MergeOffer`]), and merging       |
	/// | `POST /auth/merge/passkey/options`   | the other account's passkey, for a merge           |
	/// | `POST /auth/merge/cancel`            | drops the offer                                    |
	/// | `GET /auth/wallets/config`           | whether wallets work here ([`WalletSettings`])      |
	/// | `GET /auth/wallets`                  | the account's wallets ([`WalletInfo`])              |
	/// | `POST /auth/wallets/link/…`          | links one: `options`, then it ([`LinkWallet`])      |
	/// | `POST /auth/wallets/proof/…`         | a fresh proof: `options`, then it ([`WalletProof`]) |
	/// | `POST /auth/wallets/update`          | label, public, signs in ([`UpdateWallet`])          |
	/// | `POST /auth/wallets/unlink`          | unlinks one ([`UnlinkWallet`])                      |
	/// | `POST /auth/wallets/sign-in/…`       | signs in: `options`, then it ([`WalletSignIn`])     |
	/// | `GET /auth/operator/summary`         | the app's sign-in at a glance ([`AuthSummary`](crate::AuthSummary)) |
	/// | `GET /auth/operator/accounts`        | an operator's search ([`AccountSummary`](crate::AccountSummary)) |
	/// | `GET /auth/operator/accounts/{id}`   | an account, to an operator ([`AccountOverview`](crate::AccountOverview)) |
	/// | `GET /auth/operator/accounts/{id}/…` | `activity`, a page at a time ([`Activity`])        |
	/// | `POST /auth/operator/…/{id}/disable` | disables one ([`DisableAccount`](crate::DisableAccount)) |
	/// | `POST /auth/operator/…/{id}/…`       | `enable`, `unlock`, `reset-two-step`, `sign-out`, `delete` |
	/// | `GET /auth/operator/organizations`   | finds organizations ([`OrganizationSummary`](crate::OrganizationSummary)) |
	/// | `GET /auth/operator/organizations/{id}` | one, to an operator ([`OrganizationOverview`](crate::OrganizationOverview)) |
	/// | `POST /auth/operator/organizations/{id}/…` | `members/{account}/role`, `members/{account}/remove`, `setup-link`, `setup-link/revoke`, `delete` |
	///
	/// The routes a way to sign in needs exist only while
	/// [`AuthBuilder::sign_in_methods`](crate::AuthBuilder::sign_in_methods)
	/// allows that way: everything else answers 404, and the pages
	/// discover none of it. `GET /auth/password/config` and
	/// `GET /auth/wallets/config` stay, and say those are off. Without it,
	/// every route is here.
	///
	/// The `/auth/operator` routes, for [`Operator`]s, exist only while
	/// someone can be one: see
	/// [`AuthBuilder::operator_roles`](crate::AuthBuilder::operator_roles),
	/// or while the app trusts a platform, such as LeptosKit Cloud, whose
	/// team sends a token it signed in [`PLATFORM_HEADER`](crate::PLATFORM_HEADER)
	/// (feature `platform`).
	///
	/// In development,
	/// [`AuthBuilder::dev_mailbox`](crate::AuthBuilder::dev_mailbox)
	/// adds `GET /_leptoskit/mail`, and
	/// [`AuthBuilder::dev_sign_in`](crate::AuthBuilder::dev_sign_in) adds
	/// `POST /auth/dev/sign-in`.
	pub fn router<S>(&self) -> Router<S>
	where
		S: Clone + Send + Sync + 'static,
	{
		let email = self.allows_method("email");
		let password = self.allows_method("password");
		let passkey = self.allows_method("passkey");
		let wallet = self.allows_method("wallet");

		let mut router = Router::new()
			.route("/auth/session", get(session))
			.route("/auth/refresh", post(refresh))
			.route("/auth/sign-out", post(sign_out))
			.route("/auth/sessions", get(sessions))
			.route("/auth/sessions/revoke", post(revoke))
			.route("/auth/sessions/revoke-others", post(revoke_others))
			.route("/auth/sessions/revoke-all", post(revoke_all))
			.route("/auth/emails", get(emails).post(add_email))
			.route("/auth/emails/confirm", post(confirm_email))
			.route("/auth/emails/primary", post(make_email_primary))
			.route("/auth/emails/remove", post(remove_email))
			.route("/auth/activity", get(activity))
			.route("/auth/account/delete", post(delete_account))
			.route("/auth/second-factor", post(second_factor))
			.route("/auth/mfa", get(mfa))
			.route("/auth/mfa/default", post(default_factor))
			.route("/auth/step-up", post(step_up))
			.route("/auth/totp", post(begin_totp))
			.route("/auth/totp/confirm", post(confirm_totp))
			.route("/auth/totp/disable", post(disable_totp))
			.route("/auth/recovery-codes", post(recovery_codes))
			.route("/auth/merge", get(merge_offer).post(merge_accounts))
			.route("/auth/merge/passkey/options", post(merge_passkey_options))
			.route("/auth/merge/cancel", post(cancel_merge));

		if email {
			router = router
				.route("/auth/email/send", post(send_code))
				.route("/auth/email/verify", post(verify_code));
		}

		#[cfg(feature = "organizations")]
		if self.has_organizations() {
			router = organization_routes(router);
		}

		#[cfg(feature = "platform")]
		let operated = self.has_operators() || self.has_platform();
		#[cfg(not(feature = "platform"))]
		let operated = self.has_operators();

		if operated {
			router = operator_routes(router);
		}

		#[cfg(feature = "platform")]
		if self.has_platform() {
			router = test_account_routes(router);
		}

		// Whether passwords and wallets work here, and which bot check runs,
		// is always answered, so the pages and clients can ask first.
		router = router
			.route("/auth/human-check", get(human_challenge))
			.route("/auth/password/config", get(password_settings))
			.route("/auth/wallets/config", get(wallet_settings));

		if password {
			router = router
				.route("/auth/password/sign-in", post(password_sign_in))
				.route("/auth/password", post(set_password))
				.route("/auth/password/remove", post(remove_password));
		}

		// A reset proves the address with an emailed code, so it needs both.
		if email && password {
			router = router.route("/auth/password/reset", post(reset_password));
		}

		if passkey {
			router = router
				.route(
					"/auth/passkey/sign-in/options",
					post(passkey_sign_in_options),
				)
				.route("/auth/passkey/sign-in", post(passkey_sign_in))
				.route(
					"/auth/passkey/second-factor/options",
					post(passkey_second_factor_options),
				)
				.route("/auth/passkey/second-factor", post(passkey_second_factor))
				.route(
					"/auth/passkey/step-up/options",
					post(passkey_step_up_options),
				)
				.route("/auth/passkey/step-up", post(passkey_step_up))
				.route(
					"/auth/passkey/register/options",
					post(passkey_register_options),
				)
				.route("/auth/passkey/register", post(passkey_register))
				.route(
					"/auth/passkey/upgrade/options",
					post(passkey_upgrade_options),
				)
				.route("/auth/passkey/upgrade", post(passkey_upgrade))
				.route("/auth/passkeys", get(passkeys))
				.route("/auth/passkeys/rename", post(rename_passkey))
				.route("/auth/passkeys/remove", post(remove_passkey))
				.route("/auth/passkeys/signals", get(passkey_signals));
		}

		if wallet {
			router = router
				.route("/auth/wallets", get(wallets))
				.route("/auth/wallets/link/options", post(wallet_link_options))
				.route("/auth/wallets/link", post(link_wallet))
				.route("/auth/wallets/proof/options", post(wallet_proof_options))
				.route("/auth/wallets/proof", post(prove_wallet))
				.route("/auth/wallets/update", post(update_wallet))
				.route("/auth/wallets/unlink", post(unlink_wallet))
				.route(
					"/auth/wallets/sign-in/options",
					post(wallet_sign_in_options),
				)
				.route("/auth/wallets/sign-in", post(wallet_sign_in));
		}

		// Provider routes stay, whatever `methods` says: each disabled
		// provider is refused where its flow would start, and the pages
		// read an empty list. A disabled provider's flow can't be started,
		// and the provider isn't in `/auth/providers`' list.
		router = router
			.route("/auth/providers", get(providers))
			.route("/auth/oauth/start", post(start_provider))
			.route("/auth/oauth/link", post(link_provider))
			.route("/auth/oauth/continue", post(continue_provider))
			.route("/auth/oauth/finish", post(finish_provider))
			.route(
				"/auth/callback/{provider}",
				get(provider_callback_get).post(provider_callback_post),
			)
			.route("/auth/client/{provider}", get(client_document))
			.route("/auth/identities", get(identities))
			.route("/auth/identities/unlink", post(unlink_identity));

		if cfg!(debug_assertions) {
			#[cfg(feature = "platform")]
			if !self.has_platform() {
				router = router.route("/auth/test-sign-in", get(test_sign_in));
			}
			#[cfg(not(feature = "platform"))]
			{
				router = router.route("/auth/test-sign-in", get(test_sign_in));
			}

			if self.inner.dev_mailbox.is_some() {
				router = router.route("/_leptoskit/mail", get(mailbox));
			}

			if self.inner.dev_sign_in {
				router = router.route("/auth/dev/sign-in", post(dev_sign_in));
			}
		}

		router.with_state(self.clone())
	}

	/// Where a request came from: the client's IP address, as
	/// [`AuthBuilder::client_ip_header`](crate::AuthBuilder::client_ip_header)
	/// says to read it, and its user agent. For routes outside
	/// [`Auth::layer`] that record events, such as `leptoskit_idp`'s token
	/// endpoint; inside it, take [`RequestInfo`] as an extractor.
	pub fn request_info(&self, request: &Request<Body>) -> RequestInfo {
		self.request_info_from(request.headers(), peer(request))
	}

	fn request_info_from(&self, headers: &HeaderMap, peer: Option<SocketAddr>) -> RequestInfo {
		let ip = self.client_ip(headers, peer);
		RequestInfo {
			ip,
			place: self
				.inner
				.locate
				.as_ref()
				.and_then(|locate| locate.locate(ip, headers)),
			user_agent: headers
				.get(header::USER_AGENT)
				.and_then(|agent| agent.to_str().ok())
				.map(str::to_owned),

			transport: if bearer(headers).is_some() {
				Transport::Bearer
			} else {
				Transport::Cookie
			},

			device_name: None,
			device_key: cookie(headers, self.device_cookie_name()).or_else(|| device_key(headers)),
			human_proof: human_proof(headers),
			native_app: headers
				.get(crate::CLIENT_HEADER)
				.is_some_and(|client| client.as_bytes().eq_ignore_ascii_case(b"native")),
			actor: None,
			actor_name: None,
		}
	}

	/// What the layer learns about a request: its session, from the bearer
	/// token or the session cookie, and where it came from.
	async fn current_session(
		&self,
		parts_headers: &HeaderMap,
		peer: Option<SocketAddr>,
	) -> Result<CurrentSession, AuthError> {
		let bearer = bearer(parts_headers);
		let request = self.request_info_from(parts_headers, peer);
		let token = bearer.or_else(|| cookie(parts_headers, self.cookie_name()));

		let resolved = match &token {
			Some(token) => self.resolve_session(token, Some(&request)).await?,
			None => None,
		};

		// Everything a session signed in as someone else does is the
		// operator's doing.
		let request = RequestInfo {
			actor: resolved.as_ref().and_then(|resolved| resolved.impersonator),
			actor_name: resolved
				.as_ref()
				.and_then(|resolved| resolved.impersonator_name.clone()),
			..request
		};

		let (signed_in, enrolling) = match resolved {
			Some(resolved) if resolved.enrolling => (None, Some(resolved.signed_in)),
			Some(resolved) => (Some(resolved.signed_in), None),
			None => (None, None),
		};

		Ok(CurrentSession {
			signed_in,
			enrolling,
			request,
			delegation: None,
			token,
		})
	}

	fn client_ip(&self, headers: &HeaderMap, peer: Option<SocketAddr>) -> Option<std::net::IpAddr> {
		// A request the proxy's header is missing from, or one whose header
		// isn't an address, still came from somewhere: the limits kept per
		// address count it by its connection instead of not at all.
		self.inner
			.client_ip_header
			.as_ref()
			.and_then(|name| headers.get(name.as_str()))
			.and_then(|value| value.to_str().ok())
			.and_then(|value| value.split(',').next())
			.and_then(|value| value.trim().parse().ok())
			.or_else(|| peer.map(|peer| peer.ip()))
	}

	/// Whether a request may change anything: safe methods always may;
	/// otherwise a browser's request must come from this site.
	fn same_site(&self, method: &Method, headers: &HeaderMap) -> bool {
		if matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS) {
			return true;
		}

		// A bearer token is never sent by a browser on its own, so a request
		// that carries one, and no session cookie, can't have been forged by
		// another site. This is how browser extensions and other apps on their
		// own origin call.
		let bearer = headers
			.get(header::AUTHORIZATION)
			.and_then(|value| value.to_str().ok())
			.is_some_and(|value| value.starts_with("Bearer "));

		if bearer && cookie(headers, self.cookie_name()).is_none() {
			return true;
		}

		if let Some(origin) = headers.get(header::ORIGIN) {
			let origin = origin.to_str().unwrap_or_default();

			if let Some(expected) = &self.inner.origin {
				return origin == expected;
			}

			let host = headers
				.get(header::HOST)
				.and_then(|host| host.to_str().ok());

			return origin
				.split_once("://")
				.is_some_and(|(_, authority)| Some(authority) == host);
		}

		if let Some(site) = headers.get("sec-fetch-site") {
			return site == "same-origin" || site == "none";
		}

		// Neither header: not a browser, unless it sends a cookie a browser
		// would attach on its own.
		[
			self.cookie_name(),
			self.second_factor_cookie_name(),
			self.passkey_cookie_name(),
			self.provider_cookie_name(),
			self.wallet_cookie_name(),
		]
		.into_iter()
		.all(|name| cookie(headers, name).is_none())
	}

	/// Whether the session cookie needs `Secure`: always, unless the site
	/// is served over plain HTTP, which only development does.
	fn secure(&self) -> bool {
		self.inner
			.origin
			.as_deref()
			.is_none_or(|origin| !origin.starts_with("http://"))
	}

	/// `__Host-session` when secure, which browsers only accept from this
	/// exact origin over HTTPS.
	fn cookie_name(&self) -> &'static str {
		if self.secure() {
			"__Host-session"
		} else {
			"session"
		}
	}

	/// The cookie that keeps a browser's device key across its sign-ins,
	/// so a new browser can be told apart: `__Host-device` when secure.
	fn device_cookie_name(&self) -> &'static str {
		if self.secure() {
			"__Host-device"
		} else {
			"device"
		}
	}

	/// The cookie that carries the second step of signing in, for five
	/// minutes: `__Host-second-factor` when secure.
	fn second_factor_cookie_name(&self) -> &'static str {
		if self.secure() {
			"__Host-second-factor"
		} else {
			"second-factor"
		}
	}

	/// The cookie that matches a passkey sign-in to its ceremony, for five
	/// minutes: `__Host-passkey` when secure.
	fn passkey_cookie_name(&self) -> &'static str {
		if self.secure() {
			"__Host-passkey"
		} else {
			"passkey"
		}
	}

	/// The cookie that binds a third-party sign-in to the browser that
	/// started it, for ten minutes: `__Host-provider` when secure.
	fn provider_cookie_name(&self) -> &'static str {
		if self.secure() {
			"__Host-provider"
		} else {
			"provider"
		}
	}

	/// The cookie that matches a wallet sign-in to its challenge, for five
	/// minutes: `__Host-wallet` when secure.
	fn wallet_cookie_name(&self) -> &'static str {
		if self.secure() {
			"__Host-wallet"
		} else {
			"wallet"
		}
	}

	pub(crate) fn session_cookie(&self, token: &SessionToken) -> HeaderValue {
		let max_age = self.inner.sessions.absolute.as_secs();
		self.cookie(token.expose(), max_age)
	}

	/// The device cookie for `key`, for as long as browsers keep a cookie:
	/// 400 days.
	fn device_cookie(&self, key: &SessionToken) -> HeaderValue {
		self.named_cookie(self.device_cookie_name(), key.expose(), DEVICE_COOKIE_AGE)
	}

	/// A `Set-Cookie` value that removes the session cookie, for a route
	/// that signs the browser out.
	pub fn cleared_cookie(&self) -> HeaderValue {
		self.cookie("", 0)
	}

	fn cookie(&self, value: &str, max_age: u64) -> HeaderValue {
		self.named_cookie(self.cookie_name(), value, max_age)
	}

	fn named_cookie(&self, name: &str, value: &str, max_age: u64) -> HeaderValue {
		let secure = if self.secure() { "; Secure" } else { "" };
		let cookie =
			format!("{name}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}{secure}");
		HeaderValue::from_str(&cookie).expect("tokens are base64url, which headers allow")
	}

	/// The answer to a first factor: the session, or the second step.
	fn step_response(&self, step: SignInStep, transport: Transport) -> Response {
		match step {
			SignInStep::SignedIn(sign_in) => self.signed_in_response(*sign_in),
			SignInStep::SecondFactor(challenge) => {
				self.second_factor_response(challenge, transport)
			}
		}
	}

	/// The answer to a first factor when a second is needed: what the step
	/// accepts, and its token, in the body for a native app and in an
	/// `HttpOnly` cookie for a browser.
	fn second_factor_response(
		&self,
		challenge: SecondFactorChallenge,
		transport: Transport,
	) -> Response {
		let expires_in = (challenge.expires_at - leptoskit_db::now())
			.num_seconds()
			.max(0);
		let expires_in = u64::try_from(expires_in).unwrap_or_default();
		let body = SecondFactorResponse {
			second_factor: SecondFactor {
				factors: challenge.factors,
				expires_in,
				token: (transport == Transport::Bearer)
					.then(|| challenge.token.expose().to_owned()),
			},
		};
		let mut response = Json(body).into_response();

		if transport == Transport::Cookie {
			response.headers_mut().insert(
				header::SET_COOKIE,
				self.named_cookie(
					self.second_factor_cookie_name(),
					challenge.token.expose(),
					expires_in,
				),
			);
		}

		response
	}

	/// A privilege change replaced the session's token: the session, a
	/// native app's new tokens, and a browser's new cookie.
	fn rotated(&self, sign_in: SignIn) -> (PublicSession, Option<Tokens>, Option<HeaderValue>) {
		let tokens = sign_in.tokens();
		let cookie = tokens
			.is_none()
			.then(|| self.session_cookie(&sign_in.token));
		(PublicSession::from(sign_in.session), tokens, cookie)
	}

	/// `body`, with the cookie a privilege change set, if any.
	fn rotated_response(body: impl serde::Serialize, cookie: Option<HeaderValue>) -> Response {
		let mut response = Json(body).into_response();

		if let Some(cookie) = cookie {
			response.headers_mut().insert(header::SET_COOKIE, cookie);
		}

		response
	}

	/// The answer to a sign-in: a native app's tokens in the body, or else
	/// the cookie.
	fn signed_in_response(&self, sign_in: SignIn) -> Response {
		let tokens = sign_in.tokens();
		// A native app's device key comes in its tokens instead.
		let device_key = sign_in.device_key.clone().filter(|_| tokens.is_none());
		let cookie = tokens
			.is_none()
			.then(|| self.session_cookie(&sign_in.token));
		let body = SignedInResponse {
			session: PublicSession::from(sign_in.session),
			signed_up: sign_in.signed_up,
			tokens,
		};
		let mut response = Json(body).into_response();

		if let Some(cookie) = cookie {
			response.headers_mut().insert(header::SET_COOKIE, cookie);
		}

		if let Some(key) = &device_key {
			response
				.headers_mut()
				.append(header::SET_COOKIE, self.device_cookie(key));
		}

		response
	}
}

fn bearer(headers: &HeaderMap) -> Option<SessionToken> {
	let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
	let (scheme, token) = value.split_once(' ')?;
	scheme
		.eq_ignore_ascii_case("bearer")
		.then(|| SessionToken::new(token.trim()))
}

/// A native app's device key, from [`crate::DEVICE_KEY_HEADER`]. One no
/// server could have made is ignored.
fn device_key(headers: &HeaderMap) -> Option<SessionToken> {
	let key = headers.get(crate::DEVICE_KEY_HEADER)?.to_str().ok()?.trim();
	(!key.is_empty() && key.len() <= 128).then(|| SessionToken::new(key))
}

/// Proof a person made the request, from [`crate::HUMAN_PROOF_HEADER`].
/// Turnstile's tokens are at most 2,048 characters; anything longer is
/// ignored.
fn human_proof(headers: &HeaderMap) -> Option<String> {
	let proof = headers
		.get(crate::HUMAN_PROOF_HEADER)?
		.to_str()
		.ok()?
		.trim();
	(!proof.is_empty() && proof.len() <= 2048).then(|| proof.to_owned())
}

fn cookie(headers: &HeaderMap, name: &str) -> Option<SessionToken> {
	headers
		.get_all(header::COOKIE)
		.iter()
		.filter_map(|value| value.to_str().ok())
		.flat_map(|value| value.split(';'))
		.filter_map(|pair| pair.trim().split_once('='))
		.find(|(key, value)| *key == name && !value.is_empty())
		.map(|(_, value)| SessionToken::new(value))
}

/// The peer address axum's `ConnectInfo` recorded, if the server serves
/// with it.
fn peer(request: &Request<Body>) -> Option<SocketAddr> {
	request
		.extensions()
		.get::<ConnectInfo<SocketAddr>>()
		.map(|ConnectInfo(peer)| *peer)
}

/// The layer [`Auth::layer`] returns.
#[derive(Clone, Debug)]
pub struct SessionLayer {
	auth: Auth,
}

impl<S> tower::Layer<S> for SessionLayer {
	type Service = SessionService<S>;

	fn layer(&self, inner: S) -> Self::Service {
		SessionService {
			auth: self.auth.clone(),
			inner,
		}
	}
}

/// The service [`SessionLayer`] wraps routes in.
#[derive(Clone, Debug)]
pub struct SessionService<S> {
	auth: Auth,
	inner: S,
}

impl<S> tower::Service<Request<Body>> for SessionService<S>
where
	S: tower::Service<Request<Body>, Response = Response> + Clone + Send + 'static,
	S::Future: Send,
{
	type Error = S::Error;
	type Future = Pin<Box<dyn Future<Output = Result<Response, S::Error>> + Send>>;
	type Response = Response;

	fn poll_ready(&mut self, cx: &mut TaskContext<'_>) -> Poll<Result<(), Self::Error>> {
		self.inner.poll_ready(cx)
	}

	fn call(&mut self, mut request: Request<Body>) -> Self::Future {
		let auth = self.auth.clone();
		// The clone isn't ready; the original, which `poll_ready` readied, is
		// the one to call.
		let clone = self.inner.clone();
		let mut inner = std::mem::replace(&mut self.inner, clone);

		Box::pin(async move {
			let delegation = request.extensions_mut().remove::<Delegation>();

			if let Some(delegation) = delegation {
				let current = CurrentSession {
					signed_in: delegation.signed_in.clone(),
					enrolling: None,
					request: RequestInfo {
						transport: Transport::Bearer,
						..auth.request_info(&request)
					},
					delegation: Some(delegation),
					token: None,
				};
				let context = match auth.request_context(current.signed_in.clone()).await {
					Ok(context) => context,
					Err(error) => return Ok(error.into_response()),
				};

				let db = auth.inner.db.with_context(context);
				request.extensions_mut().insert(db);
				request.extensions_mut().insert(auth.clone());
				request.extensions_mut().insert(current);
				return inner.call(request).await;
			}

			// A provider posts its answer from its own site; the callback
			// checks for itself, and only acts on a same-site request.
			let callback = request.uri().path().starts_with("/auth/callback/");

			if !callback && !auth.same_site(request.method(), request.headers()) {
				// Asking for a code, and signing in for a bearer token, set no
				// cookie, so another origin, such as a browser extension, may
				// do both. The verify route refuses cookie sign-in from
				// elsewhere, which would sign the browser in to someone else's
				// account.
				let without_cookie = cookie(request.headers(), auth.cookie_name()).is_none();
				let sets_no_cookie = matches!(
					request.uri().path(),
					"/auth/email/send" | "/auth/email/verify"
				);
				if !(without_cookie && sets_no_cookie) {
					return Ok(error_response(
						StatusCode::FORBIDDEN,
						"forbidden",
						"this request came from another site",
					));
				}

				request.extensions_mut().insert(CrossSite);
			}

			let current = match auth
				.current_session(request.headers(), peer(&request))
				.await
			{
				Ok(current) => current,
				Err(error) => return Ok(error.into_response()),
			};
			let context = match auth.request_context(current.signed_in.clone()).await {
				Ok(context) => context,
				Err(error) => return Ok(error.into_response()),
			};

			#[cfg(feature = "rpc")]
			let context = app_session(leptoskit_rpc::Identity::new(context), &current).context;
			let db = auth.inner.db.with_context(context);
			request.extensions_mut().insert(db);
			request.extensions_mut().insert(auth.clone());
			request.extensions_mut().insert(current);

			inner.call(request).await
		})
	}
}

impl AuthError {
	/// The status and body an HTTP client gets for this error.
	pub(crate) fn describe(&self) -> (StatusCode, ErrorResponse) {
		let (status, code) = match self {
			Self::InvalidEmail => (StatusCode::BAD_REQUEST, "invalid_email"),
			Self::InvalidCode => (StatusCode::BAD_REQUEST, "invalid_code"),
			Self::RateLimited { .. } => (StatusCode::TOO_MANY_REQUESTS, "rate_limited"),
			Self::Disabled => (StatusCode::FORBIDDEN, "disabled"),
			Self::NotAllowed => (StatusCode::FORBIDDEN, "not_allowed"),
			Self::Locked { .. } => (StatusCode::FORBIDDEN, "locked"),
			Self::SignedOut => (StatusCode::UNAUTHORIZED, "signed_out"),
			Self::SignInExpired => (StatusCode::BAD_REQUEST, "sign_in_expired"),
			Self::StepUpRequired => (StatusCode::FORBIDDEN, "step_up_required"),
			Self::Reauthenticate => (StatusCode::FORBIDDEN, "reauthenticate"),
			Self::AlreadyEnrolled => (StatusCode::CONFLICT, "already_enrolled"),
			Self::NotEnrolled => (StatusCode::CONFLICT, "not_enrolled"),
			Self::MfaRequired => (StatusCode::FORBIDDEN, "mfa_required"),
			Self::PasskeyFailed => (StatusCode::BAD_REQUEST, "passkey_failed"),
			Self::UnknownPasskey => (StatusCode::NOT_FOUND, "unknown_passkey"),
			Self::LastSignInMethod => (StatusCode::CONFLICT, "last_sign_in_method"),
			Self::AlreadyAdded => (StatusCode::CONFLICT, "already_added"),
			Self::PrimaryEmail => (StatusCode::CONFLICT, "primary_email"),
			Self::EmailInUse => (StatusCode::CONFLICT, "email_in_use"),
			Self::NotFound => (StatusCode::NOT_FOUND, "not_found"),
			Self::InvalidName => (StatusCode::BAD_REQUEST, "invalid_name"),
			Self::UnknownProvider => (StatusCode::NOT_FOUND, "unknown_provider"),
			Self::Provider(_) => (StatusCode::BAD_GATEWAY, "provider"),
			Self::InvalidRedirect => (StatusCode::BAD_REQUEST, "invalid_redirect"),
			Self::Cancelled => (StatusCode::BAD_REQUEST, "cancelled"),
			Self::WalletFailed => (StatusCode::BAD_REQUEST, "wallet_failed"),
			Self::WalletInUse => (StatusCode::CONFLICT, "wallet_in_use"),
			Self::UnknownWallet => (StatusCode::NOT_FOUND, "unknown_wallet"),
			Self::ProofRequired => (StatusCode::FORBIDDEN, "proof_required"),
			Self::MergeConflict(_) => (StatusCode::CONFLICT, "merge_conflict"),
			Self::DeleteRefused(_) => (StatusCode::CONFLICT, "delete_refused"),
			Self::InvalidPassword => (StatusCode::BAD_REQUEST, "invalid_password"),
			Self::NewDevice => (StatusCode::FORBIDDEN, "new_device"),
			Self::NotHuman => (StatusCode::FORBIDDEN, "human_check"),
			Self::AddressNotAllowed(_) => (StatusCode::FORBIDDEN, "address_not_allowed"),
			Self::WeakPassword(_) => (StatusCode::BAD_REQUEST, "weak_password"),
			Self::UnavailableFactor(_) => (StatusCode::CONFLICT, "unavailable_factor"),
			Self::OperatorRefused(_) => (StatusCode::FORBIDDEN, "operator_refused"),
			Self::PlatformToken(_) => (StatusCode::UNAUTHORIZED, "platform_token"),
			Self::TestRefused(_) => (StatusCode::FORBIDDEN, "test_refused"),
			Self::TestAccountConflict(_) => (StatusCode::CONFLICT, "real_account_exists"),
			Self::OrganizationRefused(_) => (StatusCode::FORBIDDEN, "organization_refused"),
			Self::OrganizationPolicy(_) => (StatusCode::FORBIDDEN, "organization_policy"),
			Self::SlugTaken => (StatusCode::CONFLICT, "slug_taken"),
			Self::InvalidInvitation => (StatusCode::NOT_FOUND, "invalid_invitation"),
			Self::DomainUnproven => (StatusCode::CONFLICT, "domain_unproven"),
			Self::Dns(_) => (StatusCode::BAD_GATEWAY, "dns"),
			Self::SsoIssuer(_) => (StatusCode::UNPROCESSABLE_ENTITY, "sso_issuer"),
			Self::Unsupported(_) => (StatusCode::NOT_IMPLEMENTED, "unsupported"),
			Self::Mail(_) => (StatusCode::BAD_GATEWAY, "mail"),
			Self::SignUp(_) => (StatusCode::UNPROCESSABLE_ENTITY, "sign_up"),
			Self::Config(_) | Self::Db(_) => (StatusCode::INTERNAL_SERVER_ERROR, "server"),
		};

		let retry_after = match self {
			Self::RateLimited { retry_after } => Some(retry_after.as_secs().max(1)),
			_ => None,
		};

		// The server's own failures never reach the client, which hears only
		// that something went wrong.
		let message = match self {
			Self::Config(_) | Self::Db(_) => "something went wrong; try again".to_owned(),
			Self::Mail(_) => "the email couldn't be sent; try again".to_owned(),
			Self::SignUp(_) => "the account couldn't be created".to_owned(),
			Self::Provider(_) => "signing in with that account didn't work; try again".to_owned(),
			Self::Dns(_) => "the domain's DNS records couldn't be read; try again".to_owned(),
			Self::MergeConflict(_) => {
				"the other account's data couldn't move here, so nothing changed; try moving only \
				 its sign-in methods"
					.to_owned()
			}
			_ => self.to_string(),
		};

		(
			status,
			ErrorResponse {
				error: code.to_owned(),
				message,
				retry_after,
			},
		)
	}
}

impl From<AuthError> for ErrorResponse {
	fn from(error: AuthError) -> Self {
		error.describe().1
	}
}

impl IntoResponse for AuthError {
	fn into_response(self) -> Response {
		let (status, body) = self.describe();
		let retry_after = body.retry_after;
		let mut response = (status, Json(body)).into_response();

		if let Some(seconds) = retry_after {
			response
				.headers_mut()
				.insert(header::RETRY_AFTER, HeaderValue::from(seconds));
		}

		response
	}
}

fn error_response(status: StatusCode, code: &str, message: &str) -> Response {
	(
		status,
		Json(ErrorResponse {
			error: code.to_owned(),
			message: message.to_owned(),
			retry_after: None,
		}),
	)
		.into_response()
}

/// The signed-in person, or `401 signed_out`:
/// `async fn drafts(me: SignedIn, Extension(db): Extension<Db>) -> …`.
impl<S: Send + Sync> FromRequestParts<S> for SignedIn {
	type Rejection = AuthError;

	fn from_request_parts(
		parts: &mut Parts,
		_state: &S,
	) -> impl Future<Output = Result<Self, Self::Rejection>> + Send {
		let current = parts.extensions.get::<CurrentSession>();

		std::future::ready(
			if current.is_some_and(|current| current.enrolling.is_some()) {
				Err(AuthError::MfaRequired)
			} else {
				current
					.and_then(|current| current.signed_in.clone())
					.ok_or(AuthError::SignedOut)
			},
		)
	}
}

/// The signed-in person, including a session that may only set up a
/// second factor: for the routes that do that.
struct Enrolling(SignedIn);

impl<S: Send + Sync> FromRequestParts<S> for Enrolling {
	type Rejection = AuthError;

	fn from_request_parts(
		parts: &mut Parts,
		_state: &S,
	) -> impl Future<Output = Result<Self, Self::Rejection>> + Send {
		std::future::ready(
			parts
				.extensions
				.get::<CurrentSession>()
				.and_then(|current| {
					current
						.signed_in
						.clone()
						.or_else(|| current.enrolling.clone())
				})
				.map(Enrolling)
				.ok_or(AuthError::SignedOut),
		)
	}
}

/// `Option<SignedIn>`: the signed-in person, if there is one.
impl<S: Send + Sync> OptionalFromRequestParts<S> for SignedIn {
	type Rejection = std::convert::Infallible;

	fn from_request_parts(
		parts: &mut Parts,
		_state: &S,
	) -> impl Future<Output = Result<Option<Self>, Self::Rejection>> + Send {
		std::future::ready(Ok(parts
			.extensions
			.get::<CurrentSession>()
			.and_then(|current| current.signed_in.clone())))
	}
}

/// Names a role, for the [`WithRole`] extractor:
///
/// ```ignore
/// struct Admin;
/// impl auth::Role for Admin {
/// 	const ROLE: &'static str = "admin";
/// }
/// ```
pub trait Role {
	/// The role the app's [`Roles`](crate::Roles) hook returns for people
	/// who have it.
	const ROLE: &'static str;
}

/// The signed-in person who has a role, as an axum handler's argument:
///
/// ```ignore
/// async fn admin_page(me: auth::WithRole<Admin>) -> Result<Page, AuthError> {
/// 	// `me.0` is the `SignedIn`.
/// }
/// ```
///
/// A signed-out request, or one whose account doesn't have the role,
/// fails with [`AuthError::SignedOut`] or [`AuthError::NotAllowed`].
pub struct WithRole<R: Role>(pub SignedIn, PhantomData<fn() -> R>);

impl<R: Role> std::fmt::Debug for WithRole<R> {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_tuple("WithRole").field(&self.0).finish()
	}
}

impl<R: Role + Send + Sync, S: Send + Sync> FromRequestParts<S> for WithRole<R> {
	type Rejection = AuthError;

	fn from_request_parts(
		parts: &mut Parts,
		state: &S,
	) -> impl Future<Output = Result<Self, Self::Rejection>> + Send {
		let auth = parts.extensions.get::<Auth>().cloned();
		let me = <SignedIn as FromRequestParts<S>>::from_request_parts(parts, state);
		Box::pin(async move {
			let me = me.await?;
			let auth = auth.ok_or_else(|| {
				AuthError::Config("add `auth.layer()` to the server's router".into())
			})?;
			check_role(&auth, &me, R::ROLE).await?;
			Ok(WithRole(me, PhantomData))
		})
	}
}

/// Whether `me` has `role`, as the app's [`Roles`](crate::Roles) hook says.
///
/// # Errors
///
/// [`AuthError::Config`] without a registered hook, or as the hook and the
/// database fail.
async fn check_role(auth: &Auth, me: &SignedIn, role: &str) -> Result<(), AuthError> {
	let roles = auth.roles(me.account).await?;

	if roles.iter().any(|known| known == role) {
		Ok(())
	} else {
		Err(AuthError::NotAllowed)
	}
}

/// The role check as a method, for a handler that extracted [`SignedIn`]
/// itself:
///
/// ```ignore
/// async fn admin_page(me: SignedIn, State(auth): State<Auth>) -> Result<Page, AuthError> {
/// 	auth.require_role(&me, "admin").await?;
/// 	// …
/// }
/// ```
impl Auth {
	/// # Errors
	///
	/// [`AuthError::Config`] without a registered [`Roles`](crate::Roles)
	/// hook, or as the hook and the database fail.
	pub async fn require_role(&self, me: &SignedIn, role: &str) -> Result<(), AuthError> {
		check_role(self, me, role).await
	}
}

/// Where the request came from, as the layer saw it.
impl<S: Send + Sync> FromRequestParts<S> for RequestInfo {
	type Rejection = std::convert::Infallible;

	fn from_request_parts(
		parts: &mut Parts,
		_state: &S,
	) -> impl Future<Output = Result<Self, Self::Rejection>> + Send {
		std::future::ready(Ok(parts
			.extensions
			.get::<CurrentSession>()
			.map(|current| current.request.clone())
			.unwrap_or_default()))
	}
}

/// The operator a request is from: the person a platform's token in
/// [`PLATFORM_HEADER`](crate::PLATFORM_HEADER) names, its session's owner,
/// or, through an access token another app of the site's sent, such as the
/// admin's, the token's person, when it carries
/// [`OPERATE_SCOPE`](crate::OPERATE_SCOPE).
struct AsOperator(Operator);

impl<S: Send + Sync> FromRequestParts<S> for AsOperator {
	type Rejection = AuthError;

	async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
		let auth =
			parts.extensions.get::<Auth>().cloned().ok_or_else(|| {
				AuthError::Config("add `auth.layer()` to the server's router".into())
			})?;

		if let Some(token) = parts.headers.get(crate::PLATFORM_HEADER) {
			let token = token.to_str().map_err(|_| {
				AuthError::PlatformToken("the platform's token isn't one it signed")
			})?;

			#[cfg(feature = "platform")]
			return Ok(Self(auth.platform_operator(token.trim()).await?));
			#[cfg(not(feature = "platform"))]
			{
				let _ = token;

				return Err(AuthError::PlatformToken("this app trusts no platform"));
			}
		}

		let current = parts
			.extensions
			.get::<CurrentSession>()
			.ok_or(AuthError::SignedOut)?;
		let me = current.signed_in.as_ref().ok_or(AuthError::SignedOut)?;

		let operator = match &current.delegation {
			Some(delegation) => {
				let operate = delegation
					.scopes
					.iter()
					.any(|scope| scope == crate::OPERATE_SCOPE);

				if !operate {
					return Err(AuthError::NotAllowed);
				}

				auth.delegated_operator(me).await?
			}
			None => auth.operator(me).await?,
		};

		Ok(Self(operator))
	}
}

async fn operator_search(
	AsOperator(operator): AsOperator,
	Query(query): Query<crate::AccountSearch>,
) -> Result<Json<Vec<crate::AccountSummary>>, AuthError> {
	Ok(Json(operator.search_before(&query.q, query.before).await?))
}

async fn operator_summary(
	AsOperator(operator): AsOperator,
) -> Result<Json<crate::AuthSummary>, AuthError> {
	Ok(Json(operator.summary().await?))
}

async fn operator_sign_out(
	AsOperator(operator): AsOperator,
	Path(account): Path<Id<Account>>,
	request: RequestInfo,
) -> Result<StatusCode, AuthError> {
	operator.sign_out_everywhere(account, &request).await?;
	Ok(StatusCode::NO_CONTENT)
}

async fn operator_overview(
	AsOperator(operator): AsOperator,
	Path(account): Path<Id<Account>>,
) -> Result<Json<crate::AccountOverview>, AuthError> {
	Ok(Json(operator.overview(account).await?))
}

async fn operator_activity(
	AsOperator(operator): AsOperator,
	Path(account): Path<Id<Account>>,
	Query(query): Query<ActivityQuery>,
) -> Result<Json<Vec<Activity>>, AuthError> {
	Ok(Json(operator.activity(account, query.before).await?))
}

async fn operator_disable(
	AsOperator(operator): AsOperator,
	Path(account): Path<Id<Account>>,
	request: RequestInfo,
	Json(body): Json<crate::DisableAccount>,
) -> Result<StatusCode, AuthError> {
	operator
		.disable(account, &body.reason, body.until, &request)
		.await?;
	Ok(StatusCode::NO_CONTENT)
}

async fn operator_enable(
	AsOperator(operator): AsOperator,
	Path(account): Path<Id<Account>>,
	request: RequestInfo,
) -> Result<StatusCode, AuthError> {
	operator.enable(account, &request).await?;
	Ok(StatusCode::NO_CONTENT)
}

async fn operator_unlock(
	AsOperator(operator): AsOperator,
	Path(account): Path<Id<Account>>,
	request: RequestInfo,
) -> Result<StatusCode, AuthError> {
	operator.unlock(account, &request).await?;
	Ok(StatusCode::NO_CONTENT)
}

async fn operator_reset_two_step(
	AsOperator(operator): AsOperator,
	Path(account): Path<Id<Account>>,
	request: RequestInfo,
) -> Result<StatusCode, AuthError> {
	operator.reset_two_step(account, &request).await?;
	Ok(StatusCode::NO_CONTENT)
}

async fn operator_delete(
	AsOperator(operator): AsOperator,
	Path(account): Path<Id<Account>>,
	request: RequestInfo,
) -> Result<StatusCode, AuthError> {
	operator.delete(account, &request).await?;
	Ok(StatusCode::NO_CONTENT)
}

async fn operator_impersonate(
	AsOperator(operator): AsOperator,
	Path(account): Path<Id<Account>>,
	request: RequestInfo,
) -> Result<Json<crate::ImpersonationLink>, AuthError> {
	Ok(Json(operator.impersonate(account, &request).await?))
}

#[cfg(feature = "organizations")]
async fn operator_organizations(
	AsOperator(operator): AsOperator,
	Query(query): Query<crate::OrganizationSearch>,
) -> Result<Json<Vec<crate::OrganizationSummary>>, AuthError> {
	Ok(Json(
		operator
			.search_organizations(&query.q, query.before)
			.await?,
	))
}

#[cfg(feature = "organizations")]
async fn operator_organization(
	AsOperator(operator): AsOperator,
	Path(id): Path<Id<crate::Organization>>,
) -> Result<Json<crate::OrganizationOverview>, AuthError> {
	Ok(Json(operator.organization_overview(id).await?))
}

#[cfg(feature = "organizations")]
async fn operator_set_member_role(
	AsOperator(operator): AsOperator,
	Path((id, account)): Path<(Id<crate::Organization>, Id<Account>)>,
	request: RequestInfo,
	Json(body): Json<crate::ChangeRole>,
) -> Result<Json<crate::MemberInfo>, AuthError> {
	Ok(Json(
		operator
			.set_member_role(id, account, &body.role, &request)
			.await?,
	))
}

#[cfg(feature = "organizations")]
async fn operator_remove_member(
	AsOperator(operator): AsOperator,
	Path((id, account)): Path<(Id<crate::Organization>, Id<Account>)>,
	request: RequestInfo,
) -> Result<StatusCode, AuthError> {
	operator.remove_member(id, account, &request).await?;
	Ok(StatusCode::NO_CONTENT)
}

#[cfg(feature = "organizations")]
async fn operator_create_setup_link(
	AsOperator(operator): AsOperator,
	Path(id): Path<Id<crate::Organization>>,
	request: RequestInfo,
	Json(body): Json<crate::CreateSetupLink>,
) -> Result<Json<crate::SetupLinkMade>, AuthError> {
	Ok(Json(operator.create_setup_link(id, &body, &request).await?))
}

#[cfg(feature = "organizations")]
async fn operator_revoke_setup_link(
	AsOperator(operator): AsOperator,
	Path(id): Path<Id<crate::Organization>>,
	request: RequestInfo,
) -> Result<StatusCode, AuthError> {
	operator.revoke_setup_link(id, &request).await?;
	Ok(StatusCode::NO_CONTENT)
}

#[cfg(feature = "organizations")]
async fn operator_delete_organization(
	AsOperator(operator): AsOperator,
	Path(id): Path<Id<crate::Organization>>,
	request: RequestInfo,
) -> Result<StatusCode, AuthError> {
	operator.delete_organization(id, &request).await?;
	Ok(StatusCode::NO_CONTENT)
}

/// Follows an operator's link: the browser, signed in as the operator,
/// signs in as the account instead, and goes to the site's home page. A
/// platform's link needs no session, and ends any the browser had.
async fn impersonate(
	State(auth): State<Auth>,
	me: Option<SignedIn>,
	request: RequestInfo,
	Query(query): Query<crate::ImpersonationQuery>,
) -> Result<Response, AuthError> {
	let token = SessionToken::new(query.token);
	let sign_in = auth.impersonate_with(&token, me.as_ref(), &request).await?;
	let mut response = (StatusCode::SEE_OTHER, [(header::LOCATION, "/")]).into_response();
	response
		.headers_mut()
		.insert(header::SET_COOKIE, auth.session_cookie(&sign_in.token));
	Ok(response)
}

async fn emails(State(auth): State<Auth>, me: SignedIn) -> Result<Json<Vec<EmailInfo>>, AuthError> {
	Ok(Json(auth.emails(me.account).await?))
}

async fn add_email(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
	Json(body): Json<AddEmail>,
) -> Result<StatusCode, AuthError> {
	auth.add_email(&me, &body.email, &request).await?;
	Ok(StatusCode::NO_CONTENT)
}

async fn confirm_email(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
	Json(body): Json<ConfirmEmail>,
) -> Result<Json<EmailConfirmed>, AuthError> {
	Ok(Json(
		auth.confirm_email(&me, &body.email, &body.code, &request)
			.await?,
	))
}

async fn make_email_primary(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
	Json(body): Json<MakeEmailPrimary>,
) -> Result<StatusCode, AuthError> {
	auth.make_email_primary(&me, body.id, &request).await?;
	Ok(StatusCode::NO_CONTENT)
}

async fn remove_email(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
	Json(body): Json<RemoveEmail>,
) -> Result<StatusCode, AuthError> {
	auth.remove_email(&me, body.id, &request).await?;
	Ok(StatusCode::NO_CONTENT)
}

async fn activity(
	State(auth): State<Auth>,
	me: SignedIn,
	Query(query): Query<ActivityQuery>,
) -> Result<Json<Vec<Activity>>, AuthError> {
	Ok(Json(auth.activity(me.account, query.before).await?))
}

/// Deletes the signed-in person's account, and forgets this browser's
/// session cookie.
async fn delete_account(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
) -> Result<Response, AuthError> {
	auth.delete_own_account(&me, &request).await?;
	let mut response = StatusCode::NO_CONTENT.into_response();
	response
		.headers_mut()
		.insert(header::SET_COOKIE, auth.cleared_cookie());
	Ok(response)
}

async fn send_code(
	State(auth): State<Auth>,
	request: RequestInfo,
	Json(body): Json<SendCode>,
) -> Result<StatusCode, AuthError> {
	auth.send_email_code(&body.email, &request).await?;
	Ok(StatusCode::NO_CONTENT)
}

/// Marks a request the same-site check let through only because it sets no
/// cookie.
#[derive(Clone, Copy, Debug)]
struct CrossSite;

async fn verify_code(
	State(auth): State<Auth>,
	cross_site: Option<Extension<CrossSite>>,
	request: RequestInfo,
	Json(body): Json<VerifyCode>,
) -> Result<Response, AuthError> {
	if cross_site.is_some() && body.transport == Transport::Cookie {
		return Ok(error_response(
			StatusCode::FORBIDDEN,
			"forbidden",
			"this request came from another site",
		));
	}

	let request = RequestInfo {
		transport: body.transport,
		device_name: body.device_name,
		..request
	};
	let step = auth
		.verify_email_code(&body.email, &body.code, &request)
		.await?;
	Ok(auth.step_response(step, request.transport))
}

async fn second_factor(
	State(auth): State<Auth>,
	request: RequestInfo,
	headers: HeaderMap,
	Json(body): Json<SecondFactorCode>,
) -> Result<Response, AuthError> {
	let token = match body.transport {
		Transport::Bearer => body.token.map(SessionToken::new),
		Transport::Cookie => cookie(&headers, auth.second_factor_cookie_name()),
	}
	.ok_or(AuthError::SignInExpired)?;
	let request = RequestInfo {
		transport: body.transport,
		device_name: body.device_name,
		..request
	};

	let result = auth.complete_sign_in(&token, &body.code, &request).await;
	// A finished or abandoned step's cookie goes; a wrong code keeps it for
	// the next attempt.
	let clear = !matches!(
		result,
		Err(AuthError::InvalidCode | AuthError::RateLimited { .. })
	) && body.transport == Transport::Cookie;

	let mut response = match result {
		Ok(sign_in) => auth.signed_in_response(sign_in),
		Err(error) => error.into_response(),
	};

	if clear {
		response.headers_mut().append(
			header::SET_COOKIE,
			auth.named_cookie(auth.second_factor_cookie_name(), "", 0),
		);
	}

	Ok(response)
}

/// The app's bot check's challenge, or `404 not_found` without one.
async fn human_challenge(
	State(auth): State<Auth>,
) -> Result<Json<crate::HumanChallenge>, AuthError> {
	auth.human_challenge().map(Json).ok_or(AuthError::NotFound)
}

async fn password_settings(State(auth): State<Auth>) -> Json<crate::PasswordSettings> {
	Json(auth.password_settings())
}

async fn password_sign_in(
	State(auth): State<Auth>,
	cross_site: Option<Extension<CrossSite>>,
	request: RequestInfo,
	Json(body): Json<crate::PasswordSignIn>,
) -> Result<Response, AuthError> {
	if cross_site.is_some() && body.transport == Transport::Cookie {
		return Ok(error_response(
			StatusCode::FORBIDDEN,
			"forbidden",
			"this request came from another site",
		));
	}

	let request = RequestInfo {
		transport: body.transport,
		device_name: body.device_name,
		..request
	};
	let step = auth
		.sign_in_with_password(&body.email, &body.password, &request)
		.await?;
	Ok(auth.step_response(step, request.transport))
}

async fn reset_password(
	State(auth): State<Auth>,
	cross_site: Option<Extension<CrossSite>>,
	request: RequestInfo,
	Json(body): Json<crate::ResetPassword>,
) -> Result<Response, AuthError> {
	if cross_site.is_some() && body.transport == Transport::Cookie {
		return Ok(error_response(
			StatusCode::FORBIDDEN,
			"forbidden",
			"this request came from another site",
		));
	}

	let request = RequestInfo {
		transport: body.transport,
		device_name: body.device_name,
		..request
	};
	let step = auth
		.reset_password(&body.email, &body.code, &body.password, &request)
		.await?;
	Ok(auth.step_response(step, request.transport))
}

async fn set_password(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
	Json(body): Json<crate::SetPassword>,
) -> Result<StatusCode, AuthError> {
	auth.set_password(&me, &body.password, &request).await?;
	Ok(StatusCode::NO_CONTENT)
}

async fn remove_password(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
) -> Result<StatusCode, AuthError> {
	auth.remove_password(&me, &request).await?;
	Ok(StatusCode::NO_CONTENT)
}

async fn mfa(
	State(auth): State<Auth>,
	Enrolling(me): Enrolling,
) -> Result<Json<MfaStatus>, AuthError> {
	Ok(Json(auth.mfa_status(me.account).await?))
}

async fn default_factor(
	State(auth): State<Auth>,
	me: SignedIn,
	Json(body): Json<SetDefaultFactor>,
) -> Result<Json<MfaStatus>, AuthError> {
	Ok(Json(auth.set_default_factor(&me, body.factor).await?))
}

async fn step_up(
	State(auth): State<Auth>,
	Enrolling(me): Enrolling,
	request: RequestInfo,
	Json(body): Json<FactorCode>,
) -> Result<Response, AuthError> {
	let sign_in = auth.step_up(&me, &body.code, &request).await?;
	Ok(auth.signed_in_response(sign_in))
}

async fn begin_totp(
	State(auth): State<Auth>,
	Enrolling(me): Enrolling,
) -> Result<Json<TotpSetup>, AuthError> {
	Ok(Json(auth.begin_totp(&me).await?))
}

async fn confirm_totp(
	State(auth): State<Auth>,
	Enrolling(me): Enrolling,
	request: RequestInfo,
	Json(body): Json<FactorCode>,
) -> Result<Response, AuthError> {
	let TotpConfirmed {
		sign_in,
		recovery_codes,
	} = auth.confirm_totp(&me, &body.code, &request).await?;
	let (session, tokens, cookie) = auth.rotated(sign_in);
	let body = TotpConfirmedResponse {
		session,
		tokens,
		recovery_codes,
	};
	Ok(Auth::rotated_response(body, cookie))
}

async fn disable_totp(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
) -> Result<StatusCode, AuthError> {
	auth.disable_totp(&me, &request).await?;
	Ok(StatusCode::NO_CONTENT)
}

async fn recovery_codes(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
) -> Result<Json<RecoveryCodes>, AuthError> {
	Ok(Json(auth.regenerate_recovery_codes(&me, &request).await?))
}

async fn session(
	State(auth): State<Auth>,
	Extension(current): Extension<CurrentSession>,
) -> Result<Json<SessionResponse>, AuthError> {
	let session = match current.signed_in.as_ref().or(current.enrolling.as_ref()) {
		Some(me) => Session::find(&auth.inner.db, me.session)
			.await?
			.map(PublicSession::from),
		None => None,
	};

	#[cfg(feature = "organizations")]
	let organization = match &current.signed_in {
		Some(me) => auth.active_organization(me).await?,
		None => None,
	};

	#[cfg(not(feature = "organizations"))]
	let organization = None;

	Ok(Json(SessionResponse {
		impersonated: session.is_some()
			&& (current.request.actor.is_some() || current.request.actor_name.is_some()),
		session,
		organization,
	}))
}

async fn sign_out(
	State(auth): State<Auth>,
	Extension(current): Extension<CurrentSession>,
) -> Result<Response, AuthError> {
	if let Some(token) = &current.token {
		auth.sign_out(token, &current.request).await?;
	}

	let mut response = StatusCode::NO_CONTENT.into_response();
	response
		.headers_mut()
		.insert(header::SET_COOKIE, auth.cleared_cookie());
	Ok(response)
}

async fn refresh(
	State(auth): State<Auth>,
	request: RequestInfo,
	Json(body): Json<RefreshTokens>,
) -> Result<Json<Tokens>, AuthError> {
	let sign_in = auth
		.refresh(&SessionToken::new(body.refresh_token), &request)
		.await?;
	sign_in.tokens().map(Json).ok_or(AuthError::SignedOut)
}

async fn sessions(State(auth): State<Auth>, me: SignedIn) -> Result<Json<Vec<Device>>, AuthError> {
	Ok(Json(auth.devices(&me).await?))
}

async fn revoke(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
	Json(body): Json<RevokeSession>,
) -> Result<StatusCode, AuthError> {
	if auth.revoke(&me, body.id, &request).await? {
		Ok(StatusCode::NO_CONTENT)
	} else {
		Ok(StatusCode::NOT_FOUND)
	}
}

async fn revoke_others(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
) -> Result<StatusCode, AuthError> {
	auth.revoke_others(&me, &request).await?;
	Ok(StatusCode::NO_CONTENT)
}

async fn revoke_all(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
) -> Result<Response, AuthError> {
	auth.sign_out_everywhere(me.account, &request).await?;
	let mut response = StatusCode::NO_CONTENT.into_response();
	response
		.headers_mut()
		.insert(header::SET_COOKIE, auth.cleared_cookie());
	Ok(response)
}

async fn dev_sign_in(
	State(auth): State<Auth>,
	request: RequestInfo,
	Json(body): Json<SendCode>,
) -> Result<Response, AuthError> {
	// The development page signs in the browser it's open in.
	let request = RequestInfo {
		transport: Transport::Cookie,
		..request
	};
	let sign_in = auth.dev_sign_in(&body.email, &request).await?;
	Ok(auth.signed_in_response(sign_in))
}

/// The development mailbox, newest first.
async fn mailbox(State(auth): State<Auth>) -> Html<String> {
	let messages = auth
		.inner
		.dev_mailbox
		.as_ref()
		.map(crate::Mailbox::messages)
		.unwrap_or_default();
	let mut page = String::from(
		"<!doctype html><meta charset=utf-8><title>Mailbox</title><style>body{font:16px \
		 system-ui;max-width:40rem;margin:2rem auto;padding:0 1rem}article{border-top:1px solid \
		 #ccc;padding:1rem 0}pre{white-space:pre-wrap}</style><h1>Mailbox</h1>",
	);

	if messages.is_empty() {
		page.push_str("<p>No email yet. Ask for a sign-in code, then reload.</p>");
	}

	for mail in messages.iter().rev() {
		let _ = write!(
			page,
			"<article><p><strong>To:</strong> {}</p><h2>{}</h2><pre>{}</pre>",
			escape(&mail.to),
			escape(&mail.subject),
			escape(&mail.text)
		);

		if let Some(html) = &mail.html {
			let _ = write!(
				page,
				"<details><summary>HTML preview</summary><iframe sandbox=\"\" \
				 style=\"width:100%;min-height:520px;border:1px solid #ddd;border-radius:8px\" \
				 srcdoc=\"{}\"></iframe></details>",
				escape(html)
			);
		}

		page.push_str("</article>");
	}

	Html(page)
}

fn escape(text: &str) -> String {
	text.replace('&', "&amp;")
		.replace('<', "&lt;")
		.replace('>', "&gt;")
		.replace('"', "&quot;")
}

/// A ceremony's token: from the body for a native app, or the named cookie
/// for a browser.
fn ceremony_token(
	transport: Transport,
	body: Option<String>,
	headers: &HeaderMap,
	cookie_name: &str,
) -> Option<SessionToken> {
	match transport {
		Transport::Bearer => body.map(SessionToken::new),
		Transport::Cookie => cookie(headers, cookie_name),
	}
}

async fn passkey_sign_in_options(
	State(auth): State<Auth>,
	request: RequestInfo,
	Json(body): Json<PasskeyStep>,
) -> Result<Response, AuthError> {
	let challenge = auth.begin_passkey_sign_in(&request).await?;
	let bearer = body.transport == Transport::Bearer;
	let mut response = Json(PasskeyOptions {
		options: challenge.options,
		token: bearer.then(|| challenge.token.expose().to_owned()),
	})
	.into_response();

	if !bearer {
		let lifetime = crate::passkeys::CEREMONY_LIFETIME
			.num_seconds()
			.unsigned_abs();
		response.headers_mut().insert(
			header::SET_COOKIE,
			auth.named_cookie(
				auth.passkey_cookie_name(),
				challenge.token.expose(),
				lifetime,
			),
		);
	}

	Ok(response)
}

async fn passkey_sign_in(
	State(auth): State<Auth>,
	request: RequestInfo,
	headers: HeaderMap,
	Json(body): Json<PasskeyAssertion>,
) -> Result<Response, AuthError> {
	let token = ceremony_token(
		body.transport,
		body.token,
		&headers,
		auth.passkey_cookie_name(),
	)
	.ok_or(AuthError::PasskeyFailed)?;
	let request = RequestInfo {
		transport: body.transport,
		device_name: body.device_name,
		..request
	};
	// The ceremony works once, so its cookie goes whatever happens.
	let mut response = match auth
		.finish_passkey_sign_in(&token, &body.credential, &request)
		.await
	{
		Ok(sign_in) => auth.signed_in_response(sign_in),
		Err(error) => error.into_response(),
	};

	if body.transport == Transport::Cookie {
		response.headers_mut().append(
			header::SET_COOKIE,
			auth.named_cookie(auth.passkey_cookie_name(), "", 0),
		);
	}

	Ok(response)
}

async fn passkey_second_factor_options(
	State(auth): State<Auth>,
	request: RequestInfo,
	headers: HeaderMap,
	Json(body): Json<PasskeyStep>,
) -> Result<Json<PasskeyOptions>, AuthError> {
	let token = ceremony_token(
		body.transport,
		body.token,
		&headers,
		auth.second_factor_cookie_name(),
	)
	.ok_or(AuthError::SignInExpired)?;
	let options = auth.begin_passkey_second_factor(&token, &request).await?;
	Ok(Json(PasskeyOptions {
		options,
		token: None,
	}))
}

async fn passkey_second_factor(
	State(auth): State<Auth>,
	request: RequestInfo,
	headers: HeaderMap,
	Json(body): Json<PasskeyAssertion>,
) -> Result<Response, AuthError> {
	let token = ceremony_token(
		body.transport,
		body.token,
		&headers,
		auth.second_factor_cookie_name(),
	)
	.ok_or(AuthError::SignInExpired)?;
	let request = RequestInfo {
		transport: body.transport,
		device_name: body.device_name,
		..request
	};
	let result = auth
		.complete_sign_in_with_passkey(&token, &body.credential, &request)
		.await;
	let clear = !matches!(
		result,
		Err(AuthError::PasskeyFailed | AuthError::RateLimited { .. })
	) && body.transport == Transport::Cookie;

	let mut response = match result {
		Ok(sign_in) => auth.signed_in_response(sign_in),
		Err(error) => error.into_response(),
	};

	if clear {
		response.headers_mut().append(
			header::SET_COOKIE,
			auth.named_cookie(auth.second_factor_cookie_name(), "", 0),
		);
	}

	Ok(response)
}

async fn passkey_step_up_options(
	State(auth): State<Auth>,
	Enrolling(me): Enrolling,
	request: RequestInfo,
) -> Result<Json<PasskeyOptions>, AuthError> {
	let options = auth.begin_passkey_step_up(&me, &request).await?;
	Ok(Json(PasskeyOptions {
		options,
		token: None,
	}))
}

async fn passkey_step_up(
	State(auth): State<Auth>,
	Enrolling(me): Enrolling,
	request: RequestInfo,
	Json(body): Json<PasskeyAssertion>,
) -> Result<Response, AuthError> {
	let sign_in = auth
		.step_up_with_passkey(&me, &body.credential, &request)
		.await?;
	Ok(auth.signed_in_response(sign_in))
}

async fn passkey_register_options(
	State(auth): State<Auth>,
	Enrolling(me): Enrolling,
) -> Result<Json<crate::CreationChallengeResponse>, AuthError> {
	Ok(Json(auth.begin_passkey_registration(&me).await?))
}

async fn passkey_register(
	State(auth): State<Auth>,
	Enrolling(me): Enrolling,
	request: RequestInfo,
	Json(body): Json<AddPasskey>,
) -> Result<Response, AuthError> {
	let added = auth
		.finish_passkey_registration(&me, &body.credential, body.name.as_deref(), &request)
		.await?;
	let (session, tokens, cookie) = auth.rotated(added.sign_in);
	let response = PasskeyAddedResponse {
		passkey: added.passkey,
		session,
		tokens,
		recovery_codes: added.recovery_codes,
	};
	Ok(Auth::rotated_response(response, cookie))
}

async fn passkey_upgrade_options(
	State(auth): State<Auth>,
	me: SignedIn,
) -> Result<Json<crate::CreationChallengeResponse>, AuthError> {
	Ok(Json(auth.begin_passkey_upgrade(&me).await?))
}

async fn passkey_upgrade(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
	Json(body): Json<AddPasskey>,
) -> Result<Json<PasskeyInfo>, AuthError> {
	Ok(Json(
		auth.finish_passkey_upgrade(&me, &body.credential, &request)
			.await?,
	))
}

async fn passkeys(
	State(auth): State<Auth>,
	Enrolling(me): Enrolling,
) -> Result<Json<Vec<PasskeyInfo>>, AuthError> {
	Ok(Json(auth.passkeys(me.account).await?))
}

async fn passkey_signals(
	State(auth): State<Auth>,
	Enrolling(me): Enrolling,
) -> Result<Json<PasskeySignals>, AuthError> {
	Ok(Json(auth.passkey_signals(me.account).await?))
}

async fn rename_passkey(
	State(auth): State<Auth>,
	me: SignedIn,
	Json(body): Json<RenamePasskey>,
) -> Result<StatusCode, AuthError> {
	auth.rename_passkey(&me, body.id, &body.name).await?;
	Ok(StatusCode::NO_CONTENT)
}

async fn remove_passkey(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
	Json(body): Json<RemovePasskey>,
) -> Result<StatusCode, AuthError> {
	auth.remove_passkey(&me, body.id, &request).await?;
	Ok(StatusCode::NO_CONTENT)
}

async fn providers(State(auth): State<Auth>) -> Json<Vec<ProviderInfo>> {
	Json(auth.providers())
}

/// This app's metadata document, for a `leptoskit` provider to read: an
/// hour fresh, which the provider takes as how long to keep it.
async fn client_document(State(auth): State<Auth>, Path(provider): Path<String>) -> Response {
	match auth.client_document(&provider) {
		Some(document) => (
			[(header::CACHE_CONTROL, "public, max-age=3600")],
			Json(document),
		)
			.into_response(),
		None => StatusCode::NOT_FOUND.into_response(),
	}
}

async fn start_provider(
	State(auth): State<Auth>,
	request: RequestInfo,
	Json(body): Json<StartProviderRequest>,
) -> Result<Response, AuthError> {
	auth.provider_redirect(&body, None, &request).await
}

async fn link_provider(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
	Json(body): Json<StartProviderRequest>,
) -> Result<Response, AuthError> {
	auth.provider_redirect(&body, Some(&me), &request).await
}

impl Auth {
	/// The provider's authorization URL, and the cookie that binds the flow
	/// to this browser, or for a native app the binding in the body.
	#[cfg(feature = "oauth")]
	async fn provider_redirect(
		&self,
		body: &StartProviderRequest,
		me: Option<&SignedIn>,
		request: &RequestInfo,
	) -> Result<Response, AuthError> {
		let provider = &body.start.provider;
		let redirect_to = body.start.redirect_to.as_deref();
		let prompt = body.start.prompt;

		if let Some(native) = &body.native {
			let start = self
				.start_native_provider_prompted(provider, me, redirect_to, native, prompt, request)
				.await?;
			return Ok(Json(crate::ProviderRedirect {
				url: start.url,
				token: Some(start.binding.expose().to_owned()),
				nonce: start.nonce,
			})
			.into_response());
		}

		let start = self
			.start_provider_prompted(provider, me, redirect_to, prompt, request)
			.await?;
		let mut response = Json(crate::ProviderRedirect {
			url: start.url,
			token: None,
			nonce: None,
		})
		.into_response();
		response.headers_mut().insert(
			header::SET_COOKIE,
			self.named_cookie(self.provider_cookie_name(), start.binding.expose(), 600),
		);
		Ok(response)
	}

	/// Starts signing in with `provider` as `options` ask, and sends the
	/// browser there: a `303 See Other` to the provider's authorization
	/// page, with the same `HttpOnly` cookie `POST /auth/oauth/start` sets
	/// to bind the flow to this browser. For a route of the app's own that
	/// starts a sign-in by a link or a redirect, such as one asking for a
	/// fresh sign-in with
	/// [`ProviderOptions::fresh`](crate::ProviderOptions::fresh)
	/// before a dangerous action. The provider comes back to
	/// `/auth/callback/{provider}`, which returns to `redirect_to` with how
	/// the sign-in ended in its query, as any provider sign-in does.
	///
	/// Each call spends one of the browser's sign-in attempts and replaces
	/// the cookie of any sign-in it's in the middle of, so the route should
	/// answer only the app's own pages, never a link or form on another
	/// site: refuse a `Sec-Fetch-Site` other than `same-origin` or `none`,
	/// or, without one, an `Origin` or `Referer` that isn't the app's.
	///
	/// # Errors
	///
	/// As [`Auth::start_provider_with`].
	#[cfg(feature = "oauth")]
	pub async fn provider_sign_in_redirect(
		&self,
		provider: &str,
		redirect_to: Option<&str>,
		options: crate::ProviderOptions,
		request: &RequestInfo,
	) -> Result<Response, AuthError> {
		let request = RequestInfo {
			transport: Transport::Cookie,
			..request.clone()
		};
		let start = self
			.start_provider_with(provider, None, redirect_to, options, &request)
			.await?;
		let location = HeaderValue::from_str(&start.url)
			.map_err(|_| AuthError::Config(format!("`{provider}` has a bad authorization URL")))?;
		let mut response = StatusCode::SEE_OTHER.into_response();
		let headers = response.headers_mut();
		headers.insert(header::LOCATION, location);
		headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
		headers.insert(
			header::SET_COOKIE,
			self.named_cookie(self.provider_cookie_name(), start.binding.expose(), 600),
		);
		Ok(response)
	}

	#[cfg(not(feature = "oauth"))]
	#[allow(clippy::unused_async, reason = "it stands in for the provider flow")]
	async fn provider_redirect(
		&self,
		_body: &StartProviderRequest,
		_me: Option<&SignedIn>,
		_request: &RequestInfo,
	) -> Result<Response, AuthError> {
		Err(AuthError::UnknownProvider)
	}

	/// Sends a native app's system browser on to the app, with the
	/// provider's answer, when `params` belong to a native app's flow.
	#[cfg(feature = "oauth")]
	async fn relay_to_app(
		&self,
		provider: &str,
		params: &crate::CallbackParams,
	) -> Option<Response> {
		let location = self.native_relay(provider, params).await.ok()??;
		let mut response = StatusCode::SEE_OTHER.into_response();
		let headers = response.headers_mut();
		headers.insert(header::LOCATION, HeaderValue::from_str(&location).ok()?);
		headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
		headers.insert(
			header::REFERRER_POLICY,
			HeaderValue::from_static("no-referrer"),
		);
		Some(response)
	}

	#[cfg(not(feature = "oauth"))]
	#[allow(clippy::unused_async, reason = "it stands in for the provider flow")]
	async fn relay_to_app(
		&self,
		_provider: &str,
		_params: &crate::CallbackParams,
	) -> Option<Response> {
		None
	}

	/// Sends the browser back to `path` on this site, with how the sign-in
	/// ended in its query.
	fn back_to(path: &str, outcome: &ProviderOutcome) -> Response {
		let (path, fragment) = path
			.split_once('#')
			.map_or((path, None), |(path, fragment)| (path, Some(fragment)));
		let separator = if path.contains('?') { '&' } else { '?' };
		let mut location = format!("{path}{separator}{}", outcome.query());

		if let Some(fragment) = fragment {
			location.push('#');
			location.push_str(fragment);
		}

		let mut response = StatusCode::SEE_OTHER.into_response();
		response.headers_mut().insert(
			header::LOCATION,
			HeaderValue::from_str(&location).unwrap_or_else(|_| HeaderValue::from_static("/")),
		);
		response
	}

	/// Finishes a third-party sign-in in the browser that started it, and
	/// sends it back to the page it came from.
	async fn provider_callback(
		&self,
		provider: &str,
		headers: &HeaderMap,
		params: crate::CallbackParams,
		request: RequestInfo,
	) -> Response {
		if let Some(relay) = self.relay_to_app(provider, &params).await {
			return relay;
		}

		let request = RequestInfo {
			transport: Transport::Cookie,
			..request
		};
		let Some(binding) = cookie(headers, self.provider_cookie_name()) else {
			return Self::back_to("/", &ProviderOutcome::Failed("sign_in_expired".into()));
		};
		let result = self
			.provider_result(provider, &binding, &params, &request)
			.await;

		let (redirect_to, result) = match result {
			Ok((redirect_to, result)) => (redirect_to, result),
			Err((redirect_to, error)) => {
				let mut response = Self::back_to(
					&redirect_to,
					&ProviderOutcome::Failed(error.describe().1.error),
				);
				self.clear_provider_cookie(&mut response);
				return response;
			}
		};

		let mut device_key = None;

		let (outcome, cookie) = match result {
			crate::ProviderResult::SignedIn(sign_in) => {
				device_key = sign_in.device_key;
				(
					ProviderOutcome::SignedIn,
					Some(self.session_cookie(&sign_in.token)),
				)
			}
			crate::ProviderResult::SecondFactor(challenge) => {
				let lifetime = (challenge.expires_at - leptoskit_db::now())
					.num_seconds()
					.max(0)
					.unsigned_abs();
				let cookie = self.named_cookie(
					self.second_factor_cookie_name(),
					challenge.token.expose(),
					lifetime,
				);
				(
					ProviderOutcome::SecondFactor(challenge.factors),
					Some(cookie),
				)
			}
			crate::ProviderResult::Outcome(outcome) => (outcome, None),
		};

		let mut response = Self::back_to(&redirect_to, &outcome);

		if let Some(cookie) = cookie {
			response.headers_mut().append(header::SET_COOKIE, cookie);
		}

		if let Some(key) = &device_key {
			response
				.headers_mut()
				.append(header::SET_COOKIE, self.device_cookie(key));
		}

		// A sign-up waiting for the person's choice still needs the binding.
		if outcome != ProviderOutcome::EmailInUse {
			self.clear_provider_cookie(&mut response);
		}

		response
	}

	fn clear_provider_cookie(&self, response: &mut Response) {
		response.headers_mut().append(
			header::SET_COOKIE,
			self.named_cookie(self.provider_cookie_name(), "", 0),
		);
	}

	#[cfg(feature = "oauth")]
	async fn provider_result(
		&self,
		provider: &str,
		binding: &SessionToken,
		params: &crate::CallbackParams,
		request: &RequestInfo,
	) -> Result<(String, crate::ProviderResult), (String, AuthError)> {
		let flow = self
			.take_flow(provider, binding, params, crate::oauth::Mode::Browser)
			.await
			.map_err(|error| ("/".to_owned(), error))?;

		// A test of an organization's single sign-on keeps how it went,
		// and goes back to where it started, whether it worked or not.
		#[cfg(feature = "organizations")]
		if matches!(flow.intent, crate::providers::Intent::Test { .. }) {
			return match self.finish_sso_test(&flow, params, request).await {
				Ok(()) => Ok((
					flow.redirect_to,
					crate::ProviderResult::Outcome(ProviderOutcome::SsoTested),
				)),
				Err(error) => Err((flow.redirect_to, error)),
			};
		}

		let profile = self
			.flow_profile(&flow, params)
			.await
			.map_err(|error| ("/".to_owned(), error))?;
		let result = self
			.finish_flow(&flow, &profile, binding, request)
			.await
			.map_err(|error| (flow.redirect_to.clone(), error))?;
		Ok((flow.redirect_to, result))
	}

	#[cfg(not(feature = "oauth"))]
	#[allow(clippy::unused_async, reason = "it stands in for the provider flow")]
	async fn provider_result(
		&self,
		_provider: &str,
		_binding: &SessionToken,
		_params: &crate::CallbackParams,
		_request: &RequestInfo,
	) -> Result<(String, crate::ProviderResult), (String, AuthError)> {
		Err(("/".to_owned(), AuthError::UnknownProvider))
	}
}

async fn provider_callback_get(
	State(auth): State<Auth>,
	Path(provider): Path<String>,
	request: RequestInfo,
	headers: HeaderMap,
	Query(params): Query<crate::CallbackParams>,
) -> Response {
	auth.provider_callback(&provider, &headers, params, request)
		.await
}

/// A provider that posts its answer (`form_post`, as Apple does) posts it
/// from its own site, and `SameSite=Lax` keeps the binding cookie off that
/// request. So the cross-site post only gets a page that posts the same
/// fields again, from this site, where the cookie goes along.
async fn provider_callback_post(
	State(auth): State<Auth>,
	Path(provider): Path<String>,
	request: RequestInfo,
	headers: HeaderMap,
	axum::Form(params): axum::Form<crate::CallbackParams>,
) -> Response {
	// A native app's flow changes nothing here, so it goes straight on to
	// the app, from any site.
	if let Some(relay) = auth.relay_to_app(&provider, &params).await {
		return relay;
	}

	if auth.same_site(&Method::POST, &headers) && headers.contains_key(header::ORIGIN) {
		return auth
			.provider_callback(&provider, &headers, params, request)
			.await;
	}

	repost(&provider, &params)
}

/// The page that posts a provider's answer again, from this site.
fn repost(provider: &str, params: &crate::CallbackParams) -> Response {
	let fields = [
		("code", &params.code),
		("state", &params.state),
		("error", &params.error),
		("user", &params.user),
		("SAMLResponse", &params.saml_response),
	];
	let fields: Vec<_> = fields
		.iter()
		.filter_map(|(name, value)| Some((*name, value.as_deref()?)))
		.collect();
	// `no-referrer` would send `Origin: null`, which the post back needs.
	auto_post(
		&format!("/auth/callback/{provider}"),
		&fields,
		"form-action 'self'",
		"same-origin",
	)
}

/// A page that posts `fields` to `action` at once, or when its button is
/// pressed where scripts don't run. Its script is the only one its
/// `Content-Security-Policy` lets run, with `policy` added; it's never
/// kept in a cache; and `referrer` is its `Referrer-Policy`.
fn auto_post(
	action: &str,
	fields: &[(&str, &str)],
	policy: &str,
	referrer: &'static str,
) -> Response {
	use base64::Engine;
	use sha2::Digest;

	const SCRIPT: &str = "document.forms[0].submit()";
	let hash = base64::engine::general_purpose::STANDARD.encode(sha2::Sha256::digest(SCRIPT));
	let mut page =
		String::from("<!doctype html><meta charset=utf-8><title>Signing in…</title><body>");
	let _ = write!(page, "<form method=post action=\"{}\">", escape(action));

	for (name, value) in fields {
		let _ = write!(
			page,
			"<input type=hidden name={name} value=\"{}\">",
			escape(value)
		);
	}

	let _ = write!(
		page,
		"<noscript><button>Continue</button></noscript></form><script>{SCRIPT}</script>"
	);
	let mut response = Html(page).into_response();
	let headers = response.headers_mut();
	let policy =
		format!("default-src 'none'; script-src 'sha256-{hash}'; base-uri 'none'; {policy}");
	headers.insert(
		header::CONTENT_SECURITY_POLICY,
		HeaderValue::from_str(policy.trim_end_matches([';', ' '])).expect("the policy is ASCII"),
	);
	headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
	headers.insert(header::REFERRER_POLICY, HeaderValue::from_static(referrer));
	response
}

async fn continue_provider(
	State(auth): State<Auth>,
	request: RequestInfo,
	headers: HeaderMap,
	body: Option<Json<ContinueProvider>>,
) -> Result<Response, AuthError> {
	if let Some(Json(ContinueProvider {
		token: Some(token),
		device_name,
	})) = body
	{
		let request = RequestInfo {
			transport: Transport::Bearer,
			device_name,
			..request
		};
		let binding = SessionToken::new(token);
		let sign_in = auth.continue_provider_sign_up(&binding, &request).await?;

		return Ok(auth.signed_in_response(sign_in));
	}

	let binding = cookie(&headers, auth.provider_cookie_name()).ok_or(AuthError::SignInExpired)?;
	let request = RequestInfo {
		transport: Transport::Cookie,
		..request
	};
	let sign_in = auth.continue_provider_sign_up(&binding, &request).await?;
	let mut response = auth.signed_in_response(sign_in);
	auth.clear_provider_cookie(&mut response);
	Ok(response)
}

/// Finishes a native app's provider flow: what its system browser came
/// back with, or Sign in with Apple's ID token from the device.
async fn finish_provider(
	State(auth): State<Auth>,
	request: RequestInfo,
	Json(body): Json<FinishProvider>,
) -> Result<Json<ProviderFinished>, AuthError> {
	auth.native_provider_finished(&body, &request).await
}

impl Auth {
	#[cfg(feature = "oauth")]
	async fn native_provider_finished(
		&self,
		body: &FinishProvider,
		request: &RequestInfo,
	) -> Result<Json<ProviderFinished>, AuthError> {
		let finished = match self.finish_native_provider(body, request).await? {
			crate::ProviderResult::SignedIn(sign_in) => {
				let sign_in = *sign_in;
				ProviderFinished {
					outcome: ProviderOutcome::SignedIn,
					signed_in: Some(SignedInResponse {
						tokens: sign_in.tokens(),
						signed_up: sign_in.signed_up,
						session: PublicSession::from(sign_in.session),
					}),
					second_factor: None,
				}
			}
			crate::ProviderResult::SecondFactor(challenge) => {
				let expires_in = (challenge.expires_at - leptoskit_db::now())
					.num_seconds()
					.max(0)
					.unsigned_abs();
				ProviderFinished {
					outcome: ProviderOutcome::SecondFactor(challenge.factors.clone()),
					signed_in: None,
					second_factor: Some(SecondFactor {
						factors: challenge.factors,
						expires_in,
						token: Some(challenge.token.expose().to_owned()),
					}),
				}
			}
			crate::ProviderResult::Outcome(outcome) => ProviderFinished {
				outcome,
				signed_in: None,
				second_factor: None,
			},
		};

		Ok(Json(finished))
	}

	#[cfg(not(feature = "oauth"))]
	#[allow(clippy::unused_async, reason = "it stands in for the provider flow")]
	async fn native_provider_finished(
		&self,
		_body: &FinishProvider,
		_request: &RequestInfo,
	) -> Result<Json<ProviderFinished>, AuthError> {
		Err(AuthError::UnknownProvider)
	}
}

async fn identities(
	State(auth): State<Auth>,
	me: SignedIn,
) -> Result<Json<Vec<IdentityInfo>>, AuthError> {
	Ok(Json(auth.identities(me.account).await?))
}

async fn unlink_identity(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
	Json(body): Json<UnlinkIdentity>,
) -> Result<StatusCode, AuthError> {
	auth.unlink_identity(&me, body.id, &request).await?;
	Ok(StatusCode::NO_CONTENT)
}

async fn merge_offer(
	State(auth): State<Auth>,
	me: SignedIn,
) -> Result<Json<Option<MergeOffer>>, AuthError> {
	Ok(Json(auth.merge_offer(&me).await?))
}

async fn merge_accounts(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
	Json(body): Json<MergeAccounts>,
) -> Result<StatusCode, AuthError> {
	auth.merge_accounts(&me, &body, &request).await?;
	Ok(StatusCode::NO_CONTENT)
}

async fn merge_passkey_options(
	State(auth): State<Auth>,
	me: SignedIn,
) -> Result<Json<PasskeyOptions>, AuthError> {
	Ok(Json(PasskeyOptions {
		options: auth.begin_merge_passkey(&me).await?,
		token: None,
	}))
}

async fn cancel_merge(State(auth): State<Auth>, me: SignedIn) -> Result<StatusCode, AuthError> {
	auth.cancel_merge(&me).await?;
	Ok(StatusCode::NO_CONTENT)
}

async fn wallet_settings(State(auth): State<Auth>) -> Json<WalletSettings> {
	Json(auth.wallet_settings())
}

async fn wallets(
	State(auth): State<Auth>,
	me: SignedIn,
) -> Result<Json<Vec<WalletInfo>>, AuthError> {
	Ok(Json(auth.wallets(me.account).await?))
}

async fn wallet_link_options(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
) -> Result<Json<WalletChallenge>, AuthError> {
	Ok(Json(WalletChallenge {
		input: auth.begin_wallet_link(&me, &request).await?,
		token: None,
	}))
}

async fn link_wallet(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
	Json(body): Json<LinkWallet>,
) -> Result<Json<WalletLinked>, AuthError> {
	Ok(Json(auth.finish_wallet_link(&me, &body, &request).await?))
}

async fn wallet_proof_options(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
	Json(body): Json<ProveWallet>,
) -> Result<Json<WalletChallenge>, AuthError> {
	Ok(Json(WalletChallenge {
		input: auth
			.begin_wallet_proof(&me, &body.address, &request)
			.await?,
		token: None,
	}))
}

async fn prove_wallet(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
	Json(body): Json<WalletProof>,
) -> Result<Json<WalletInfo>, AuthError> {
	Ok(Json(auth.finish_wallet_proof(&me, &body, &request).await?))
}

async fn update_wallet(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
	Json(body): Json<UpdateWallet>,
) -> Result<Json<WalletInfo>, AuthError> {
	Ok(Json(auth.update_wallet(&me, &body, &request).await?))
}

async fn unlink_wallet(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
	Json(body): Json<UnlinkWallet>,
) -> Result<StatusCode, AuthError> {
	auth.unlink_wallet(&me, body.id, &request).await?;
	Ok(StatusCode::NO_CONTENT)
}

async fn wallet_sign_in_options(
	State(auth): State<Auth>,
	request: RequestInfo,
	Json(body): Json<WalletSignInStart>,
) -> Result<Response, AuthError> {
	let challenge = auth.begin_wallet_sign_in(&request).await?;
	let bearer = body.transport == Transport::Bearer;
	let mut response = Json(WalletChallenge {
		input: challenge.input,
		token: bearer.then(|| challenge.token.expose().to_owned()),
	})
	.into_response();

	if !bearer {
		let lifetime = crate::passkeys::CEREMONY_LIFETIME
			.num_seconds()
			.unsigned_abs();
		response.headers_mut().insert(
			header::SET_COOKIE,
			auth.named_cookie(
				auth.wallet_cookie_name(),
				challenge.token.expose(),
				lifetime,
			),
		);
	}

	Ok(response)
}

async fn wallet_sign_in(
	State(auth): State<Auth>,
	request: RequestInfo,
	headers: HeaderMap,
	Json(body): Json<WalletSignIn>,
) -> Result<Response, AuthError> {
	let token = ceremony_token(
		body.transport,
		body.token,
		&headers,
		auth.wallet_cookie_name(),
	)
	.ok_or(AuthError::WalletFailed)?;
	let request = RequestInfo {
		transport: body.transport,
		device_name: body.device_name,
		..request
	};
	// The challenge works once, so its cookie goes whatever happens.
	let mut response = match auth
		.finish_wallet_sign_in(&token, &body.proof, &request)
		.await
	{
		Ok(SignInStep::SignedIn(sign_in)) => auth.signed_in_response(*sign_in),
		Ok(SignInStep::SecondFactor(challenge)) => {
			auth.second_factor_response(challenge, request.transport)
		}
		Err(error) => error.into_response(),
	};

	if body.transport == Transport::Cookie {
		response.headers_mut().append(
			header::SET_COOKIE,
			auth.named_cookie(auth.wallet_cookie_name(), "", 0),
		);
	}

	Ok(response)
}

/// Derives a stable, isolated RPC caller key for a delegated request so
/// separate users, grants, and machine clients never collide on the nil
/// session ID used by delegated `SignedIn` records.
#[cfg(feature = "rpc")]
fn delegated_caller(delegation: &Delegation, signed_in: Option<&SignedIn>) -> String {
	if let Some(grant_id) = delegation.grant_id.as_deref().filter(|id| !id.is_empty()) {
		return format!("delegation:{grant_id}");
	}

	match signed_in {
		Some(me) => format!("delegation:{}:{}", delegation.client_id, me.account),
		None => format!("client:{}", delegation.client_id),
	}
}

/// Keep the same first-party authority on the request's database handle
/// and on identities resolved directly by the RPC server.
#[cfg(feature = "rpc")]
fn app_session(
	identity: leptoskit_rpc::Identity,
	current: &CurrentSession,
) -> leptoskit_rpc::Identity {
	if current.delegation.is_none()
		&& current.token.is_some()
		&& current.request.actor.is_none()
		&& current.request.actor_name.is_none()
		&& let Some(me) = &current.signed_in
		&& !me.session.uuid().is_nil()
	{
		return identity.with_app_session(me.account.to_string());
	}
	identity
}

/// Queries and mutations run as the signed-in person: the session the
/// layer resolved for the request, or, when the layer didn't run, the
/// request's own cookie or bearer token. Each session's idempotency keys are
/// its own.
#[cfg(feature = "rpc")]
impl leptoskit_rpc::Identify for Auth {
	fn identify<'a>(
		&'a self,
		request: &'a Parts,
	) -> Pin<
		Box<dyn Future<Output = Result<leptoskit_rpc::Identity, leptoskit_rpc::Error>> + Send + 'a>,
	> {
		Box::pin(async move {
			let current = if let Some(current) = request.extensions.get::<CurrentSession>() {
				current.clone()
			} else {
				let peer = request
					.extensions
					.get::<ConnectInfo<SocketAddr>>()
					.map(|ConnectInfo(peer)| *peer);
				self.current_session(&request.headers, peer)
					.await
					.map_err(|error| rpc_error(&error))?
			};

			let caller = if let Some(delegation) = &current.delegation {
				Some(delegated_caller(delegation, current.signed_in.as_ref()))
			} else {
				current.signed_in.as_ref().map(|me| me.session.to_string())
			};

			let mut context = crate::context(current.signed_in.clone());
			if caller.is_some()
				&& let Some(token) = &current.token
			{
				context = context.with(crate::live_identity::Credential(token.hash()));
			}
			let mut identity = app_session(leptoskit_rpc::Identity::new(context), &current);
			if let Some(delegation) = current.delegation {
				identity = match (current.signed_in, delegation.grant_id) {
					(Some(me), Some(grant)) => identity.with_agent_grant(
						delegation.scopes,
						me.account.to_string(),
						delegation.client_id,
						grant,
					),
					_ => identity.with_agent_scopes(delegation.scopes),
				};
			}
			Ok(match caller {
				Some(session) => identity.with_caller(session),
				None => identity,
			})
		})
	}

	fn identify_token<'a>(
		&'a self,
		token: &'a str,
	) -> Pin<
		Box<dyn Future<Output = Result<leptoskit_rpc::Identity, leptoskit_rpc::Error>> + Send + 'a>,
	> {
		Box::pin(async move {
			let value = HeaderValue::from_str(&format!("Bearer {token}"))
				.map_err(|_| leptoskit_rpc::Error::unauthorized("the token is invalid"))?;
			let mut request = Request::new(());
			request.headers_mut().insert(header::AUTHORIZATION, value);
			let (parts, ()) = request.into_parts();
			let identity = leptoskit_rpc::Identify::identify(self, &parts).await?;
			if identity
				.context
				.get::<crate::live_identity::Credential>()
				.is_none()
			{
				return Err(leptoskit_rpc::Error::unauthorized("the session has ended"));
			}
			Ok(identity)
		})
	}

	fn lease<'a>(
		&'a self,
		identity: &'a leptoskit_rpc::Identity,
	) -> Pin<
		Box<
			dyn Future<Output = Result<leptoskit_rpc::server::IdentityLease, leptoskit_rpc::Error>>
				+ Send
				+ 'a,
		>,
	> {
		Box::pin(crate::live_identity::lease(self, identity))
	}
}

/// What the caller of an operation hears about a failure to identify them.
#[cfg(feature = "rpc")]
fn rpc_error(error: &AuthError) -> leptoskit_rpc::Error {
	let (status, body) = error.describe();

	match status {
		StatusCode::UNAUTHORIZED => leptoskit_rpc::Error::unauthorized(body.message),
		StatusCode::FORBIDDEN => leptoskit_rpc::Error::forbidden(body.message),
		_ => leptoskit_rpc::Error::server(body.message),
	}
}

/// The `/auth/organizations` and `/auth/invitations` routes.
/// The `/auth/operator` routes, and following an operator's link.
fn operator_routes(router: Router<Auth>) -> Router<Auth> {
	#[cfg(feature = "organizations")]
	let router = operator_organization_routes(router);

	router
		.route("/auth/operator/accounts", get(operator_search))
		.route("/auth/operator/accounts/{id}", get(operator_overview))
		.route(
			"/auth/operator/accounts/{id}/activity",
			get(operator_activity),
		)
		.route(
			"/auth/operator/accounts/{id}/disable",
			post(operator_disable),
		)
		.route("/auth/operator/accounts/{id}/enable", post(operator_enable))
		.route("/auth/operator/accounts/{id}/unlock", post(operator_unlock))
		.route(
			"/auth/operator/accounts/{id}/reset-two-step",
			post(operator_reset_two_step),
		)
		.route("/auth/operator/accounts/{id}/delete", post(operator_delete))
		.route(
			"/auth/operator/accounts/{id}/sign-out",
			post(operator_sign_out),
		)
		.route("/auth/operator/summary", get(operator_summary))
		.route(
			"/auth/operator/accounts/{id}/impersonate",
			post(operator_impersonate),
		)
		.route("/auth/impersonate", get(impersonate))
}

/// Platform-authenticated synthetic test account routes, plus the one-time
/// browser sign-in link endpoint. Mounted only when a platform is configured
/// (with `/auth/test-sign-in` also available in debug builds).
#[cfg(feature = "platform")]
fn test_account_routes(router: Router<Auth>) -> Router<Auth> {
	router
		.route("/auth/test/capabilities", get(test_capabilities))
		.route(
			"/auth/test/users",
			get(test_list_users).post(test_create_user),
		)
		.route("/auth/test/users/{id}/sign-in", post(test_sign_in_user))
		.route("/auth/test/users/{id}/inbox", get(test_user_inbox))
		.route("/auth/test/users/{id}/delete", post(test_delete_user))
		.route("/auth/test/runs/{run_id}/cleanup", post(test_cleanup_run))
		.route("/auth/test-sign-in", get(test_sign_in))
}

#[cfg(feature = "platform")]
fn extract_platform_header(headers: &HeaderMap) -> Result<&str, AuthError> {
	let value = headers
		.get(crate::PLATFORM_HEADER)
		.ok_or(AuthError::PlatformToken("missing platform token"))?;
	let text = value
		.to_str()
		.map_err(|_| AuthError::PlatformToken("the platform's token isn't one it signed"))?
		.trim();
	if text.is_empty() {
		return Err(AuthError::PlatformToken("missing platform token"));
	}
	Ok(text)
}

#[cfg(feature = "platform")]
async fn test_capabilities(
	State(auth): State<Auth>,
	headers: HeaderMap,
) -> Result<Json<crate::TestAuthCapabilities>, AuthError> {
	let token = extract_platform_header(&headers)?;
	let _ = auth.verify_test_probe_token(token).await?;
	Ok(Json(auth.test_capabilities().await?))
}

#[cfg(feature = "platform")]
async fn test_list_users(
	State(auth): State<Auth>,
	headers: HeaderMap,
	Query(query): Query<crate::ListTestAccountsQuery>,
) -> Result<Json<Vec<crate::TestAccountInfo>>, AuthError> {
	let token = extract_platform_header(&headers)?;
	let _ = auth
		.verify_test_platform_token(token, crate::PlatformOperation::TestRead)
		.await?;
	Ok(Json(
		auth.list_test_accounts(query.run_id.as_deref()).await?,
	))
}

#[cfg(feature = "platform")]
async fn test_create_user(
	State(auth): State<Auth>,
	headers: HeaderMap,
	request: RequestInfo,
	Json(mut body): Json<crate::CreateTestAccountRequest>,
) -> Result<(StatusCode, Json<crate::CreatedTestAccount>), AuthError> {
	let token = extract_platform_header(&headers)?;
	let actor = auth
		.verify_test_platform_token(token, crate::PlatformOperation::TestCreateUser)
		.await?;
	if body
		.reason
		.as_deref()
		.is_none_or(|reason| reason.trim().is_empty())
	{
		body.reason.clone_from(&actor.reason);
	}
	let created = auth
		.create_test_account(body, &actor.name, actor.test_policy.as_ref(), &request)
		.await?;
	Ok((StatusCode::CREATED, Json(created)))
}

#[cfg(feature = "platform")]
async fn test_sign_in_user(
	State(auth): State<Auth>,
	headers: HeaderMap,
	Path(account): Path<Id<Account>>,
	request: RequestInfo,
	Json(mut body): Json<crate::SignInTestAccountRequest>,
) -> Result<Json<crate::TestSignInResult>, AuthError> {
	let token = extract_platform_header(&headers)?;
	let actor = auth
		.verify_test_platform_token(token, crate::PlatformOperation::TestSignInUser)
		.await?;
	if body
		.reason
		.as_deref()
		.is_none_or(|reason| reason.trim().is_empty())
	{
		body.reason.clone_from(&actor.reason);
	}
	let result = auth
		.sign_in_test_account(account, body, &actor.name, &request)
		.await?;
	Ok(Json(result))
}

#[cfg(feature = "platform")]
async fn test_user_inbox(
	State(auth): State<Auth>,
	headers: HeaderMap,
	Path(account): Path<Id<Account>>,
) -> Result<Json<Vec<crate::TestInboxMessage>>, AuthError> {
	let token = extract_platform_header(&headers)?;
	let _ = auth
		.verify_test_platform_token(token, crate::PlatformOperation::TestRead)
		.await?;
	Ok(Json(auth.read_test_inbox(account).await?))
}

#[cfg(feature = "platform")]
async fn test_delete_user(
	State(auth): State<Auth>,
	headers: HeaderMap,
	Path(account): Path<Id<Account>>,
	request: RequestInfo,
) -> Result<StatusCode, AuthError> {
	let token = extract_platform_header(&headers)?;
	let actor = auth
		.verify_test_platform_token(token, crate::PlatformOperation::TestDeleteUser)
		.await?;
	auth.delete_test_account(account, &actor.name, actor.reason.as_deref(), &request)
		.await?;
	Ok(StatusCode::NO_CONTENT)
}

#[cfg(feature = "platform")]
async fn test_cleanup_run(
	State(auth): State<Auth>,
	headers: HeaderMap,
	Path(run_id): Path<String>,
	request: RequestInfo,
) -> Result<Json<crate::CleanupRunResult>, AuthError> {
	let token = extract_platform_header(&headers)?;
	let actor = auth
		.verify_test_platform_token(token, crate::PlatformOperation::TestCleanupRun)
		.await?;
	let cleaned = auth
		.cleanup_test_run(&run_id, &actor.name, actor.reason.as_deref(), &request)
		.await?;
	Ok(Json(cleaned))
}

/// Redeems a one-time browser sign-in link for a synthetic test account, sets
/// a strictly bounded `HttpOnly` session cookie, and redirects to a validated
/// relative path on this site.
async fn test_sign_in(
	State(auth): State<Auth>,
	me: Option<SignedIn>,
	request: RequestInfo,
	Query(query): Query<crate::TestSignInQuery>,
) -> Result<Response, AuthError> {
	let location = safe_return_to(query.return_to.as_deref())?;
	let token = SessionToken::new(query.token);
	let sign_in = auth
		.redeem_test_sign_in(&token, me.as_ref(), &request)
		.await?;
	let max_age = (sign_in.session.expires_at - leptoskit_db::now())
		.num_seconds()
		.max(1)
		.unsigned_abs();
	let mut response = StatusCode::SEE_OTHER.into_response();
	let headers = response.headers_mut();
	headers.insert(header::LOCATION, location);
	headers.insert(
		header::SET_COOKIE,
		auth.cookie(sign_in.token.expose(), max_age),
	);
	headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
	headers.insert(
		header::REFERRER_POLICY,
		HeaderValue::from_static("no-referrer"),
	);
	Ok(response)
}

/// Validates a relative redirect path on this origin, rejecting external URLs,
/// protocol-relative paths, backslashes, and header-injection characters.
fn safe_return_to(raw: Option<&str>) -> Result<HeaderValue, AuthError> {
	let Some(path) = raw.map(str::trim).filter(|value| !value.is_empty()) else {
		return Ok(HeaderValue::from_static("/"));
	};
	if !path.starts_with('/')
		|| path.starts_with("//")
		|| path.starts_with("/\\")
		|| path.contains('\\')
		|| path.bytes().any(|b| b < 0x20 || b == 0x7f)
	{
		return Err(AuthError::InvalidRedirect);
	}
	HeaderValue::from_str(path).map_err(|_| AuthError::InvalidRedirect)
}

/// What operators do to organizations, which answer as unsupported when
/// the app has none.
#[cfg(feature = "organizations")]
fn operator_organization_routes(router: Router<Auth>) -> Router<Auth> {
	router
		.route("/auth/operator/organizations", get(operator_organizations))
		.route(
			"/auth/operator/organizations/{id}",
			get(operator_organization),
		)
		.route(
			"/auth/operator/organizations/{id}/members/{account}/role",
			post(operator_set_member_role),
		)
		.route(
			"/auth/operator/organizations/{id}/members/{account}/remove",
			post(operator_remove_member),
		)
		.route(
			"/auth/operator/organizations/{id}/setup-link",
			post(operator_create_setup_link),
		)
		.route(
			"/auth/operator/organizations/{id}/setup-link/revoke",
			post(operator_revoke_setup_link),
		)
		.route(
			"/auth/operator/organizations/{id}/delete",
			post(operator_delete_organization),
		)
}

#[cfg(feature = "organizations")]
fn organization_routes(router: Router<Auth>) -> Router<Auth> {
	use axum::routing::patch;

	#[cfg(feature = "oauth")]
	let router = sso_routes(router);
	#[cfg(feature = "scim")]
	let router = directory_routes(router);
	let router = setup_routes(router);

	router
		.route(
			"/auth/organizations",
			get(organizations).post(create_organization),
		)
		.route("/auth/organizations/roles", get(organization_roles))
		.route(
			"/auth/organizations/suggestions",
			get(organization_suggestions),
		)
		.route(
			"/auth/organizations/{id}",
			get(organization)
				.patch(update_organization)
				.delete(delete_organization),
		)
		.route("/auth/organizations/{id}/members", get(members))
		.route(
			"/auth/organizations/{id}/members/{account}",
			patch(set_member_role).delete(remove_member),
		)
		.route("/auth/organizations/{id}/leave", post(leave_organization))
		.route("/auth/organizations/{id}/join", post(join_organization))
		.route(
			"/auth/organizations/{id}/domains",
			get(organization_domains).post(add_organization_domain),
		)
		.route(
			"/auth/organizations/{id}/domains/{domain}",
			patch(set_domain_enrollment).delete(remove_organization_domain),
		)
		.route(
			"/auth/organizations/{id}/domains/{domain}/code",
			post(send_domain_code),
		)
		.route(
			"/auth/organizations/{id}/domains/{domain}/confirm",
			post(confirm_domain),
		)
		.route(
			"/auth/organizations/{id}/domains/{domain}/check",
			post(check_domain_record),
		)
		.route(
			"/auth/organizations/{id}/requests",
			get(membership_requests),
		)
		.route(
			"/auth/organizations/{id}/requests/{request}/accept",
			post(accept_membership_request),
		)
		.route(
			"/auth/organizations/{id}/requests/{request}/decline",
			post(decline_membership_request),
		)
		.route(
			"/auth/organizations/{id}/invitations",
			get(organization_invitations).post(invite),
		)
		.route(
			"/auth/organizations/{id}/invitations/{invitation}",
			axum::routing::delete(revoke_invitation),
		)
		.route("/auth/invitations", get(my_invitations))
		.route("/auth/invitations/link", post(invitation_for_link))
		.route("/auth/invitations/accept", post(accept_invitation))
		.route(
			"/auth/invitations/{invitation}/accept",
			post(accept_invitation_by_id),
		)
		.route(
			"/auth/invitations/{invitation}/decline",
			post(decline_invitation),
		)
		.route(
			"/auth/session/organization",
			get(active_organization).post(choose_organization),
		)
}

#[cfg(feature = "organizations")]
async fn organizations(
	State(auth): State<Auth>,
	me: SignedIn,
) -> Result<Json<Vec<crate::OrganizationInfo>>, AuthError> {
	Ok(Json(auth.my_organizations(&me).await?))
}

#[cfg(feature = "organizations")]
async fn create_organization(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
	Json(body): Json<crate::CreateOrganization>,
) -> Result<(StatusCode, Json<crate::OrganizationInfo>), AuthError> {
	let created = auth.create_organization(&me, &body, &request).await?;
	Ok((StatusCode::CREATED, Json(created)))
}

#[cfg(feature = "organizations")]
async fn organization(
	State(auth): State<Auth>,
	me: SignedIn,
	Path(id): Path<Id<crate::Organization>>,
) -> Result<Json<crate::OrganizationInfo>, AuthError> {
	Ok(Json(auth.organization(&me, id).await?))
}

#[cfg(feature = "organizations")]
async fn update_organization(
	State(auth): State<Auth>,
	me: SignedIn,
	Path(id): Path<Id<crate::Organization>>,
	Json(body): Json<crate::UpdateOrganization>,
) -> Result<Json<crate::OrganizationInfo>, AuthError> {
	Ok(Json(auth.update_organization(&me, id, &body).await?))
}

#[cfg(feature = "organizations")]
async fn delete_organization(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
	Path(id): Path<Id<crate::Organization>>,
) -> Result<StatusCode, AuthError> {
	auth.delete_organization(&me, id, &request).await?;
	Ok(StatusCode::NO_CONTENT)
}

#[cfg(feature = "organizations")]
async fn members(
	State(auth): State<Auth>,
	me: SignedIn,
	Path(id): Path<Id<crate::Organization>>,
) -> Result<Json<Vec<crate::MemberInfo>>, AuthError> {
	Ok(Json(auth.members(&me, id).await?))
}

#[cfg(feature = "organizations")]
async fn set_member_role(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
	Path((id, account)): Path<(Id<crate::Organization>, Id<Account>)>,
	Json(body): Json<crate::ChangeRole>,
) -> Result<Json<crate::MemberInfo>, AuthError> {
	Ok(Json(
		auth.set_member_role(&me, id, account, &body.role, &request)
			.await?,
	))
}

#[cfg(feature = "organizations")]
async fn remove_member(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
	Path((id, account)): Path<(Id<crate::Organization>, Id<Account>)>,
) -> Result<StatusCode, AuthError> {
	auth.remove_member(&me, id, account, &request).await?;
	Ok(StatusCode::NO_CONTENT)
}

#[cfg(feature = "organizations")]
async fn leave_organization(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
	Path(id): Path<Id<crate::Organization>>,
) -> Result<StatusCode, AuthError> {
	auth.leave_organization(&me, id, &request).await?;
	Ok(StatusCode::NO_CONTENT)
}

#[cfg(feature = "organizations")]
async fn organization_invitations(
	State(auth): State<Auth>,
	me: SignedIn,
	Path(id): Path<Id<crate::Organization>>,
) -> Result<Json<Vec<crate::InvitationInfo>>, AuthError> {
	Ok(Json(auth.invitations(&me, id).await?))
}

#[cfg(feature = "organizations")]
async fn invite(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
	Path(id): Path<Id<crate::Organization>>,
	Json(body): Json<crate::InviteMember>,
) -> Result<(StatusCode, Json<crate::InvitationInfo>), AuthError> {
	let invitation = auth.invite(&me, id, &body, &request).await?;
	Ok((StatusCode::CREATED, Json(invitation)))
}

#[cfg(feature = "organizations")]
async fn revoke_invitation(
	State(auth): State<Auth>,
	me: SignedIn,
	Path((id, invitation)): Path<(Id<crate::Organization>, Id<crate::Invitation>)>,
) -> Result<StatusCode, AuthError> {
	auth.revoke_invitation(&me, id, invitation).await?;
	Ok(StatusCode::NO_CONTENT)
}

#[cfg(feature = "organizations")]
async fn my_invitations(
	State(auth): State<Auth>,
	me: SignedIn,
) -> Result<Json<Vec<crate::PendingInvitation>>, AuthError> {
	Ok(Json(auth.my_invitations(&me).await?))
}

#[cfg(feature = "organizations")]
async fn organization_roles(
	State(auth): State<Auth>,
	_me: SignedIn,
) -> Result<Json<Vec<crate::RoleInfo>>, AuthError> {
	Ok(Json(auth.organization_roles()?))
}

#[cfg(feature = "organizations")]
async fn invitation_for_link(
	State(auth): State<Auth>,
	Json(body): Json<crate::InvitationToken>,
) -> Result<Json<crate::PendingInvitation>, AuthError> {
	Ok(Json(auth.invitation_for_link(&body.token).await?))
}

#[cfg(feature = "organizations")]
async fn accept_invitation(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
	Json(body): Json<crate::InvitationToken>,
) -> Result<Json<crate::OrganizationInfo>, AuthError> {
	Ok(Json(
		auth.accept_invitation(&me, &body.token, &request).await?,
	))
}

#[cfg(feature = "organizations")]
async fn accept_invitation_by_id(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
	Path(invitation): Path<Id<crate::Invitation>>,
) -> Result<Json<crate::OrganizationInfo>, AuthError> {
	Ok(Json(
		auth.accept_invitation_by_id(&me, invitation, &request)
			.await?,
	))
}

#[cfg(feature = "organizations")]
async fn decline_invitation(
	State(auth): State<Auth>,
	me: SignedIn,
	Path(invitation): Path<Id<crate::Invitation>>,
) -> Result<StatusCode, AuthError> {
	auth.decline_invitation(&me, invitation).await?;
	Ok(StatusCode::NO_CONTENT)
}

/// The routes of organizations' single sign-on.
#[cfg(all(feature = "organizations", feature = "oauth"))]
fn sso_routes(router: Router<Auth>) -> Router<Auth> {
	router
		.route(
			"/auth/organizations/{id}/sso",
			get(organization_sso)
				.post(save_organization_sso)
				.delete(remove_organization_sso),
		)
		.route(
			"/auth/organizations/{id}/sso/test",
			post(test_organization_sso),
		)
		.route("/auth/sso/lookup", post(sso_lookup))
		.route("/auth/sso/request", get(saml_request))
		.route("/auth/sso/{id}/metadata", get(saml_metadata))
}

/// The routes of setup links: an organization's, for those who make them,
/// and the IT admin's, who opens one, then says when they're done.
#[cfg(feature = "organizations")]
fn setup_routes(router: Router<Auth>) -> Router<Auth> {
	router
		.route(
			"/auth/organizations/{id}/setup-link",
			get(setup_link)
				.post(create_setup_link)
				.delete(revoke_setup_link),
		)
		.route("/auth/organizations/{id}/setup/finish", post(finish_setup))
		.route("/auth/setup/lookup", post(setup_invitation))
		.route("/auth/setup/claim", post(claim_setup_link))
		.route(
			"/auth/organizations/{id}/policy",
			get(organization_policy).post(set_organization_policy),
		)
}

#[cfg(feature = "organizations")]
async fn organization_policy(
	State(auth): State<Auth>,
	me: SignedIn,
	Path(id): Path<Id<crate::Organization>>,
) -> Result<Json<crate::OrganizationPolicy>, AuthError> {
	Ok(Json(auth.organization_policy(&me, id).await?))
}

#[cfg(feature = "organizations")]
async fn set_organization_policy(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
	Path(id): Path<Id<crate::Organization>>,
	Json(body): Json<crate::OrganizationPolicy>,
) -> Result<Json<crate::OrganizationPolicy>, AuthError> {
	Ok(Json(
		auth.set_organization_policy(&me, id, &body, &request)
			.await?,
	))
}

#[cfg(feature = "organizations")]
async fn setup_link(
	State(auth): State<Auth>,
	me: SignedIn,
	Path(id): Path<Id<crate::Organization>>,
) -> Result<Json<Option<crate::SetupLinkInfo>>, AuthError> {
	Ok(Json(auth.setup_link(&me, id).await?))
}

#[cfg(feature = "organizations")]
async fn create_setup_link(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
	Path(id): Path<Id<crate::Organization>>,
	Json(body): Json<crate::CreateSetupLink>,
) -> Result<Json<crate::SetupLinkMade>, AuthError> {
	Ok(Json(
		auth.create_setup_link(&me, id, &body, &request).await?,
	))
}

#[cfg(feature = "organizations")]
async fn revoke_setup_link(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
	Path(id): Path<Id<crate::Organization>>,
) -> Result<StatusCode, AuthError> {
	auth.revoke_setup_link(&me, id, &request).await?;
	Ok(StatusCode::NO_CONTENT)
}

#[cfg(feature = "organizations")]
async fn finish_setup(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
	Path(id): Path<Id<crate::Organization>>,
) -> Result<StatusCode, AuthError> {
	auth.finish_setup(&me, id, &request).await?;
	Ok(StatusCode::NO_CONTENT)
}

#[cfg(feature = "organizations")]
async fn setup_invitation(
	State(auth): State<Auth>,
	me: Option<SignedIn>,
	Json(body): Json<crate::SetupToken>,
) -> Result<Json<crate::SetupInvitation>, AuthError> {
	Ok(Json(auth.setup_invitation(me.as_ref(), &body.token).await?))
}

#[cfg(feature = "organizations")]
async fn claim_setup_link(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
	Json(body): Json<crate::SetupToken>,
) -> Result<Json<crate::SetupAccess>, AuthError> {
	Ok(Json(
		auth.claim_setup_link(&me, &body.token, &request).await?,
	))
}

/// The routes of organizations' directory sync: its settings, and the
/// SCIM endpoint their identity providers call.
#[cfg(feature = "scim")]
fn directory_routes(router: Router<Auth>) -> Router<Auth> {
	router
		.route(
			"/auth/organizations/{id}/directory",
			get(organization_directory).delete(remove_directory),
		)
		.route(
			"/auth/organizations/{id}/directory/token",
			post(create_directory_token),
		)
		.route(
			"/auth/scim/{organization}/v2/{*path}",
			axum::routing::any(scim),
		)
}

#[cfg(feature = "scim")]
async fn organization_directory(
	State(auth): State<Auth>,
	me: SignedIn,
	Path(id): Path<Id<crate::Organization>>,
) -> Result<Json<crate::OrganizationDirectory>, AuthError> {
	Ok(Json(auth.organization_directory(&me, id).await?))
}

#[cfg(feature = "scim")]
async fn create_directory_token(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
	Path(id): Path<Id<crate::Organization>>,
) -> Result<Json<crate::DirectoryToken>, AuthError> {
	Ok(Json(auth.create_directory_token(&me, id, &request).await?))
}

#[cfg(feature = "scim")]
async fn remove_directory(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
	Path(id): Path<Id<crate::Organization>>,
) -> Result<StatusCode, AuthError> {
	auth.remove_directory(&me, id, &request).await?;
	Ok(StatusCode::NO_CONTENT)
}

/// An organization's SCIM endpoint, which its identity provider calls
/// with the directory's token. Its body is read here, whatever its content
/// type says, as identity providers send `application/scim+json`.
#[cfg(feature = "scim")]
async fn scim(
	State(auth): State<Auth>,
	info: RequestInfo,
	Path((organization, path)): Path<(Id<crate::Organization>, String)>,
	Query(query): Query<Vec<(String, String)>>,
	method: Method,
	headers: HeaderMap,
	body: axum::body::Bytes,
) -> Response {
	let request = crate::ScimRequest {
		method: method.as_str().to_owned(),
		path,
		query,
		authorization: headers
			.get(header::AUTHORIZATION)
			.and_then(|value| value.to_str().ok())
			.map(str::to_owned),
		body: body.to_vec(),
	};
	let answer = auth.scim(organization, &request, &info).await;
	let status = StatusCode::from_u16(answer.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);

	let mut response = match answer.body {
		Some(body) => (status, body).into_response(),
		None => status.into_response(),
	};

	let headers = response.headers_mut();

	if headers.contains_key(header::CONTENT_TYPE) {
		headers.insert(
			header::CONTENT_TYPE,
			HeaderValue::from_static(crate::SCIM_CONTENT_TYPE),
		);
	}

	if let Some(location) = answer
		.location
		.and_then(|location| HeaderValue::from_str(&location).ok())
	{
		headers.insert(header::LOCATION, location);
	}

	if let Some(retry_after) = answer.retry_after {
		headers.insert(
			header::RETRY_AFTER,
			HeaderValue::from(retry_after.as_secs().max(1)),
		);
	}

	response
}

/// The app's SAML metadata for an organization's identity provider.
#[cfg(all(feature = "organizations", feature = "saml"))]
async fn saml_metadata(
	State(auth): State<Auth>,
	Path(id): Path<Id<crate::Organization>>,
) -> Result<Response, AuthError> {
	let metadata = auth.saml_metadata(id)?;
	let mut response = metadata.into_response();
	response.headers_mut().insert(
		header::CONTENT_TYPE,
		HeaderValue::from_static("application/samlmetadata+xml"),
	);
	Ok(response)
}

#[cfg(all(feature = "organizations", feature = "oauth", not(feature = "saml")))]
#[allow(clippy::unused_async, reason = "it stands in for SAML")]
async fn saml_metadata() -> Result<Response, AuthError> {
	Err(AuthError::NotFound)
}

/// The query of `GET /auth/sso/request`.
#[cfg(all(feature = "organizations", feature = "saml"))]
#[derive(serde::Deserialize)]
struct SamlRequestQuery {
	/// The request, sealed.
	#[serde(default)]
	r: String,
}

/// Sends a sign-in request to an identity provider that takes requests
/// only by HTTP POST: a page that posts it there, as the sign-in's start
/// sealed it in the query. The identity provider is another site, which
/// may send the browser on to another again, so where the form may go
/// isn't limited, and the page sends no `Referer`.
#[cfg(all(feature = "organizations", feature = "saml"))]
async fn saml_request(State(auth): State<Auth>, Query(query): Query<SamlRequestQuery>) -> Response {
	if let Ok(post) = auth.saml_post(&query.r) {
		return auto_post(
			&post.sso_url,
			&[
				("SAMLRequest", &post.request),
				("RelayState", &post.relay_state),
			],
			"",
			"no-referrer",
		);
	}

	let mut response = (
		StatusCode::BAD_REQUEST,
		Html(
			"<!doctype html><meta charset=utf-8><title>This sign-in has expired</title>\
			 <p>This sign-in has expired. Go back and start it again.</p>",
		),
	)
		.into_response();
	response
		.headers_mut()
		.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
	response
}

#[cfg(all(feature = "organizations", feature = "oauth", not(feature = "saml")))]
#[allow(clippy::unused_async, reason = "it stands in for SAML")]
async fn saml_request() -> Result<Response, AuthError> {
	Err(AuthError::NotFound)
}

#[cfg(all(feature = "organizations", feature = "oauth"))]
async fn organization_sso(
	State(auth): State<Auth>,
	me: SignedIn,
	Path(id): Path<Id<crate::Organization>>,
) -> Result<Json<crate::OrganizationSso>, AuthError> {
	Ok(Json(auth.organization_sso(&me, id).await?))
}

#[cfg(all(feature = "organizations", feature = "oauth"))]
async fn save_organization_sso(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
	Path(id): Path<Id<crate::Organization>>,
	Json(body): Json<crate::SaveSsoConnection>,
) -> Result<Json<crate::OrganizationSso>, AuthError> {
	Ok(Json(
		auth.save_organization_sso(&me, id, &body, &request).await?,
	))
}

#[cfg(all(feature = "organizations", feature = "oauth"))]
async fn remove_organization_sso(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
	Path(id): Path<Id<crate::Organization>>,
) -> Result<StatusCode, AuthError> {
	auth.remove_organization_sso(&me, id, &request).await?;
	Ok(StatusCode::NO_CONTENT)
}

/// Starts a test sign-in through an organization's single sign-on: the
/// identity provider's URL, and the cookie that binds the flow to this
/// browser, as `POST /auth/oauth/start` answers.
#[cfg(all(feature = "organizations", feature = "oauth"))]
async fn test_organization_sso(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
	Path(id): Path<Id<crate::Organization>>,
	Json(body): Json<crate::SsoTestStart>,
) -> Result<Response, AuthError> {
	let start = auth
		.test_organization_sso(&me, id, body.redirect_to.as_deref(), &request)
		.await?;
	let mut response = Json(crate::ProviderRedirect {
		url: start.url,
		token: None,
		nonce: None,
	})
	.into_response();
	response.headers_mut().insert(
		header::SET_COOKIE,
		auth.named_cookie(auth.provider_cookie_name(), start.binding.expose(), 600),
	);
	Ok(response)
}

#[cfg(all(feature = "organizations", feature = "oauth"))]
async fn sso_lookup(
	State(auth): State<Auth>,
	Json(body): Json<crate::SsoLookup>,
) -> Result<Json<Option<crate::SsoRoute>>, AuthError> {
	Ok(Json(auth.sso_for_email(&body.email).await?))
}

#[cfg(feature = "organizations")]
async fn organization_domains(
	State(auth): State<Auth>,
	me: SignedIn,
	Path(id): Path<Id<crate::Organization>>,
) -> Result<Json<Vec<crate::DomainInfo>>, AuthError> {
	Ok(Json(auth.organization_domains(&me, id).await?))
}

#[cfg(feature = "organizations")]
async fn add_organization_domain(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
	Path(id): Path<Id<crate::Organization>>,
	Json(body): Json<crate::AddDomain>,
) -> Result<(StatusCode, Json<crate::DomainInfo>), AuthError> {
	let added = auth
		.add_organization_domain(&me, id, &body.domain, &request)
		.await?;
	Ok((StatusCode::CREATED, Json(added)))
}

#[cfg(feature = "organizations")]
async fn set_domain_enrollment(
	State(auth): State<Auth>,
	me: SignedIn,
	Path((id, domain)): Path<(Id<crate::Organization>, Id<crate::OrganizationDomain>)>,
	Json(body): Json<crate::UpdateDomain>,
) -> Result<Json<crate::DomainInfo>, AuthError> {
	Ok(Json(
		auth.set_domain_enrollment(&me, id, domain, body.enrollment)
			.await?,
	))
}

#[cfg(feature = "organizations")]
async fn remove_organization_domain(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
	Path((id, domain)): Path<(Id<crate::Organization>, Id<crate::OrganizationDomain>)>,
) -> Result<StatusCode, AuthError> {
	auth.remove_organization_domain(&me, id, domain, &request)
		.await?;
	Ok(StatusCode::NO_CONTENT)
}

#[cfg(feature = "organizations")]
async fn send_domain_code(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
	Path((id, domain)): Path<(Id<crate::Organization>, Id<crate::OrganizationDomain>)>,
	Json(body): Json<crate::DomainCode>,
) -> Result<StatusCode, AuthError> {
	auth.send_domain_code(&me, id, domain, &body, &request)
		.await?;
	Ok(StatusCode::NO_CONTENT)
}

#[cfg(feature = "organizations")]
async fn confirm_domain(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
	Path((id, domain)): Path<(Id<crate::Organization>, Id<crate::OrganizationDomain>)>,
	Json(body): Json<crate::ConfirmDomain>,
) -> Result<Json<crate::DomainInfo>, AuthError> {
	Ok(Json(
		auth.confirm_domain(&me, id, domain, &body, &request)
			.await?,
	))
}

#[cfg(feature = "organizations")]
async fn check_domain_record(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
	Path((id, domain)): Path<(Id<crate::Organization>, Id<crate::OrganizationDomain>)>,
) -> Result<Json<crate::DomainInfo>, AuthError> {
	Ok(Json(
		auth.check_domain_record(&me, id, domain, &request).await?,
	))
}

#[cfg(feature = "organizations")]
async fn organization_suggestions(
	State(auth): State<Auth>,
	me: SignedIn,
) -> Result<Json<Vec<crate::OrganizationSuggestion>>, AuthError> {
	Ok(Json(auth.organization_suggestions(&me).await?))
}

#[cfg(feature = "organizations")]
async fn join_organization(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
	Path(id): Path<Id<crate::Organization>>,
) -> Result<Json<crate::JoinOutcome>, AuthError> {
	Ok(Json(auth.join_organization(&me, id, &request).await?))
}

#[cfg(feature = "organizations")]
async fn membership_requests(
	State(auth): State<Auth>,
	me: SignedIn,
	Path(id): Path<Id<crate::Organization>>,
) -> Result<Json<Vec<crate::MembershipRequestInfo>>, AuthError> {
	Ok(Json(auth.membership_requests(&me, id).await?))
}

#[cfg(feature = "organizations")]
async fn accept_membership_request(
	State(auth): State<Auth>,
	me: SignedIn,
	request: RequestInfo,
	Path((id, asked)): Path<(Id<crate::Organization>, Id<crate::MembershipRequest>)>,
) -> Result<StatusCode, AuthError> {
	auth.accept_membership_request(&me, id, asked, &request)
		.await?;
	Ok(StatusCode::NO_CONTENT)
}

#[cfg(feature = "organizations")]
async fn decline_membership_request(
	State(auth): State<Auth>,
	me: SignedIn,
	Path((id, asked)): Path<(Id<crate::Organization>, Id<crate::MembershipRequest>)>,
) -> Result<StatusCode, AuthError> {
	auth.decline_membership_request(&me, id, asked).await?;
	Ok(StatusCode::NO_CONTENT)
}

/// The organization the session works in: none when signed out.
#[cfg(feature = "organizations")]
async fn active_organization(
	State(auth): State<Auth>,
	Extension(current): Extension<CurrentSession>,
) -> Result<Json<Option<crate::ActiveOrganization>>, AuthError> {
	Ok(Json(match &current.signed_in {
		Some(me) => auth.active_organization(me).await?,
		None => None,
	}))
}

#[cfg(feature = "organizations")]
async fn choose_organization(
	State(auth): State<Auth>,
	me: SignedIn,
	Json(body): Json<crate::ChooseOrganization>,
) -> Result<Json<Option<crate::ActiveOrganization>>, AuthError> {
	Ok(Json(
		auth.choose_organization(&me, body.organization_id).await?,
	))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn wallet_and_merge_errors_have_stable_codes_and_keep_details_home() {
		for (error, status, code) in [
			(
				AuthError::WalletFailed,
				StatusCode::BAD_REQUEST,
				"wallet_failed",
			),
			(
				AuthError::WalletInUse,
				StatusCode::CONFLICT,
				"wallet_in_use",
			),
			(
				AuthError::UnknownWallet,
				StatusCode::NOT_FOUND,
				"unknown_wallet",
			),
			(
				AuthError::ProofRequired,
				StatusCode::FORBIDDEN,
				"proof_required",
			),
			(
				AuthError::MergeConflict("badges.user_id: duplicate key".into()),
				StatusCode::CONFLICT,
				"merge_conflict",
			),
		] {
			let (got, body) = error.describe();
			assert_eq!((got, body.error.as_str()), (status, code));
			assert!(!body.message.contains("badges"), "{}", body.message);
		}
	}

	#[test]
	#[allow(clippy::too_many_lines, reason = "one row for each error")]
	fn every_error_has_a_stable_code_and_an_http_status() {
		use std::time::Duration;

		use crate::PasswordProblem;

		let errors = [
			(
				AuthError::InvalidEmail,
				StatusCode::BAD_REQUEST,
				"invalid_email",
			),
			(
				AuthError::InvalidCode,
				StatusCode::BAD_REQUEST,
				"invalid_code",
			),
			(
				AuthError::RateLimited {
					retry_after: Duration::from_secs(5),
				},
				StatusCode::TOO_MANY_REQUESTS,
				"rate_limited",
			),
			(AuthError::Disabled, StatusCode::FORBIDDEN, "disabled"),
			(
				AuthError::Locked {
					until: leptoskit_db::now(),
				},
				StatusCode::FORBIDDEN,
				"locked",
			),
			(AuthError::SignedOut, StatusCode::UNAUTHORIZED, "signed_out"),
			(
				AuthError::SignInExpired,
				StatusCode::BAD_REQUEST,
				"sign_in_expired",
			),
			(
				AuthError::StepUpRequired,
				StatusCode::FORBIDDEN,
				"step_up_required",
			),
			(
				AuthError::Reauthenticate,
				StatusCode::FORBIDDEN,
				"reauthenticate",
			),
			(
				AuthError::AlreadyEnrolled,
				StatusCode::CONFLICT,
				"already_enrolled",
			),
			(AuthError::NotEnrolled, StatusCode::CONFLICT, "not_enrolled"),
			(
				AuthError::MfaRequired,
				StatusCode::FORBIDDEN,
				"mfa_required",
			),
			(
				AuthError::PasskeyFailed,
				StatusCode::BAD_REQUEST,
				"passkey_failed",
			),
			(
				AuthError::LastSignInMethod,
				StatusCode::CONFLICT,
				"last_sign_in_method",
			),
			(
				AuthError::AlreadyAdded,
				StatusCode::CONFLICT,
				"already_added",
			),
			(
				AuthError::PrimaryEmail,
				StatusCode::CONFLICT,
				"primary_email",
			),
			(AuthError::EmailInUse, StatusCode::CONFLICT, "email_in_use"),
			(AuthError::NotFound, StatusCode::NOT_FOUND, "not_found"),
			(
				AuthError::InvalidName,
				StatusCode::BAD_REQUEST,
				"invalid_name",
			),
			(
				AuthError::UnknownProvider,
				StatusCode::NOT_FOUND,
				"unknown_provider",
			),
			(
				AuthError::Provider("bad signature".into()),
				StatusCode::BAD_GATEWAY,
				"provider",
			),
			(
				AuthError::InvalidRedirect,
				StatusCode::BAD_REQUEST,
				"invalid_redirect",
			),
			(AuthError::Cancelled, StatusCode::BAD_REQUEST, "cancelled"),
			(
				AuthError::InvalidPassword,
				StatusCode::BAD_REQUEST,
				"invalid_password",
			),
			(
				AuthError::WeakPassword(PasswordProblem::Common),
				StatusCode::BAD_REQUEST,
				"weak_password",
			),
			(
				AuthError::Unsupported("not here"),
				StatusCode::NOT_IMPLEMENTED,
				"unsupported",
			),
			(
				AuthError::Mail(crate::MailError("the provider is down".into())),
				StatusCode::BAD_GATEWAY,
				"mail",
			),
			(
				AuthError::sign_up("closed"),
				StatusCode::UNPROCESSABLE_ENTITY,
				"sign_up",
			),
			(
				AuthError::Config("no keys".into()),
				StatusCode::INTERNAL_SERVER_ERROR,
				"server",
			),
		];

		for (error, status, code) in errors {
			let (got, body) = error.describe();
			assert_eq!((got, body.error.as_str()), (status, code), "{body:?}");
		}

		// A server's own failure never says why; the client hears only that
		// something went wrong.
		let (_, body) = AuthError::Config("AUTH_KEYS is not set".into()).describe();
		assert_eq!(body.message, "something went wrong; try again");
		let (_, body) = AuthError::Mail(crate::MailError("relay refused".into())).describe();
		assert_eq!(body.message, "the email couldn't be sent; try again");
		let (_, body) = AuthError::sign_up("closed").describe();
		assert_eq!(body.message, "the account couldn't be created");
		let (_, body) = AuthError::Provider("a forged ID token".into()).describe();
		assert_eq!(
			body.message,
			"signing in with that account didn't work; try again"
		);

		let (_, body) =
			AuthError::MergeConflict("posts.author_id: duplicate key".into()).describe();
		assert!(body.message.contains("couldn't move here"), "{body:?}");
		assert!(!body.message.contains("posts"), "{body:?}");

		// A rate limit says how long, in the body and the header.
		let limited = AuthError::RateLimited {
			retry_after: Duration::from_secs(5),
		};
		assert_eq!(limited.describe().1.retry_after, Some(5));
		assert!(limited.to_string().contains("try again in 5 seconds"));
	}

	#[tokio::test]
	async fn only_unsafe_methods_from_another_site_are_checked() {
		// Read methods always may.
		let db = leptoskit_db::testing::sqlite().await;
		let auth = Auth::builder(&db, crate::Keys::single("test", [3; 32]))
			.mailer(crate::Mailbox::new())
			.origin("https://notes.example")
			.build()
			.unwrap();
		let headers = HeaderMap::new();

		for method in [Method::GET, Method::HEAD, Method::OPTIONS] {
			assert!(auth.same_site(&method, &headers), "{method}");
		}
	}
}
