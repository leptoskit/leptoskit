//! <!-- {=authSummary|trim|linePrefix:"//! ":true} -->
//!
//! It owns the server-side session and the shared client, and uses the passkey and web-auth
//! plugins for native sign-in. `leptoskit_idp` turns the same accounts into an OIDC
//! provider.
//!
//! <!-- {/authSummary} -->
//!
//! - **The `auth` schema pack:** accounts, verified emails, sessions,
//!   short-lived challenges, rate limits, and an audit trail, as tables in the
//!   app's own database. Add them to the crate that declares your tables with
//!   `leptoskit::db::packs!(leptoskit_auth)`.
//! - **Sessions:** opaque 256-bit tokens, of which the database keeps only a
//!   hash, with idle and absolute lifetimes and immediate revocation.
//! - **Email codes:** one flow that signs in to an address's account, or
//!   creates it, and never says which addresses have accounts.
//! - **Second factors:** an authenticator app (TOTP) with recovery codes, asked
//!   for after the email code once an account turns it on, and step-up, which
//!   sensitive actions ask for again. Passkeys count as both factors at once,
//!   and can be required for everyone or for certain roles.
//! - **Passwords** (the `password` feature), off unless the app turns them on:
//!   Argon2id, NIST SP 800-63B rules, and resets through emailed codes.
//! - **Passkeys** (the `passkey` feature): WebAuthn on the web, through
//!   `webauthn-rs`, with ceremony state sealed on the server.
//! - **Third-party sign-in** (the `oauth` feature): Google, Apple, Microsoft,
//!   GitHub, Facebook, X, Discord, LinkedIn, GitLab, Slack, and any OpenID
//!   Connect provider, identified by the provider's subject, never an email
//!   address; with linking, unlinking, and merging accounts.
//! - **Solana wallets** (the `solana` feature): linked to an account with a
//!   signed Sign-In With Solana message, re-proved when an action needs a fresh
//!   signature, and used to sign in only when their owner turns that on.
//! - **Merging accounts** in either mode: moving only the sign-in methods, or
//!   bringing the other account's data along, as each table's
//!   `on_account_merge` says.
//! - **[`SignedIn`]:** the signed-in person, as access policies read them:
//!   `cx.signed_in(|me| post.author_id.eq(me.user_id()))`, and their linked
//!   wallets, as `cx.wallets()`.
//!
//! The tables, [`SignedIn`], and the public row types work everywhere. The
//! service itself, `Auth`, needs the `server` feature and a database:
//! `postgres` or `sqlite`.

// The shared test helpers name this crate as an outside test would.
#[cfg(all(
	test,
	feature = "passkey",
	feature = "client",
	feature = "axum",
	feature = "sqlite"
))]
extern crate self as leptoskit_auth;

mod api;
#[cfg(feature = "client")]
pub mod client;
mod passkey_providers;
mod signed_in;
mod siws;
mod tables;
#[cfg(feature = "server")]
#[doc(hidden)]
pub use tables::__LEPTOSKIT_PACK;

#[cfg(all(feature = "leptos", any(feature = "postgres", feature = "sqlite")))]
mod guards;
#[cfg(all(feature = "axum", any(feature = "postgres", feature = "sqlite")))]
mod http;
#[cfg(all(
	feature = "axum",
	feature = "rpc",
	any(feature = "postgres", feature = "sqlite")
))]
mod live_identity;

#[cfg(any(feature = "postgres", feature = "sqlite"))]
mod addresses;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
mod auth;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
mod config;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
mod dns;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
mod email;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
mod emails;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
mod error;

#[cfg(any(feature = "postgres", feature = "sqlite"))]
mod events;
#[cfg(all(feature = "turnstile", any(feature = "postgres", feature = "sqlite")))]
mod human;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
mod limits;
#[cfg(all(feature = "axum", any(feature = "postgres", feature = "sqlite")))]
mod locate;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
mod mail;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
mod mailers;

