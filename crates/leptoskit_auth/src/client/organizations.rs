//! Organizations, from the client: the queries and mutations an
//! organization switcher, its profile, members and invitations, and the
//! page an invitation's link opens are built from. They speak the
//! `/auth/organizations` and `/auth/invitations` routes, which answer 404
//! when the app has no organizations.
//!
//! The reads run in process while the server renders, as the session's
//! do; the changes run in the browser or the app.

use leptoskit_db::Id;
use leptoskit_query::MutationScope;
use leptoskit_query::QueryClient;
use leptoskit_query::QueryHandle;
use leptoskit_query::QueryScope;
use leptoskit_query::use_query;
use serde::Deserialize;
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::Api;
use super::Method;
use super::api;
use super::protocol::decode;
use super::protocol::json;
use crate::ActiveOrganization;
use crate::AddDomain;
use crate::ChangeRole;
use crate::ChooseOrganization;
use crate::ConfirmDomain;
use crate::CreateOrganization;
use crate::CreateSetupLink;
use crate::DirectoryToken;
use crate::DomainCode;
use crate::DomainEnrollment;
use crate::DomainInfo;
use crate::ErrorResponse;
use crate::Invitation;
use crate::InvitationInfo;
use crate::InvitationToken;
use crate::InviteMember;
use crate::JoinOutcome;
use crate::MemberInfo;
use crate::MembershipRequest;
use crate::MembershipRequestInfo;
use crate::Organization;
use crate::OrganizationDirectory;
use crate::OrganizationDomain;
use crate::OrganizationInfo;
use crate::OrganizationPolicy;
use crate::OrganizationSso;
use crate::OrganizationSuggestion;
use crate::PendingInvitation;
use crate::ProviderRedirect;
use crate::RoleInfo;
use crate::SaveSsoConnection;
use crate::SetupAccess;
use crate::SetupInvitation;
use crate::SetupLinkInfo;
use crate::SetupLinkMade;
use crate::SetupToken;
use crate::SsoLookup;
use crate::SsoRoute;
use crate::SsoTestStart;
use crate::StartProvider;
use crate::UpdateDomain;
use crate::UpdateOrganization;

/// Sends a request to an organization route and reads its answer.
pub(super) async fn ask<A: Api + ?Sized, T: DeserializeOwned>(
	api: &A,
	method: Method,
	path: String,
	body: Option<String>,
) -> Result<T, ErrorResponse> {
	let response = api.send(method, path, body).await?;
	decode(&response)
}

/// [`ask`], from this device's client.
async fn request<T: DeserializeOwned>(
	method: Method,
	path: String,
	body: Option<String>,
) -> Result<T, ErrorResponse> {
	ask(&*api(), method, path, body).await
}

/// Sends a request whose answer has no body.
async fn act(method: Method, path: String, body: Option<String>) -> Result<(), ErrorResponse> {
	let response = api().send(method, path, body).await?;

	if (200..300).contains(&response.status) {
		Ok(())
	} else {
		decode::<()>(&response)
	}
}

/// The organizations the signed-in person is in, with their role in each,
/// oldest membership first.
pub fn organizations() -> QueryScope<(), Vec<OrganizationInfo>, ErrorResponse> {
	QueryScope::new(|()| async { api().organizations().await })
}

/// The signed-in person's organizations, as a query handle.
#[track_caller]
pub fn use_organizations() -> QueryHandle<Vec<OrganizationInfo>, ErrorResponse> {
	use_query(organizations(), || ())
}

/// The organization this session works in: `None` in none, or when signed
/// out. The app scopes what it shows by it.
pub fn active_organization() -> QueryScope<(), Option<ActiveOrganization>, ErrorResponse> {
	QueryScope::new(|()| async { api().active_organization().await })
}

/// The organization this session works in, as a query handle.
#[track_caller]
pub fn use_active_organization() -> QueryHandle<Option<ActiveOrganization>, ErrorResponse> {
	use_query(active_organization(), || ())
}

/// Who's in an organization, owners first. Needs `members:read`.
pub fn members() -> QueryScope<Id<Organization>, Vec<MemberInfo>, ErrorResponse> {
	QueryScope::new(
		|organization: Id<Organization>| async move { api().members(organization).await },
	)
}

/// The invitations to an organization still waiting for an answer, newest
/// first. Needs `members:manage`.
pub fn organization_invitations() -> QueryScope<Id<Organization>, Vec<InvitationInfo>, ErrorResponse>
{
	QueryScope::new(|organization: Id<Organization>| async move {
		api().organization_invitations(organization).await
	})
}

/// The roles members may have: `owner`, `admin`, and `member`, then the
/// app's own, each with what it lets them do, for choosing one.
pub fn organization_roles() -> QueryScope<(), Vec<RoleInfo>, ErrorResponse> {
	QueryScope::new(|()| async { api().organization_roles().await })
}

