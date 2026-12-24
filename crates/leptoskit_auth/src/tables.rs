//! The `auth` schema pack: the tables sign-in keeps, in the `auth` namespace
//! (`auth.sessions` on Postgres, `auth_sessions` on SQLite).
//!
//! Apps read them through policies that show each signed-in person only
//! their own rows, and link to [`Account`] with `Id<auth::Account>`. Only this
//! crate writes them.

use leptoskit_db::Enum;
use leptoskit_db::Id;
use leptoskit_db::Timestamp;
use leptoskit_db::policy;
use leptoskit_db::table;

/// One per person. Everything else about them, from their emails to their
/// sessions, points here; the app's own user table shares its key.
#[table(name = "accounts", pack = "auth", public, live)]
#[policy(select, |account, cx| account.id.eq(cx.setting::<crate::SignedIn>()))]
pub struct Account {
	pub id: Id<Self>,
	#[db(created_at)]
	pub created_at: Timestamp,
	/// When the account was disabled. A disabled account can't sign in, and
	/// its sessions stop working.
	pub disabled_at: Option<Timestamp>,
	/// Why an operator disabled it, for other operators: the person isn't
	/// shown it.
	#[db(max_len = 500, private)]
	pub disabled_reason: Option<String>,
	/// When a disabled account may sign in again by itself. `None` keeps it
	/// disabled until an operator enables it.
	#[db(private)]
	pub disabled_until: Option<Timestamp>,
	/// Until when sign-in is refused, after too many failed attempts.
	pub locked_until: Option<Timestamp>,
	/// The second factor the person chose to be asked for first, a passkey
	/// or the authenticator app. `None` until they choose, which starts with
	/// a passkey.
	pub default_factor: Option<crate::Factor>,
}

/// An email address an account has proved it receives mail at.
#[table(name = "emails", pack = "auth", index(account_id))]
#[policy(select, |email, cx| email.account_id.eq(cx.setting::<crate::SignedIn>()))]
pub struct EmailAddress {
	pub id: Id<Self>,
	#[db(on_delete = cascade, backlink = emails)]
	pub account_id: Id<Account>,
	/// The address, trimmed and lowercased. Each belongs to one account.
	#[db(unique, private)]
	pub address: leptoskit_db::Email,
	/// When the account last proved it receives mail here.
	pub verified_at: Option<Timestamp>,
	/// Whether this is the address the account's mail goes to.
	pub is_primary: bool,
	#[db(created_at)]
	pub created_at: Timestamp,
}

/// How strongly a session's owner proved who they are, following NIST SP
/// 800-63B's authenticator assurance levels.
#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Aal {
	/// One factor, such as an email code.
	#[db(rename = "aal1")]
	One,
	/// Two factors, or a passkey that verified its user.
	#[db(rename = "aal2")]
	Two,
}

/// A signed-in device. The tokens that prove it live only on the device:
/// this row keeps their SHA-256 hashes, so a copy of the database signs no
/// one in.
///
/// A browser holds one token, in a cookie. A native app holds two: a
/// short-lived access token it sends with each request, and a refresh token
/// that trades for a new pair and works once.
#[table(
	name = "sessions",
	pack = "auth",
	public,
	live,
	index(account_id, created_at)
)]
#[policy(select, |session, cx| session.account_id.eq(cx.setting::<crate::SignedIn>()))]
pub struct Session {
	pub id: Id<Self>,
	#[db(on_delete = cascade, backlink = sessions)]
	pub account_id: Id<Account>,
	/// The cookie's token, or a native app's access token.
	#[db(unique, secret)]
	pub token_hash: Vec<u8>,
	/// When a native app's access token stops working, so it must refresh.
	/// `None` for a browser's cookie.
	#[db(private)]
	pub access_expires_at: Option<Timestamp>,
	/// A native app's refresh token.
	#[db(unique, secret)]
	pub refresh_hash: Option<Vec<u8>>,
	/// The refresh token this one replaced. Seen again after a short grace,
	/// it means someone else has a copy, and the session ends.
	#[db(unique, secret)]
	pub previous_refresh_hash: Option<Vec<u8>>,
	/// When the refresh token was last replaced.
	#[db(private)]
	pub refreshed_at: Option<Timestamp>,
	pub aal: Aal,
	/// When its owner last proved who they are, which carries over when the
	/// session's token is replaced.
	pub authenticated_at: Timestamp,
	/// When its owner last completed a second factor.
	pub mfa_at: Option<Timestamp>,
	/// When the session was last used, to the minute.
	pub last_seen_at: Timestamp,
	/// When it ends unless it's used before then.
	pub idle_expires_at: Timestamp,
	/// When it ends however often it's used.
	pub expires_at: Timestamp,
	/// What signed in, such as "Firefox on macOS", for the list of devices.
	#[db(max_len = 200)]
	pub device: String,
	/// The `User-Agent` it was last used with, which the list of devices
	/// reads the browser, its version, and the operating system from.
	#[db(max_len = 512, private)]
	pub user_agent: Option<String>,
	/// The IP address it was last used from.
	#[db(max_len = 45, private)]
	pub ip_address: Option<String>,
	/// The city that address was in, when the server knew.
	#[db(max_len = 100, private)]
	pub city: Option<String>,
	/// That address's country, as its ISO 3166-1 alpha-2 code.
	#[db(max_len = 2, private)]
	pub country: Option<String>,
	/// The browser's device key, which it keeps in a cookie across its
	/// sign-ins, so a new browser can be told from one that signed in
	/// before. `None` for a native app.
	#[db(secret)]
	pub device_hash: Option<Vec<u8>>,
	/// When it was signed out or revoked.
	pub revoked_at: Option<Timestamp>,
	/// The operator signed in as the account, when one is impersonating it.
	/// Every event the session causes names them as its actor, and the
	/// session never counts as stepped up.
	#[db(on_delete = cascade, private)]
	pub impersonator_id: Option<Id<Account>>,
	/// Who for the platform hosting the app is signed in as the account,
	/// when its token made the session: as
	/// [`impersonator_id`](Self::impersonator_id), with no account here.
	#[db(max_len = 200, private)]
	pub impersonator_name: Option<String>,
	/// The organization the session is working in, which the person
	/// chooses among theirs: the app scopes what it shows by it. `None` for
	/// their own things, or when the app has no organizations.
	#[db(on_delete = set_null)]
	pub organization_id: Option<Id<Organization>>,
	/// The organization whose single sign-on signed the session in, which
	/// that organization's policy may ask for.
	#[db(on_delete = set_null, private)]
	pub sso_organization_id: Option<Id<Organization>>,
	#[db(created_at)]
	pub created_at: Timestamp,
}