#[cfg(any(feature = "postgres", feature = "sqlite"))]
mod merge;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
mod mfa;
#[cfg(all(
	feature = "oauth",
	feature = "organizations",
	any(feature = "postgres", feature = "sqlite")
))]
mod net;
#[cfg(all(feature = "oauth", any(feature = "postgres", feature = "sqlite")))]
#[cfg_attr(
	not(feature = "axum"),
	allow(dead_code, reason = "the provider routes finish the flows")
)]
mod oauth;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
mod operators;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
mod organizations;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
#[cfg_attr(
	not(all(feature = "axum", feature = "passkey")),
	allow(dead_code, reason = "the ceremonies and their routes use it")
)]
mod passkeys;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
mod passwords;
#[cfg(all(feature = "platform", any(feature = "postgres", feature = "sqlite")))]
mod platform;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
#[cfg_attr(
	not(all(feature = "axum", feature = "oauth")),
	allow(dead_code, reason = "the provider routes finish the flows")
)]
mod provider_tokens;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
#[cfg_attr(
	not(all(feature = "axum", feature = "oauth")),
	allow(dead_code, reason = "the provider routes finish the flows")
)]
mod providers;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
mod rotate;
#[cfg(all(feature = "saml", any(feature = "postgres", feature = "sqlite")))]
#[cfg_attr(
	not(feature = "axum"),
	allow(dead_code, reason = "the provider routes finish the flows")
)]
mod saml;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
mod secrets;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
mod sessions;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
mod test_accounts;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
mod totp;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
mod user_agent;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
mod wallets;
#[cfg(all(feature = "saml", any(feature = "postgres", feature = "sqlite")))]
#[cfg_attr(
	not(feature = "axum"),
	allow(dead_code, reason = "the provider routes finish the flows")
)]
mod xmldsig;