/// An organization's email domains, oldest first, with the DNS record that
/// proves each. Needs `domains:manage`.
pub fn organization_domains() -> QueryScope<Id<Organization>, Vec<DomainInfo>, ErrorResponse> {
	QueryScope::new(|organization: Id<Organization>| async move {
		api().organization_domains(organization).await
	})
}

/// The requests to join an organization waiting for an answer, oldest
/// first. Needs `members:manage`.
pub fn membership_requests()
-> QueryScope<Id<Organization>, Vec<MembershipRequestInfo>, ErrorResponse> {
	QueryScope::new(|organization: Id<Organization>| async move {
		api().membership_requests(organization).await
	})
}

/// An organization's single sign-on: the redirect URI to register at its
/// provider, the domains it signs people in for, and the connection once
/// it's set up. Needs `sso:manage`, which only owners have unless the app
/// gives it.
pub fn organization_sso() -> QueryScope<Id<Organization>, OrganizationSso, ErrorResponse> {
	QueryScope::new(|organization: Id<Organization>| async move {
		api().organization_sso(organization).await
	})
}

/// How an organization asks its members to have signed in: through its
/// single sign-on, with a second step, or within some hours. Needs
/// `sso:manage`.
pub fn organization_policy() -> QueryScope<Id<Organization>, OrganizationPolicy, ErrorResponse> {
	QueryScope::new(|organization: Id<Organization>| async move {
		api().organization_policy(organization).await
	})
}

/// An organization's directory sync: the SCIM base URL to enter at its
/// identity provider, the domains it provisions people at, and the
/// directory once it has a token. Needs `sso:manage`. Fails with
/// `not_found` where the server doesn't sync directories.
pub fn organization_directory() -> QueryScope<Id<Organization>, OrganizationDirectory, ErrorResponse>
{
	QueryScope::new(|organization: Id<Organization>| async move {
		api().organization_directory(organization).await
	})
}

/// The organizations the signed-in person may join, or ask to, because a
/// confirmed address of theirs is at one of their verified domains.
pub fn organization_suggestions() -> QueryScope<(), Vec<OrganizationSuggestion>, ErrorResponse> {
	QueryScope::new(|()| async { api().organization_suggestions().await })
}

/// The invitations waiting for the signed-in person, to any of their
/// confirmed addresses.
pub fn my_invitations() -> QueryScope<(), Vec<PendingInvitation>, ErrorResponse> {
	QueryScope::new(|()| async { api().my_invitations().await })
}

/// The invitation an emailed link names, by the link's `invitation`
/// parameter: who invited them, to what. Works signed out, so the page the
/// link opens can say so before they sign in. Fails with
/// `invalid_invitation` when the link is wrong, used, or expired.
pub fn invitation() -> QueryScope<String, PendingInvitation, ErrorResponse> {
	QueryScope::new(|token: String| async move { api().invitation(token).await })
}

/// An organization's setup link for its IT admin, while one works: who
/// it went to, what it sets up, and who opened it. Needs `sso:manage`.
pub fn setup_link() -> QueryScope<Id<Organization>, Option<SetupLinkInfo>, ErrorResponse> {
	QueryScope::new(
		|organization: Id<Organization>| async move { api().setup_link(organization).await },
	)
}

/// What the setup link an owner sent names, by the link's `setup`
/// parameter: the organization, who sent it, what it sets up, and, once the
/// signed-in person has opened it with [`claim_setup_link`], the
/// organization as they set it up. Works signed out, so the page the link
/// opens can say what it's for before they sign in. Fails with `not_found`
/// when the link is wrong, ended, or expired.
pub fn setup_invitation() -> QueryScope<String, SetupInvitation, ErrorResponse> {
	QueryScope::new(|token: String| async move { api().setup_invitation(token).await })
}

/// Refetches what a change to the person's organizations changes.
async fn refresh(client: &QueryClient) {
	client.invalidate_scope(&organizations()).await;
	client.invalidate_scope(&active_organization()).await;
}

/// Makes an organization with the signed-in person as its owner, and has
/// the session work in it. Fails with `invalid_name`, `slug_taken`, or
/// `organization_refused` (a bad slug, or as many as they may own).
pub fn create_organization() -> MutationScope<CreateOrganization, OrganizationInfo, ErrorResponse> {
	MutationScope::new(|new: CreateOrganization| async move {
		request(Method::Post, "/auth/organizations".into(), Some(json(&new))).await
	})
	.with_on_success_async(|args| async move { refresh(&args.client).await })
}

/// What [`update_organization`] changes: each field left out stays.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrganizationChanges {
	/// The organization.
	pub organization: Id<Organization>,
	/// The changes.
	pub changes: UpdateOrganization,
}