/// What a [`Challenge`] is for.
#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Purpose {
	/// A code sent to an email address, to sign in or sign up with.
	EmailCode,
	/// The second step of signing in, after the first factor, to an account
	/// with a second factor. Its subject is the account.
	SecondFactor,
	/// Adding a passkey to a signed-in account. Its subject is the session,
	/// and its state is the sealed WebAuthn registration.
	PasskeyRegistration,
	/// Signing in with a passkey, or using one as a second factor or for
	/// step-up. Its state is the sealed WebAuthn authentication.
	PasskeyAuthentication,
	/// Signing in with, or connecting, a third-party account. Its secret is
	/// the hash of the `state` sent to the provider, and its state the sealed
	/// PKCE verifier, nonce, and what the flow is for.
	Provider,
	/// A third-party sign-in that found an email address another account
	/// already has, waiting for the person to choose a separate account.
	ProviderSignUp,
	/// An offer to merge another account into the signed-in one, after the
	/// person proved they control it.
	Merge,
	/// Linking a wallet to the signed-in account. Its subject is the
	/// session, and its state the Sign-In With Solana message's fields.
	WalletLink,
	/// A linked wallet proving it's still the person's. Its subject is the
	/// session.
	WalletProof,
	/// Signing in with a wallet. Its token finds it.
	WalletSignIn,
	/// Too many wrong passwords for an address, whether or not it has an
	/// account: password sign-in for it waits until this expires. Its
	/// subject is the address.
	PasswordPause,
	/// A code sent to an address the signed-in account is adding. Its
	/// subject is the account, and its secret covers the address too, so
	/// the code proves only that address, for only that account.
	AddEmail,
	/// A link an operator follows to sign in as an account. Its subject is
	/// the account, and its state the operator's account ID.
	Impersonation,
	/// A code sent to an address at an organization's domain, to prove
	/// someone there receives its mail. Its subject is the domain's row,
	/// and its secret covers the address too.
	DomainCode,
	/// A one-time browser sign-in link for a synthetic test account in
	/// [`TestAccount`]. Its subject is the synthetic account ID.
	TestSignIn,
}

/// A short-lived secret a sign-in method sent or expects, such as an email
/// code or the second step of signing in. Only its hash is stored, it
/// expires, and it works once.
#[table(name = "challenges", pack = "auth", index(purpose, subject))]
#[policy(select, |_, _| leptoskit_db::Expr::never())]
pub struct Challenge {
	pub id: Id<Self>,
	pub purpose: Purpose,
	/// Who it was issued to, such as an email address.
	#[db(max_len = 320, private)]
	pub subject: String,
	#[db(secret)]
	pub secret_hash: Vec<u8>,
	/// What the ceremony needs to finish, such as a WebAuthn challenge or a
	/// PKCE verifier: sealed with the server's keys and bound to this row.
	#[db(secret)]
	pub state: Option<Vec<u8>>,
	/// Failed attempts so far.
	#[db(min = 0)]
	pub attempts: i32,
	pub expires_at: Timestamp,
	pub used_at: Option<Timestamp>,
	#[db(created_at)]
	pub created_at: Timestamp,
}

