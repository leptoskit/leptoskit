//! What the `/auth` routes send and receive. Clients build these too, so
//! they need no server code.

use leptoskit_db::Id;
use leptoskit_db::Pubkey;
use leptoskit_db::Signature;
use leptoskit_db::Timestamp;
use serde::Deserialize;
use serde::Serialize;
pub use webauthn_rs_proto::CreationChallengeResponse;
pub use webauthn_rs_proto::PublicKeyCredential;
pub use webauthn_rs_proto::RegisterPublicKeyCredential;
pub use webauthn_rs_proto::RequestChallengeResponse;

use crate::EmailAddress;
use crate::Event;
use crate::EventKind;
use crate::Identity;
use crate::Passkey;
use crate::PublicSession;
use crate::SiwsInput;
use crate::Wallet;

/// The body of `POST /auth/email/send`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SendCode {
	/// The address to send a code to.
	pub email: String,
}

/// The body of `POST /auth/email/verify`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifyCode {
	/// The address the code was sent to.
	pub email: String,
	/// The code, as typed.
	pub code: String,
	/// How the device keeps its session.
	#[serde(default)]
	pub transport: Transport,
	/// What a native app calls its device, such as "Ada's iPhone", for the
	/// list of signed-in devices. Browsers are named from their user agent.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub device_name: Option<String>,
}

/// One of the signed-in person's email addresses, as `GET /auth/emails`
/// lists them: the primary one first, then the oldest.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmailInfo {
	/// The address's row.
	pub id: Id<EmailAddress>,
	/// The address, trimmed and lowercased.
	pub email: String,
	/// Whether the account's mail goes here.
	pub primary: bool,
	/// When the account last proved it receives mail here.
	pub verified_at: Option<Timestamp>,
	/// When it was added.
	pub created_at: Timestamp,
}

/// The body of `POST /auth/emails`: an address to add to the signed-in
/// account, which gets a code to confirm it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddEmail {
	/// The address.
	pub email: String,
}

/// The body of `POST /auth/emails/confirm`.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfirmEmail {
	/// The address the code was sent to.
	pub email: String,
	/// The code, as typed.
	pub code: String,
}

impl std::fmt::Debug for ConfirmEmail {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("ConfirmEmail")
			.field("email", &self.email)
			.finish_non_exhaustive()
	}
}

/// How confirming an address ended, as `POST /auth/emails/confirm` answers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "outcome", content = "email")]
#[allow(
	variant_size_differences,
	reason = "one is made per confirmation, and never kept in bulk"
)]
pub enum EmailConfirmed {
	/// It's on the signed-in account now.
	Added(EmailInfo),
	/// Another account has it, and the code proved it's the person's, so
	/// that account can be merged into this one: `GET /auth/merge`
	/// describes it.
	Merge,
}

/// The body of `POST /auth/emails/primary`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MakeEmailPrimary {
	/// The address to send the account's mail to.
	pub id: Id<EmailAddress>,
}

/// The body of `POST /auth/emails/remove`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoveEmail {
	/// The address to remove.
	pub id: Id<EmailAddress>,
}

/// The query of `GET /auth/activity`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ActivityQuery {
	/// Lists what happened before this entry, for the page after one that
	/// ended with it. `None` lists the newest.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub before: Option<Id<Event>>,
}

/// How a device keeps its session token.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Transport {
	/// In an `HttpOnly` cookie, which scripts can't read: for browsers.
	#[default]
	Cookie,
	/// As [`Tokens`] in the response body, for a native app: an access token
	/// it sends as `Authorization: Bearer`, and a refresh token it keeps in
	/// its secure store and trades for new ones at `POST /auth/refresh`.
	Bearer,
}

/// A native app's tokens. Keep the refresh token in the platform's secure
/// store; it works once, and trades for a new pair before the access token
/// expires.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tokens {
	/// Sent with each request as `Authorization: Bearer`.
	pub access_token: String,
	/// Trades for new tokens at `POST /auth/refresh`, once.
	pub refresh_token: String,
	/// Seconds until the access token stops working.
	pub expires_in: u64,
	/// This device's key, the first time it signs in: the app keeps it
	/// beside the refresh token, past signing out, and sends it as
	/// [`DEVICE_KEY_HEADER`] so the server knows the device next time. A
	/// browser's is in its device cookie instead.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub device_key: Option<String>,
}

/// The header a native app sends its device key in: what a browser's
/// device cookie holds, so the server can tell a device that signed in
/// before from a new one.
pub const DEVICE_KEY_HEADER: &str = "leptoskit-device";

/// The header that carries proof a person, not a bot, made a request: the
/// token the app's bot check, such as Cloudflare Turnstile, gave the
/// browser. Sending an emailed code and signing in with a password ask for
/// it when the app has a bot check.
pub const HUMAN_PROOF_HEADER: &str = "leptoskit-human";

/// The header a native app marks its requests with, `native`, so a bot
/// check that lets native apps through can tell them apart. Anyone can send
/// it: a bot check that trusts it trusts every client that does.
pub const CLIENT_HEADER: &str = "leptoskit-client";

/// What a bot check guards: the requests that send email or guess a
/// secret, which bots make in bulk.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HumanAction {
	/// `POST /auth/email/send`: a code that signs in, signs up, or resets a
	/// password.
	SendCode,
	/// `POST /auth/password/sign-in`.
	PasswordSignIn,
}

impl HumanAction {
	/// Its name, as a Turnstile widget's `action` carries it:
	/// `send_code` or `password_sign_in`.
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::SendCode => "send_code",
			Self::PasswordSignIn => "password_sign_in",
		}
	}
}

/// How a client proves a person is there, from `GET /auth/human-check`:
/// the client runs it when a request is refused with `human_check`, then
/// sends what it gave as [`HUMAN_PROOF_HEADER`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HumanChallenge {
	/// Which check: `turnstile` for Cloudflare Turnstile, which the
	/// browser client runs itself, or the app's own name for another.
	pub kind: String,
	/// The key the widget runs with, which is public.
	pub site_key: String,
}

impl std::fmt::Debug for Tokens {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("Tokens")
			.field("expires_in", &self.expires_in)
			.finish_non_exhaustive()
	}
}

/// The body of `POST /auth/refresh`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefreshTokens {
	/// The refresh token from the last sign-in or refresh.
	pub refresh_token: String,
}

impl std::fmt::Debug for RefreshTokens {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("RefreshTokens").finish_non_exhaustive()
	}
}

/// The answer to a successful sign-in.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SignedInResponse {
	/// The new session.
	pub session: PublicSession,
	/// Whether the account was created by this sign-in.
	pub signed_up: bool,
	/// The new tokens, only for [`Transport::Bearer`].
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub tokens: Option<Tokens>,
}

/// What `POST /auth/email/verify` answers: signed in, or the second step.
/// Untagged, so a completed sign-in reads exactly as [`SignedInResponse`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum VerifyResponse {
	/// Signed in.
	SignedIn(SignedInResponse),
	/// The account has a second factor; send a code from it to
	/// `POST /auth/second-factor`.
	SecondFactor(SecondFactorResponse),
}

/// The second step of signing in, as `POST /auth/email/verify` describes
/// it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecondFactorResponse {
	/// What the step accepts.
	pub second_factor: SecondFactor,
}

/// The second step of signing in.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecondFactor {
	/// The factors the account can use, best first.
	pub factors: Vec<Factor>,
	/// Seconds until the step expires and signing in starts again.
	pub expires_in: u64,
	/// What a native app sends back with the code. A browser gets it in an
	/// `HttpOnly` cookie instead, so this is `None` there.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub token: Option<String>,
}

impl std::fmt::Debug for SecondFactor {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("SecondFactor")
			.field("factors", &self.factors)
			.field("expires_in", &self.expires_in)
			.finish_non_exhaustive()
	}
}

/// A way to prove who you are a second time. It's written in `snake_case`,
/// in JSON and in the database.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, leptoskit_db::Enum)]
pub enum Factor {
	/// A six-digit code from an authenticator app.
	Totp,
	/// One of the account's recovery codes, which each work once.
	RecoveryCode,
	/// One of the account's passkeys.
	Passkey,
}

/// The body of `POST /auth/second-factor`.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecondFactorCode {
	/// A code from the authenticator app, or a recovery code, as typed.
	pub code: String,
	/// A native app's [`SecondFactor::token`]. A browser's comes in its
	/// cookie.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub token: Option<String>,
	/// How the device keeps its session.
	#[serde(default)]
	pub transport: Transport,
	/// What a native app calls its device.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub device_name: Option<String>,
}

impl std::fmt::Debug for SecondFactorCode {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("SecondFactorCode")
			.field("transport", &self.transport)
			.field("device_name", &self.device_name)
			.finish_non_exhaustive()
	}
}

/// The body of `POST /auth/password/sign-in`. Its `Debug` leaves the
/// password out.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasswordSignIn {
	/// The account's email address.
	pub email: String,
	/// The password, as typed.
	pub password: String,
	/// How the device keeps its session.
	#[serde(default)]
	pub transport: Transport,
	/// What a native app calls its device.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub device_name: Option<String>,
}

impl std::fmt::Debug for PasswordSignIn {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("PasswordSignIn")
			.field("email", &self.email)
			.field("transport", &self.transport)
			.field("device_name", &self.device_name)
			.finish_non_exhaustive()
	}
}

/// The body of `POST /auth/password`: the signed-in person's new
/// password. Its `Debug` leaves it out.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetPassword {
	/// The new password, as typed.
	pub password: String,
}

impl std::fmt::Debug for SetPassword {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("SetPassword").finish_non_exhaustive()
	}
}

/// The body of `POST /auth/password/reset`: a code from
/// `POST /auth/email/send`, and the new password. Its `Debug` leaves both
/// out.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResetPassword {
	/// The address the code was sent to.
	pub email: String,
	/// The emailed code, as typed.
	pub code: String,
	/// The new password, as typed.
	pub password: String,
	/// How the device keeps its session.
	#[serde(default)]
	pub transport: Transport,
	/// What a native app calls its device.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub device_name: Option<String>,
}

impl std::fmt::Debug for ResetPassword {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("ResetPassword")
			.field("email", &self.email)
			.field("transport", &self.transport)
			.field("device_name", &self.device_name)
			.finish_non_exhaustive()
	}
}

/// Whether this server takes passwords, and the rules for new ones, from
/// `GET /auth/password/config`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasswordSettings {
	/// Whether people may set a password and sign in with it.
	pub enabled: bool,
	/// The fewest characters a new password may have.
	pub min_length: u32,
	/// The most characters a password may have.
	pub max_length: u32,
}

/// The body of `POST /auth/step-up` and `POST /auth/totp/confirm`: a code
/// from the authenticator app, or for step-up a recovery code.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FactorCode {
	/// The code, as typed.
	pub code: String,
}

impl std::fmt::Debug for FactorCode {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("FactorCode").finish_non_exhaustive()
	}
}

/// The answer to `GET /auth/mfa`: the second factors the account has on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MfaStatus {
	/// Whether an authenticator app is on.
	pub totp: bool,
	/// How many unused recovery codes are left.
	pub recovery_codes: u32,
	/// How many passkeys can be the second step: every one the account has,
	/// except while its only passkeys are ones the password manager saved
	/// on its own ([`PasskeyInfo::automatic`]), when none can.
	#[serde(default)]
	pub passkeys: u32,
	/// Whether the account must have a second factor, as `[auth] mfa` or
	/// `required_for` says. Until it has one, its sessions may only set one
	/// up.
	#[serde(default)]
	pub required: bool,
	/// Whether the account has a password. It's a first factor, like an
	/// emailed code, never a second one.
	#[serde(default)]
	pub password: bool,
	/// The factor the second step of signing in, and step-up, start with:
	/// [`Factor::Passkey`] or [`Factor::Totp`], whichever the person chose
	/// with `POST /auth/mfa/default`, or a passkey when they haven't chosen.
	/// `None` without either.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub default_factor: Option<Factor>,
}

