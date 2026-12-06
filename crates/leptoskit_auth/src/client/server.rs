//! The client while the server renders a page: it reads the session the
//! layer resolved for the request leptos is serving, with no HTTP hop.
//! Signing in and out happen in the browser, so only the reads work here.

#![cfg_attr(
	target_arch = "wasm32",
	allow(dead_code, reason = "server rendering never runs in Wasm")
)]

use leptoskit_db::Id;

use super::Api;
use super::EmailCode;
use super::HttpResponse;
use super::LinkWalletInput;
use super::MergeInput;
use super::Method;
use super::PasskeyAdded;
use super::PasskeyMode;
use super::Pending;
use super::ProveWalletInput;
use super::SignInStep;
use super::TotpConfirmation;
use super::WalletApp;
use super::protocol::error;
use crate::Activity;
use crate::ConfirmEmail;
use crate::Device;
use crate::EmailAddress;
use crate::EmailConfirmed;
use crate::EmailInfo;
use crate::Event;
use crate::Identity;
use crate::IdentityInfo;
use crate::MergeOffer;
use crate::MfaStatus;
use crate::Passkey;
use crate::PasskeyInfo;
use crate::ProviderInfo;
use crate::ProviderOutcome;
use crate::PublicSession;
use crate::RecoveryCodes;
use crate::RenamePasskey;
use crate::Session;
use crate::StartProvider;
use crate::TotpSetup;
use crate::UpdateWallet;
use crate::Wallet;
use crate::WalletInfo;
use crate::WalletLinked;
use crate::WalletSettings;

/// The request's own session, in process.
pub(crate) struct Server;

fn in_the_browser<T: Send + 'static>() -> Pending<'static, T> {
	Box::pin(std::future::ready(Err(error(
		"server",
		"signing in and out runs in the browser or the app, not while the server renders",
	))))
}