/// What an [`Event`] records.
#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EventKind {
	/// A new account was created.
	SignedUp,
	/// A session started.
	SignedIn,
	/// A sign-in attempt failed.
	SignInFailed,
	/// A session was signed out from its own device.
	SignedOut,
	/// A session was revoked from another device.
	SessionRevoked,
	/// A refresh token that had already been used was presented again, so
	/// its session was ended.
	RefreshReused,
	/// A sign-in code was emailed.
	CodeSent,
	/// An authenticator app was turned on.
	TotpEnabled,
	/// The authenticator app was turned off, and the recovery codes deleted.
	TotpDisabled,
	/// A code from an authenticator app or a recovery code was wrong.
	SecondFactorFailed,
	/// A signed-in session confirmed it's still its owner with a second
	/// factor.
	SteppedUp,
	/// A recovery code was used, and the account's other sessions ended.
	RecoveryCodeUsed,
	/// New recovery codes replaced the old ones.
	RecoveryCodesRegenerated,
	/// A passkey was added.
	PasskeyAdded,
	/// A passkey was removed.
	PasskeyRemoved,
	/// A passkey was refused: an unknown key, a bad signature, or a
	/// counter that went backwards, which can mean a cloned key.
	PasskeyFailed,
	/// Too many wrong second factors: the account was locked for a while,
	/// and its owner emailed.
	Locked,
	/// An administrator lifted a lock.
	Unlocked,
	/// An administrator removed every second factor and passkey, and ended
	/// every session.
	MfaReset,
	/// A third-party account was connected.
	IdentityLinked,
	/// A third-party account was disconnected.
	IdentityUnlinked,
	/// Another account was merged into this one.
	AccountMerged,
	/// A wallet was linked, with a signed proof.
	WalletLinked,
	/// A wallet was unlinked.
	WalletUnlinked,
	/// A linked wallet signed a fresh proof.
	WalletProved,
	/// Signing in with a wallet was turned on or off.
	WalletSignInChanged,
	/// A wallet's signature was refused.
	WalletFailed,
	/// They let another app sign in with their account, or let it do more.
	/// `detail` names the app.
	AppConnected,
	/// They disconnected an app, ending every token it held for them.
	/// `detail` names the app.
	AppDisconnected,
	/// An app's code or refresh token was used twice, so the sign-in it
	/// belonged to was ended. `detail` names the app.
	AppTokenReused,
	/// They registered an app of their own, in the developer portal.
	/// `detail` names the app.
	AppRegistered,
	/// They changed an app of their own, or replaced its secret, in the
	/// developer portal. `detail` names the app.
	AppChanged,
	/// They deleted an app of their own, ending every grant and token it
	/// held. `detail` names the app.
	AppDeleted,
	/// An account was deleted. Its own history goes with it; this entry
	/// has no account, and `detail` holds the deleted account's ID.
	AccountDeleted,
	/// A password was set where there was none.
	PasswordSet,
	/// The password was changed, and the account's other sessions ended.
	PasswordChanged,
	/// The password was removed.
	PasswordRemoved,
	/// The password was reset with an emailed code, and every session
	/// ended.
	PasswordReset,
	/// Too many wrong passwords for the account's address: signing in with
	/// a password was paused for a while, and its owner emailed. Other ways
	/// to sign in still work.
	PasswordPaused,
	/// An email address was added, after a code sent to it came back.
	EmailAdded,
	/// An email address was removed.
	EmailRemoved,
	/// Another address became the one the account's mail goes to.
	PrimaryEmailChanged,
	/// An operator disabled the account, and its sessions ended.
	Disabled,
	/// An operator let the disabled account sign in again.
	Enabled,
	/// An operator signed in as the account, to see what its owner sees.
	Impersonated,
	/// They made an organization, and are its owner. `detail` names it.
	OrganizationCreated,
	/// They deleted an organization they owned. `detail` names it.
	OrganizationDeleted,
	/// They joined an organization, from an invitation, its email domain,
	/// or an accepted request. `detail` names it.
	OrganizationJoined,
	/// They left an organization. `detail` names it.
	OrganizationLeft,
	/// Someone who may manage an organization's members removed them from
	/// it. `detail` names it.
	OrganizationRemoved,
	/// Their role in an organization changed. `detail` names it and the
	/// new role.
	OrganizationRoleChanged,
	/// They invited someone to an organization. `detail` names it.
	OrganizationInvited,
	/// They proved an organization's email domain, by a code emailed there
	/// or a DNS record. `detail` names the domain.
	OrganizationDomainVerified,
	/// They removed an email domain from an organization. `detail` names
	/// the domain.
	OrganizationDomainRemoved,
	/// They asked to join an organization whose domain their address is
	/// at. `detail` names it.
	OrganizationJoinRequested,
	/// They set up or changed an organization's single sign-on. `detail`
	/// names the organization.
	SsoConnectionSaved,
	/// They removed an organization's single sign-on. `detail` names the
	/// organization.
	SsoConnectionRemoved,
	/// They made or replaced the token an organization's identity provider
	/// syncs its directory with. `detail` names the organization.
	DirectoryTokenCreated,
	/// They turned off an organization's directory sync. `detail` names
	/// the organization.
	DirectoryRemoved,
	/// Their organization's directory turned them off: the account was
	/// disabled, as the organization manages it, or else they were taken
	/// out of the organization. `detail` names it.
	Deprovisioned,
	/// Their organization's directory turned them back on. `detail` names
	/// it.
	Reprovisioned,
	/// They made a setup link for an organization's IT admin. `detail`
	/// names the organization.
	SetupLinkCreated,
	/// They ended an organization's setup link before it expired.
	/// `detail` names the organization.
	SetupLinkRevoked,
	/// They opened an organization's setup link, which lets them set it up
	/// from then on. `detail` names the organization.
	SetupLinkClaimed,
	/// They said they finished setting an organization up, which ended its
	/// setup link. `detail` names the organization.
	SetupFinished,
	/// They ran a test sign-in through an organization's single sign-on.
	/// `detail` names the organization.
	SsoTested,
	/// They changed how an organization's members must sign in to work in
	/// it. `detail` names the organization.
	OrganizationPolicyChanged,
	/// A synthetic test account was created through the platform test harness.
	TestAccountCreated,
	/// A session or sign-in link was minted for a synthetic test account.
	TestAccountSignedIn,
	/// A synthetic test account was deleted through the platform test harness.
	TestAccountDeleted,
}