impl MfaStatus {
	/// Whether the account has a second factor: an authenticator app or a
	/// passkey.
	pub const fn enrolled(&self) -> bool {
		self.totp || self.passkeys > 0
	}
}

/// The body of `POST /auth/mfa/default`: the factor the second step of
/// signing in starts with, [`Factor::Passkey`] or [`Factor::Totp`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetDefaultFactor {
	/// The factor, which the account must have.
	pub factor: Factor,
}

/// A new authenticator app's secret, from `POST /auth/totp`. Show `uri` as
/// a QR code, or as a link on the phone itself, and `secret` for typing in.
/// Its `Debug` leaves both out.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TotpSetup {
	/// The secret, in base32, as authenticator apps take it typed in.
	pub secret: String,
	/// The `otpauth://` link that carries the secret, the app's name, and
	/// the account's address.
	pub uri: String,
}

impl std::fmt::Debug for TotpSetup {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("TotpSetup").finish_non_exhaustive()
	}
}

/// Recovery codes, shown once: ten, each working once in place of a code
/// from the authenticator app. Its `Debug` gives only how many.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryCodes {
	/// The codes, such as `K7QMR-2XDPA`.
	pub codes: Vec<String>,
}

impl std::fmt::Debug for RecoveryCodes {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("RecoveryCodes")
			.field("count", &self.codes.len())
			.finish_non_exhaustive()
	}
}

/// The answer to `POST /auth/totp/confirm`: the session, now at `aal2` with
/// a new token, and recovery codes when the account had none.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TotpConfirmedResponse {
	/// The session.
	pub session: PublicSession,
	/// A native app's new tokens.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub tokens: Option<Tokens>,
	/// New recovery codes, shown once.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub recovery_codes: Option<RecoveryCodes>,
}

/// The answer to `GET /auth/session`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionResponse {
	/// The request's session, or `None` when it's signed out.
	pub session: Option<PublicSession>,
	/// Whether an operator is signed in as the account, to see what its
	/// owner sees: the pages should say so.
	#[serde(default)]
	pub impersonated: bool,
	/// The organization the session is working in, with the person's role
	/// there, when the app has organizations and they chose one.
	#[serde(default)]
	pub organization: Option<ActiveOrganization>,
}

/// One of the signed-in person's sessions, as `GET /auth/sessions` lists
/// them: one per device, with what its browser said about it and where it
/// was last used from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Device {
	/// The session.
	#[serde(flatten)]
	pub session: PublicSession,
	/// Whether it's the session the request came from.
	pub current: bool,
	/// The browser, such as "Chrome" or "Firefox", or "Electron" for a
	/// desktop app built on it. `None` for one of the app's own native apps,
	/// or an agent it couldn't read.
	#[serde(default)]
	pub browser: Option<String>,
	/// The browser's version, as it gave it, such as "131.0.0.0".
	#[serde(default)]
	pub browser_version: Option<String>,
	/// The operating system, such as "macOS", "Windows", "iOS", or
	/// "Android". Browsers stopped saying which version, so this doesn't.
	#[serde(default)]
	pub os: Option<String>,
	/// What kind of device it is.
	#[serde(default)]
	pub kind: DeviceKind,
	/// The IP address it was last used from.
	#[serde(default)]
	pub ip_address: Option<String>,
	/// Roughly where that was, when the server knows: see `Locate`.
	#[serde(default)]
	pub place: Option<Place>,
}

/// Something that happened to the signed-in person's account, as `GET
/// /auth/activity` lists them, newest first: a sign-in, a new passkey, a
/// changed password, a disconnected app. Like [`Device`], it says what the
/// browser was and roughly where; never a credential.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Activity {
	/// The entry, for [`ActivityQuery::before`].
	pub id: Id<Event>,
	/// What happened, such as `signed_in` or `passkey_added`.
	pub kind: EventKind,
	/// Whether an operator did it, such as support disabling the account,
	/// rather than its owner. Their device and whereabouts aren't given.
	#[serde(default)]
	pub by_operator: bool,
	/// What it concerns, such as the app that was connected.
	#[serde(default)]
	pub detail: Option<String>,
	/// When it happened.
	pub at: Timestamp,
	/// The browser it came from, such as "Chrome", when it said.
	#[serde(default)]
	pub browser: Option<String>,
	/// The browser's version, as it gave it.
	#[serde(default)]
	pub browser_version: Option<String>,
	/// The operating system, such as "macOS".
	#[serde(default)]
	pub os: Option<String>,
	/// The IP address it came from.
	#[serde(default)]
	pub ip_address: Option<String>,
	/// Roughly where that was, when the server knew.
	#[serde(default)]
	pub place: Option<Place>,
	/// Who acted for the platform hosting the app, such as "LeptosKit
	/// Cloud: Ana Lima", when its [`PlatformOperation`] did it. Only
	/// operators see it; the account's owner sees only
	/// [`by_operator`](Self::by_operator).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub actor_name: Option<String>,
}

/// What kind of device a session is on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
	/// A desktop or laptop browser, or a desktop app built on one.
	Desktop,
	/// A phone's browser.
	Phone,
	/// A tablet's browser.
	Tablet,
	/// One of the app's own native apps, which signs in with tokens.
	App,
	/// One whose user agent didn't say.
	#[default]
	Unknown,
}

/// Roughly where a request came from: a city at most, never closer.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Place {
	/// The city, such as "Lagos".
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub city: Option<String>,
	/// The country, as its ISO 3166-1 alpha-2 code, such as "NG".
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub country: Option<String>,
}

/// The longest city name kept, in characters.
const CITY_LENGTH: usize = 100;

impl Place {
	/// A place from what an edge network or an IP geolocation database said, keeping
	/// only what's usable: a city of printable characters, at most 100 of
	/// them, and a country that's two letters, upper-cased. Cloudflare's
	/// `XX` (no country) and `T1` (Tor) aren't countries. `None` when
	/// neither is left.
	pub fn new(city: Option<&str>, country: Option<&str>) -> Option<Self> {
		let city = city
			.map(str::trim)
			.filter(|city| !city.is_empty() && !city.chars().any(char::is_control))
			.map(|city| city.chars().take(CITY_LENGTH).collect::<String>());
		let country = country
			.map(str::trim)
			.filter(|country| {
				country.len() == 2 && country.bytes().all(|byte| byte.is_ascii_alphabetic())
			})
			.map(str::to_ascii_uppercase)
			.filter(|country| country != "XX" && country != "T1");

		(city.is_some() || country.is_some()).then_some(Self { city, country })
	}
}

/// The body of `POST /auth/sessions/revoke`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevokeSession {
	/// The session to end.
	pub id: Id<crate::Session>,
}

/// Why an `/auth` request failed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorResponse {
	/// What went wrong, for code to match on: `invalid_email`,
	/// `invalid_code`, `rate_limited`, `disabled`, `locked`, `signed_out`,
	/// `sign_in_expired`, `step_up_required`, `reauthenticate`,
	/// `already_enrolled`, `not_enrolled`, `mfa_required`, `passkey_failed`,
	/// `unknown_passkey`, `unavailable_factor`,
	/// `last_sign_in_method`, `already_added`, `primary_email`,
	/// `email_in_use`, `not_found`, `invalid_name`,
	/// `unknown_provider`, `provider`, `invalid_redirect`, `cancelled`,
	/// `wallet_failed`, `wallet_in_use`, `unknown_wallet`, `proof_required`,
	/// `merge_conflict`, `invalid_password`, `weak_password`, `new_device`,
	/// `human_check`, `address_not_allowed`, `operator_refused`,
	/// `organization_refused`, `organization_policy`, `unsupported`,
	/// `forbidden`, `mail`, `sign_up`, or `server`; and from
	/// the client, `network` when the server can't be reached, `config` when
	/// the app isn't set up to reach it, `storage` when a native app's secure
	/// store fails, `cancelled` when the person dismissed a passkey or wallet
	/// prompt, `no_wallet` when the browser has no wallet by that name, or
	/// `unsupported` when this device can't do that yet, such as wallets in
	/// a native app.
	pub error: String,
	/// What went wrong, for people.
	pub message: String,
	/// For `rate_limited`, how many seconds until the next attempt counts.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub retry_after: Option<u64>,
}

impl ErrorResponse {
	/// Whether a passkey sign-in failed after the person chose a passkey,
	/// rather than being stopped or never offered: worth telling them even
	/// when it began in the email field's autofill, since they picked one
	/// there.
	#[must_use]
	pub fn passkey_was_chosen(&self) -> bool {
		matches!(
			self.error.as_str(),
			"unknown_passkey" | "passkey_failed" | "disabled" | "locked"
		)
	}
}

/// One of the signed-in person's passkeys, as `GET /auth/passkeys` lists
/// them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasskeyInfo {
	/// The passkey.
	pub id: Id<Passkey>,
	/// What the person calls it.
	pub name: String,
	/// Whether it's synced to their other devices, such as through a
	/// password manager.
	pub backed_up: bool,
	/// Whether their password manager saved it on its own, right after a
	/// password sign-in. It signs in, but only becomes a second step once
	/// they add a passkey themselves or turn on an authenticator app.
	#[serde(default)]
	pub automatic: bool,
	/// When it was added.
	pub created_at: Timestamp,
	/// When it last signed in or confirmed it's them.
	pub last_used_at: Option<Timestamp>,
}

/// What a device's passkey manager needs to keep its list of the signed-in
/// person's passkeys for this site true, as `GET /auth/passkeys/signals`
/// answers: the [WebAuthn Signal API]'s `signalAllAcceptedCredentials` and
/// `signalCurrentUserDetails`, for each of `user_ids`. A passkey removed
/// here stops being offered, and each shows the name the account has now.
///
/// [WebAuthn Signal API]: https://w3c.github.io/webauthn/#sctn-signal-methods
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasskeySignals {
	/// The relying party: the site's host.
	pub rp_id: String,
	/// The user handles the account's passkeys carry, base64url: its own,
	/// then those of accounts merged into it, whose passkeys came along.
	pub user_ids: Vec<String>,
	/// Every passkey the account has, base64url. One its passkey manager
	/// holds that isn't here was removed.
	pub credential_ids: Vec<String>,
	/// The name its passkeys show: the primary email, or the app's name,
	/// as when they were added.
	pub name: String,
}

/// What a device needs to ask its passkeys for a signature: the WebAuthn
/// options, and for a native app the token that matches its answer to this
/// request. A browser gets that in an `HttpOnly` cookie instead.
#[derive(Clone, Serialize, Deserialize)]
pub struct PasskeyOptions {
	/// The options for `navigator.credentials.get`.
	pub options: RequestChallengeResponse,
	/// What a native app sends back with the signature.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub token: Option<String>,
}

impl std::fmt::Debug for PasskeyOptions {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("PasskeyOptions").finish_non_exhaustive()
	}
}

/// The body of `POST /auth/passkey/sign-in/options` and
/// `POST /auth/passkey/second-factor/options`.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasskeyStep {
	/// For the second step, a native app's [`SecondFactor::token`]. A
	/// browser's comes in its cookie.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub token: Option<String>,
	/// How the device keeps its session, and so where the ceremony's own
	/// token goes: a cookie, or the body.
	#[serde(default)]
	pub transport: Transport,
}

impl std::fmt::Debug for PasskeyStep {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("PasskeyStep").finish_non_exhaustive()
	}
}

/// A passkey's signature, for `POST /auth/passkey/sign-in`,
/// `/auth/passkey/second-factor`, and `/auth/passkey/step-up`.
#[derive(Clone, Serialize, Deserialize)]
pub struct PasskeyAssertion {
	/// What `navigator.credentials.get` returned.
	pub credential: PublicKeyCredential,
	/// A native app's [`PasskeyOptions::token`], or for the second step its
	/// [`SecondFactor::token`].
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub token: Option<String>,
	/// How the device keeps its session.
	#[serde(default)]
	pub transport: Transport,
	/// What a native app calls its device.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub device_name: Option<String>,
}

