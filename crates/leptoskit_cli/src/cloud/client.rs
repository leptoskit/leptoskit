//! Typed calls to the account control plane and its first-party device login.

use std::path::Path;
use std::time::Duration;
use std::time::Instant;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use anyhow::Context as _;
use anyhow::Result;
use anyhow::bail;
use anyhow::ensure;
use leptoskit_cloud::account;
use leptoskit_cloud::billing;
use leptoskit_cloud::config;
use leptoskit_cloud::databases;
use leptoskit_cloud::deployments;
use leptoskit_cloud::domains;
use leptoskit_cloud::notifications;
use leptoskit_cloud::operator;
use leptoskit_cloud::previews;
use leptoskit_cloud::project_access;
use leptoskit_cloud::projects;
use leptoskit_cloud::publishing;
use leptoskit_cloud::reviews;
use leptoskit_cloud::test_mcp;
use leptoskit_cloud::tokens;
use leptoskit_cloud::updates;
use serde::Deserialize;
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::credentials::Session;
use super::credentials::Store;
pub use super::transport::Rejected;
use super::transport::Reply;
use super::transport::{self};
use crate::publish::secrets::Secret;

/// A connection to one cloud origin. Debug never exposes credentials.
pub struct Client {
	origin: String,
	agent: ureq::Agent,
	store: Store,
	api_token: Option<Secret>,
}

#[derive(Deserialize)]
struct Discovery {
	cli_client_id: String,
	scope: String,
	rpc: String,
}

#[derive(Deserialize)]
struct OAuthDiscovery {
	#[serde(rename = "device_authorization_endpoint")]
	device_authorization: String,
	#[serde(rename = "token_endpoint")]
	token: String,
	#[serde(rename = "revocation_endpoint")]
	revocation: String,
}

/// What login shows while waiting for approval. Never contains the device code.
#[derive(Debug)]
pub struct Verification {
	/// Where to enter the user code.
	pub url: String,
	/// The short code to enter in the browser.
	pub code: String,
}

#[derive(Deserialize)]
struct DeviceAuthorization {
	#[serde(with = "super::credentials::secret")]
	device_code: Secret,
	user_code: String,
	verification_uri: String,
	expires_in: u64,
	#[serde(default = "default_interval")]
	interval: u64,
}

const fn default_interval() -> u64 {
	5
}

#[derive(Deserialize)]
struct Tokens {
	#[serde(with = "super::credentials::secret")]
	access_token: Secret,
	#[serde(with = "super::credentials::secret")]
	refresh_token: Secret,
	expires_in: u64,
}

fn now() -> u64 {
	SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map_or(0, |time| time.as_secs())
}

impl Client {
	/// Connects with an explicit credential directory and optional CI token.
	///
	/// # Errors
	/// When the URL isn't a secure origin.
	pub fn new(origin: &str, directory: &Path, api_token: Option<Secret>) -> Result<Self> {
		let origin = transport::origin(origin)?;
		Ok(Self {
			agent: transport::agent(&origin),
			store: Store::new(directory, &origin),
			origin,
			api_token,
		})
	}

	/// The same connection, with each request giving up after `timeout`:
	/// for work a command can do without, so a slow cloud doesn't hold it up.
	#[must_use]
	pub fn waiting_at_most(&self, timeout: Duration) -> Self {
		Self {
			origin: self.origin.clone(),
			agent: transport::agent_waiting(&self.origin, timeout),
			store: self.store.clone(),
			api_token: self.api_token.clone(),
		}
	}

	/// Whether the cloud is on this machine, as in tests and a local stack.
	#[must_use]
	pub fn is_loopback(&self) -> bool {
		url::Url::parse(&self.origin).is_ok_and(|url| match url.host() {
			Some(url::Host::Domain(host)) => host == "localhost",
			Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
			Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
			None => false,
		})
	}

	/// Whether this invocation uses a CI token rather than a signed-in person.
	#[must_use]
	pub fn uses_api_token(&self) -> bool {
		self.api_token.is_some()
	}