/// The audit trail: what happened to an account, and from where. Never
/// credentials.
#[table(
	name = "events",
	pack = "auth",
	index(created_at),
	index(account_id, created_at)
)]
#[policy(select, |event, cx| event.account_id.eq(cx.setting::<crate::SignedIn>()))]
pub struct Event {
	pub id: Id<Self>,
	#[db(on_delete = cascade, backlink = events)]
	pub account_id: Option<Id<Account>>,
	/// Who did it, when it wasn't the account's owner: an operator acting
	/// on the account, or impersonating it.
	#[db(on_delete = set_null)]
	pub actor_id: Option<Id<Account>>,
	/// Who did it for the platform hosting the app, such as "LeptosKit
	/// Cloud: Ana Lima", when its token did: they have no account here.
	#[db(max_len = 200)]
	pub actor_name: Option<String>,
	pub kind: EventKind,
	/// What it concerns, such as the app that was connected: never a
	/// credential.
	#[db(max_len = 200)]
	pub detail: Option<String>,
	#[db(max_len = 64, private)]
	pub ip: Option<String>,
	#[db(max_len = 512, private)]
	pub user_agent: Option<String>,
	/// The city the request came from, when the server knew.
	#[db(max_len = 100, private)]
	pub city: Option<String>,
	/// Its country, as its ISO 3166-1 alpha-2 code.
	#[db(max_len = 2, private)]
	pub country: Option<String>,
	#[db(created_at)]
	pub created_at: Timestamp,
}

/// An account's authenticator app: the TOTP secret it shares with the
/// server. The secret is encrypted with the server's keys, so a copy of the
/// database can't produce codes, and bound to its account.
#[table(name = "totp", pack = "auth")]
#[policy(select, |_, _| leptoskit_db::Expr::never())]
pub struct TotpSecret {
	pub id: Id<Self>,
	/// One authenticator per account.
	#[db(unique, on_delete = cascade)]
	pub account_id: Id<Account>,
	/// AES-256-GCM-SIV under the newest key, with the key's ID.
	#[db(secret)]
	pub secret: Vec<u8>,
	/// When a code from the app first matched. Until then the app isn't
	/// trusted to sign in with.
	pub confirmed_at: Option<Timestamp>,
	/// The last 30-second step whose code was used, so no code works twice.
	pub last_used_step: Option<i64>,
	#[db(created_at)]
	pub created_at: Timestamp,
}

/// An account's password, as an Argon2id hash in the PHC string format,
/// which names its parameters, so a hash made with older ones is replaced
/// at the next sign-in. Nobody reads it but this crate.
#[table(name = "passwords", pack = "auth")]
#[policy(select, |_, _| leptoskit_db::Expr::never())]
pub struct Password {
	pub id: Id<Self>,
	/// One password per account.
	#[db(unique, on_delete = cascade)]
	pub account_id: Id<Account>,
	#[db(secret, max_len = 512)]
	pub hash: String,
	/// When it was last set, changed, or reset.
	pub changed_at: Timestamp,
	#[db(created_at)]
	pub created_at: Timestamp,
}

/// One of an account's recovery codes, for when its authenticator is lost.
/// Each works once; only its keyed hash is stored.
#[table(name = "recovery_codes", pack = "auth", index(account_id))]
#[policy(select, |_, _| leptoskit_db::Expr::never())]
pub struct RecoveryCode {
	pub id: Id<Self>,
	#[db(on_delete = cascade)]
	pub account_id: Id<Account>,
	#[db(secret)]
	pub code_hash: Vec<u8>,
	pub used_at: Option<Timestamp>,
	#[db(created_at)]
	pub created_at: Timestamp,
}

/// A passkey: a key pair on the person's device, or synced through their
/// password manager, whose public half signs them in. Only public keys are
/// stored.
#[table(name = "passkeys", pack = "auth", index(account_id))]
#[policy(select, |passkey, cx| passkey.account_id.eq(cx.setting::<crate::SignedIn>()))]
pub struct Passkey {
	pub id: Id<Self>,
	#[db(on_delete = cascade, backlink = passkeys)]
	pub account_id: Id<Account>,
	/// The credential ID the device names the key by. Each belongs to one
	/// account.
	#[db(unique, private)]
	pub credential_id: Vec<u8>,
	/// The public key, its algorithm, and its signature counter, as
	/// `webauthn-rs` keeps them, in JSON.
	#[db(private)]
	pub credential: Vec<u8>,
	/// What the person calls it, such as "iCloud Keychain".
	#[db(min_len = 1, max_len = 100)]
	pub name: String,
	/// Whether it's synced to other devices, such as through a password
	/// manager, rather than bound to one.
	pub backed_up: bool,
	/// Whether the password manager saved it on its own, right after a
	/// password sign-in, without the person seeing it made. It signs in,
	/// but only becomes a second step once the account has one the person
	/// chose: a passkey they added, or an authenticator app.
	#[db(default = false)]
	pub automatic: bool,
	/// When it last signed in or confirmed it's them.
	pub last_used_at: Option<Timestamp>,
	#[db(created_at)]
	pub created_at: Timestamp,
}

/// A third-party account someone signs in with, such as their Google
/// account. Who they are there is the provider and the provider's subject,
/// never the email address, which some providers let people change to
/// anything.
#[table(
	name = "identities",
	pack = "auth",
	unique(provider, subject),
	index(account_id)
)]
#[policy(select, |identity, cx| identity.account_id.eq(cx.setting::<crate::SignedIn>()))]
pub struct Identity {
	pub id: Id<Self>,
	#[db(on_delete = cascade, backlink = identities)]
	pub account_id: Id<Account>,
	/// The provider's ID in `[auth.providers]`, such as `google`.
	#[db(max_len = 64)]
	pub provider: String,
	/// The provider's stable ID for the person.
	#[db(max_len = 255, private)]
	pub subject: String,
	/// The address the provider gave, as it gave it.
	#[db(max_len = 320, private)]
	pub email: Option<String>,
	/// Whether the provider vouched for that address. Even then, it never
	/// connects accounts by itself.
	pub email_verified: bool,
	/// Their name or username there, to tell connected accounts apart.
	#[db(max_len = 200, private)]
	pub name: Option<String>,
	/// When it last signed in.
	pub last_used_at: Option<Timestamp>,
	#[db(created_at)]
	pub created_at: Timestamp,
}