/// Changes an organization's name, slug, or logo. Needs
/// `organization:update`.
pub fn update_organization() -> MutationScope<OrganizationChanges, OrganizationInfo, ErrorResponse>
{
	MutationScope::new(|input: OrganizationChanges| async move {
		request(
			Method::Patch,
			format!("/auth/organizations/{}", input.organization),
			Some(json(&input.changes)),
		)
		.await
	})
	.with_on_success_async(|args| async move { refresh(&args.client).await })
}

/// Deletes an organization, its memberships and invitations. Only an owner
/// may, after a fresh sign-in: it fails with `step_up_required` or
/// `reauthenticate` until then.
pub fn delete_organization() -> MutationScope<Id<Organization>, (), ErrorResponse> {
	MutationScope::new(|organization: Id<Organization>| async move {
		act(
			Method::Delete,
			format!("/auth/organizations/{organization}"),
			None,
		)
		.await
	})
	.with_on_success_async(|args| async move { refresh(&args.client).await })
}

/// One member of one organization, and for [`set_member_role`] the role
/// they get.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberChange {
	/// The organization.
	pub organization: Id<Organization>,
	/// The member's account.
	pub account: Id<crate::Account>,
	/// Their new role, for [`set_member_role`].
	#[serde(default)]
	pub role: Option<String>,
}

/// Gives a member another role. Needs `members:manage`; only an owner
/// makes or changes an owner, and the last owner stays one.
pub fn set_member_role() -> MutationScope<MemberChange, MemberInfo, ErrorResponse> {
	MutationScope::new(|change: MemberChange| async move {
		let body = ChangeRole {
			role: change.role.unwrap_or_default(),
		};
		request(
			Method::Patch,
			format!(
				"/auth/organizations/{}/members/{}",
				change.organization, change.account
			),
			Some(json(&body)),
		)
		.await
	})
	.with_on_success_async(|args| async move {
		args.client
			.invalidate_query(&members(), &args.variables.organization)
			.await;
		refresh(&args.client).await;
	})
}

/// Takes someone out of an organization. Needs `members:manage`; only an
/// owner removes an owner.
pub fn remove_member() -> MutationScope<MemberChange, (), ErrorResponse> {
	MutationScope::new(|change: MemberChange| async move {
		act(
			Method::Delete,
			format!(
				"/auth/organizations/{}/members/{}",
				change.organization, change.account
			),
			None,
		)
		.await
	})
	.with_on_success_async(|args| async move {
		args.client
			.invalidate_query(&members(), &args.variables.organization)
			.await;
		refresh(&args.client).await;
	})
}

/// Leaves an organization. Its last owner can't while others are in it.
pub fn leave_organization() -> MutationScope<Id<Organization>, (), ErrorResponse> {
	MutationScope::new(|organization: Id<Organization>| async move {
		act(
			Method::Post,
			format!("/auth/organizations/{organization}/leave"),
			None,
		)
		.await
	})
	.with_on_success_async(|args| async move { refresh(&args.client).await })
}

/// Who [`invite_member`] invites, and to what.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Invite {
	/// The organization.
	pub organization: Id<Organization>,
	/// The address, and the role joining gives.
	pub invite: InviteMember,
}

/// Emails someone an invitation. Needs `members:manage`. Fails with
/// `invalid_email`, `address_not_allowed`, `organization_refused` (already
/// in it, or a role theirs may not give), or `rate_limited`.
pub fn invite_member() -> MutationScope<Invite, InvitationInfo, ErrorResponse> {
	MutationScope::new(|input: Invite| async move {
		request(
			Method::Post,
			format!("/auth/organizations/{}/invitations", input.organization),
			Some(json(&input.invite)),
		)
		.await
	})
	.with_on_success_async(|args| async move {
		args.client
			.invalidate_query(&organization_invitations(), &args.variables.organization)
			.await;
	})
}

/// One invitation to one organization.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InvitationOf {
	/// The organization.
	pub organization: Id<Organization>,
	/// The invitation.
	pub invitation: Id<Invitation>,
}

/// Takes back an invitation: its link stops working. Needs
/// `members:manage`.
pub fn revoke_invitation() -> MutationScope<InvitationOf, (), ErrorResponse> {
	MutationScope::new(|input: InvitationOf| async move {
		act(
			Method::Delete,
			format!(
				"/auth/organizations/{}/invitations/{}",
				input.organization, input.invitation
			),
			None,
		)
		.await
	})
	.with_on_success_async(|args| async move {
		args.client
			.invalidate_query(&organization_invitations(), &args.variables.organization)
			.await;
	})
}

/// Refetches what answering an invitation changes.
async fn answered(client: &QueryClient) {
	client.invalidate_scope(&my_invitations()).await;
	refresh(client).await;
}