	fn discovery(&self) -> Result<Discovery> {
		let reply = transport::read(
			self.agent
				.get(format!("{}/.well-known/leptoskit-cloud", self.origin))
				.call(),
		)?;
		let discovery: Discovery = reply.result(&[]).context("Cloud discovery failed")?;
		ensure!(
			discovery.rpc.starts_with('/')
				&& !discovery.rpc.starts_with("//")
				&& !discovery.rpc.contains(['?', '#']),
			"Invalid cloud RPC path."
		);
		Ok(discovery)
	}

	fn form(&self, path: &str, fields: &[(&str, &str)]) -> Result<Reply> {
		transport::read(
			self.agent
				.post(format!("{}{path}", self.origin))
				.send_form(fields.iter().copied()),
		)
	}

	fn oauth(&self) -> Result<OAuthDiscovery> {
		let mut discovery: OAuthDiscovery = transport::read(
			self.agent
				.get(format!("{}/.well-known/openid-configuration", self.origin))
				.call(),
		)?
		.result(&[])?;
		for endpoint in [
			&mut discovery.device_authorization,
			&mut discovery.token,
			&mut discovery.revocation,
		] {
			let url = url::Url::parse(endpoint).context("Invalid OAuth endpoint.")?;
			ensure!(
				url.origin().ascii_serialization() == self.origin
					&& url.username().is_empty()
					&& url.password().is_none()
					&& url.query().is_none()
					&& url.fragment().is_none(),
				"OAuth endpoint must belong to this cloud."
			);
			url.path().clone_into(endpoint);
		}
		Ok(discovery)
	}