impl std::fmt::Debug for PasskeyAssertion {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("PasskeyAssertion")
			.field("transport", &self.transport)
			.field("device_name", &self.device_name)
			.finish_non_exhaustive()
	}
}

/// The body of `POST /auth/passkey/register`: the new passkey, and what to
/// call it. `POST /auth/passkey/upgrade` takes it too, without a name: a
/// passkey the password manager saved on its own is named after it.
#[derive(Clone, Serialize, Deserialize)]
pub struct AddPasskey {
	/// What `navigator.credentials.create` returned.
	pub credential: RegisterPublicKeyCredential,
	/// A name, such as "Work laptop". Without one, it's named after its
	/// provider, such as "1Password", when the passkey says which, and
	/// otherwise after the device that added it.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub name: Option<String>,
}

impl std::fmt::Debug for AddPasskey {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("AddPasskey")
			.field("name", &self.name)
			.finish_non_exhaustive()
	}
}

/// The answer to `POST /auth/passkey/register`: the passkey, the session,
/// now at `aal2` with a new token, and recovery codes when the account had
/// none.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PasskeyAddedResponse {
	/// The new passkey.
	pub passkey: PasskeyInfo,
	/// The session.
	pub session: PublicSession,
	/// A native app's new tokens.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub tokens: Option<Tokens>,
	/// New recovery codes, shown once.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub recovery_codes: Option<RecoveryCodes>,
}

/// The body of `POST /auth/passkeys/rename`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenamePasskey {
	/// The passkey.
	pub id: Id<Passkey>,
	/// Its new name: 1 to 100 characters.
	pub name: String,
}

/// The body of `POST /auth/passkeys/remove`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemovePasskey {
	/// The passkey.
	pub id: Id<Passkey>,
}

/// A third-party sign-in provider the server has set up, as
/// `GET /auth/providers` lists them.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ProviderInfo {
	/// Its ID in `[auth.providers]`, such as `google`.
	pub id: String,
	/// Its name, for a button: "Google".
	pub name: String,
}

/// Which provider to sign in with, and where to come back to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartProvider {
	/// The provider's ID, such as `google`.
	pub provider: String,
	/// The path on this site to come back to, such as `/settings`. Anything
	/// else is refused. Defaults to `/`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub redirect_to: Option<String>,
	/// What the provider should ask the person before it answers, such as
	/// [`Prompt::Login`] to switch accounts. `None` lets the provider
	/// decide, which usually reuses whoever is signed in there.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub prompt: Option<Prompt>,
}

/// What a provider asks the person before it answers, sent as OpenID
/// Connect's `prompt` parameter. A provider that doesn't know it ignores it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Prompt {
	/// Sign in again, even when someone is signed in at the provider:
	/// how a person switches to another account there.
	Login,
	/// Show the provider's account picker.
	SelectAccount,
}

impl Prompt {
	/// The parameter's value: `login` or `select_account`.
	#[must_use]
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::Login => "login",
			Self::SelectAccount => "select_account",
		}
	}
}

/// What the client sends `POST /auth/oauth/start` and `POST /auth/oauth/link`:
/// the app's [`StartProvider`], and for a native app how it goes through the
/// provider's sign-in. The client fills that in; app code never does.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartProviderRequest {
	/// The provider, and where to come back to.
	#[serde(flatten)]
	pub start: StartProvider,
	/// How a native app signs in, which also says it keeps its session as
	/// [`Tokens`]. `None` in a browser.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub native: Option<NativeStart>,
}

/// How a native app goes through a provider's sign-in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NativeStart {
	/// In the system browser, never a web view in the app (RFC 8252). The
	/// provider sends the browser back to this site, which sends it on to
	/// `return_to`: the app's own address on this site's
	/// `/auth/native/return`, a loopback address with that path for a
	/// desktop app, or `<package id>:/auth/native/return`.
	Browser {
		/// Where the system browser comes back to the app.
		return_to: String,
	},
	/// With Sign in with Apple on the device itself, which answers with an
	/// ID token for the app's bundle ID.
	AppleId,
}

/// Where to send the browser to sign in with a provider.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderRedirect {
	/// The provider's authorization page.
	pub url: String,
	/// For a native app: what binds the flow to it, sent back to
	/// `POST /auth/oauth/finish`. A browser keeps it in an `HttpOnly`
	/// cookie instead, so this is `None` there.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub token: Option<String>,
	/// For [`NativeStart::AppleId`]: the nonce to give Sign in with Apple,
	/// which its ID token must carry.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub nonce: Option<String>,
}

impl std::fmt::Debug for ProviderRedirect {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("ProviderRedirect")
			.field("url", &self.url)
			.finish_non_exhaustive()
	}
}

/// The body of `POST /auth/oauth/finish`: a native app's provider flow,
/// back from the system browser or from Sign in with Apple.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FinishProvider {
	/// The provider's ID, such as `google`.
	pub provider: String,
	/// [`ProviderRedirect::token`], from starting the flow.
	pub token: String,
	/// The `state` the browser came back with.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub state: Option<String>,
	/// The authorization code it came back with.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub code: Option<String>,
	/// Why the provider refused, such as `access_denied`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub error: Option<String>,
	/// Sign in with Apple's name, sent on the first sign-in only: the web
	/// flow's `user` JSON, or `{"name":{"firstName":…,"lastName":…}}` from
	/// the device.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub user: Option<String>,
	/// The ID token Sign in with Apple gave the device.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub id_token: Option<String>,
	/// What the app calls this device, for the list of signed-in devices.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub device_name: Option<String>,
}

impl std::fmt::Debug for FinishProvider {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("FinishProvider")
			.field("provider", &self.provider)
			.field("error", &self.error)
			.finish_non_exhaustive()
	}
}

/// What `POST /auth/oauth/finish` answers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProviderFinished {
	/// How it ended, as a browser's return page would say.
	pub outcome: ProviderOutcome,
	/// The new session and its tokens, when it signed in.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub signed_in: Option<SignedInResponse>,
	/// The second step, when the account has a second factor.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub second_factor: Option<SecondFactor>,
}

/// The body a native app sends to `POST /auth/oauth/continue`, after the
/// outcome [`ProviderOutcome::EmailInUse`]. A browser sends none: its
/// binding is in a cookie.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContinueProvider {
	/// [`ProviderRedirect::token`], from starting the flow. Without it, the
	/// browser's cookie binds the sign-up.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub token: Option<String>,
	/// What the app calls this device.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub device_name: Option<String>,
}

impl std::fmt::Debug for ContinueProvider {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("ContinueProvider")
			.field("device_name", &self.device_name)
			.finish_non_exhaustive()
	}
}

/// One of the signed-in person's connected accounts, as
/// `GET /auth/identities` lists them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdentityInfo {
	/// The connection.
	pub id: Id<Identity>,
	/// The provider's ID, such as `google`.
	pub provider: String,
	/// The provider's name, such as "Google".
	pub provider_name: String,
	/// Their name or username there.
	pub name: Option<String>,
	/// The address the provider gave.
	pub email: Option<String>,
	/// Whether that address is one of the account's confirmed addresses.
	/// When the provider gave one it doesn't vouch for (see
	/// [`EmailTrust`](crate::EmailTrust)), it isn't, and the app can offer
	/// to add it: `add_email` sends it a code.
	#[serde(default)]
	pub email_confirmed: bool,
	/// When it was connected.
	pub created_at: Timestamp,
	/// When it last signed in.
	pub last_used_at: Option<Timestamp>,
}

/// The body of `POST /auth/identities/unlink`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnlinkIdentity {
	/// The connection to remove.
	pub id: Id<Identity>,
}

/// How a third-party sign-in ended, as the `auth` query parameter on the
/// page it returns to says.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderOutcome {
	/// Signed in: the session query is out of date.
	SignedIn,
	/// The account has two-step verification: finish signing in with one
	/// of these factors.
	SecondFactor(Vec<Factor>),
	/// The provider's account is now connected to the signed-in one.
	Linked,
	/// It was already connected to the signed-in one.
	AlreadyLinked,
	/// It belongs to another account, which can be merged into this one.
	Merge,
	/// An account with the provider's email address already exists. Sign in
	/// to it to connect the provider, or continue with a separate account.
	EmailInUse,
	/// A test sign-in through an organization's single sign-on finished,
	/// whether it worked or not:
	/// [`OrganizationSso`]'s connection says how it went.
	SsoTested,
	/// It failed, with the [`ErrorResponse::error`] code.
	Failed(String),
}

impl ProviderOutcome {
	/// The outcome a page's query string, such as `?auth=signed_in`, holds.
	pub fn from_query(query: &str) -> Option<Self> {
		let mut outcome = None;
		let mut error = None;
		let mut factors = Vec::new();

		for pair in query.trim_start_matches('?').split('&') {
			match pair.split_once('=') {
				Some(("auth", value)) => outcome = Some(value),
				Some(("auth_error", value)) => error = Some(value),
				Some(("auth_factors", value)) => {
					factors = value
						.split(',')
						.filter_map(|factor| match factor {
							"passkey" => Some(Factor::Passkey),
							"totp" => Some(Factor::Totp),
							"recovery_code" => Some(Factor::RecoveryCode),
							_ => None,
						})
						.collect();
				}
				_ => {}
			}
		}

		Some(match outcome? {
			"signed_in" => Self::SignedIn,
			"second_factor" => Self::SecondFactor(factors),
			"linked" => Self::Linked,
			"already_linked" => Self::AlreadyLinked,
			"merge" => Self::Merge,
			"email_in_use" => Self::EmailInUse,
			"sso_tested" => Self::SsoTested,
			"error" => {
				let code = error.filter(|code| {
					!code.is_empty()
						&& code
							.bytes()
							.all(|byte| byte.is_ascii_lowercase() || byte == b'_')
				});
				Self::Failed(code.unwrap_or("provider").to_owned())
			}
			_ => return None,
		})
	}

	/// The query parameters that carry it.
	pub fn query(&self) -> String {
		match self {
			Self::SignedIn => "auth=signed_in".into(),
			Self::SecondFactor(factors) => {
				let factors: Vec<&str> = factors
					.iter()
					.map(|factor| match factor {
						Factor::Passkey => "passkey",
						Factor::Totp => "totp",
						Factor::RecoveryCode => "recovery_code",
					})
					.collect();
				format!("auth=second_factor&auth_factors={}", factors.join(","))
			}
			Self::Linked => "auth=linked".into(),
			Self::AlreadyLinked => "auth=already_linked".into(),
			Self::Merge => "auth=merge".into(),
			Self::EmailInUse => "auth=email_in_use".into(),
			Self::SsoTested => "auth=sso_tested".into(),
			Self::Failed(code) => format!("auth=error&auth_error={code}"),
		}
	}
}

/// What merging would do, from `GET /auth/merge`: the other account, which
/// the person just proved they control, and what it still needs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeOffer {
	/// The provider whose sign-in found the other account.
	pub provider: String,
	/// When the other account was created.
	pub created_at: Timestamp,
	/// Its verified email addresses, which move here.
	pub emails: Vec<String>,
	/// Its connected accounts' providers, which move here.
	pub identities: Vec<String>,
	/// How many passkeys move here.
	pub passkeys: u32,
	/// Its linked wallets' addresses, which move here.
	#[serde(default)]
	pub wallets: Vec<Pubkey>,
	/// Its data, table by table, for "bring its data": what moves here, and
	/// what's dropped because this account already has its own.
	#[serde(default)]
	pub data: Vec<MergeData>,
	/// The other account's second factors, one of which the merge needs,
	/// since merging mustn't get around them. Empty when it has none.
	pub second_factor: Vec<Factor>,
	/// What a merge may do with the other account's data.
	pub modes: Vec<MergeMode>,
	/// Seconds until the offer expires.
	pub expires_in: u64,
}