impl Api for Server {
	fn session(&self) -> Pending<'_, Option<PublicSession>> {
		Box::pin(reads::session())
	}

	fn send_code(&self, _email: String) -> Pending<'_, ()> {
		in_the_browser()
	}

	fn verify_code(&self, _input: EmailCode) -> Pending<'_, SignInStep> {
		in_the_browser()
	}

	fn complete_sign_in(&self, _code: String) -> Pending<'_, PublicSession> {
		in_the_browser()
	}

	fn mfa(&self) -> Pending<'_, MfaStatus> {
		Box::pin(reads::mfa())
	}

	fn password_settings(&self) -> Pending<'_, crate::PasswordSettings> {
		Box::pin(reads::password_settings())
	}

	fn sign_in_with_password(&self, _input: super::EmailPassword) -> Pending<'_, SignInStep> {
		in_the_browser()
	}

	fn set_password(&self, _password: String) -> Pending<'_, ()> {
		in_the_browser()
	}

	fn remove_password(&self) -> Pending<'_, ()> {
		in_the_browser()
	}

	fn reset_password(&self, _input: super::PasswordReset) -> Pending<'_, SignInStep> {
		in_the_browser()
	}

	fn step_up(&self, _code: String) -> Pending<'_, PublicSession> {
		in_the_browser()
	}

	fn begin_totp(&self) -> Pending<'_, TotpSetup> {
		in_the_browser()
	}

	fn confirm_totp(&self, _code: String) -> Pending<'_, TotpConfirmation> {
		in_the_browser()
	}

	fn disable_totp(&self) -> Pending<'_, ()> {
		in_the_browser()
	}

	fn regenerate_recovery_codes(&self) -> Pending<'_, RecoveryCodes> {
		in_the_browser()
	}

	fn set_default_factor(&self, _factor: crate::Factor) -> Pending<'_, MfaStatus> {
		in_the_browser()
	}

	fn sign_out(&self) -> Pending<'_, ()> {
		in_the_browser()
	}

	fn devices(&self) -> Pending<'_, Vec<Device>> {
		Box::pin(reads::devices())
	}

	fn revoke(&self, _id: Id<Session>) -> Pending<'_, bool> {
		in_the_browser()
	}

	fn revoke_others(&self) -> Pending<'_, ()> {
		in_the_browser()
	}

	fn sign_out_everywhere(&self) -> Pending<'_, ()> {
		in_the_browser()
	}

	fn passkey_sign_in(&self, _mode: PasskeyMode) -> Pending<'_, PublicSession> {
		in_the_browser()
	}

	fn cancel_passkey(&self) {}

	fn add_passkey(&self, _name: Option<String>) -> Pending<'_, PasskeyAdded> {
		in_the_browser()
	}

	fn complete_sign_in_with_passkey(&self) -> Pending<'_, PublicSession> {
		in_the_browser()
	}

	fn step_up_with_passkey(&self) -> Pending<'_, PublicSession> {
		in_the_browser()
	}

	fn passkeys(&self) -> Pending<'_, Vec<PasskeyInfo>> {
		Box::pin(reads::passkeys())
	}

	fn emails(&self) -> Pending<'_, Vec<EmailInfo>> {
		Box::pin(reads::emails())
	}

	fn add_email(&self, _email: String) -> Pending<'_, ()> {
		in_the_browser()
	}

	fn confirm_email(&self, _input: ConfirmEmail) -> Pending<'_, EmailConfirmed> {
		in_the_browser()
	}

	fn make_email_primary(&self, _id: Id<EmailAddress>) -> Pending<'_, ()> {
		in_the_browser()
	}

	fn remove_email(&self, _id: Id<EmailAddress>) -> Pending<'_, ()> {
		in_the_browser()
	}

	fn activity(&self, before: Option<Id<Event>>) -> Pending<'_, Vec<Activity>> {
		Box::pin(reads::activity(before))
	}

	fn delete_account(&self) -> Pending<'_, ()> {
		in_the_browser()
	}

	fn rename_passkey(&self, _input: RenamePasskey) -> Pending<'_, ()> {
		in_the_browser()
	}

	fn remove_passkey(&self, _id: Id<Passkey>) -> Pending<'_, ()> {
		in_the_browser()
	}

	fn providers(&self) -> Pending<'_, Vec<ProviderInfo>> {
		Box::pin(reads::providers())
	}

	fn start_provider(&self, _input: StartProvider, _link: bool) -> Pending<'_, ()> {
		in_the_browser()
	}

	fn continue_provider_sign_up(&self) -> Pending<'_, PublicSession> {
		in_the_browser()
	}

	fn provider_outcome(&self) -> Option<ProviderOutcome> {
		None
	}

	fn go_to(&self, _url: &str) -> Result<(), crate::ErrorResponse> {
		Err(error(
			"unsupported",
			"there's no browser to send while the server renders",
		))
	}

	fn identities(&self) -> Pending<'_, Vec<IdentityInfo>> {
		Box::pin(reads::identities())
	}

	fn unlink_identity(&self, _id: Id<Identity>) -> Pending<'_, ()> {
		in_the_browser()
	}

	fn merge_offer(&self) -> Pending<'_, Option<MergeOffer>> {
		Box::pin(reads::merge_offer())
	}

	fn merge_accounts(&self, _input: MergeInput) -> Pending<'_, ()> {
		in_the_browser()
	}

	fn cancel_merge(&self) -> Pending<'_, ()> {
		in_the_browser()
	}

	fn wallet_settings(&self) -> Pending<'_, WalletSettings> {
		Box::pin(reads::wallet_settings())
	}

	fn wallet_apps(&self) -> Pending<'_, Vec<WalletApp>> {
		in_the_browser()
	}

	fn wallets(&self) -> Pending<'_, Vec<WalletInfo>> {
		Box::pin(reads::wallets())
	}

	fn link_wallet(&self, _input: LinkWalletInput) -> Pending<'_, WalletLinked> {
		in_the_browser()
	}

	fn prove_wallet(&self, _input: ProveWalletInput) -> Pending<'_, WalletInfo> {
		in_the_browser()
	}

	fn update_wallet(&self, _input: UpdateWallet) -> Pending<'_, WalletInfo> {
		in_the_browser()
	}

	fn unlink_wallet(&self, _id: Id<Wallet>) -> Pending<'_, ()> {
		in_the_browser()
	}

	fn wallet_sign_in(&self, _wallet: String) -> Pending<'_, SignInStep> {
		in_the_browser()
	}

	fn send(
		&self,
		_method: Method,
		_path: String,
		_body: Option<String>,
	) -> Pending<'_, HttpResponse> {
		Box::pin(std::future::ready(Err(error(
			"server",
			"requests to the server run in the browser or the app, not while the server renders",
		))))
	}

	#[cfg(all(
		feature = "organizations",
		any(feature = "postgres", feature = "sqlite")
	))]
	fn organizations(&self) -> Pending<'_, Vec<crate::OrganizationInfo>> {
		Box::pin(organization_reads::organizations())
	}

	#[cfg(all(
		feature = "organizations",
		any(feature = "postgres", feature = "sqlite")
	))]
	fn active_organization(&self) -> Pending<'_, Option<crate::ActiveOrganization>> {
		Box::pin(organization_reads::active_organization())
	}

	#[cfg(all(
		feature = "organizations",
		any(feature = "postgres", feature = "sqlite")
	))]
	fn members(
		&self,
		organization: Id<crate::Organization>,
	) -> Pending<'_, Vec<crate::MemberInfo>> {
		Box::pin(organization_reads::members(organization))
	}

	#[cfg(all(
		feature = "organizations",
		any(feature = "postgres", feature = "sqlite")
	))]
	fn organization_invitations(
		&self,
		organization: Id<crate::Organization>,
	) -> Pending<'_, Vec<crate::InvitationInfo>> {
		Box::pin(organization_reads::organization_invitations(organization))
	}

	#[cfg(all(
		feature = "organizations",
		any(feature = "postgres", feature = "sqlite")
	))]
	fn my_invitations(&self) -> Pending<'_, Vec<crate::PendingInvitation>> {
		Box::pin(organization_reads::my_invitations())
	}

	#[cfg(all(
		feature = "organizations",
		any(feature = "postgres", feature = "sqlite")
	))]
	fn organization_roles(&self) -> Pending<'_, Vec<crate::RoleInfo>> {
		Box::pin(std::future::ready(organization_reads::organization_roles()))
	}

	#[cfg(all(
		feature = "organizations",
		any(feature = "postgres", feature = "sqlite")
	))]
	fn invitation(&self, token: String) -> Pending<'_, crate::PendingInvitation> {
		Box::pin(organization_reads::invitation(token))
	}

	#[cfg(all(
		feature = "organizations",
		any(feature = "postgres", feature = "sqlite")
	))]
	fn organization_domains(
		&self,
		organization: Id<crate::Organization>,
	) -> Pending<'_, Vec<crate::DomainInfo>> {
		Box::pin(organization_reads::organization_domains(organization))
	}

	#[cfg(all(
		feature = "organizations",
		any(feature = "postgres", feature = "sqlite")
	))]
	fn membership_requests(
		&self,
		organization: Id<crate::Organization>,
	) -> Pending<'_, Vec<crate::MembershipRequestInfo>> {
		Box::pin(organization_reads::membership_requests(organization))
	}

	#[cfg(all(
		feature = "organizations",
		feature = "oauth",
		any(feature = "postgres", feature = "sqlite")
	))]
	fn organization_sso(
		&self,
		organization: Id<crate::Organization>,
	) -> Pending<'_, crate::OrganizationSso> {
		Box::pin(organization_reads::organization_sso(organization))
	}

	#[cfg(all(
		feature = "organizations",
		any(feature = "postgres", feature = "sqlite")
	))]
	fn organization_policy(
		&self,
		organization: Id<crate::Organization>,
	) -> Pending<'_, crate::OrganizationPolicy> {
		Box::pin(organization_reads::organization_policy(organization))
	}

	#[cfg(all(
		feature = "organizations",
		any(feature = "postgres", feature = "sqlite")
	))]
	fn organization_directory(
		&self,
		organization: Id<crate::Organization>,
	) -> Pending<'_, crate::OrganizationDirectory> {
		#[cfg(feature = "scim")]
		return Box::pin(organization_reads::organization_directory(organization));

		// Without `scim` the route isn't there, and the browser hears `404`.
		#[cfg(not(feature = "scim"))]
		{
			let _ = organization;
			Box::pin(std::future::ready(Err(error(
				"not_found",
				"the server doesn't sync directories",
			))))
		}
	}

	#[cfg(all(
		feature = "organizations",
		any(feature = "postgres", feature = "sqlite")
	))]
	fn organization_suggestions(&self) -> Pending<'_, Vec<crate::OrganizationSuggestion>> {
		Box::pin(organization_reads::organization_suggestions())
	}

	#[cfg(all(
		feature = "organizations",
		any(feature = "postgres", feature = "sqlite")
	))]
	fn setup_link(
		&self,
		organization: Id<crate::Organization>,
	) -> Pending<'_, Option<crate::SetupLinkInfo>> {
		Box::pin(organization_reads::setup_link(organization))
	}

	#[cfg(all(
		feature = "organizations",
		any(feature = "postgres", feature = "sqlite")
	))]
	fn setup_invitation(&self, token: String) -> Pending<'_, crate::SetupInvitation> {
		Box::pin(organization_reads::setup_invitation(token))
	}

	/// The RPC identifies the request being rendered itself.
	#[cfg(feature = "rpc")]
	fn authorization(&self) -> Pending<'_, Option<String>> {
		Box::pin(std::future::ready(Ok(None)))
	}

	#[cfg(feature = "rpc")]
	fn refused(&self, _sent: Option<String>) -> Pending<'_, bool> {
		Box::pin(std::future::ready(Ok(false)))
	}
}