/// Joins the organization an emailed link invites the signed-in person to,
/// by the link's `invitation` parameter, and has the session work in it.
/// Fails with `invalid_invitation`, or `organization_refused` when it's for
/// an address they haven't confirmed.
pub fn accept_invitation() -> MutationScope<String, OrganizationInfo, ErrorResponse> {
	MutationScope::new(|token: String| async move {
		request(
			Method::Post,
			"/auth/invitations/accept".into(),
			Some(json(&InvitationToken { token })),
		)
		.await
	})
	.with_on_success_async(|args| async move { answered(&args.client).await })
}

/// Joins the organization of one of [`my_invitations`].
pub fn accept_my_invitation() -> MutationScope<Id<Invitation>, OrganizationInfo, ErrorResponse> {
	MutationScope::new(|invitation: Id<Invitation>| async move {
		request(
			Method::Post,
			format!("/auth/invitations/{invitation}/accept"),
			None,
		)
		.await
	})
	.with_on_success_async(|args| async move { answered(&args.client).await })
}

/// Says no to one of [`my_invitations`].
pub fn decline_invitation() -> MutationScope<Id<Invitation>, (), ErrorResponse> {
	MutationScope::new(|invitation: Id<Invitation>| async move {
		act(
			Method::Post,
			format!("/auth/invitations/{invitation}/decline"),
			None,
		)
		.await
	})
	.with_on_success_async(|args| async move {
		args.client.invalidate_scope(&my_invitations()).await;
	})
}

/// A domain [`add_domain`] adds to an organization.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewDomain {
	/// The organization.
	pub organization: Id<Organization>,
	/// The email domain, such as `acme.com`.
	pub domain: String,
}

/// One of an organization's domains.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DomainOf {
	/// The organization.
	pub organization: Id<Organization>,
	/// The domain's row.
	pub domain: Id<OrganizationDomain>,
}

/// How [`set_domain_enrollment`] lets people at a domain join.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DomainChange {
	/// The organization.
	pub organization: Id<Organization>,
	/// The domain's row.
	pub domain: Id<OrganizationDomain>,
	/// How people with an address there join.
	pub enrollment: DomainEnrollment,
}

/// Where [`send_domain_code`] emails a code.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DomainCodeFor {
	/// The organization.
	pub organization: Id<Organization>,
	/// The domain's row.
	pub domain: Id<OrganizationDomain>,
	/// An address at the domain.
	pub email: String,
}

/// The code [`confirm_domain`] proves a domain with.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DomainConfirmation {
	/// The organization.
	pub organization: Id<Organization>,
	/// The domain's row.
	pub domain: Id<OrganizationDomain>,
	/// The address and the code it was sent.
	pub confirm: ConfirmDomain,
}

/// Refetches an organization's domains after `organization`'s changed.
async fn domains_changed(client: &QueryClient, organization: &Id<Organization>) {
	client
		.invalidate_query(&organization_domains(), organization)
		.await;
}

/// Adds an email domain to an organization. Needs `domains:manage`. It's
/// verified at once when the person has confirmed an address there;
/// otherwise [`send_domain_code`] or [`check_domain_record`] verifies it.
/// Fails with `organization_refused` for something that isn't a domain, a
/// public or throwaway one, one it has, or past ten.
pub fn add_domain() -> MutationScope<NewDomain, DomainInfo, ErrorResponse> {
	MutationScope::new(|input: NewDomain| async move {
		request(
			Method::Post,
			format!("/auth/organizations/{}/domains", input.organization),
			Some(json(&AddDomain {
				domain: input.domain,
			})),
		)
		.await
	})
	.with_on_success_async(|args| async move {
		domains_changed(&args.client, &args.variables.organization).await;
	})
}

/// Takes an email domain away from an organization. Needs
/// `domains:manage`.
pub fn remove_domain() -> MutationScope<DomainOf, (), ErrorResponse> {
	MutationScope::new(|input: DomainOf| async move {
		act(
			Method::Delete,
			format!(
				"/auth/organizations/{}/domains/{}",
				input.organization, input.domain
			),
			None,
		)
		.await
	})
	.with_on_success_async(|args| async move {
		domains_changed(&args.client, &args.variables.organization).await;
	})
}

/// Says how people with a confirmed address at a domain join. Needs
/// `domains:manage`, and anything but `manual` a verified domain: it fails
/// with `organization_refused` until then.
pub fn set_domain_enrollment() -> MutationScope<DomainChange, DomainInfo, ErrorResponse> {
	MutationScope::new(|input: DomainChange| async move {
		request(
			Method::Patch,
			format!(
				"/auth/organizations/{}/domains/{}",
				input.organization, input.domain
			),
			Some(json(&UpdateDomain {
				enrollment: input.enrollment,
			})),
		)
		.await
	})
	.with_on_success_async(|args| async move {
		domains_changed(&args.client, &args.variables.organization).await;
	})
}