/// Some of the other account's data, as the merge preview counts it,
/// such as "12 posts".
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeData {
	/// What it is, such as `posts`: the app's own label, or the table's
	/// name.
	pub label: String,
	/// How many there are.
	pub count: u64,
	/// What "bring its data" does with them.
	pub fate: MergeFate,
}

/// What "bring its data" does with some of the other account's data.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeFate {
	/// It moves here.
	Moves,
	/// It moves here, except what duplicates this account's own.
	MovesUnlessDuplicate,
	/// Whichever of the two accounts' is newer stays.
	NewestStays,
	/// It's dropped: this account's own stays.
	Dropped,
	/// The app decides.
	AppDecides,
}

/// What a merge does with the other account's data.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeMode {
	/// Move its sign-in methods here, and delete its data.
	MoveLogin,
	/// Move its sign-in methods and its data here, as each table's
	/// `on_account_merge` says, then delete what's left. Only offered when
	/// every table says.
	BringData,
}

/// Which Solana cluster a wallet is asked to sign for, and whether the
/// server lets wallets sign in: `GET /auth/wallets/config`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WalletSettings {
	/// Whether wallets can be linked here: the server has the `solana`
	/// feature and an origin to bind messages to.
	pub enabled: bool,
	/// Whether a wallet whose owner turned it on may sign in.
	pub sign_in: bool,
	/// The cluster messages name, such as `mainnet`.
	pub chain_id: String,
}

/// One of the signed-in person's linked wallets, as `GET /auth/wallets`
/// lists them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WalletInfo {
	/// The link.
	pub id: Id<Wallet>,
	/// The chain: `solana`.
	pub chain: String,
	/// The address.
	pub address: Pubkey,
	/// What the person calls it.
	pub label: Option<String>,
	/// Whether it may sign in to this account.
	pub can_sign_in: bool,
	/// Whether it shows on the person's public profile.
	pub is_public: bool,
	/// When it was linked.
	pub verified_at: Timestamp,
	/// When it last signed a proof that the person still controls it.
	pub last_proved_at: Timestamp,
}

/// A wallet someone chose to show, as their profile lists it: the address
/// and its label, nothing else.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicWallet {
	/// The chain: `solana`.
	pub chain: String,
	/// The address.
	pub address: Pubkey,
	/// What its owner calls it.
	pub label: Option<String>,
}

/// What a wallet must sign: `POST /auth/wallets/link/options`,
/// `/auth/wallets/proof/options`, and `/auth/wallets/sign-in/options`.
#[derive(Clone, Serialize, Deserialize)]
pub struct WalletChallenge {
	/// The Sign-In With Solana fields, for the wallet's `solana:signIn`; or,
	/// with [`SiwsInput::message`], the text for `solana:signMessage`.
	pub input: SiwsInput,
	/// For signing in, what a native app sends back with the signature. A
	/// browser gets it in an `HttpOnly` cookie instead.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub token: Option<String>,
}

impl std::fmt::Debug for WalletChallenge {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("WalletChallenge")
			.field("input", &self.input)
			.finish_non_exhaustive()
	}
}

/// What a wallet signed: the address, the exact message, and its ed25519
/// signature.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WalletProof {
	/// The address that signed.
	pub address: Pubkey,
	/// The message, exactly as signed.
	pub message: String,
	/// The signature over the message's bytes.
	pub signature: Signature,
}

/// The body of `POST /auth/wallets/link`: a proof, and what to call the
/// wallet.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkWallet {
	/// The signed challenge.
	pub proof: WalletProof,
	/// A name, such as "Treasury". At most 100 characters.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub label: Option<String>,
}

/// What linking a wallet did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "outcome", content = "wallet")]
#[allow(
	variant_size_differences,
	reason = "one is made per link, and never kept in bulk"
)]
pub enum WalletLinked {
	/// It's linked to the signed-in account now.
	Linked(WalletInfo),
	/// It was already linked to the signed-in account; its proof is fresh
	/// now.
	AlreadyLinked(WalletInfo),
	/// It belongs to another account that it can sign in to, which can be
	/// merged into this one: `GET /auth/merge` describes it.
	Merge,
}

/// The body of `POST /auth/wallets/proof/options`: which linked wallet must
/// prove it's still the person's.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProveWallet {
	/// The wallet's address.
	pub address: Pubkey,
}

/// The body of `POST /auth/wallets/sign-in/options`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WalletSignInStart {
	/// How the device keeps its session, and so where the challenge's token
	/// goes: a cookie, or the body.
	#[serde(default)]
	pub transport: Transport,
}

/// The body of `POST /auth/wallets/sign-in`.
#[derive(Clone, Serialize, Deserialize)]
pub struct WalletSignIn {
	/// The signed challenge.
	pub proof: WalletProof,
	/// A native app's [`WalletChallenge::token`].
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub token: Option<String>,
	/// How the device keeps its session.
	#[serde(default)]
	pub transport: Transport,
	/// What a native app calls its device.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub device_name: Option<String>,
}

impl std::fmt::Debug for WalletSignIn {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("WalletSignIn")
			.field("address", &self.proof.address)
			.field("transport", &self.transport)
			.field("device_name", &self.device_name)
			.finish_non_exhaustive()
	}
}

/// The body of `POST /auth/wallets/update`: what to change about a linked
/// wallet. Fields left out stay as they are.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateWallet {
	/// The wallet.
	pub id: Id<Wallet>,
	/// A new name; an empty one clears it.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub label: Option<String>,
	/// Whether it may sign in. Turning it on needs a fresh sign-in or
	/// step-up.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub can_sign_in: Option<bool>,
	/// Whether it shows on the person's public profile.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub is_public: Option<bool>,
}

/// The body of `POST /auth/wallets/unlink`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnlinkWallet {
	/// The wallet to unlink.
	pub id: Id<Wallet>,
}

/// The body of `POST /auth/merge`: the person's explicit go-ahead, and the
/// other account's second factor when it has one.
#[derive(Clone, Serialize, Deserialize)]
pub struct MergeAccounts {
	/// What to do with the other account's data.
	pub mode: MergeMode,
	/// Must be `true`: a merge can't be undone.
	pub confirm: bool,
	/// A code from the other account's authenticator app, or one of its
	/// recovery codes.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub code: Option<String>,
	/// Or a signature from one of its passkeys, for the options
	/// `POST /auth/merge/passkey/options` gave.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub credential: Option<PublicKeyCredential>,
}

impl std::fmt::Debug for MergeAccounts {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("MergeAccounts")
			.field("mode", &self.mode)
			.field("confirm", &self.confirm)
			.finish_non_exhaustive()
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn provider_outcomes_round_trip_through_the_query() {
		for outcome in [
			ProviderOutcome::SignedIn,
			ProviderOutcome::SecondFactor(vec![
				Factor::Passkey,
				Factor::Totp,
				Factor::RecoveryCode,
			]),
			ProviderOutcome::Linked,
			ProviderOutcome::AlreadyLinked,
			ProviderOutcome::Merge,
			ProviderOutcome::EmailInUse,
			ProviderOutcome::SsoTested,
			ProviderOutcome::Failed("sign_in_expired".into()),
		] {
			assert_eq!(
				ProviderOutcome::from_query(&format!("?tab=2&{}", outcome.query())),
				Some(outcome)
			);
		}

		// Only the outcome's own words come through.
		assert_eq!(ProviderOutcome::from_query("?tab=2"), None);
		assert_eq!(ProviderOutcome::from_query("auth=nonsense"), None);
		assert_eq!(
			ProviderOutcome::from_query("auth=error&auth_error=<script>"),
			Some(ProviderOutcome::Failed("provider".into()))
		);
		assert_eq!(
			ProviderOutcome::from_query("auth=second_factor&auth_factors=totp,sms"),
			Some(ProviderOutcome::SecondFactor(vec![Factor::Totp]))
		);
	}

	#[test]
	fn enrolled_means_an_authenticator_or_a_passkey() {
		assert!(!MfaStatus::default().enrolled());
		assert!(
			MfaStatus {
				passkeys: 1,
				..MfaStatus::default()
			}
			.enrolled()
		);
	}

	#[test]
	fn secrets_stay_out_of_debug() {
		let merge = MergeAccounts {
			mode: MergeMode::MoveLogin,
			confirm: true,
			code: Some("123456".into()),
			credential: None,
		};
		assert!(!format!("{merge:?}").contains("123456"));
		let step = PasskeyStep {
			token: Some("secret-token".into()),
			transport: Transport::Bearer,
		};
		assert!(!format!("{step:?}").contains("secret-token"));
		let options: RequestChallengeResponse = serde_json::from_value(serde_json::json!({
			"publicKey": { "challenge": "AAAA", "rpId": "notes.example", "allowCredentials": [], "userVerification": "required" }
		}))
		.unwrap();
		let options = PasskeyOptions {
			options,
			token: Some("secret-token".into()),
		};
		assert_eq!(format!("{options:?}"), "PasskeyOptions { .. }");
		let credential: PublicKeyCredential = serde_json::from_value(serde_json::json!({
			"id": "AA", "rawId": "AA", "type": "public-key", "extensions": {},
			"response": { "authenticatorData": "AA", "clientDataJSON": "AA", "signature": "AA" }
		}))
		.unwrap();

		let assertion = PasskeyAssertion {
			credential,
			token: Some("secret-token".into()),
			transport: Transport::Bearer,
			device_name: None,
		};
		assert!(!format!("{assertion:?}").contains("secret-token"));
		let added: RegisterPublicKeyCredential = serde_json::from_value(serde_json::json!({
			"id": "AA", "rawId": "AA", "type": "public-key", "extensions": {},
			"response": { "attestationObject": "AA", "clientDataJSON": "AA" }
		}))
		.unwrap();
		let add = AddPasskey {
			credential: added,
			name: Some("Laptop".into()),
		};
		assert_eq!(
			format!("{add:?}"),
			r#"AddPasskey { name: Some("Laptop"), .. }"#
		);
		let challenge = WalletChallenge {
			input: SiwsInput::default(),
			token: Some("secret-token".into()),
		};
		assert!(!format!("{challenge:?}").contains("secret-token"));
		let address = Pubkey::from_bytes([7; 32]);

		let sign_in = WalletSignIn {
			proof: WalletProof {
				address: address.clone(),
				message: "message".into(),
				signature: Signature::from_bytes([1; 64]),
			},
			token: Some("secret-token".into()),
			transport: Transport::Bearer,
			device_name: None,
		};
		let printed = format!("{sign_in:?}");
		assert!(!printed.contains("secret-token"), "{printed}");
		assert!(printed.contains(address.as_str()), "{printed}");

		let refresh = RefreshTokens {
			refresh_token: "secret-token".into(),
		};
		assert_eq!(format!("{refresh:?}"), "RefreshTokens { .. }");
		let second = SecondFactorCode {
			code: "123456".into(),
			token: Some("secret-token".into()),
			transport: Transport::Bearer,
			device_name: Some("Ada's phone".into()),
		};
		let printed = format!("{second:?}");
		assert!(!printed.contains("secret-token"), "{printed}");
		assert!(!printed.contains("123456"), "{printed}");
		let password = PasswordSignIn {
			email: "ada@example.com".into(),
			password: "secret-token".into(),
			transport: Transport::Bearer,
			device_name: None,
		};
		let printed = format!("{password:?}");

		assert!(!printed.contains("secret-token"), "{printed}");
		assert!(printed.contains("ada@example.com"), "{printed}");
		let set = SetPassword {
			password: "secret-token".into(),
		};
		assert_eq!(format!("{set:?}"), "SetPassword { .. }");
		let reset = ResetPassword {
			email: "ada@example.com".into(),
			code: "123456".into(),
			password: "secret-token".into(),
			transport: Transport::Bearer,
			device_name: None,
		};
		let printed = format!("{reset:?}");
		assert!(!printed.contains("secret-token"), "{printed}");
		assert!(!printed.contains("123456"), "{printed}");
		let factor = FactorCode {
			code: "123456".into(),
		};
		assert_eq!(format!("{factor:?}"), "FactorCode { .. }");
	}
}