	/// Runs device login, calling `show` before polling and replacing the
	/// stored session. A `fresh` login asks the browser for a sign-in made
	/// after it started (`max_age=0`): the person confirms it's them before
	/// approving, and the cloud counts the login as a recent sign-in, which
	/// changing an app's users needs.
	///
	/// # Errors
	/// When discovery, approval, or private credential storage fails.
	pub fn login(&self, fresh: bool, show: impl FnOnce(&Verification) -> Result<()>) -> Result<()> {
		let discovery = self.discovery()?;
		let oauth = self.oauth()?;
		let mut fields = vec![
			("client_id", discovery.cli_client_id.as_str()),
			("scope", discovery.scope.as_str()),
		];

		if fresh {
			fields.push(("max_age", "0"));
		}

		let device: DeviceAuthorization = self
			.form(&oauth.device_authorization, &fields)?
			.result(&[])
			.context("Device authorization failed")?;
		// Only open a same-origin verification URL. Discovery cannot redirect
		// credentials.
		let verification =
			url::Url::parse(&device.verification_uri).context("Invalid verification URL.")?;
		ensure!(
			verification.origin().ascii_serialization() == self.origin,
			"Verification URL must belong to this cloud."
		);
		show(&Verification {
			url: device.verification_uri,
			code: device.user_code,
		})?;
		let deadline = Instant::now()
			.checked_add(Duration::from_secs(device.expires_in))
			.context("Invalid device login expiry.")?;
		let mut interval = device.interval.max(1);

		loop {
			if deadline.saturating_duration_since(Instant::now()) <= Duration::from_secs(interval) {
				bail!("Login expired. Run `lk cloud login` again.");
			}

			std::thread::sleep(Duration::from_secs(interval));
			let reply = self.form(
				&oauth.token,
				&[
					("client_id", &discovery.cli_client_id),
					("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
					("device_code", device.device_code.expose()),
				],
			)?;

			if reply.status == 200 {
				let tokens: Tokens = reply.json()?;
				let _lock = self.store.lock()?;
				self.store.save(&Session {
					client_id: discovery.cli_client_id,
					access: tokens.access_token,
					refresh: tokens.refresh_token,
					expires_at: now().saturating_add(tokens.expires_in),
				})?;

				return Ok(());
			}

			#[derive(Deserialize)]
			struct OAuthError {
				error: String,
			}
			let error: OAuthError = reply.json()?;

			match error.error.as_str() {
				"authorization_pending" => {}
				"slow_down" => interval = interval.saturating_add(5),
				"access_denied" => bail!("Login was denied. Run `lk cloud login` to try again."),
				"expired_token" => bail!("Login expired. Run `lk cloud login` again."),
				_ => bail!("Cloud login failed. Run `lk cloud login` again."),
			}
		}
	}

	/// Revokes the refresh token and removes the local session even if offline.
	/// Returns whether server revocation succeeded.
	///
	/// # Errors
	/// When local credentials cannot be safely read or deleted.
	pub fn logout(&self) -> Result<bool> {
		let _lock = self.store.lock()?;
		let session = self.store.load()?;
		let revoked = session.as_ref().is_none_or(|session| {
			self.oauth()
				.and_then(|oauth| {
					self.form(
						&oauth.revocation,
						&[
							("client_id", &session.client_id),
							("token", session.refresh.expose()),
							("token_type_hint", "refresh_token"),
						],
					)
				})
				.is_ok_and(|reply| (200..300).contains(&reply.status))
		});
		self.store.delete()?;
		Ok(revoked)
	}

	fn access(&self, refused: Option<&Secret>) -> Result<Secret> {
		if let Some(token) = &self.api_token {
			return Ok(token.clone());
		}

		let session = self
			.store
			.load()?
			.context("You're not signed in. Run `lk cloud login`.")?;

		if refused.is_none() && session.expires_at > now().saturating_add(30) {
			return Ok(session.access);
		}

		let _lock = self.store.lock()?;
		// A different process may have rotated while we waited. Never reuse its
		// refresh token.
		let session = self
			.store
			.load()?
			.context("You're not signed in. Run `lk cloud login`.")?;

		if session.expires_at > now().saturating_add(30)
			&& refused.is_none_or(|token| token.expose() != session.access.expose())
		{
			return Ok(session.access);
		}
		let oauth = self.oauth()?;
		let reply = self.form(
			&oauth.token,
			&[
				("client_id", &session.client_id),
				("grant_type", "refresh_token"),
				("refresh_token", session.refresh.expose()),
			],
		)?;

		if reply.status != 200 {
			if (400..500).contains(&reply.status) {
				self.store.delete()?;
			}

			bail!("Could not refresh cloud login. Run `lk cloud login` again.");
		}

		let tokens: Tokens = reply.json()?;
		let session = Session {
			client_id: session.client_id,
			access: tokens.access_token,
			refresh: tokens.refresh_token,
			expires_at: now().saturating_add(tokens.expires_in),
		};
		self.store.save(&session)?;
		Ok(session.access)
	}

	fn call<A: Serialize, T: DeserializeOwned>(&self, name: &str, args: &A) -> Result<T> {
		self.call_hiding(name, args, &[])
	}

	/// Calls `name`, hiding `hidden` as well as the credential in what a
	/// refusal says: for arguments that carry a value nothing may echo.
	fn call_hiding<A: Serialize, T: DeserializeOwned>(
		&self,
		name: &str,
		args: &A,
		hidden: &[&Secret],
	) -> Result<T> {
		let discovery = self.discovery()?;
		let token = self.access(None)?;
		let send = |token: &Secret| {
			let authorization = bearer(token)?;
			transport::read(
				self.agent
					.post(format!(
						"{}{}{name}",
						self.origin,
						format_args!("{}/", discovery.rpc.trim_end_matches('/'))
					))
					.header("Authorization", authorization)
					.send_json(args),
			)
		};
		let reply = send(&token)?;

		if reply.status == 401 && self.api_token.is_none() {
			let fresh = self.access(Some(&token))?;
			let mut secrets = vec![&token, &fresh];
			secrets.extend_from_slice(hidden);

			return send(&fresh)?.result(&secrets);
		}

		let mut secrets = vec![&token];
		secrets.extend_from_slice(hidden);
		reply.result(&secrets)
	}

	/// Calls the cloud's routes for an environment's app's users
	/// ([`leptoskit_cloud::users`]): `GET`, or `POST` with `body` when
	/// `change` is set, of
	/// `/api/<organization>/<project>/<environment>/operator/<segments>`,
	/// which the cloud passes on to the app's own `/auth/operator` routes.
	/// Answers the app's JSON, or `null` when it answered nothing.
	///
	/// # Errors
	/// Network, authentication, or a typed [`Rejected`]: the cloud's own
	/// refusal, such as `not_shipped` or `reauthenticate`, or the app's.
	pub fn users(&self, call: &UsersCall<'_>) -> Result<serde_json::Value> {
		let mut url = url::Url::parse(&self.origin).context("Invalid cloud URL.")?;
		url.path_segments_mut()
			.map_err(|()| anyhow::anyhow!("Invalid cloud URL."))?
			.clear()
			.extend(["api", call.organization, call.project, call.environment])
			.push("operator")
			.extend(call.segments);

		if !call.query.is_empty() {
			url.query_pairs_mut().extend_pairs(call.query);
		}

		let token = self.access(None)?;
		let send = |token: &Secret| {
			let authorization = bearer(token)?;
			transport::read(if call.change {
				let request = self
					.agent
					.post(url.as_str())
					.header("Authorization", authorization)
					.header("Accept", "application/json");

				match call.body {
					Some(body) => request.send_json(body),
					None => request.send_empty(),
				}
			} else {
				self.agent
					.get(url.as_str())
					.header("Authorization", authorization)
					.header("Accept", "application/json")
					.call()
			})
		};
		let reply = send(&token)?;

		if reply.status == 401 && self.api_token.is_none() {
			let fresh = self.access(Some(&token))?;

			return send(&fresh)?.answer(&[&token, &fresh]);
		}

		reply.answer(&[&token])
	}

	/// Calls `set_secret`, hiding the value in what a refusal says as well
	/// as the credential.
	///
	/// # Errors
	/// Network, authentication, or a typed [`Rejected`] control-plane error.
	pub fn set_secret(&self, args: &config::SetSecret) -> Result<config::SecretSummary> {
		let value = Secret::new(args.value.expose().to_owned());
		self.call_hiding("set_secret", args, &[&value])
	}

	/// Calls `set_apple_push_key`, hiding the key in what a refusal says as
	/// well as the credential.
	///
	/// # Errors
	/// Network, authentication, or a typed [`Rejected`] control-plane error.
	pub fn set_apple_push_key(
		&self,
		args: &notifications::SetApplePushKey,
	) -> Result<notifications::ApplePushKeySummary> {
		let key = Secret::new(args.key.expose().to_owned());
		self.call_hiding("set_apple_push_key", args, &[&key])
	}

	/// Calls `redeem_cloud_invite`, hiding the invite code in what a refusal
	/// says as well as the credential.
	///
	/// # Errors
	/// Network, authentication, or a typed [`Rejected`] control-plane error.
	pub fn redeem_cloud_invite(
		&self,
		args: &account::RedeemCloudInvite,
	) -> Result<account::OrganizationSummary> {
		let code = Secret::new(args.code.clone());
		self.call_hiding("redeem_cloud_invite", args, &[&code])
	}
}

/// One call to an environment's app's users, for [`Client::users`].
#[derive(Clone, Copy, Debug)]
pub struct UsersCall<'a> {
	/// The organization's slug.
	pub organization: &'a str,
	/// The project's slug.
	pub project: &'a str,
	/// The environment's name.
	pub environment: &'a str,
	/// The route under the app's `/auth/operator/`, a segment at a time,
	/// such as `["accounts", "<id>", "disable"]`.
	pub segments: &'a [&'a str],
	/// The query, such as `q` for a search.
	pub query: &'a [(&'a str, &'a str)],
	/// Whether it changes anything: a `POST` rather than a `GET`.
	pub change: bool,
	/// What a change sends, as JSON.
	pub body: Option<&'a serde_json::Value>,
}