/// Emails a code to an address at the domain, which [`confirm_domain`]
/// takes. Needs `domains:manage`. Fails with `invalid_email`,
/// `organization_refused` for an address at another domain,
/// `address_not_allowed`, or `rate_limited`.
pub fn send_domain_code() -> MutationScope<DomainCodeFor, (), ErrorResponse> {
	MutationScope::new(|input: DomainCodeFor| async move {
		act(
			Method::Post,
			format!(
				"/auth/organizations/{}/domains/{}/code",
				input.organization, input.domain
			),
			Some(json(&DomainCode { email: input.email })),
		)
		.await
	})
}

/// Verifies a domain with the code [`send_domain_code`] emailed. Fails with
/// `invalid_code`.
pub fn confirm_domain() -> MutationScope<DomainConfirmation, DomainInfo, ErrorResponse> {
	MutationScope::new(|input: DomainConfirmation| async move {
		request(
			Method::Post,
			format!(
				"/auth/organizations/{}/domains/{}/confirm",
				input.organization, input.domain
			),
			Some(json(&input.confirm)),
		)
		.await
	})
	.with_on_success_async(|args| async move {
		domains_changed(&args.client, &args.variables.organization).await;
	})
}

/// Verifies the organization controls a domain by its DNS `TXT` record,
/// [`DomainInfo::record`]. Needs `domains:manage`. Fails with
/// `domain_unproven` until the record shows, `dns` when the records
/// couldn't be read, or `rate_limited`.
pub fn check_domain_record() -> MutationScope<DomainOf, DomainInfo, ErrorResponse> {
	MutationScope::new(|input: DomainOf| async move {
		request(
			Method::Post,
			format!(
				"/auth/organizations/{}/domains/{}/check",
				input.organization, input.domain
			),
			None,
		)
		.await
	})
	.with_on_success_async(|args| async move {
		domains_changed(&args.client, &args.variables.organization).await;
	})
}

/// Joins one of [`organization_suggestions`]: at once when its domain
/// invites them, and the session works in it; or by asking, when it
/// suggests it. Fails with `organization_refused` when none of its domains
/// offers it to them.
pub fn join_organization() -> MutationScope<Id<Organization>, JoinOutcome, ErrorResponse> {
	MutationScope::new(|organization: Id<Organization>| async move {
		request(
			Method::Post,
			format!("/auth/organizations/{organization}/join"),
			None,
		)
		.await
	})
	.with_on_success_async(|args| async move {
		args.client
			.invalidate_scope(&organization_suggestions())
			.await;
		refresh(&args.client).await;
	})
}

/// One request to join one organization.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestOf {
	/// The organization.
	pub organization: Id<Organization>,
	/// The request.
	pub request: Id<MembershipRequest>,
}

/// Refetches what answering a request to join changes.
async fn request_answered(client: &QueryClient, organization: &Id<Organization>) {
	client
		.invalidate_query(&membership_requests(), organization)
		.await;
	client.invalidate_query(&members(), organization).await;
	refresh(client).await;
}

/// Lets in someone who asked to join, with the default role. Needs
/// `members:manage`.
pub fn accept_membership_request() -> MutationScope<RequestOf, (), ErrorResponse> {
	MutationScope::new(|input: RequestOf| async move {
		act(
			Method::Post,
			format!(
				"/auth/organizations/{}/requests/{}/accept",
				input.organization, input.request
			),
			None,
		)
		.await
	})
	.with_on_success_async(|args| async move {
		request_answered(&args.client, &args.variables.organization).await;
	})
}

/// Turns away someone who asked to join: the organization's domains stop
/// offering it to them. Needs `members:manage`.
pub fn decline_membership_request() -> MutationScope<RequestOf, (), ErrorResponse> {
	MutationScope::new(|input: RequestOf| async move {
		act(
			Method::Post,
			format!(
				"/auth/organizations/{}/requests/{}/decline",
				input.organization, input.request
			),
			None,
		)
		.await
	})
	.with_on_success_async(|args| async move {
		request_answered(&args.client, &args.variables.organization).await;
	})
}

/// The single sign-on [`save_organization_sso`] sets up for an
/// organization.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SsoChange {
	/// The organization.
	pub organization: Id<Organization>,
	/// Its provider, and whether it's on.
	pub save: SaveSsoConnection,
}

/// Refetches an organization's single sign-on after it changed.
async fn sso_changed(client: &QueryClient, organization: &Id<Organization>) {
	client
		.invalidate_query(&organization_sso(), organization)
		.await;
}