/// A provider's access and refresh tokens for one connected account, kept
/// only for providers the app configured with `store_tokens`, so the app
/// can call that provider's API for the person. Both are encrypted with the
/// server's keys and bound to the identity, so a copy of the database calls
/// no one's API. Nobody reads them directly, not even their owner: the app
/// asks [`Auth::provider_access_token`](crate::Auth), which refreshes them.
/// Disconnecting the account, merging it away, or deleting the account
/// deletes them, and revokes them where the provider allows.
#[table(name = "provider_tokens", pack = "auth", index(account_id))]
#[policy(select, |_, _| leptoskit_db::Expr::never())]
pub struct ProviderToken {
	pub id: Id<Self>,
	/// The connected account they belong to: one set each.
	#[db(unique, on_delete = cascade)]
	pub identity_id: Id<Identity>,
	#[db(on_delete = cascade)]
	pub account_id: Id<Account>,
	/// The provider's ID in `[auth.providers]`, such as `github`.
	#[db(max_len = 64)]
	pub provider: String,
	/// The access token, AES-256-GCM-SIV under the newest key.
	#[db(secret)]
	pub access_token: Vec<u8>,
	/// The refresh token, sealed the same way, when the provider gave one.
	#[db(secret)]
	pub refresh_token: Option<Vec<u8>>,
	/// When the access token stops working, if the provider said.
	pub expires_at: Option<Timestamp>,
	/// The scopes the provider granted, as it listed them.
	#[db(max_len = 2048)]
	pub scope: Option<String>,
	/// When they were last replaced, at sign-in or by a refresh.
	pub updated_at: Timestamp,
	#[db(created_at)]
	pub created_at: Timestamp,
}

/// A wallet linked to an account, with proof that the account's owner
/// controls it: a Sign-In With Solana message signed by its key. A wallet
/// belongs to one account. It's private unless its owner shows it, and
/// signs in only when its owner turns that on.
#[table(
	name = "wallets",
	pack = "auth",
	unique(chain, address),
	index(account_id)
)]
#[policy(select, |wallet, cx| wallet.account_id.eq(cx.setting::<crate::SignedIn>()))]
pub struct Wallet {
	pub id: Id<Self>,
	#[db(on_delete = cascade, backlink = wallets)]
	pub account_id: Id<Account>,
	/// The chain: `solana`.
	#[db(max_len = 32)]
	pub chain: String,
	/// The address.
	#[db(private)]
	pub address: leptoskit_db::Pubkey,
	/// What the person calls it, such as "Treasury".
	#[db(max_len = 100)]
	pub label: Option<String>,
	/// Whether it may sign in to the account. Off until its owner turns it
	/// on.
	pub can_sign_in: bool,
	/// Whether it shows on its owner's public profile.
	pub is_public: bool,
	/// When it was linked.
	pub verified_at: Timestamp,
	/// When it last signed a proof.
	pub last_proved_at: Timestamp,
	/// The latest signed message, kept for audit.
	#[db(private, max_len = 4096)]
	pub proof: String,
	/// The message's signature.
	#[db(private)]
	pub proof_signature: leptoskit_db::Signature,
	#[db(created_at)]
	pub created_at: Timestamp,
}

/// An account that was merged into another. Old references to it, such as
/// profile links, resolve to the account that absorbed it.
#[table(name = "merged_accounts", pack = "auth")]
#[policy(select, |_, _| leptoskit_db::Expr::never())]
pub struct MergedAccount {
	pub id: Id<Self>,
	/// The account that no longer exists.
	#[db(unique, no_foreign_key)]
	pub absorbed_id: Id<Account>,
	/// The account it became part of.
	#[db(on_delete = cascade)]
	pub survivor_id: Id<Account>,
	#[db(created_at)]
	pub merged_at: Timestamp,
}

/// A fixed-window counter for one action from one source, such as code
/// requests for one address. The key is a hash, so the table holds no
/// addresses.
#[table(name = "rate_limits", pack = "auth")]
#[policy(select, |_, _| leptoskit_db::Expr::never())]
pub struct RateLimit {
	pub id: Id<Self>,
	#[db(unique, secret)]
	pub key: Vec<u8>,
	pub window_start: Timestamp,
	#[db(min = 0)]
	pub count: i32,
}

/// A group of people who share the app's things, such as a company: its
/// members each have a role, which says what they may do in it. Only
/// members see it.
#[table(name = "organizations", pack = "auth", public, live)]
#[policy(select, |organization, cx| cx.exists(Membership::query()
	.filter(|member| member.organization_id.eq(organization.id)
		& member.account_id.eq(cx.setting::<crate::SignedIn>()))))]
pub struct Organization {
	pub id: Id<Self>,
	/// What addresses and other apps call it, such as `acme`: lowercase
	/// letters, digits, and dashes, unique.
	#[db(unique, min_len = 2, max_len = 48)]
	pub slug: String,
	/// What people call it, such as "Acme".
	#[db(min_len = 1, max_len = 100)]
	pub name: String,
	/// Its logo, as an `https` address.
	#[db(max_len = 2048)]
	pub image_url: Option<String>,
	/// Who made it, while their account exists.
	#[db(on_delete = set_null, private)]
	pub created_by: Option<Id<Account>>,
	/// Whether its members' sessions work in it only after signing in
	/// through its single sign-on, while that's on. Owners may come in
	/// another way with a second step, so an identity provider that breaks
	/// can't lock everyone out.
	#[db(default = false)]
	pub require_sso: bool,
	/// Whether its members' sessions work in it only after a second step:
	/// their own, or the identity provider's where its connection trusts
	/// it.
	#[db(default = false)]
	pub require_second_step: bool,
	/// How many hours after signing in its members' sessions stop working
	/// in it, until they sign in again. `None` for as long as a session
	/// lasts.
	#[db(min = 1, max = 720)]
	pub session_hours: Option<i32>,
	#[db(created_at)]
	pub created_at: Timestamp,
	#[db(updated_at)]
	pub updated_at: Timestamp,
}