/// The scope an access token needs for the `/auth/operator` routes, which
/// an admin app on another site, signed in through this site, sends with
/// the operator's own token. Only the app's first-party clients may ask
/// for it.
pub const OPERATE_SCOPE: &str = "operate";

/// The query of `GET /auth/operator/accounts`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AccountSearch {
	/// What to look for: part of an email address, or an account's ID.
	/// Empty lists the newest accounts.
	#[serde(default)]
	pub q: String,
	/// The last account the previous page listed, for the next page.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub before: Option<Id<crate::Account>>,
}

/// An app's sign-in at a glance, as `GET /auth/operator/summary` gives it
/// to an operator: how many accounts it has, how many were made and used
/// lately, and the ways in it offers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthSummary {
	/// Every account.
	pub accounts: u64,
	/// The accounts made in the last [`days`](Self::days).
	pub signed_up: u64,
	/// The accounts with a session in use in the last
	/// [`days`](Self::days).
	pub active: u64,
	/// The days those count over: 30.
	pub days: u64,
	/// The ways people sign in, besides providers, as
	/// [`AuthBuilder::sign_in_methods`](crate::AuthBuilder::sign_in_methods)
	/// names them: `email` for emailed codes, `password`, `passkey`, and
	/// `wallet`.
	pub methods: Vec<String>,
	/// The providers they may sign in with.
	pub providers: Vec<ProviderInfo>,
	/// Whether everyone must have a second step.
	pub second_step_required: bool,
	/// The roles whose people must have one.
	pub second_step_roles: Vec<String>,
	/// Whether the app has organizations.
	pub organizations: bool,
}

/// An account, as an operator's search lists it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountSummary {
	/// The account.
	pub id: Id<crate::Account>,
	/// The address its mail goes to, if it has one.
	#[serde(default)]
	pub email: Option<leptoskit_db::Email>,
	/// When it was made.
	pub created_at: Timestamp,
	/// Whether it's disabled now.
	pub disabled: bool,
	/// Whether too many failed attempts locked it.
	pub locked: bool,
}

/// Why and until when an operator disabled an account.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Disabled {
	/// When.
	pub at: Timestamp,
	/// Why, as the operator put it.
	#[serde(default)]
	pub reason: Option<String>,
	/// When it may sign in again by itself, if ever.
	#[serde(default)]
	pub until: Option<Timestamp>,
}

/// Everything an operator sees about an account, from
/// `GET /auth/operator/accounts/{id}`: what its owner's own account pages
/// show, and its state.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AccountOverview {
	/// The account.
	pub id: Id<crate::Account>,
	/// When it was made.
	pub created_at: Timestamp,
	/// Whether it's disabled now, and why.
	#[serde(default)]
	pub disabled: Option<Disabled>,
	/// Until when failed attempts locked it.
	#[serde(default)]
	pub locked_until: Option<Timestamp>,
	/// Whether it's an operator's, which operators can't act on.
	pub operator: bool,
	/// Its addresses, the primary one first.
	pub emails: Vec<EmailInfo>,
	/// Its second factors, and whether it has a password.
	pub mfa: MfaStatus,
	/// Its passkeys.
	pub passkeys: Vec<PasskeyInfo>,
	/// Its connected accounts at providers.
	pub identities: Vec<IdentityInfo>,
	/// Its linked wallets.
	pub wallets: Vec<WalletInfo>,
	/// Its signed-in devices, with where each was last used.
	pub devices: Vec<Device>,
	/// What happened to it lately, newest first: the first page of
	/// `GET /auth/operator/accounts/{id}/activity`.
	pub activity: Vec<Activity>,
	/// The organizations it's in, the oldest membership first: none when
	/// the app has none.
	#[serde(default)]
	pub organizations: Vec<AccountOrganization>,
}

/// One of an account's organizations, as an operator sees it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountOrganization {
	/// The organization.
	pub id: Id<crate::Organization>,
	/// What addresses call it, such as `acme`.
	pub slug: String,
	/// What people call it.
	pub name: String,
	/// The account's role in it, such as `owner`.
	pub role: String,
	/// When the account joined it.
	pub joined_at: Timestamp,
}

/// The body of `POST /auth/operator/accounts/{id}/disable`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisableAccount {
	/// Why, for other operators: its owner isn't shown it.
	pub reason: String,
	/// When it may sign in again by itself. `None` keeps it disabled until
	/// an operator enables it.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub until: Option<Timestamp>,
}

/// What `POST /auth/operator/accounts/{id}/impersonate` answers: a link
/// that signs the operator in as the account.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImpersonationLink {
	/// Where to send the operator's browser: this site's
	/// `/auth/impersonate`, with a token that works once.
	pub url: String,
	/// When the link stops working, a minute after it was made.
	pub expires_at: Timestamp,
}

/// The query of `GET /auth/operator/organizations`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct OrganizationSearch {
	/// What to look for: part of an organization's name or slug, or its
	/// ID. Empty lists the newest organizations.
	#[serde(default)]
	pub q: String,
	/// The last organization the previous page listed, for the next page.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub before: Option<Id<crate::Organization>>,
}

/// An organization, as an operator's search lists it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrganizationSummary {
	/// The organization.
	pub id: Id<crate::Organization>,
	/// What addresses call it, such as `acme`.
	pub slug: String,
	/// What people call it.
	pub name: String,
	/// Its logo, as an `https` address.
	#[serde(default)]
	pub image_url: Option<String>,
	/// How many people are in it.
	pub members: u64,
	/// When it was made.
	pub created_at: Timestamp,
}

/// Everything an operator sees about an organization, from
/// `GET /auth/operator/organizations/{id}`: who's in it, who's invited, and
/// how its people sign in.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OrganizationOverview {
	/// The organization.
	pub id: Id<crate::Organization>,
	/// What addresses call it, such as `acme`.
	pub slug: String,
	/// What people call it.
	pub name: String,
	/// Its logo, as an `https` address.
	#[serde(default)]
	pub image_url: Option<String>,
	/// When it was made.
	pub created_at: Timestamp,
	/// Who's in it, owners first, then by when they joined. `you` marks the
	/// operator's own account.
	pub members: Vec<MemberInfo>,
	/// The invitations still waiting for an answer, newest first.
	pub invitations: Vec<InvitationInfo>,
	/// Its email domains, oldest first.
	pub domains: Vec<DomainInfo>,
	/// How its members must sign in to work in it.
	pub policy: OrganizationPolicy,
	/// Its single sign-on connection, once it has one.
	#[serde(default)]
	pub sso: Option<SsoConnectionInfo>,
	/// Its directory sync, once it has one.
	#[serde(default)]
	pub directory: Option<DirectoryInfo>,
	/// Its setup link for its IT admin, while one works.
	#[serde(default)]
	pub setup_link: Option<SetupLinkInfo>,
	/// What a setup link for it can cover in this app: its domains always,
	/// single sign-on and directory sync when the app has them.
	#[serde(default)]
	pub offers: SetupParts,
}

/// The header the platform hosting the app, such as LeptosKit Cloud, sends
/// its token in, to act on accounts through the `/auth/operator` routes:
/// a JWS whose claims are [`PlatformClaims`].
pub const PLATFORM_HEADER: &str = "leptoskit-platform";

/// The `typ` a platform's token carries in its header, so that no other
/// token its issuer signs, such as an ID token, passes for one.
pub const PLATFORM_TOKEN_TYPE: &str = "lk-platform+jwt";

/// The longest a platform's token may live, from `iat` to `exp`: five
/// minutes.
pub const PLATFORM_TOKEN_LIFETIME: u64 = 5 * 60;

/// Authoritative environment classification used for test/seeding guardrails.
///
/// Never guessed from an environment's name: set explicitly by LeptosKit Cloud
/// (`LEPTOSKIT_ENVIRONMENT_KIND`) or locally in debug builds, and fails closed
/// to [`Self::Production`] in release builds when unset or unrecognized.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TestEnvironmentKind {
	/// Local development (`#[cfg(debug_assertions)]` or explicit `development`).
	Development,
	/// Short-lived preview environment (for example per pull request).
	Preview,
	/// Long-lived staging, UAT, or QA environment.
	Staging,
	/// Protected live environment (fail-closed default in release builds).
	Production,
}

impl TestEnvironmentKind {
	/// Stable lowercase wire/env representation.
	#[must_use]
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::Development => "development",
			Self::Preview => "preview",
			Self::Staging => "staging",
			Self::Production => "production",
		}
	}

	/// Whether this environment is protected / production-class.
	#[must_use]
	pub const fn is_production(self) -> bool {
		matches!(self, Self::Production)
	}

	/// Parses an explicit environment kind string, failing closed to
	/// [`Self::Production`] for unknown or empty values.
	#[must_use]
	pub fn parse_fail_closed(raw: &str) -> Self {
		match raw.trim().to_ascii_lowercase().as_str() {
			"development" | "dev" => Self::Development,
			"preview" => Self::Preview,
			"staging" => Self::Staging,
			_ => Self::Production,
		}
	}

	/// Reads `LEPTOSKIT_ENVIRONMENT_KIND`, failing closed to [`Self::Production`]
	/// in release builds when unset or unrecognized.
	#[must_use]
	pub fn from_env() -> Self {
		match std::env::var("LEPTOSKIT_ENVIRONMENT_KIND") {
			Ok(value) if !value.trim().is_empty() => Self::parse_fail_closed(&value),
			_ => {
				if cfg!(debug_assertions) {
					Self::Development
				} else {
					Self::Production
				}
			}
		}
	}
}

impl std::fmt::Display for TestEnvironmentKind {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str(self.as_str())
	}
}

/// What a platform's token lets it do: one operation, so a token taken
/// from one call can't be spent on another.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum PlatformOperation {
	/// Search accounts, and read one and its activity.
	Read,
	/// Disable an account.
	Disable,
	/// Let a disabled account sign in again.
	Enable,
	/// Let a locked account sign in again.
	Unlock,
	/// Reset an account's two-step verification.
	ResetTwoStep,
	/// Delete an account.
	Delete,
	/// Sign in as an account, to see what its owner sees.
	Impersonate,
	/// End every session an account has.
	SignOut,
	/// Change a member's role in an organization, or take them out of it.
	ManageMembers,
	/// Make an organization's setup link for its IT admin, or end it.
	ManageSetupLinks,
	/// Delete an organization.
	DeleteOrganization,
	/// Read test-harness capabilities, synthetic accounts, or synthetic inbox.
	TestRead,
	/// Create a synthetic test account in `auth.test_accounts`.
	TestCreateUser,
	/// Mint a sign-in link or short-lived bearer session for a synthetic account.
	TestSignInUser,
	/// Delete one synthetic account in `auth.test_accounts`.
	TestDeleteUser,
	/// Clean up every synthetic account (and fixture state) for one `run_id`.
	TestCleanupRun,
	/// Run an app-declared typed fixture (`#[mcp::fixture]`).
	TestRunFixture,
	/// Invoke an app RPC operation authenticated as a synthetic account.
	TestCallRpc,
}

impl PlatformOperation {
	/// Whether this operation is part of the synthetic Test & Seeding MCP surface.
	#[must_use]
	pub const fn is_test_operation(self) -> bool {
		matches!(
			self,
			Self::TestRead
				| Self::TestCreateUser
				| Self::TestSignInUser
				| Self::TestDeleteUser
				| Self::TestCleanupRun
				| Self::TestRunFixture
				| Self::TestCallRpc
		)
	}
}