/// Sets up an organization's single sign-on, or changes it. Needs
/// `sso:manage` and a fresh sign-in. The server reads the issuer's
/// discovery document first. Fails with `organization_refused` for a
/// missing name or client ID, or an issuer that isn't `https` on the
/// public internet, `sso_issuer` when the discovery document can't be read
/// or doesn't check out, or `step_up_required` or `reauthenticate` without
/// a fresh sign-in. A new issuer or client ID forgets the identities the
/// old one gave.
pub fn save_organization_sso() -> MutationScope<SsoChange, OrganizationSso, ErrorResponse> {
	MutationScope::new(|input: SsoChange| async move {
		request::<OrganizationSso>(
			Method::Post,
			format!("/auth/organizations/{}/sso", input.organization),
			Some(json(&input.save)),
		)
		.await
	})
	.with_on_success(|args| {
		args.client.set_query_data(
			&organization_sso(),
			args.variables.organization,
			args.data.clone(),
		);
	})
}

/// Takes away an organization's single sign-on: its people sign in the
/// other ways the app offers. Needs `sso:manage`.
pub fn remove_organization_sso() -> MutationScope<Id<Organization>, (), ErrorResponse> {
	MutationScope::new(|organization: Id<Organization>| async move {
		act(
			Method::Delete,
			format!("/auth/organizations/{organization}/sso"),
			None,
		)
		.await
	})
	.with_on_success_async(|args| async move {
		sso_changed(&args.client, &args.variables).await;
	})
}

/// Starts a test sign-in through an organization's single sign-on, on or
/// off: the browser goes to its identity provider, and comes back to this
/// page with the outcome `sso_tested`, when [`organization_sso`] says how
/// it went, as the connection's `last_test`. No one signs in. Needs
/// `sso:manage`; fails with `unsupported` in a native app, which tests
/// in a browser, or `not_found` without single sign-on.
pub fn test_organization_sso() -> MutationScope<Id<Organization>, (), ErrorResponse> {
	MutationScope::new(|organization: Id<Organization>| async move {
		let api = api();
		let start = SsoTestStart {
			redirect_to: api.page_path().filter(|path| path.starts_with('/')),
		};
		let redirect: ProviderRedirect = ask(
			&*api,
			Method::Post,
			format!("/auth/organizations/{organization}/sso/test"),
			Some(json(&start)),
		)
		.await?;
		api.go_to(&redirect.url)
	})
}

/// The sign-in policy [`set_organization_policy`] sets for an
/// organization.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyChange {
	/// The organization.
	pub organization: Id<Organization>,
	/// The whole policy, as it should be.
	pub policy: OrganizationPolicy,
}

/// Sets how an organization asks its members to have signed in. Needs
/// `sso:manage` and a fresh sign-in, so it fails with `step_up_required`
/// or `reauthenticate` without one, and `organization_refused` for hours
/// out of range, single sign-on that isn't on, or a policy the person's
/// own session wouldn't meet, saying what to do first.
pub fn set_organization_policy() -> MutationScope<PolicyChange, OrganizationPolicy, ErrorResponse> {
	MutationScope::new(|input: PolicyChange| async move {
		request::<OrganizationPolicy>(
			Method::Post,
			format!("/auth/organizations/{}/policy", input.organization),
			Some(json(&input.policy)),
		)
		.await
	})
	.with_on_success_async(|args| async move {
		args.client.set_query_data(
			&organization_policy(),
			args.variables.organization,
			args.data.clone(),
		);
		args.client.invalidate_scope(&organizations()).await;
	})
}

/// Signs in through an organization's single sign-on, by the provider an
/// [`OrganizationNeed::SingleSignOn`](crate::OrganizationNeed::SingleSignOn)
/// names, when its policy asks for it: the browser goes to its identity
/// provider and comes back to this page, the session working in the
/// organization. A native app goes there in the system browser and
/// resolves once it's back. Fails as
/// [`sign_in_with_provider`](super::sign_in_with_provider) does.
pub fn sign_in_through_organization() -> MutationScope<String, (), ErrorResponse> {
	MutationScope::new(|provider: String| async move {
		let api = api();
		let start = StartProvider {
			provider,
			redirect_to: api.page_path().filter(|path| path.starts_with('/')),
			prompt: None,
		};
		api.start_provider(start, false).await
	})
	.with_on_success_async(|args| async move {
		args.client.invalidate_scope(&super::session()).await;
		refresh(&args.client).await;
	})
}

/// Makes the token an organization's identity provider syncs its
/// directory with, setting the directory up if it has none. Needs
/// `sso:manage` and a fresh sign-in, so it fails with `step_up_required` or
/// `reauthenticate` without one. The token is in the answer this once; an
/// older one stops working at once.
pub fn create_directory_token() -> MutationScope<Id<Organization>, DirectoryToken, ErrorResponse> {
	MutationScope::new(|organization: Id<Organization>| async move {
		request::<DirectoryToken>(
			Method::Post,
			format!("/auth/organizations/{organization}/directory/token"),
			None,
		)
		.await
	})
	.with_on_success(|args| {
		args.client.set_query_data(
			&organization_directory(),
			args.variables,
			args.data.directory.clone(),
		);
	})
}