/// Someone in an organization, with their role there: one row per person
/// and organization. People see their own memberships; who else is in an
/// organization comes from `Auth::members`, since a policy that counted
/// this table's own rows couldn't be row-level security.
#[table(
	name = "memberships",
	pack = "auth",
	public,
	live,
	unique(organization_id, account_id),
	index(account_id)
)]
#[policy(select, |member, cx| member.account_id.eq(cx.setting::<crate::SignedIn>()))]
pub struct Membership {
	pub id: Id<Self>,
	#[db(on_delete = cascade, backlink = members)]
	pub organization_id: Id<Organization>,
	#[db(on_delete = cascade, backlink = memberships)]
	pub account_id: Id<Account>,
	/// Their role, such as `owner`, `admin`, `member`, or one of the app's
	/// own.
	#[db(min_len = 1, max_len = 64)]
	pub role: String,
	#[db(created_at)]
	pub created_at: Timestamp,
	#[db(updated_at)]
	pub updated_at: Timestamp,
}

/// An invitation to join an organization, sent by email. Its link works
/// once, until it expires, for whoever has the invited address on their
/// account; only the link token's hash is kept.
#[table(
	name = "invitations",
	pack = "auth",
	index(organization_id),
	index(email)
)]
#[policy(select, |_, _| leptoskit_db::Expr::never())]
pub struct Invitation {
	pub id: Id<Self>,
	#[db(on_delete = cascade)]
	pub organization_id: Id<Organization>,
	/// The invited address, trimmed and lowercased.
	#[db(private)]
	pub email: leptoskit_db::Email,
	/// The role joining gives.
	#[db(min_len = 1, max_len = 64)]
	pub role: String,
	/// The SHA-256 of the link's token.
	#[db(unique, secret)]
	pub token_hash: Vec<u8>,
	pub expires_at: Timestamp,
	/// Who sent it, while their account exists.
	#[db(on_delete = set_null)]
	pub invited_by: Option<Id<Account>>,
	/// When it was accepted, declined, or revoked: then it's done.
	pub closed_at: Option<Timestamp>,
	/// How it was closed.
	pub outcome: Option<InvitationOutcome>,
	#[db(created_at)]
	pub created_at: Timestamp,
}

/// How an [`Invitation`] ended.
#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InvitationOutcome {
	/// The invited person joined.
	Accepted,
	/// The invited person said no.
	Declined,
	/// Someone who manages the organization's members took it back.
	Revoked,
}

/// An email domain an organization claims, such as `acme.com`. Once proven,
/// people with a confirmed address there may join the organization, or ask
/// to, as its [`DomainEnrollment`] says.
///
/// A code emailed to an address there proves someone at the domain added
/// it; a DNS record proves the organization controls the domain, a higher
/// bar. Several
/// organizations may have the same domain, but only one owns it by DNS at
/// a time, and then only its enrollment applies.
#[table(
	name = "organization_domains",
	pack = "auth",
	unique(organization_id, domain),
	index(domain)
)]
#[policy(select, |_, _| leptoskit_db::Expr::never())]
pub struct OrganizationDomain {
	pub id: Id<Self>,
	#[db(on_delete = cascade)]
	pub organization_id: Id<Organization>,
	/// The domain, lowercase, such as `acme.com`. Only addresses at exactly
	/// it match: `eu.acme.com` is another domain.
	#[db(min_len = 3, max_len = 253)]
	pub domain: String,
	/// How people with an address there join.
	pub enrollment: DomainEnrollment,
	/// When someone proved they receive mail at the domain.
	pub affiliated_at: Option<Timestamp>,
	/// When a DNS record proved the organization controls the domain.
	pub owned_at: Option<Timestamp>,
	/// The value of the DNS `TXT` record that proves it.
	#[db(min_len = 16, max_len = 64, private)]
	pub dns_token: String,
	/// Who added it, while their account exists.
	#[db(on_delete = set_null, private)]
	pub created_by: Option<Id<Account>>,
	#[db(created_at)]
	pub created_at: Timestamp,
	#[db(updated_at)]
	pub updated_at: Timestamp,
}

/// How people with a confirmed address at an organization's proven domain
/// join it. The API and the database spell it in `snake_case`, such as
/// `automatic_invitation`.
#[derive(Enum, Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DomainEnrollment {
	/// Only by invitation: the domain is proven, and nothing more.
	#[default]
	Manual,
	/// They're invited: they join with the default role when they choose.
	AutomaticInvitation,
	/// They're told it's there, and may ask to join; a member manager
	/// accepts or declines.
	AutomaticSuggestion,
}

/// Someone who asked to join an organization because their address is at
/// one of its domains, or whom it turned away. A declined request, or a
/// member's removal, stays, so its domains stop offering it to them; an
/// invitation brings them back.
#[table(
	name = "membership_requests",
	pack = "auth",
	unique(organization_id, account_id),
	index(account_id)
)]
#[policy(select, |_, _| leptoskit_db::Expr::never())]
pub struct MembershipRequest {
	pub id: Id<Self>,
	#[db(on_delete = cascade)]
	pub organization_id: Id<Organization>,
	#[db(on_delete = cascade)]
	pub account_id: Id<Account>,
	/// Their address at the domain, when they asked.
	#[db(private)]
	pub email: Option<leptoskit_db::Email>,
	/// When it was declined, or they were removed: then it's closed.
	pub closed_at: Option<Timestamp>,
	#[db(created_at)]
	pub created_at: Timestamp,
}