/// The organization reads, in the request being rendered.
#[cfg(all(
	feature = "organizations",
	any(feature = "postgres", feature = "sqlite")
))]
mod organization_reads {
	use leptoskit_db::Id;

	use crate::ActiveOrganization;
	use crate::Auth;
	use crate::DomainInfo;
	use crate::ErrorResponse;
	use crate::InvitationInfo;
	use crate::MemberInfo;
	use crate::MembershipRequestInfo;
	use crate::Organization;
	use crate::OrganizationInfo;
	use crate::OrganizationSuggestion;
	use crate::PendingInvitation;
	use crate::RoleInfo;

	pub(super) async fn organizations() -> Result<Vec<OrganizationInfo>, ErrorResponse> {
		let me = crate::require_signed_in()?;
		let auth: Auth = crate::guards::extension()?;
		Ok(auth.my_organizations(&me).await?)
	}

	pub(super) async fn active_organization() -> Result<Option<ActiveOrganization>, ErrorResponse> {
		let Some(me) = crate::current_session()?.signed_in else {
			return Ok(None);
		};
		let auth: Auth = crate::guards::extension()?;
		Ok(auth.active_organization(&me).await?)
	}

	pub(super) async fn members(
		organization: Id<Organization>,
	) -> Result<Vec<MemberInfo>, ErrorResponse> {
		let me = crate::require_signed_in()?;
		let auth: Auth = crate::guards::extension()?;
		Ok(auth.members(&me, organization).await?)
	}