/// Turns off an organization's directory sync: its token stops working,
/// and the people it added keep their accounts and memberships. Needs
/// `sso:manage`.
pub fn remove_directory() -> MutationScope<Id<Organization>, (), ErrorResponse> {
	MutationScope::new(|organization: Id<Organization>| async move {
		act(
			Method::Delete,
			format!("/auth/organizations/{organization}/directory"),
			None,
		)
		.await
	})
	.with_on_success_async(|args| async move {
		args.client
			.invalidate_query(&organization_directory(), &args.variables)
			.await;
	})
}

/// The setup link [`create_setup_link`] makes for an organization.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupLinkFor {
	/// The organization.
	pub organization: Id<Organization>,
	/// Who it's for, and what it sets up.
	pub create: CreateSetupLink,
}

/// Makes a setup link for an organization's IT admin, emailed to
/// [`CreateSetupLink::email`] when there is one, in place of its older
/// link, which stops working at once. Needs `sso:manage` and a fresh
/// sign-in, so it fails with `step_up_required` or `reauthenticate`
/// without one. The link's address is in the answer this once. Fails with
/// `organization_refused` when it sets up nothing or a part the server
/// can't, `invalid_email`, `address_not_allowed`, or `rate_limited`.
pub fn create_setup_link() -> MutationScope<SetupLinkFor, SetupLinkMade, ErrorResponse> {
	MutationScope::new(|input: SetupLinkFor| async move {
		request::<SetupLinkMade>(
			Method::Post,
			format!("/auth/organizations/{}/setup-link", input.organization),
			Some(json(&input.create)),
		)
		.await
	})
	.with_on_success(|args| {
		args.client.set_query_data(
			&setup_link(),
			args.variables.organization,
			Some(args.data.setup.clone()),
		);
	})
}

/// Ends an organization's setup link: it stops working at once, even for
/// whoever opened it. Needs `sso:manage`.
pub fn revoke_setup_link() -> MutationScope<Id<Organization>, (), ErrorResponse> {
	MutationScope::new(|organization: Id<Organization>| async move {
		act(
			Method::Delete,
			format!("/auth/organizations/{organization}/setup-link"),
			None,
		)
		.await
	})
	.with_on_success(|args| {
		args.client
			.set_query_data(&setup_link(), args.variables, None);
	})
}

/// Opens the setup link an owner sent, by its `setup` parameter, for the
/// signed-in person, who alone may use it from then on, to set up what it
/// covers without joining. Opening it again is fine. Fails with
/// `not_found` when the link is wrong, ended, or expired, and
/// `organization_refused` when someone else opened it, or it was sent to
/// an address they haven't confirmed.
pub fn claim_setup_link() -> MutationScope<String, SetupAccess, ErrorResponse> {
	MutationScope::new(|token: String| async move {
		request::<SetupAccess>(
			Method::Post,
			"/auth/setup/claim".into(),
			Some(json(&SetupToken { token })),
		)
		.await
	})
	.with_on_success(|args| {
		let access = args.data.organization.clone();
		args.client
			.update_query_data(&setup_invitation(), args.variables.clone(), |known| {
				known.map(|invitation| SetupInvitation {
					claimed: true,
					yours: true,
					access: Some(access),
					..invitation
				})
			});
	})
}

/// Says the signed-in person is done setting up an organization with its
/// setup link, which ends it. Fails with `not_found` when they hold none
/// for it.
pub fn finish_setup() -> MutationScope<Id<Organization>, (), ErrorResponse> {
	MutationScope::new(|organization: Id<Organization>| async move {
		act(
			Method::Post,
			format!("/auth/organizations/{organization}/setup/finish"),
			None,
		)
		.await
	})
}

/// Where someone signs in whose address is the one given: its
/// organization's single sign-on, when the address is at a domain one
/// proved by DNS and its sign-on is on; `None` otherwise. Start it with
/// [`start_provider`](super::start_provider) and the route's provider.
/// Works signed out.
pub fn sso_lookup() -> MutationScope<String, Option<SsoRoute>, ErrorResponse> {
	MutationScope::new(|email: String| async move {
		request(
			Method::Post,
			"/auth/sso/lookup".into(),
			Some(json(&SsoLookup { email })),
		)
		.await
	})
}

/// Has the session work in another organization, or in none. The active
/// organization query holds the answer at once; the app's own queries that
/// depend on it should key on its ID.
pub fn choose_organization()
-> MutationScope<Option<Id<Organization>>, Option<ActiveOrganization>, ErrorResponse> {
	MutationScope::new(|organization: Option<Id<Organization>>| async move {
		request::<Option<ActiveOrganization>>(
			Method::Post,
			"/auth/session/organization".into(),
			Some(json(&ChooseOrganization {
				organization_id: organization,
			})),
		)
		.await
	})
	.with_on_success_async(|args| async move {
		args.client
			.set_query_data(&active_organization(), (), args.data.clone());
		// A step-up or sign-in that let the session in changes what the
		// others ask too.
		args.client.invalidate_scope(&organizations()).await;
	})
}