/// Optional Cloud-enforced bounds carried inside a platform test token so the
/// app enforces the intersection of its own policy and Cloud's environment policy.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformTestPolicy {
	/// Allowed email domains for synthetic users created by this call.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub allowed_domains: Vec<String>,
	/// Maximum simultaneously active synthetic accounts allowed by Cloud.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub max_active_users: Option<u32>,
	/// Maximum TTL in minutes allowed by Cloud.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub max_ttl_minutes: Option<u32>,
	/// Whether the RPC bridge is allowed by Cloud policy for this environment.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub allow_rpc_bridge: Option<bool>,
}

/// The claims of a platform's token, in [`PLATFORM_HEADER`]: signed by the
/// platform's issuer with a key its OpenID discovery document publishes,
/// for this deployment, for one [`PlatformOperation`], once, within
/// [`PLATFORM_TOKEN_LIFETIME`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformClaims {
	/// The platform's issuer, such as `https://cloud.leptoskit.dev`.
	pub iss: String,
	/// This deployment, as the platform names it, such as an environment's
	/// ID.
	pub aud: String,
	/// The platform's own ID for the person acting.
	pub sub: String,
	/// Their name, as the audit trail says it: 100 characters at most.
	pub name: String,
	/// When the token was made, in seconds since the epoch.
	pub iat: i64,
	/// When it stops working.
	pub exp: i64,
	/// When the person last proved who they are at the platform, second
	/// step included: a change needs it within the last five minutes.
	pub auth_time: i64,
	/// The token's own ID, which works once.
	pub jti: String,
	/// What it lets the platform do.
	pub operation: PlatformOperation,
	/// Why, as the person said it, such as for signing in as an account in
	/// production: the audit trail keeps it with what they did.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub reason: Option<String>,
	/// Cloud-attested environment classification (`"production"`, `"staging"`,
	/// `"preview"`, `"development"`). Checked against the container's own
	/// `LEPTOSKIT_ENVIRONMENT_KIND`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub env_kind: Option<TestEnvironmentKind>,
	/// Cloud-attested environment slug (such as `"staging"`, `"uat"`,
	/// `"production"`).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub env_name: Option<String>,
	/// Optional Cloud-side test bounds intersected with the app's own policy.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub test_policy: Option<PlatformTestPolicy>,
}

/// How to sign in as a synthetic test account.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TestSignInMode {
	/// Do not mint any sign-in credential.
	#[default]
	None,
	/// Mint a 1-minute single-use browser sign-in link (`/auth/test-sign-in?token=...`).
	Link,
	/// Mint a short-lived bearer session token (`Authorization: Bearer ...`) for API/RPC tests.
	Bearer,
	/// Mint both a browser sign-in link and a bearer session token.
	Both,
}

/// Request body for `POST /auth/test/users`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateTestAccountRequest {
	/// Optional email address within the allowed synthetic domains. When
	/// omitted, a unique `<tag-or-user>-<random>@<first-allowed-domain>`
	/// address is generated automatically.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub email: Option<String>,
	/// Optional display name passed into `OnSignUp` (`Profile::name`).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub name: Option<String>,
	/// Optional password (only accepted when password sign-in is enabled).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub password: Option<String>,
	/// Optional non-operator app roles (requires `AuthBuilder::on_test_roles`;
	/// `operator_roles` are always refused).
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub roles: Vec<String>,
	/// Test run identifier grouping accounts for atomic cleanup (`cleanup_run`).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub run_id: Option<String>,
	/// Optional scenario or persona label (e.g. `"checkout-buyer"`).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub tag: Option<String>,
	/// Requested lifetime in minutes (clamped to the environment's `max_ttl_minutes`).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub ttl_minutes: Option<u32>,
	/// Whether to immediately mint a sign-in link and/or bearer session token.
	#[serde(default)]
	pub sign_in: TestSignInMode,
	/// Reason for creating this synthetic user (mandatory on protected/production environments).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub reason: Option<String>,
}

/// Summary of one synthetic test account.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestAccountInfo {
	pub account_id: Id<crate::Account>,
	pub email: String,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub name: Option<String>,
	pub run_id: String,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub tag: Option<String>,
	pub created_by: String,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub reason: Option<String>,
	pub expires_at: Timestamp,
	pub created_at: Timestamp,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub roles: Vec<String>,
}

/// Credentials minted for a synthetic test account.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestSignInResult {
	pub account_id: Id<crate::Account>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub sign_in_url: Option<String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub sign_in_url_expires_at: Option<Timestamp>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub bearer_token: Option<String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub session_expires_at: Option<Timestamp>,
}

impl std::fmt::Debug for TestSignInResult {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("TestSignInResult")
			.field("account_id", &self.account_id)
			.field(
				"sign_in_url",
				&self.sign_in_url.as_ref().map(|_| "[redacted]"),
			)
			.field("sign_in_url_expires_at", &self.sign_in_url_expires_at)
			.field(
				"bearer_token",
				&self.bearer_token.as_ref().map(|_| "[redacted]"),
			)
			.field("session_expires_at", &self.session_expires_at)
			.finish()
	}
}

/// Response from `POST /auth/test/users`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatedTestAccount {
	pub account: TestAccountInfo,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub sign_in: Option<TestSignInResult>,
}

/// Request body for `POST /auth/test/users/{id}/sign-in`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignInTestAccountRequest {
	#[serde(default = "default_test_sign_in_mode")]
	pub mode: TestSignInMode,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub reason: Option<String>,
}

const fn default_test_sign_in_mode() -> TestSignInMode {
	TestSignInMode::Both
}

/// Query parameters for `GET /auth/test/users`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListTestAccountsQuery {
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub run_id: Option<String>,
}

/// Query parameters for `GET /auth/test-sign-in`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestSignInQuery {
	pub token: String,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub return_to: Option<String>,
}

/// One captured message from the in-memory synthetic test inbox.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestInboxMessage {
	pub to: String,
	pub subject: String,
	pub text: String,
	pub sent_at: Timestamp,
}

/// Result of `POST /auth/test/runs/{run_id}/cleanup`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CleanupRunResult {
	pub run_id: String,
	pub deleted_accounts: Vec<Id<crate::Account>>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub failed_accounts: Vec<String>,
}

/// Auth capabilities and runtime test-account policy reported by
/// `GET /auth/test/capabilities`.
#[expect(
	clippy::struct_excessive_bools,
	reason = "JSON capabilities response reports independent boolean feature flags"
)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestAuthCapabilities {
	pub enabled: bool,
	pub environment_kind: TestEnvironmentKind,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub environment_name: Option<String>,
	pub methods: Vec<String>,
	pub passwords_enabled: bool,
	pub roles_hook: bool,
	pub test_roles_hook: bool,
	pub organizations_enabled: bool,
	pub production_canary_allowed: bool,
	pub allowed_domains: Vec<String>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub allowed_production_roles: Vec<String>,
	pub max_active_users: u32,
	pub max_ttl_minutes: u32,
	pub active_test_users: u64,
}

/// The query of `GET /auth/impersonate`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImpersonationQuery {
	/// The link's token.
	pub token: String,
}

/// The role of whoever made an organization: they may do everything in it,
/// including delete it and make others owners. An organization always has
/// at least one.
pub const OWNER_ROLE: &str = "owner";

/// A role that may change the organization and manage its members, except
/// its owners.
pub const ADMIN_ROLE: &str = "admin";

/// The role an invitation gives unless it names another: sees the other
/// members, and whatever the app's own permissions for it allow.
pub const MEMBER_ROLE: &str = "member";

/// Not a member's role: what an opened [setup link](SetupAccess) shows as
/// the role of the IT admin who opened it, who may set up only the parts
/// it names and isn't in the organization. The app's own roles can't be
/// called this.
pub const SETUP_ROLE: &str = "setup";

/// Changing an organization's name, slug, and logo.
pub const UPDATE_ORGANIZATION: &str = "organization:update";

/// Inviting people, taking invitations back, changing members' roles, and
/// removing members. Only owners may touch owners.
pub const MANAGE_MEMBERS: &str = "members:manage";

/// Seeing who's in an organization. Every member may.
pub const READ_MEMBERS: &str = "members:read";

/// Adding an organization's email domains, proving them, and choosing how
/// people with an address at them join.
pub const MANAGE_DOMAINS: &str = "domains:manage";

/// Setting up an organization's single sign-on. Owners have it; give it to
/// another role only if its people may decide who signs in as anyone at
/// the organization's domains.
pub const MANAGE_SSO: &str = "sso:manage";

/// One of the signed-in person's organizations, with their role there and
/// what it lets them do. `GET /auth/organizations` lists them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrganizationInfo {
	/// The organization.
	pub id: Id<crate::Organization>,
	/// What addresses call it, such as `acme`.
	pub slug: String,
	/// What people call it.
	pub name: String,
	/// Its logo, as an `https` address.
	#[serde(default)]
	pub image_url: Option<String>,
	/// Their role in it, such as `owner`.
	pub role: String,
	/// What the role lets them do, such as `members:manage`. An owner's
	/// lists every permission the app knows.
	pub permissions: Vec<String>,
	/// How many people are in it.
	pub members: u64,
	/// When it was made.
	pub created_at: Timestamp,
	/// What this session lacks to work in it, by its policy: `None` when
	/// it may. A session that lacks something can't choose it, and the
	/// organization's routes refuse it, until it does what this says.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub needs: Option<OrganizationNeed>,
}

impl OrganizationInfo {
	/// Whether their role lets them do `permission`, such as
	/// `members:manage`.
	#[must_use]
	pub fn can(&self, permission: &str) -> bool {
		self.role == OWNER_ROLE || self.permissions.iter().any(|known| known == permission)
	}
}

/// Someone in an organization, as `GET /auth/organizations/{id}/members`
/// lists them, to its other members.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberInfo {
	/// Their account.
	pub account_id: Id<crate::Account>,
	/// The address their mail goes to, if they have one.
	#[serde(default)]
	pub email: Option<leptoskit_db::Email>,
	/// Their role in it.
	pub role: String,
	/// When they joined.
	pub joined_at: Timestamp,
	/// Whether it's the signed-in person.
	pub you: bool,
}

/// An invitation still waiting for an answer, as the organization's
/// member managers see it at `GET /auth/organizations/{id}/invitations`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InvitationInfo {
	/// The invitation.
	pub id: Id<crate::Invitation>,
	/// The address it went to.
	pub email: leptoskit_db::Email,
	/// The role joining gives.
	pub role: String,
	/// When its link stops working.
	pub expires_at: Timestamp,
	/// The address of whoever sent it, while their account exists.
	#[serde(default)]
	pub invited_by: Option<leptoskit_db::Email>,
	/// When it was sent.
	pub created_at: Timestamp,
}

/// An invitation to the person, from `GET /auth/invitations` (those sent to
/// any of their confirmed addresses) or `POST /auth/invitations/link` (the
/// one an emailed link names, before they sign in).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingInvitation {
	/// The invitation.
	pub id: Id<crate::Invitation>,
	/// The organization's ID.
	pub organization_id: Id<crate::Organization>,
	/// What people call the organization.
	pub organization: String,
	/// Its logo, as an `https` address.
	#[serde(default)]
	pub image_url: Option<String>,
	/// The address it went to.
	pub email: leptoskit_db::Email,
	/// The role joining gives.
	pub role: String,
	/// The address of whoever sent it, while their account exists.
	#[serde(default)]
	pub invited_by: Option<leptoskit_db::Email>,
	/// When it stops working.
	pub expires_at: Timestamp,
}

/// The organization a session is working in, as `GET /auth/session`
/// reports it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveOrganization {
	/// The organization.
	pub id: Id<crate::Organization>,
	/// What addresses call it.
	pub slug: String,
	/// What people call it.
	pub name: String,
	/// Its logo, as an `https` address.
	#[serde(default)]
	pub image_url: Option<String>,
	/// Their role in it.
	pub role: String,
	/// What the role lets them do.
	pub permissions: Vec<String>,
}