	pub(super) async fn organization_invitations(
		organization: Id<Organization>,
	) -> Result<Vec<InvitationInfo>, ErrorResponse> {
		let me = crate::require_signed_in()?;
		let auth: Auth = crate::guards::extension()?;
		Ok(auth.invitations(&me, organization).await?)
	}

	pub(super) async fn my_invitations() -> Result<Vec<PendingInvitation>, ErrorResponse> {
		let me = crate::require_signed_in()?;
		let auth: Auth = crate::guards::extension()?;
		Ok(auth.my_invitations(&me).await?)
	}

	pub(super) fn organization_roles() -> Result<Vec<RoleInfo>, ErrorResponse> {
		crate::require_signed_in()?;
		let auth: Auth = crate::guards::extension()?;
		Ok(auth.organization_roles()?)
	}

	pub(super) async fn invitation(token: String) -> Result<PendingInvitation, ErrorResponse> {
		let auth: Auth = crate::guards::extension()?;
		Ok(auth.invitation_for_link(&token).await?)
	}

	pub(super) async fn organization_domains(
		organization: Id<Organization>,
	) -> Result<Vec<DomainInfo>, ErrorResponse> {
		let me = crate::require_signed_in()?;
		let auth: Auth = crate::guards::extension()?;
		Ok(auth.organization_domains(&me, organization).await?)
	}