/// The reads' HTTP side, which every client but the server's shares.
pub(super) mod remote {
	use super::*;

	pub(in super::super) async fn organizations<A: Api + ?Sized>(
		api: &A,
	) -> Result<Vec<OrganizationInfo>, ErrorResponse> {
		ask(api, Method::Get, "/auth/organizations".into(), None).await
	}

	pub(in super::super) async fn active_organization<A: Api + ?Sized>(
		api: &A,
	) -> Result<Option<ActiveOrganization>, ErrorResponse> {
		ask(api, Method::Get, "/auth/session/organization".into(), None).await
	}

	pub(in super::super) async fn members<A: Api + ?Sized>(
		api: &A,
		organization: Id<Organization>,
	) -> Result<Vec<MemberInfo>, ErrorResponse> {
		let path = format!("/auth/organizations/{organization}/members");
		ask(api, Method::Get, path, None).await
	}

	pub(in super::super) async fn organization_invitations<A: Api + ?Sized>(
		api: &A,
		organization: Id<Organization>,
	) -> Result<Vec<InvitationInfo>, ErrorResponse> {
		let path = format!("/auth/organizations/{organization}/invitations");
		ask(api, Method::Get, path, None).await
	}

	pub(in super::super) async fn organization_roles<A: Api + ?Sized>(
		api: &A,
	) -> Result<Vec<RoleInfo>, ErrorResponse> {
		ask(api, Method::Get, "/auth/organizations/roles".into(), None).await
	}

	pub(in super::super) async fn organization_domains<A: Api + ?Sized>(
		api: &A,
		organization: Id<Organization>,
	) -> Result<Vec<DomainInfo>, ErrorResponse> {
		let path = format!("/auth/organizations/{organization}/domains");
		ask(api, Method::Get, path, None).await
	}

	pub(in super::super) async fn organization_sso<A: Api + ?Sized>(
		api: &A,
		organization: Id<Organization>,
	) -> Result<OrganizationSso, ErrorResponse> {
		let path = format!("/auth/organizations/{organization}/sso");
		ask(api, Method::Get, path, None).await
	}

	pub(in super::super) async fn organization_policy<A: Api + ?Sized>(
		api: &A,
		organization: Id<Organization>,
	) -> Result<OrganizationPolicy, ErrorResponse> {
		let path = format!("/auth/organizations/{organization}/policy");
		ask(api, Method::Get, path, None).await
	}

	pub(in super::super) async fn organization_directory<A: Api + ?Sized>(
		api: &A,
		organization: Id<Organization>,
	) -> Result<OrganizationDirectory, ErrorResponse> {
		let path = format!("/auth/organizations/{organization}/directory");
		ask(api, Method::Get, path, None).await
	}

	pub(in super::super) async fn membership_requests<A: Api + ?Sized>(
		api: &A,
		organization: Id<Organization>,
	) -> Result<Vec<MembershipRequestInfo>, ErrorResponse> {
		let path = format!("/auth/organizations/{organization}/requests");
		ask(api, Method::Get, path, None).await
	}

	pub(in super::super) async fn organization_suggestions<A: Api + ?Sized>(
		api: &A,
	) -> Result<Vec<OrganizationSuggestion>, ErrorResponse> {
		ask(
			api,
			Method::Get,
			"/auth/organizations/suggestions".into(),
			None,
		)
		.await
	}

	pub(in super::super) async fn my_invitations<A: Api + ?Sized>(
		api: &A,
	) -> Result<Vec<PendingInvitation>, ErrorResponse> {
		ask(api, Method::Get, "/auth/invitations".into(), None).await
	}

	pub(in super::super) async fn setup_link<A: Api + ?Sized>(
		api: &A,
		organization: Id<Organization>,
	) -> Result<Option<SetupLinkInfo>, ErrorResponse> {
		let path = format!("/auth/organizations/{organization}/setup-link");
		ask(api, Method::Get, path, None).await
	}

	pub(in super::super) async fn setup_invitation<A: Api + ?Sized>(
		api: &A,
		token: String,
	) -> Result<SetupInvitation, ErrorResponse> {
		let body = json(&SetupToken { token });
		ask(api, Method::Post, "/auth/setup/lookup".into(), Some(body)).await
	}

	pub(in super::super) async fn invitation<A: Api + ?Sized>(
		api: &A,
		token: String,
	) -> Result<PendingInvitation, ErrorResponse> {
		let body = json(&InvitationToken { token });
		ask(
			api,
			Method::Post,
			"/auth/invitations/link".into(),
			Some(body),
		)
		.await
	}
}