impl ActiveOrganization {
	/// Whether the role lets them do `permission`, such as
	/// `members:manage`. An owner may do everything.
	#[must_use]
	pub fn can(&self, permission: &str) -> bool {
		self.role == OWNER_ROLE || self.permissions.iter().any(|known| known == permission)
	}
}

impl From<OrganizationInfo> for ActiveOrganization {
	fn from(info: OrganizationInfo) -> Self {
		Self {
			id: info.id,
			slug: info.slug,
			name: info.name,
			image_url: info.image_url,
			role: info.role,
			permissions: info.permissions,
		}
	}
}

/// How an organization's members must sign in for a session to work in it,
/// as `GET /auth/organizations/{id}/policy` shows it and
/// `PUT /auth/organizations/{id}/policy` sets it, for those who may set up
/// its single sign-on. As [WorkOS's organization policies](https://workos.com/docs/authkit/organization-policies)
/// and [Stytch's organization settings](https://stytch.com/docs/multi-tenant-auth/enterprise-ready/org-management/configure-auth-methods)
/// do, it holds for each session: someone who signed in another way is
/// still a member, and works in the organization once they sign in as it
/// asks.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrganizationPolicy {
	/// Members sign in through the organization's single sign-on, while
	/// it's on. Owners may come in another way with a second step, so an
	/// identity provider that breaks can't lock everyone out.
	#[serde(default)]
	pub require_sso: bool,
	/// Members have used a second step: their own, or the identity
	/// provider's where the connection trusts it.
	#[serde(default)]
	pub require_second_step: bool,
	/// Members sign in again this many hours after they last did, from 1
	/// to 720 (30 days). `None` for as long as a session lasts.
	#[serde(default)]
	pub session_hours: Option<u32>,
}

impl OrganizationPolicy {
	/// Whether it asks anything of a session.
	#[must_use]
	pub const fn asks(&self) -> bool {
		self.require_sso || self.require_second_step || self.session_hours.is_some()
	}
}

/// What a session lacks to work in an organization, by the organization's
/// [`OrganizationPolicy`], in [`OrganizationInfo::needs`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum OrganizationNeed {
	/// Signing in through the organization's single sign-on: start the
	/// provider flow with `provider`, as [`SsoRoute`] says to.
	SingleSignOn {
		/// The provider ID: `sso-` and the organization's ID.
		provider: String,
		/// What people call the provider, such as "Okta".
		name: String,
	},
	/// A second step this session hasn't used: step up, or, when the
	/// account has no second factor, set one up first.
	SecondStep {
		/// Whether the account has a second factor to use.
		enrolled: bool,
	},
	/// Signing in again: this session signed in longer ago than the
	/// organization allows.
	SignInAgain {
		/// How many hours a sign-in lasts there.
		hours: u32,
	},
}

impl std::fmt::Display for OrganizationNeed {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		match self {
			Self::SingleSignOn { name, .. } => {
				write!(f, "this organization asks you to sign in with {name}")
			}
			Self::SecondStep { enrolled: true } => f.write_str(
				"this organization asks for two-step verification: confirm it's you to continue",
			),
			Self::SecondStep { enrolled: false } => f.write_str(
				"this organization asks for two-step verification: set it up to continue",
			),
			Self::SignInAgain { hours: 1 } => {
				f.write_str("this organization asks you to sign in again every hour")
			}
			Self::SignInAgain { hours } => {
				write!(
					f,
					"this organization asks you to sign in again every {hours} hours"
				)
			}
		}
	}
}

/// A role an organization's members may have, as
/// `GET /auth/organizations/roles` lists them: `owner`, `admin`, and
/// `member`, then the app's own.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoleInfo {
	/// Its name, such as `admin`.
	pub name: String,
	/// What it lets members do. An owner's lists every permission the app
	/// knows.
	pub permissions: Vec<String>,
	/// Whether an invitation gives it unless it names another: the app's
	/// `default_role`.
	#[serde(default)]
	pub default: bool,
}

/// The body of `POST /auth/organizations`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateOrganization {
	/// What people call it.
	pub name: String,
	/// What addresses call it: made from the name when left out.
	#[serde(default)]
	pub slug: Option<String>,
}

/// The body of `PATCH /auth/organizations/{id}`: each field left out stays
/// as it is.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateOrganization {
	/// A new name.
	#[serde(default)]
	pub name: Option<String>,
	/// A new slug.
	#[serde(default)]
	pub slug: Option<String>,
	/// A new logo address; empty removes it.
	#[serde(default)]
	pub image_url: Option<String>,
}

/// The body of `POST /auth/organizations/{id}/invitations`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InviteMember {
	/// The address to invite.
	pub email: String,
	/// The role joining gives: the app's default role when left out.
	#[serde(default)]
	pub role: Option<String>,
}

/// The body of `PATCH /auth/organizations/{id}/members/{account}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeRole {
	/// Their new role.
	pub role: String,
}

/// The body of `POST /auth/invitations/accept` and
/// `POST /auth/invitations/link`: the token from an invitation's link.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InvitationToken {
	/// The `invitation` parameter of the emailed link.
	pub token: String,
}

impl std::fmt::Debug for InvitationToken {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("InvitationToken").finish_non_exhaustive()
	}
}

/// One of an organization's email domains, as
/// `GET /auth/organizations/{id}/domains` lists them to those who may
/// manage them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DomainInfo {
	/// The domain's row.
	pub id: Id<crate::OrganizationDomain>,
	/// The domain, such as `acme.com`.
	pub domain: String,
	/// How people with an address there join.
	pub enrollment: crate::DomainEnrollment,
	/// When someone proved they receive mail there, by a code emailed to
	/// an address there or one already on their account.
	#[serde(default)]
	pub affiliated_at: Option<Timestamp>,
	/// When a DNS record proved the organization controls it.
	#[serde(default)]
	pub owned_at: Option<Timestamp>,
	/// Whether another organization owns it by DNS: then this one's
	/// enrollment waits until this one proves it by DNS too.
	#[serde(default)]
	pub owned_elsewhere: bool,
	/// The DNS `TXT` record that proves the organization controls it.
	pub record: DnsRecord,
	/// When it was added.
	pub created_at: Timestamp,
}

impl DomainInfo {
	/// Whether it's proven, by either way, so its enrollment may apply.
	#[must_use]
	pub const fn verified(&self) -> bool {
		self.affiliated_at.is_some() || self.owned_at.is_some()
	}
}

/// A DNS `TXT` record to publish: `name` holds `value`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DnsRecord {
	/// Its full name, such as `_myapp-challenge.acme.com`.
	pub name: String,
	/// What it holds.
	pub value: String,
}

/// The body of `POST /auth/organizations/{id}/domains`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddDomain {
	/// The email domain, such as `acme.com`: the part of the members'
	/// addresses after the `@`.
	pub domain: String,
}

/// The body of `PATCH /auth/organizations/{id}/domains/{domain}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateDomain {
	/// How people with an address there join.
	pub enrollment: crate::DomainEnrollment,
}

/// The body of `POST /auth/organizations/{id}/domains/{domain}/code`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DomainCode {
	/// An address at the domain to email a code to.
	pub email: String,
}

/// The body of `POST /auth/organizations/{id}/domains/{domain}/confirm`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfirmDomain {
	/// The address the code went to.
	pub email: String,
	/// The code.
	pub code: String,
}

impl std::fmt::Debug for ConfirmDomain {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("ConfirmDomain")
			.field("email", &self.email)
			.finish_non_exhaustive()
	}
}

/// An organization's single sign-on, as `GET /auth/organizations/{id}/sso`
/// shows it to those who may set it up: where the provider sends people
/// back, which is known before it's set up, the domains it signs people in
/// for, and the connection once there is one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrganizationSso {
	/// Where the provider sends people back: the redirect URI to register
	/// there, which is also SAML's assertion consumer service URL.
	pub redirect_uri: String,
	/// What a SAML identity provider is told about the app, when the
	/// server has SAML (feature `saml`).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub saml: Option<SamlServiceProvider>,
	/// The domains it signs people in for: the organization's, proven by
	/// DNS. Without one, no one signs in through it.
	#[serde(default)]
	pub domains: Vec<String>,
	/// The connection, once it's set up: everything but the secret.
	pub connection: Option<SsoConnectionInfo>,
}

/// The app as a SAML identity provider knows it: the values to type in
/// there, or the URL of the metadata that holds them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SamlServiceProvider {
	/// The app's entity ID, also called its audience or identifier: the
	/// address of its metadata.
	pub entity_id: String,
	/// The assertion consumer service URL, also called the reply or single
	/// sign-on URL: where the identity provider posts its response.
	pub acs_url: String,
	/// Where the app's metadata is, for an identity provider that reads it.
	pub metadata_url: String,
}

/// An organization's connection to its identity provider.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SsoConnectionInfo {
	/// The connection.
	pub id: Id<crate::SsoConnection>,
	/// What people call the provider, such as "Okta".
	pub name: String,
	/// Which protocol it speaks.
	#[serde(default)]
	pub protocol: crate::SsoProtocol,
	/// OpenID Connect: the provider's issuer. SAML: the identity provider's
	/// entity ID.
	pub issuer: String,
	/// OpenID Connect: the app's client ID there. `None` for SAML.
	#[serde(default)]
	pub client_id: Option<String>,
	/// Whether a client secret is kept: `false` for a public client, and
	/// for SAML.
	pub has_secret: bool,
	/// SAML: where the identity provider takes sign-in requests.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub sso_url: Option<String>,
	/// SAML: how it takes them.
	#[serde(default)]
	pub sso_binding: crate::SamlBinding,
	/// SAML: the certificates it signs with.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub certificates: Vec<SsoCertificate>,
	/// Whether people sign in through it now.
	pub enabled: bool,
	/// Whether the provider's word that it asked for a second factor
	/// counts as the app's second step.
	pub trust_idp_mfa: bool,
	/// How the last test sign-in through it went, until its settings
	/// change.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub last_test: Option<SsoTestInfo>,
	/// When it was set up.
	pub created_at: Timestamp,
	/// When it last changed.
	pub updated_at: Timestamp,
}

/// How a test sign-in through an organization's single sign-on went, as
/// those who set it up see it: whether the identity provider signed
/// someone in, and what it said about them, so a connection is known to
/// work before it's turned on. A test signs no one in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SsoTestInfo {
	/// When it ran.
	pub tested_at: Timestamp,
	/// Why it failed, for those setting it up to fix: what the provider
	/// refused, or what in its answer didn't check out. `None` when it
	/// said who signed in.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub error: Option<String>,
	/// The address the provider vouched for.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub email: Option<leptoskit_db::Email>,
	/// Whether that address is at a domain the organization verified by
	/// DNS, now: only those sign in through it.
	#[serde(default)]
	pub domain_verified: bool,
	/// The provider's ID for whoever signed in: the ID token's `sub`, or
	/// the SAML assertion's `NameID`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub subject: Option<String>,
	/// Whether the provider said it asked for a second factor, which
	/// counts as the app's second step when the connection trusts it.
	#[serde(default)]
	pub mfa: bool,
	/// The names of the claims, or SAML attributes, the provider sent, to
	/// see what it maps.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub claims: Vec<String>,
}

/// The body of `POST /auth/organizations/{id}/sso/test`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SsoTestStart {
	/// The path on this site to come back to, with `auth=sso_tested`.
	#[serde(default)]
	pub redirect_to: Option<String>,
}