	pub(super) async fn membership_requests(
		organization: Id<Organization>,
	) -> Result<Vec<MembershipRequestInfo>, ErrorResponse> {
		let me = crate::require_signed_in()?;
		let auth: Auth = crate::guards::extension()?;
		Ok(auth.membership_requests(&me, organization).await?)
	}

	#[cfg(feature = "oauth")]
	pub(super) async fn organization_sso(
		organization: Id<Organization>,
	) -> Result<crate::OrganizationSso, ErrorResponse> {
		let me = crate::require_signed_in()?;
		let auth: Auth = crate::guards::extension()?;
		Ok(auth.organization_sso(&me, organization).await?)
	}

	pub(super) async fn organization_policy(
		organization: Id<Organization>,
	) -> Result<crate::OrganizationPolicy, ErrorResponse> {
		let me = crate::require_signed_in()?;
		let auth: Auth = crate::guards::extension()?;
		Ok(auth.organization_policy(&me, organization).await?)
	}

	#[cfg(feature = "scim")]
	pub(super) async fn organization_directory(
		organization: Id<Organization>,
	) -> Result<crate::OrganizationDirectory, ErrorResponse> {
		let me = crate::require_signed_in()?;
		let auth: Auth = crate::guards::extension()?;
		Ok(auth.organization_directory(&me, organization).await?)
	}

	pub(super) async fn organization_suggestions()
	-> Result<Vec<OrganizationSuggestion>, ErrorResponse> {
		let me = crate::require_signed_in()?;
		let auth: Auth = crate::guards::extension()?;
		Ok(auth.organization_suggestions(&me).await?)
	}

	pub(super) async fn setup_link(
		organization: Id<Organization>,
	) -> Result<Option<crate::SetupLinkInfo>, ErrorResponse> {
		let me = crate::require_signed_in()?;
		let auth: Auth = crate::guards::extension()?;
		Ok(auth.setup_link(&me, organization).await?)
	}

	pub(super) async fn setup_invitation(
		token: String,
	) -> Result<crate::SetupInvitation, ErrorResponse> {
		let me = crate::current_session()?.signed_in;
		let auth: Auth = crate::guards::extension()?;
		Ok(auth.setup_invitation(me.as_ref(), &token).await?)
	}
}

#[cfg(any(feature = "postgres", feature = "sqlite"))]
mod reads {
	use crate::Auth;
	use crate::AuthError;
	use crate::Device;
	use crate::ErrorResponse;
	use crate::PublicSession;
	use crate::Session;

	pub(super) async fn session() -> Result<Option<PublicSession>, ErrorResponse> {
		// A session that may only set up two-step verification is still
		// the person's session.
		let current = crate::current_session()?;
		let Some(me) = current.signed_in.or(current.enrolling) else {
			return Ok(None);
		};
		let auth: Auth = crate::guards::extension()?;
		let session = Session::find(&auth.inner.db, me.session)
			.await
			.map_err(AuthError::from)?;
		Ok(session.map(PublicSession::from))
	}

	pub(super) async fn devices() -> Result<Vec<Device>, ErrorResponse> {
		let me = crate::require_signed_in()?;
		let auth: Auth = crate::guards::extension()?;
		Ok(auth.devices(&me).await?)
	}

	pub(super) async fn mfa() -> Result<crate::MfaStatus, ErrorResponse> {
		let me = enrolling()?;
		let auth: Auth = crate::guards::extension()?;
		Ok(auth.mfa_status(me.account).await?)
	}

	pub(super) async fn passkeys() -> Result<Vec<crate::PasskeyInfo>, ErrorResponse> {
		let me = enrolling()?;
		let auth: Auth = crate::guards::extension()?;
		Ok(auth.passkeys(me.account).await?)
	}

	#[allow(clippy::unused_async, reason = "the reads share a shape")]
	pub(super) async fn providers() -> Result<Vec<crate::ProviderInfo>, ErrorResponse> {
		let auth: Auth = crate::guards::extension()?;
		Ok(auth.providers())
	}

	pub(super) async fn identities() -> Result<Vec<crate::IdentityInfo>, ErrorResponse> {
		let me = crate::require_signed_in()?;
		let auth: Auth = crate::guards::extension()?;
		Ok(auth.identities(me.account).await?)
	}