#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use addresses::AddressRules;
pub use api::*;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use auth::Auth;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use auth::AuthBuilder;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use auth::CodeRules;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use auth::HumanAttempt;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use auth::HumanCheck;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use auth::MfaPolicy;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use auth::NativeApps;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use auth::OnDeleteAccount;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use auth::OnDisableAccount;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use auth::OnSignUp;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use auth::Profile;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use auth::RequestInfo;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use auth::Roles;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use auth::SessionLifetimes;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use auth::SignInAttempt;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use auth::SignInGate;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use auth::context;
#[cfg(all(
	feature = "organizations",
	any(feature = "postgres", feature = "sqlite")
))]
pub use dns::DnsOverHttps;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use dns::DomainRecords;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use email::ensure_verified_email_account;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use error::AuthError;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use error::PasswordProblem;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use error::Result;
#[cfg(all(feature = "leptos", any(feature = "postgres", feature = "sqlite")))]
pub use guards::*;
#[cfg(all(feature = "axum", any(feature = "postgres", feature = "sqlite")))]
pub use http::CurrentSession;
#[cfg(all(feature = "axum", any(feature = "postgres", feature = "sqlite")))]
pub use http::Delegation;
#[cfg(all(feature = "axum", any(feature = "postgres", feature = "sqlite")))]
pub use http::Role;
#[cfg(all(feature = "axum", any(feature = "postgres", feature = "sqlite")))]
pub use http::SessionLayer;
#[cfg(all(feature = "axum", any(feature = "postgres", feature = "sqlite")))]
pub use http::SessionService;
#[cfg(all(feature = "axum", any(feature = "postgres", feature = "sqlite")))]
pub use http::WithRole;
#[cfg(all(feature = "turnstile", any(feature = "postgres", feature = "sqlite")))]
pub use human::Turnstile;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use limits::DbRateLimiter;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use limits::Limit;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use limits::LimitFuture;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use limits::Limits;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use limits::RateLimiter;
#[cfg(all(feature = "axum", any(feature = "postgres", feature = "sqlite")))]
pub use locate::EdgeHeaders;
#[cfg(all(feature = "axum", any(feature = "postgres", feature = "sqlite")))]
pub use locate::Locate;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use mail::BrandedEmailRenderer;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use mail::DefaultEmailRenderer;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use mail::DomainCodeEmail;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use mail::EmailRenderer;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use mail::InvitationEmail;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use mail::Mail;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use mail::MailError;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use mail::MailFuture;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use mail::Mailbox;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use mail::Mailer;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use mail::NewDeviceCodeEmail;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use mail::RenderedMail;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use mail::SecurityNoticeEmail;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use mail::SetupLinkEmail;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use mail::SignInCodeEmail;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use mail::split_advice;
#[cfg(all(feature = "smtp", any(feature = "postgres", feature = "sqlite")))]
pub use mailers::SmtpMailer;
#[cfg(all(feature = "webhook", any(feature = "postgres", feature = "sqlite")))]
pub use mailers::WebhookMailer;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use merge::OnMerge;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use mfa::STEP_UP_WINDOW;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use mfa::SecondFactorChallenge;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use mfa::SignInStep;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use mfa::TotpConfirmed;
#[cfg(all(feature = "oauth", any(feature = "postgres", feature = "sqlite")))]
pub use oauth::EmailTrust;
#[cfg(all(feature = "oauth", any(feature = "postgres", feature = "sqlite")))]
pub use oauth::FACEBOOK_GRAPH_VERSION;
#[cfg(all(feature = "oauth", any(feature = "postgres", feature = "sqlite")))]
pub use oauth::GITLAB_COM;
#[cfg(all(feature = "oauth", any(feature = "postgres", feature = "sqlite")))]
pub use oauth::Provider;
#[cfg(all(feature = "oauth", any(feature = "postgres", feature = "sqlite")))]
pub use oauth::ProviderFuture;
#[cfg(all(feature = "oauth", any(feature = "postgres", feature = "sqlite")))]
pub use oauth::ProviderHttp;
#[cfg(all(feature = "oauth", any(feature = "postgres", feature = "sqlite")))]
pub use oauth::ProviderOptions;
#[cfg(all(feature = "oauth", any(feature = "postgres", feature = "sqlite")))]
pub use oauth::ProviderRequest;
#[cfg(all(feature = "oauth", any(feature = "postgres", feature = "sqlite")))]
pub use oauth::ProviderResponse;
#[cfg(all(feature = "oauth", any(feature = "postgres", feature = "sqlite")))]
pub use oauth::ProviderStart;
#[cfg(all(feature = "oauth", any(feature = "postgres", feature = "sqlite")))]
pub use oauth::VERIFIED as PROVIDERS_VERIFIED;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use operators::IMPERSONATION_LIFETIME;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use operators::OPERATOR_WINDOW;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use operators::Operator;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use organizations::CLOUDFLARE_DNS;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use organizations::InvitationRow;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use organizations::Joining;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use organizations::Leaving;
#[cfg(all(feature = "scim", any(feature = "postgres", feature = "sqlite")))]
pub use organizations::MAX_SCIM_BODY;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use organizations::OnOrganization;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use organizations::OrganizationChange;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use organizations::OrganizationOptions;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use organizations::OrganizationRows;
#[cfg(all(feature = "scim", any(feature = "postgres", feature = "sqlite")))]
pub use organizations::SCIM_CONTENT_TYPE;
#[cfg(all(feature = "scim", any(feature = "postgres", feature = "sqlite")))]
pub use organizations::ScimRequest;
#[cfg(all(feature = "scim", any(feature = "postgres", feature = "sqlite")))]
pub use organizations::ScimResponse;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use organizations::organization_rows;
pub use passkey_providers::passkey_provider;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use passkeys::PasskeyAdded;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use passkeys::PasskeyChallenge;
#[cfg(all(feature = "password", any(feature = "postgres", feature = "sqlite")))]
pub use passwords::BreachFuture;
#[cfg(all(feature = "password", any(feature = "postgres", feature = "sqlite")))]
pub use passwords::BreachedPasswords;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use passwords::PasswordOptions;
#[cfg(all(feature = "platform", any(feature = "postgres", feature = "sqlite")))]
pub use platform::PLATFORM_AUDIENCE_ENV;
#[cfg(all(feature = "platform", any(feature = "postgres", feature = "sqlite")))]
pub use platform::PLATFORM_ISSUER_ENV;
#[cfg(all(feature = "platform", any(feature = "postgres", feature = "sqlite")))]
pub use platform::PLATFORM_NAME_ENV;
#[cfg(all(feature = "platform", any(feature = "postgres", feature = "sqlite")))]
pub use platform::Platform;
#[cfg(all(feature = "platform", any(feature = "postgres", feature = "sqlite")))]
pub use platform::PlatformActor;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use provider_tokens::ProviderAccess;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use providers::CallbackParams;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use providers::ProviderResult;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use rotate::Rotated;
#[cfg(all(
	fuzzing,
	feature = "saml",
	any(feature = "postgres", feature = "sqlite")
))]
#[doc(hidden)]
pub use saml::fuzzing as saml_fuzzing;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use secrets::Keys;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use secrets::SessionToken;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use sessions::SignIn;
#[cfg(feature = "server")]
pub use signed_in::AuthContext;
pub use signed_in::SignedIn;
pub use signed_in::Wallets;
pub use siws::MAX_MESSAGE_LENGTH;
pub use siws::SiwsError;
pub use siws::SiwsInput;
pub use siws::SiwsMessage;
pub use tables::*;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use test_accounts::ENVIRONMENT_KIND_ENV;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use test_accounts::ENVIRONMENT_NAME_ENV;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use test_accounts::NON_PROD_MAX_ACTIVE_USERS_CAP;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use test_accounts::NON_PROD_MAX_TTL_MINUTES_CAP;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use test_accounts::PRODUCTION_MAX_ACTIVE_USERS_CAP;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use test_accounts::PRODUCTION_MAX_TTL_MINUTES_CAP;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use test_accounts::ProductionTestOptions;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use test_accounts::TEST_SESSION_LIFETIME;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use test_accounts::TestAccountOptions;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use test_accounts::TestRoles;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use wallets::SolanaOptions;
#[cfg(any(feature = "postgres", feature = "sqlite"))]
pub use wallets::WalletSignInChallenge;