/// A certificate a SAML identity provider signs with, as those who set it
/// up see it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SsoCertificate {
	/// Its subject, such as `CN=acme.okta.com`.
	pub subject: String,
	/// Its SHA-256 fingerprint, as uppercase hex pairs joined by colons, as
	/// identity providers show it.
	pub sha256: String,
	/// When it expires. Its key's signatures still count afterwards, but
	/// the provider is likely to change keys around then.
	pub expires_at: Timestamp,
	/// Whether it had expired when this was read.
	#[serde(default)]
	pub expired: bool,
	/// Whether it expires within 30 days of when this was read: time to
	/// add the provider's next certificate beside it.
	#[serde(default)]
	pub expires_soon: bool,
}

/// The body of `POST /auth/organizations/{id}/sso`, which sets up or
/// changes the organization's single sign-on. Saving an OpenID Connect
/// connection reads the issuer's discovery document, and a SAML one reads
/// its certificates, so a mistake fails at once. Another protocol, issuer,
/// or client ID forgets the identities the old one gave: people sign in
/// again and join the accounts with their addresses.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveSsoConnection {
	/// What people call the provider, such as "Okta".
	pub name: String,
	/// Which protocol it speaks: OpenID Connect unless it says.
	#[serde(default)]
	pub protocol: crate::SsoProtocol,
	/// OpenID Connect: the provider's issuer, such as
	/// `https://acme.okta.com`. SAML: the identity provider's entity ID, or
	/// empty to read it from `metadata`.
	#[serde(default)]
	pub issuer: String,
	/// OpenID Connect: the app's client ID there.
	#[serde(default)]
	pub client_id: String,
	/// OpenID Connect: the client secret. `None` keeps the one kept
	/// already, and an empty one makes it a public client.
	#[serde(default)]
	pub client_secret: Option<String>,
	/// SAML: the identity provider's metadata, as its XML or the `https`
	/// URL it's at. It fills in the entity ID, the SSO URL, and the
	/// certificates where they're left out.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub metadata: Option<String>,
	/// SAML: where the identity provider takes sign-in requests. `None`
	/// keeps the one kept already, or reads `metadata`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub sso_url: Option<String>,
	/// SAML: how it takes them there. `None` goes with where the SSO URL
	/// came from: the binding `metadata` names for it (HTTP-Redirect when
	/// it names both), the one kept with the same URL, or HTTP-Redirect,
	/// which every identity provider takes.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub sso_binding: Option<crate::SamlBinding>,
	/// SAML: the certificates it signs with, as PEM, one after another.
	/// `None` keeps the ones kept already, or reads `metadata`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub certificates: Option<String>,
	/// Whether people sign in through it now.
	#[serde(default)]
	pub enabled: bool,
	/// Whether the provider's word that it asked for a second factor
	/// counts as the app's second step.
	#[serde(default)]
	pub trust_idp_mfa: bool,
}

impl std::fmt::Debug for SaveSsoConnection {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("SaveSsoConnection")
			.field("name", &self.name)
			.field("protocol", &self.protocol)
			.field("issuer", &self.issuer)
			.field("client_id", &self.client_id)
			.field("sso_url", &self.sso_url)
			.field("sso_binding", &self.sso_binding)
			.field("enabled", &self.enabled)
			.field("trust_idp_mfa", &self.trust_idp_mfa)
			.finish_non_exhaustive()
	}
}

/// The body of `POST /auth/sso/lookup`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SsoLookup {
	/// The address typed to sign in.
	pub email: String,
}

/// Where someone signs in whose address is at a domain with single sign-on,
/// as `POST /auth/sso/lookup` answers: start the provider flow with
/// `provider`, as with any other provider.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SsoRoute {
	/// The provider ID to sign in with: `sso-` and the organization's ID.
	pub provider: String,
	/// What people call the provider, such as "Okta".
	pub name: String,
	/// The organization whose sign-in it is.
	pub organization: String,
	/// Whether the organization asks its members to sign in through it:
	/// the sign-in screen offers no other way for the address, though
	/// another way still signs the person in to anything else.
	#[serde(default)]
	pub required: bool,
}

/// An organization's directory sync, as `GET /auth/organizations/{id}/directory`
/// shows it to those who may set it up: where its identity provider sends
/// its people over SCIM 2.0, and the directory, once it has one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrganizationDirectory {
	/// The SCIM base URL, also called the tenant URL, to enter at the
	/// identity provider.
	pub base_url: String,
	/// The domains it provisions people at: the organization's, proven by
	/// DNS. Someone with no address at one isn't provisioned.
	#[serde(default)]
	pub domains: Vec<String>,
	/// The directory, once a token is made for it.
	pub directory: Option<DirectoryInfo>,
}

/// An organization's directory, as those who set it up see it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectoryInfo {
	/// The directory.
	pub id: Id<crate::ScimDirectory>,
	/// The last characters of its token, to tell it apart.
	pub token_hint: String,
	/// When its token was made.
	pub token_created_at: Timestamp,
	/// When the identity provider last called, to the minute.
	#[serde(default)]
	pub last_used_at: Option<Timestamp>,
	/// How many people it keeps.
	pub users: u64,
	/// How many of them are active.
	pub active_users: u64,
	/// When it was set up.
	pub created_at: Timestamp,
}

/// A new token for an organization's directory, as
/// `POST /auth/organizations/{id}/directory/token` answers: shown this
/// once, for the identity provider. It replaces any older one at once.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectoryToken {
	/// The bearer token, which starts with `lkscim_`.
	pub token: String,
	/// The directory sync, with the new token's hint.
	pub directory: OrganizationDirectory,
}

impl std::fmt::Debug for DirectoryToken {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("DirectoryToken")
			.field("directory", &self.directory)
			.finish_non_exhaustive()
	}
}

/// What a setup link lets an organization's IT admin set up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupParts {
	/// Its domains: adding them and proving them, by DNS or an address
	/// there. Not removing them, nor choosing how people there join.
	#[serde(default)]
	pub domains: bool,
	/// Its single sign-on, over OpenID Connect or SAML.
	#[serde(default)]
	pub sso: bool,
	/// Its directory sync, over SCIM.
	#[serde(default)]
	pub directory: bool,
}

impl SetupParts {
	/// Whether it sets up nothing at all.
	#[must_use]
	pub const fn is_empty(&self) -> bool {
		!self.domains && !self.sso && !self.directory
	}
}

/// A setup link to make, as `POST /auth/organizations/{id}/setup-link`
/// takes it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateSetupLink {
	/// The IT admin's address. The link is emailed there, and only someone
	/// with it confirmed on their account may open it. Left out, the link
	/// is only shown, to send another way, and the first person to open it
	/// signed in may use it.
	#[serde(default)]
	pub email: Option<String>,
	/// What it sets up: at least one part.
	pub parts: SetupParts,
}

/// An organization's setup link, as those who may make one see it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupLinkInfo {
	/// The link.
	pub id: Id<crate::SetupLink>,
	/// The last characters of its token, to tell it apart.
	pub token_hint: String,
	/// The address it was sent to, if any.
	#[serde(default)]
	pub email: Option<leptoskit_db::Email>,
	/// What it sets up.
	pub parts: SetupParts,
	/// The primary address of whoever opened it, once someone has.
	#[serde(default)]
	pub claimed_by: Option<leptoskit_db::Email>,
	/// When they opened it.
	#[serde(default)]
	pub claimed_at: Option<Timestamp>,
	/// When it stops working.
	pub expires_at: Timestamp,
	/// The address of whoever made it, while their account exists.
	#[serde(default)]
	pub created_by: Option<leptoskit_db::Email>,
	/// When it was made.
	pub created_at: Timestamp,
}

/// A new setup link, as `POST /auth/organizations/{id}/setup-link`
/// answers: its address is shown this once.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupLinkMade {
	/// The link to send: the app's setup page, with the token as its
	/// `setup` parameter.
	pub link: String,
	/// Whether it was emailed to [`CreateSetupLink::email`].
	pub emailed: bool,
	/// The link, as [`SetupLinkInfo`].
	pub setup: SetupLinkInfo,
}

impl std::fmt::Debug for SetupLinkMade {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("SetupLinkMade")
			.field("emailed", &self.emailed)
			.field("setup", &self.setup)
			.finish_non_exhaustive()
	}
}

/// A setup link's token, which `POST /auth/setup/lookup` and
/// `POST /auth/setup/claim` take in their body, so it stays out of the
/// server's request logs.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupToken {
	/// The token: the link's `setup` parameter.
	pub token: String,
}

impl std::fmt::Debug for SetupToken {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("SetupToken").finish_non_exhaustive()
	}
}

/// What a setup link asks of whoever opens it, as `POST /auth/setup/lookup`
/// says, signed in or not.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupInvitation {
	/// The organization's ID.
	pub organization_id: Id<crate::Organization>,
	/// What people call the organization.
	pub organization: String,
	/// Its logo, as an `https` address.
	#[serde(default)]
	pub image_url: Option<String>,
	/// What it sets up.
	pub parts: SetupParts,
	/// The address it was sent to, which opening it needs, if any.
	#[serde(default)]
	pub email: Option<leptoskit_db::Email>,
	/// The address of whoever made it, while their account exists.
	#[serde(default)]
	pub invited_by: Option<leptoskit_db::Email>,
	/// When it stops working.
	pub expires_at: Timestamp,
	/// Whether someone has opened it, who alone may use it.
	pub claimed: bool,
	/// Whether that's the signed-in person.
	pub yours: bool,
	/// The organization as they set it up, once it's theirs: with the role
	/// [`SETUP_ROLE`](crate::SETUP_ROLE) and the permissions its parts
	/// need, as [`SetupAccess`] has it.
	#[serde(default)]
	pub access: Option<ActiveOrganization>,
}

/// What an opened setup link lets the person do, as `POST /auth/setup/claim`
/// answers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupAccess {
	/// The organization, with the role [`SETUP_ROLE`](crate::SETUP_ROLE)
	/// and the permissions its parts need. They aren't a member.
	pub organization: ActiveOrganization,
	/// What it sets up.
	pub parts: SetupParts,
	/// When it stops working.
	pub expires_at: Timestamp,
}

/// An organization the signed-in person may join, or ask to, because a
/// confirmed address of theirs is at one of its proven domains, as
/// `GET /auth/organizations/suggestions` lists them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrganizationSuggestion {
	/// The organization.
	pub organization_id: Id<crate::Organization>,
	/// What people call it.
	pub organization: String,
	/// Its logo, as an `https` address.
	#[serde(default)]
	pub image_url: Option<String>,
	/// The domain their address is at.
	pub domain: String,
	/// [`DomainEnrollment::AutomaticInvitation`](crate::DomainEnrollment::AutomaticInvitation)
	/// when they may join now, or
	/// [`DomainEnrollment::AutomaticSuggestion`](crate::DomainEnrollment::AutomaticSuggestion)
	/// when they may ask.
	pub enrollment: crate::DomainEnrollment,
	/// Whether they asked, and wait for an answer.
	#[serde(default)]
	pub requested: bool,
}

/// What `POST /auth/organizations/{id}/join` did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
#[allow(
	clippy::large_enum_variant,
	reason = "an answer, made once and read once"
)]
pub enum JoinOutcome {
	/// They're in, and their session works in it.
	Joined {
		/// The organization, with their role.
		organization: OrganizationInfo,
	},
	/// They asked to join, and someone who manages its members will answer.
	Requested,
}

/// A request to join an organization waiting for an answer, as its member
/// managers see it at `GET /auth/organizations/{id}/requests`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MembershipRequestInfo {
	/// The request.
	pub id: Id<crate::MembershipRequest>,
	/// Who asked.
	pub account_id: Id<crate::Account>,
	/// Their address at the organization's domain.
	#[serde(default)]
	pub email: Option<leptoskit_db::Email>,
	/// When they asked.
	pub created_at: Timestamp,
}

/// The body of `POST /auth/session/organization`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChooseOrganization {
	/// The organization to work in, or `None` for their own things.
	#[serde(default)]
	pub organization_id: Option<Id<crate::Organization>>,
}