	pub(super) async fn emails() -> Result<Vec<crate::EmailInfo>, ErrorResponse> {
		let me = crate::require_signed_in()?;
		let auth: Auth = crate::guards::extension()?;
		Ok(auth.emails(me.account).await?)
	}

	pub(super) async fn activity(
		before: Option<leptoskit_db::Id<crate::Event>>,
	) -> Result<Vec<crate::Activity>, ErrorResponse> {
		let me = crate::require_signed_in()?;
		let auth: Auth = crate::guards::extension()?;
		Ok(auth.activity(me.account, before).await?)
	}

	pub(super) async fn merge_offer() -> Result<Option<crate::MergeOffer>, ErrorResponse> {
		let me = crate::require_signed_in()?;
		let auth: Auth = crate::guards::extension()?;
		Ok(auth.merge_offer(&me).await?)
	}

	#[allow(clippy::unused_async, reason = "the reads share a shape")]
	pub(super) async fn wallet_settings() -> Result<crate::WalletSettings, ErrorResponse> {
		let auth: Auth = crate::guards::extension()?;
		Ok(auth.wallet_settings())
	}

	#[allow(clippy::unused_async, reason = "the reads share a shape")]
	pub(super) async fn password_settings() -> Result<crate::PasswordSettings, ErrorResponse> {
		let auth: Auth = crate::guards::extension()?;
		Ok(auth.password_settings())
	}

	pub(super) async fn wallets() -> Result<Vec<crate::WalletInfo>, ErrorResponse> {
		let me = crate::require_signed_in()?;
		let auth: Auth = crate::guards::extension()?;
		Ok(auth.wallets(me.account).await?)
	}

	/// The signed-in person, including a session that may only set up a
	/// second factor, as the routes that do that accept it.
	fn enrolling() -> Result<crate::SignedIn, ErrorResponse> {
		let current = crate::current_session()?;
		current
			.signed_in
			.or(current.enrolling)
			.ok_or_else(|| AuthError::SignedOut.into())
	}
}

/// Without a database there is no sign-in to read, and the reads say so.
#[cfg(not(any(feature = "postgres", feature = "sqlite")))]
mod reads {
	#![allow(
		clippy::unused_async,
		reason = "they stand in for the async functions with a database"
	)]

	use super::error;
	use crate::Device;
	use crate::ErrorResponse;
	use crate::PublicSession;

	fn no_database() -> ErrorResponse {
		error(
			"server",
			"sign-in needs a database: turn on leptoskit_auth's `postgres` or `sqlite`",
		)
	}

	pub(super) async fn session() -> Result<Option<PublicSession>, ErrorResponse> {
		Err(no_database())
	}

	pub(super) async fn devices() -> Result<Vec<Device>, ErrorResponse> {
		Err(no_database())
	}

	pub(super) async fn mfa() -> Result<crate::MfaStatus, ErrorResponse> {
		Err(no_database())
	}

	pub(super) async fn passkeys() -> Result<Vec<crate::PasskeyInfo>, ErrorResponse> {
		Err(no_database())
	}

	pub(super) async fn providers() -> Result<Vec<crate::ProviderInfo>, ErrorResponse> {
		Err(no_database())
	}

	pub(super) async fn identities() -> Result<Vec<crate::IdentityInfo>, ErrorResponse> {
		Err(no_database())
	}

	pub(super) async fn emails() -> Result<Vec<crate::EmailInfo>, ErrorResponse> {
		Err(no_database())
	}

	pub(super) async fn activity(
		_before: Option<leptoskit_db::Id<crate::Event>>,
	) -> Result<Vec<crate::Activity>, ErrorResponse> {
		Err(no_database())
	}

	pub(super) async fn merge_offer() -> Result<Option<crate::MergeOffer>, ErrorResponse> {
		Err(no_database())
	}

	pub(super) async fn wallet_settings() -> Result<crate::WalletSettings, ErrorResponse> {
		Err(no_database())
	}

	pub(super) async fn password_settings() -> Result<crate::PasswordSettings, ErrorResponse> {
		Err(no_database())
	}

	pub(super) async fn wallets() -> Result<Vec<crate::WalletInfo>, ErrorResponse> {
		Err(no_database())
	}
}