/// Which protocol an organization's single sign-on speaks. The API and the
/// database spell it `oidc` or `saml`.
#[derive(Enum, Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SsoProtocol {
	/// OpenID Connect: the provider's issuer, and the app's client there.
	#[default]
	Oidc,
	/// SAML 2.0: the identity provider's entity ID, where it takes sign-in
	/// requests, and the certificates it signs with.
	Saml,
}

/// How a SAML identity provider takes sign-in requests. The API and the
/// database spell it `redirect` or `post`.
#[derive(Enum, Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SamlBinding {
	/// HTTP-Redirect: the browser is sent to the SSO URL with the request
	/// in its query. Every identity provider takes requests this way, as
	/// SAML's conformance rules require.
	#[default]
	Redirect,
	/// HTTP-POST: a page on this site posts the request to the SSO URL, for
	/// an identity provider whose metadata offers no other way.
	Post,
}

/// An organization's single sign-on: its people sign in at their company's
/// identity provider, such as Okta or Entra ID, over OpenID Connect or
/// SAML. Only addresses at the domains the organization proved by DNS sign
/// in through it, and someone typing one is sent there.
#[table(name = "sso_connections", pack = "auth", unique(organization_id))]
#[policy(select, |_, _| leptoskit_db::Expr::never())]
pub struct SsoConnection {
	pub id: Id<Self>,
	#[db(on_delete = cascade)]
	pub organization_id: Id<Organization>,
	/// What people call the provider, such as "Okta".
	#[db(min_len = 1, max_len = 100)]
	pub name: String,
	/// Which protocol it speaks. Connections made before SAML speak
	/// OpenID Connect.
	#[db(default = "oidc")]
	pub protocol: SsoProtocol,
	/// OpenID Connect: the provider's issuer, an `https` URL, whose
	/// discovery document names its endpoints. SAML: the identity
	/// provider's entity ID, which its responses name as their issuer.
	#[db(min_len = 9, max_len = 2048)]
	pub issuer: String,
	/// OpenID Connect: the app's client ID there. SAML connections have
	/// none.
	#[db(min_len = 1, max_len = 512)]
	pub client_id: Option<String>,
	/// The client secret, sealed with the server's keys. `None` for a
	/// public client, which PKCE alone protects.
	#[db(private)]
	pub client_secret: Option<Vec<u8>>,
	/// Whether people sign in through it now.
	pub enabled: bool,
	/// SAML: where the identity provider takes sign-in requests.
	#[db(max_len = 2048)]
	pub sso_url: Option<String>,
	/// SAML: how it takes them there.
	#[db(default = "redirect")]
	pub sso_binding: SamlBinding,
	/// SAML: the certificates whose keys may sign its responses, as PEM:
	/// more than one while it rotates its key.
	#[db(max_len = 32768)]
	pub certificates: Option<String>,
	/// Whether the provider saying it asked for a second factor (its ID
	/// token's `amr`, or a SAML assertion's authentication context)
	/// counts as the app's second step.
	pub trust_idp_mfa: bool,
	/// When someone who sets it up last ran a test sign-in through it,
	/// which signs no one in. Changing where it signs in, or how, forgets
	/// the test.
	pub tested_at: Option<Timestamp>,
	/// Why the last test failed; `None` when the provider said who
	/// signed in.
	#[db(max_len = 1000)]
	pub test_error: Option<String>,
	/// The address the provider vouched for in the last test.
	#[db(private)]
	pub test_email: Option<leptoskit_db::Email>,
	/// The provider's ID for whoever signed in to the last test.
	#[db(max_len = 255, private)]
	pub test_subject: Option<String>,
	/// Whether the provider said it asked for a second factor in the last
	/// test.
	#[db(default = false)]
	pub test_mfa: bool,
	/// The names of the claims, or SAML attributes, the provider sent in
	/// the last test, one a line: what it may be mapping wrong.
	#[db(max_len = 4000)]
	pub test_claims: Option<String>,
	/// Who set it up, while their account exists.
	#[db(on_delete = set_null, private)]
	pub created_by: Option<Id<Account>>,
	#[db(created_at)]
	pub created_at: Timestamp,
	#[db(updated_at)]
	pub updated_at: Timestamp,
}

/// An organization's directory sync: its identity provider, such as Okta
/// or Entra ID, adds, changes, and removes its people over SCIM 2.0, with a
/// bearer token only its hash is kept of.
#[table(name = "scim_directories", pack = "auth", unique(organization_id))]
#[policy(select, |_, _| leptoskit_db::Expr::never())]
pub struct ScimDirectory {
	pub id: Id<Self>,
	#[db(on_delete = cascade)]
	pub organization_id: Id<Organization>,
	/// The SHA-256 of the bearer token.
	#[db(unique, secret)]
	pub token_hash: Vec<u8>,
	/// The token's last characters, to tell it apart.
	#[db(min_len = 1, max_len = 8)]
	pub token_hint: String,
	/// When the token was made: a new one replaces the old at once.
	pub token_created_at: Timestamp,
	/// When the identity provider last called, to the minute.
	pub last_used_at: Option<Timestamp>,
	/// Who set it up, while their account exists.
	#[db(on_delete = set_null, private)]
	pub created_by: Option<Id<Account>>,
	#[db(created_at)]
	pub created_at: Timestamp,
	#[db(updated_at)]
	pub updated_at: Timestamp,
}