/// `token` as an `Authorization` header, which no log or error shows.
fn bearer(token: &Secret) -> Result<ureq::http::HeaderValue> {
	let mut authorization =
		ureq::http::HeaderValue::from_str(&format!("Bearer {}", token.expose())).map_err(|_| {
			anyhow::anyhow!(
				"Invalid cloud credential. Run `lk cloud login` or check LEPTOSKIT_CLOUD_TOKEN."
			)
		})?;
	authorization.set_sensitive(true);
	Ok(authorization)
}

macro_rules! operations {
	($($method:ident : $module:ident :: $args:ident => $result:ty),* $(,)?) => {
		impl Client { $(
			#[doc = concat!("Calls `", stringify!($method), "` with the control plane's wire types.")]
			///
			/// # Errors
			/// Network, authentication, or a typed [`Rejected`] control-plane error.
			pub fn $method(&self, args: $module::$args) -> Result<$result> {
				self.call(stringify!($method), &args)
			}
		)* }
	};
}

operations! {
	whoami: account::Whoami => account::WhoAmI,
	organizations: account::Organizations => Vec<account::OrganizationSummary>,
	create_organization: account::CreateOrganization => account::OrganizationSummary,
	rename_organization: account::RenameOrganization => account::OrganizationSummary,
	members: account::Members => Vec<account::Member>,
	invite_member: account::InviteMember => account::PendingInvitation,
	invitations: account::Invitations => Vec<account::PendingInvitation>,
	accept_invitation: account::AcceptInvitation => account::OrganizationSummary,
	join_waitlist: account::JoinWaitlist => account::WaitlistPlace,
	revoke_invitation: account::RevokeInvitation => (),
	set_member_role: account::SetMemberRole => (),
	remove_member: account::RemoveMember => (),
	projects: projects::Projects => Vec<projects::ProjectSummary>,
	project: projects::Project => projects::ProjectDetail,
	create_project: projects::CreateProject => projects::CreatedProject,
	delete_project: projects::DeleteProject => (),
	transfer_project: projects::TransferProject => projects::TransferredProject,
	set_project_collection: projects::SetProjectCollection => projects::CollectionSettings,
	project_access: project_access::ProjectAccess => project_access::ProjectPeople,
	organization_access: project_access::OrganizationAccess => Vec<project_access::GivenAccess>,
	set_project_access: project_access::SetProjectAccess => project_access::ProjectPerson,
	remove_project_access: project_access::RemoveProjectAccess => (),
	set_project_picture: projects::SetProjectPicture => projects::ProjectSummary,
	remove_project_picture: projects::RemoveProjectPicture => projects::ProjectSummary,
	suggest_project_picture: projects::SuggestProjectPicture => projects::SuggestedPicture,
	environments: projects::Environments => Vec<projects::EnvironmentSummary>,
	create_environment: projects::CreateEnvironment => projects::EnvironmentSummary,
	update_environment: projects::UpdateEnvironment => projects::EnvironmentSummary,
	delete_environment: projects::DeleteEnvironment => (),
	prepare_preview: previews::PreparePreview => previews::PreparedPreview,
	remove_preview: previews::RemovePreview => (),
	tokens: tokens::Tokens => Vec<tokens::TokenSummary>,
	create_token: tokens::CreateToken => tokens::CreatedToken,
	revoke_token: tokens::RevokeToken => (),
	variables: config::Variables => Vec<config::Variable>,
	set_variable: config::SetVariable => config::Variable,
	unset_variable: config::UnsetVariable => (),
	secrets: config::Secrets => Vec<config::SecretSummary>,
	unset_secret: config::UnsetSecret => (),
	domains: domains::Domains => Vec<domains::DomainSummary>,
	attach_domain: domains::AttachDomain => domains::DomainSummary,
	verify_domain: domains::VerifyDomain => domains::DomainSummary,
	detach_domain: domains::DetachDomain => (),
	deployments: deployments::Deployments => Vec<deployments::DeploymentSummary>,
	deployment: deployments::Deployment => deployments::DeploymentSheet,
	deploy: deployments::Deploy => deployments::DeploymentSummary,
	preview_release: deployments::PreviewRelease => deployments::ReleasePreview,
	build_logs: deployments::BuildLogs => deployments::LogPage,
	runtime_logs: deployments::RuntimeLogs => deployments::LogPage,
	environment_status: projects::EnvironmentStatus => deployments::EnvironmentStatus,
	wake_environment: deployments::WakeEnvironment => deployments::WakeResult,
	rollback: deployments::Rollback => deployments::DeploymentSummary,
	cancel_deployment: deployments::CancelDeployment => deployments::DeploymentSummary,
	begin_upload: deployments::BeginUpload => deployments::BeganUpload,
	complete_upload: deployments::CompleteUpload => deployments::ArchiveSummary,
	database: databases::Database => Option<databases::DatabaseSummary>,
	database_backups: databases::DatabaseBackups => databases::BackupList,
	create_backup: databases::CreateBackup => databases::BackupSummary,
	restore_backup: databases::RestoreBackup => databases::RestoreSummary,
	notifications: notifications::Notifications => Option<notifications::NotificationsSummary>,
	test_notification: notifications::TestNotification => notifications::TestedNotification,
	apple_push_key: notifications::ApplePushKey => Option<notifications::ApplePushKeySummary>,
	remove_apple_push_key: notifications::RemoveApplePushKey => bool,
	publish: publishing::Publish => publishing::PublicationSummary,
	publication: publishing::Publication => publishing::PublicationSummary,
	publications: publishing::Publications => Vec<publishing::PublicationSummary>,
	publication_log: publishing::PublicationLog => deployments::LogPage,
	usage: billing::Usage => billing::UsageReport,
	subscription: billing::Subscription => billing::SubscriptionSummary,
	solana_subscription_prepare: billing::SolanaSubscriptionPrepare => leptoskit_cloud::solana::PreparedSolanaSubscription,
	solana_subscription_verify: billing::SolanaSubscriptionVerify => billing::SubscriptionSummary,
	solana_subscription_cancel_prepare: billing::SolanaSubscriptionCancelPrepare => leptoskit_cloud::solana::PreparedSolanaAction,
	solana_subscription_resume_prepare: billing::SolanaSubscriptionResumePrepare => leptoskit_cloud::solana::PreparedSolanaAction,
	issue_cloud_invite: operator::IssueCloudInvite => operator::IssuedCloudInvite,
	cloud_invites: operator::CloudInvites => Vec<operator::CloudInviteSummary>,
	revoke_cloud_invite: operator::RevokeCloudInvite => operator::CloudInviteSummary,
	grant_plan: operator::GrantPlan => operator::PlanGrantSummary,
	revoke_plan_grant: operator::RevokePlanGrant => operator::PlanGrantSummary,
	plan_grants: operator::PlanGrants => Vec<operator::PlanGrantSummary>,
	waitlist: operator::Waitlist => Vec<operator::WaitlistEntrySummary>,
	workers: operator::Workers => Vec<leptoskit_cloud::workers::WorkerSummary>,
	jobs: operator::Jobs => Vec<operator::JobSummary>,
	admit_from_waitlist: operator::AdmitFromWaitlist => operator::WaitlistEntrySummary,
	solana_collectible_subscriptions: operator::SolanaCollectibleSubscriptions => Vec<operator::CollectibleSolanaSubscription>,
	reserve_solana_collection: operator::ReserveSolanaCollection => (),
	reconcile_solana_collections: operator::ReconcileSolanaCollections => (),
	record_solana_collection: operator::RecordSolanaCollection => operator::RecordedSolanaCollection,
	share_review: reviews::ShareReview => reviews::RelayTicket,
	admit_reviewer: reviews::AdmitReviewer => reviews::Reviewer,
	test_mcp_policy: test_mcp::TestMcpPolicy => test_mcp::TestMcpPolicyView,
	configure_test_mcp: test_mcp::ConfigureTestMcp => test_mcp::TestMcpPolicyView,
	create_test_mcp_token: test_mcp::CreateTestMcpToken => tokens::CreatedToken,
	begin_update_upload: updates::BeginUpdateUpload => updates::BeganUpdateUpload,
	publish_codepush_release: updates::PublishCodepushRelease => updates::CodepushReleaseSummary,
	codepush_releases: updates::CodepushReleases => Vec<updates::CodepushReleaseSummary>,
	prune_codepush_releases: updates::PruneCodepushReleases => updates::UpdatePruneSummary,
	publish_native_release: updates::PublishNativeRelease => updates::NativeReleaseSummary,
	set_native_release_rollout: updates::SetNativeReleaseRollout => updates::NativeReleaseSummary,
	native_releases: updates::NativeReleases => Vec<updates::NativeReleaseSummary>,
	update_retention: updates::UpdateRetention => updates::UpdateRetentionSummary,
	set_update_retention: updates::SetUpdateRetention => updates::UpdateRetentionSummary,
	prune_native_releases: updates::PruneNativeReleases => updates::UpdatePruneSummary,
}