/// A link an organization's owner sends its IT admin, who sets up its
/// domains, single sign-on, or directory sync with it without joining the
/// organization, as other auth services' setup links do. The first person
/// to open it signed in claims it, and only they may use it after; one
/// sent to an address needs that address confirmed on their account. It
/// works until it expires, its owner ends it, or the IT admin says they're
/// done, and an organization has one at a time. Only its token's hash is
/// kept.
#[table(
	name = "setup_links",
	pack = "auth",
	unique(organization_id),
	index(account_id)
)]
#[policy(select, |_, _| leptoskit_db::Expr::never())]
pub struct SetupLink {
	pub id: Id<Self>,
	#[db(on_delete = cascade)]
	pub organization_id: Id<Organization>,
	/// The SHA-256 of the link's token.
	#[db(unique, secret)]
	pub token_hash: Vec<u8>,
	/// The token's last characters, to tell it apart.
	#[db(min_len = 1, max_len = 8)]
	pub token_hint: String,
	/// The address it was sent to: only an account with it confirmed may
	/// claim it.
	#[db(private)]
	pub email: Option<leptoskit_db::Email>,
	/// Whether it sets up the organization's domains.
	pub domains: bool,
	/// Whether it sets up its single sign-on.
	pub sso: bool,
	/// Whether it sets up its directory sync.
	pub directory: bool,
	/// Who claimed it.
	#[db(on_delete = cascade)]
	pub account_id: Option<Id<Account>>,
	/// When they claimed it.
	pub claimed_at: Option<Timestamp>,
	/// When it stops working.
	pub expires_at: Timestamp,
	/// Who made it, while their account exists.
	#[db(on_delete = set_null, private)]
	pub created_by: Option<Id<Account>>,
	#[db(created_at)]
	pub created_at: Timestamp,
	#[db(updated_at)]
	pub updated_at: Timestamp,
}

/// Someone an organization's directory provisioned: the SCIM user its
/// identity provider keeps, and the account it stands for while they're
/// active. The row's ID is the user's SCIM `id`.
#[table(
	name = "scim_users",
	pack = "auth",
	unique(directory_id, user_name_key),
	index(directory_id, external_id),
	index(account_id)
)]
#[policy(select, |_, _| leptoskit_db::Expr::never())]
pub struct ScimUser {
	pub id: Id<Self>,
	#[db(on_delete = cascade)]
	pub directory_id: Id<ScimDirectory>,
	/// Its `userName`, as the identity provider spells it.
	#[db(min_len = 1, max_len = 256, private)]
	pub user_name: String,
	/// Its `userName` lowercased: unique in the directory, as SCIM compares
	/// it without case.
	#[db(min_len = 1, max_len = 256, private)]
	pub user_name_key: String,
	/// Its `externalId`, the identity provider's own ID for it.
	#[db(max_len = 512, private)]
	pub external_id: Option<String>,
	/// Whether the identity provider has it active: an inactive user has
	/// no access through the organization.
	pub active: bool,
	/// The address it was provisioned with, at one of the organization's
	/// domains.
	#[db(private)]
	pub email: Option<leptoskit_db::Email>,
	/// The account it stands for, once provisioned.
	#[db(on_delete = set_null, private)]
	pub account_id: Option<Id<Account>>,
	/// The SCIM resource as the identity provider last sent it, as JSON,
	/// without its `id`, `meta`, or any password.
	#[db(max_len = 65536, private)]
	pub resource: String,
	#[db(created_at)]
	pub created_at: Timestamp,
	#[db(updated_at)]
	pub updated_at: Timestamp,
}

/// A synthetic test account created for UAT, staging, preview, or bounded
/// production canary verification.
///
/// Every platform test operation checks membership in this table inside the
/// database transaction so a test agent can never read, sign into, modify, or
/// delete a real user's account.
#[table(
	name = "test_accounts",
	pack = "auth",
	index(run_id),
	index(expires_at)
)]
#[policy(select, |_, _| leptoskit_db::Expr::never())]
pub struct TestAccount {
	pub id: Id<Self>,
	/// The synthetic account this row marks. Deleting the account deletes this row.
	#[db(unique, on_delete = cascade)]
	pub account_id: Id<Account>,
	/// Groups accounts created in one test run for atomic cleanup.
	#[db(min_len = 1, max_len = 100)]
	pub run_id: String,
	/// Optional scenario or persona label (such as `"checkout-buyer"`).
	#[db(max_len = 100)]
	pub tag: Option<String>,
	/// Who created this synthetic account (for example
	/// `"LeptosKit Cloud: API token uat of ana@acme.com"`).
	#[db(min_len = 1, max_len = 200, private)]
	pub created_by: String,
	/// Why this synthetic account was created (mandatory in production).
	#[db(max_len = 200, private)]
	pub reason: Option<String>,
	/// When this synthetic account and all of its sessions stop working.
	pub expires_at: Timestamp,
	#[db(created_at)]
	pub created_at: Timestamp,
}

leptoskit_db::schema_pack!(
	name = "auth",
	tables = [
		Account,
		EmailAddress,
		Session,
		Challenge,
		Event,
		TotpSecret,
		Password,
		RecoveryCode,
		Passkey,
		Identity,
		ProviderToken,
		Wallet,
		MergedAccount,
		RateLimit,
		Organization,
		Membership,
		Invitation,
		OrganizationDomain,
		MembershipRequest,
		SsoConnection,
		ScimDirectory,
		ScimUser,
		SetupLink,
		TestAccount,
	],
);
