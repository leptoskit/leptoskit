//! Who is calling, the organisations they're in, and who else is in them:
//! `whoami`, organisations, members, and invitations.
//!
//! Organisations are named by slug in every argument, and the server finds
//! them again in the database for each call: a caller sees an organisation
//! only when they're in it, or, for a token, when it's the token's own. Any
//! other slug, including one that exists, answers "not found".

use leptoskit_db::Timestamp;
use leptoskit_rpc as rpc;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;
use uuid::Uuid;

use crate::access::Role;
use crate::access::TokenScope;
use crate::project_access::ProjectGrant;

/// How the caller reached the cloud.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Via {
	/// A browser session, or a native app's session token.
	Web,
	/// The CLI, signed in with the device flow.
	Cli,
	/// An API token.
	Token,
}

/// An organisation, as one caller sees it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OrganizationSummary {
	pub id: Uuid,
	pub slug: String,
	pub name: String,
	/// The plan it is on, such as `hobby`.
	pub plan: String,
	/// Whether it is someone's personal organisation.
	pub personal: bool,
	/// The caller's role in it. A token has the role of the person it acts
	/// for, narrowed by its scopes.
	pub role: Role,
	/// Its logo's address on the control plane, when it has one
	/// ([`crate::pictures::address`]). A personal organisation's is its
	/// person's picture.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub picture: Option<String>,
}

/// The API token a call came with: never its secret.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CallerToken {
	pub id: Uuid,
	pub name: String,
	/// The non-secret part of its value, `lkc_<prefix>_…`.
	pub prefix: String,
	/// The organisation it belongs to.
	pub organization: String,
	/// The one project it may touch, when it is bound to one.
	pub project: Option<String>,
	pub scopes: Vec<TokenScope>,
	pub expires_at: Timestamp,
}

const fn default_true() -> bool {
	true
}

#[allow(
	clippy::trivially_copy_pass_by_ref,
	reason = "serde skip_serializing_if signature"
)]
const fn is_true(value: &bool) -> bool {
	*value
}

/// Who is calling.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WhoAmI {
	/// The person: the one signed in, or the one a token acts for.
	pub account: Uuid,
	/// Their primary verified address, for a person signed in themselves.
	pub email: Option<String>,
	pub via: Via,
	/// Whether they run the cloud itself. Always `false` for a token.
	pub operator: bool,
	/// Whether the caller is admitted to create and use cloud resources.
	/// Always `true` when invite-only mode is off, for operators, for tokens,
	/// and for invited accounts; `false` for signed-in uninvited accounts on
	/// an invite-only cloud until they redeem an invite code or accept an
	/// organisation invitation.
	#[serde(default = "default_true", skip_serializing_if = "is_true")]
	pub admitted: bool,
	/// Whether the caller is on the waitlist and not yet let in. Only ever
	/// `true` for a signed-in person who isn't admitted.
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub waitlisted: bool,
	/// The organisations the caller can see, with their role in each.
	pub organizations: Vec<OrganizationSummary>,
	/// The token, when the call came with one.
	pub token: Option<CallerToken>,
	/// For a person, how many unpaid organisations they may make and have
	/// made, when the cloud limits it: New organisation says so before a
	/// press is refused.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub organization_room: Option<OrganizationRoom>,
}

/// How many organisations one person may make without a paid subscription
/// (on the starting plan or by grant), their personal one included, and how
/// many they have.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OrganizationRoom {
	/// The most they may have.
	pub limit: u64,
	/// How many they have that count.
	pub made: u64,
	/// The starting plan, by name: "Hobby".
	pub plan: String,
	/// Whether this cloud sells subscriptions, which a paid organisation
	/// doesn't count against.
	pub sells: bool,
}

impl OrganizationRoom {
	/// Whether another would be refused.
	#[must_use]
	pub const fn full(&self) -> bool {
		self.made >= self.limit
	}

	/// The limit reached, as the console and a refused
	/// `create_organization` both say it: "you've made 3 of the 3
	/// organisations one person may make without a paid subscription"
	/// where the cloud sells subscriptions, "… one person may make" where
	/// it sells none.
	#[must_use]
	pub fn at_limit(&self) -> String {
		let organizations = if self.limit == 1 {
			"organisation"
		} else {
			"organisations"
		};

		// Where the cloud sells none, every one counts: a subscription isn't
		// a way past it.
		let unless = if self.sells {
			" without a paid subscription"
		} else {
			""
		};

		format!(
			"you've made {} of the {} {organizations} one person may make{unless}",
			self.made, self.limit
		)
	}

	/// What counts: "your personal one included, each one on the Hobby
	/// plan or a granted plan".
	#[must_use]
	pub fn counted(&self) -> String {
		format!(
			"your personal one included, each one on the {} plan or a granted plan",
			self.plan
		)
	}

	/// What makes room, and where; for an `operator`, where the limit is
	/// set too.
	#[must_use]
	pub fn way_on(&self, operator: bool) -> String {
		format!(
			"delete one you made and no longer need (the console's Organisation settings for it \
			 has Delete, once its projects are gone), or {}",
			self.or_else(operator)
		)
	}

	/// The way on besides deleting one: "start a subscription for one of
	/// them in its Billing", "raise `limits.organizations` of the Hobby
	/// plan in this cloud's price catalogue" (for an `operator`), or "ask
	/// this cloud's operators to raise the limit".
	#[must_use]
	pub fn or_else(&self, operator: bool) -> String {
		if self.sells {
			"start a subscription for one of them in its Billing".to_owned()
		} else if operator {
			format!(
				"raise `limits.organizations` of the {} plan in this cloud's price catalogue",
				self.plan
			)
		} else {
			"ask this cloud's operators to raise the limit".to_owned()
		}
	}
}

/// Someone in an organisation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Member {
	pub account: Uuid,
	/// Their primary verified address, when they have one.
	pub email: Option<String>,
	pub role: Role,
	pub joined_at: Timestamp,
	/// Their picture's address on the control plane, when they have one:
	/// their personal organisation's logo.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub picture: Option<String>,
}

/// An invitation that hasn't been accepted, revoked, or let expire. Never
/// its link.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PendingInvitation {
	pub id: Uuid,
	pub email: String,
	pub role: Role,
	pub invited_by: Uuid,
	pub expires_at: Timestamp,
	pub created_at: Timestamp,
	/// The roles on projects it comes with, by the project's slug.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub projects: Vec<ProjectGrant>,
}

/// Who is calling: the person, how they reached the cloud, the
/// organisations they can see with their role in each, and a token's
/// scopes.
///
/// # Errors
///
/// `Unauthorized` for a caller who isn't signed in.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "account")]
#[rpc::query]
pub async fn whoami(cx: &rpc::QueryCx) -> rpc::Result<WhoAmI> {
	crate::server::account::whoami(cx).await
}

/// The organisations the caller can see: every one a person is in, or a
/// token's own.
///
/// # Errors
///
/// `Unauthorized` for a caller who isn't signed in.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "account")]
#[rpc::query]
pub async fn organizations(cx: &rpc::QueryCx) -> rpc::Result<Vec<OrganizationSummary>> {
	crate::server::account::organizations(cx).await
}

/// Makes an organisation, with the caller as its owner. Only a person may:
/// a token belongs to an organisation already.
///
/// # Arguments
///
/// - `slug`: what `/<org>` will call it: 3 to 40 lower-case letters, digits,
///   and hyphens, starting with a letter.
/// - `name`: what the console shows.
///
/// # Errors
///
/// `Invalid` for a slug or name that breaks the rules or is reserved,
/// `Conflict` (`slug_taken`) when the slug is in use, `Forbidden` for a token
/// or an uninvited account on an invite-only cloud.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "account")]
#[rpc::mutation]
pub async fn create_organization(
	cx: &rpc::MutationCx,
	slug: String,
	name: String,
) -> rpc::Result<OrganizationSummary> {
	crate::server::account::create_organization(cx, slug, name).await
}

/// Changes an organisation's slug, its name, or both. For a personal
/// organisation the slug is the person's username. Giving what it has
/// already changes nothing.
///
/// The old slug is free for anyone at once, and nothing redirects from it:
/// console addresses, `--org` and `[cloud] organization` must use the new
/// one. Environments already placed keep their hostnames.
///
/// # Arguments
///
/// - `organization`: its slug now.
/// - `slug`: the new slug, by [`create_organization`]'s rules.
/// - `name`: the new name. At least one of the two is given.
///
/// # Errors
///
/// `Forbidden` unless the caller is a person who owns the organisation;
/// `Invalid` for a slug or name that breaks the rules or is reserved, or
/// neither given (`nothing_to_change`); `Conflict` (`slug_taken`) when the
/// slug is in use, and (`deployment_in_flight`) while one of its
/// deployments is queued, building, or rolling out and the slug would
/// change.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "account")]
#[rpc::mutation]
pub async fn rename_organization(
	cx: &rpc::MutationCx,
	organization: String,
	#[serde(default)] slug: Option<String>,
	#[serde(default)] name: Option<String>,
) -> rpc::Result<OrganizationSummary> {
	crate::server::account::rename_organization(cx, &organization, slug, name).await
}

/// Gives an organisation a logo, in place of any it had. For a personal
/// organisation, it is its person's picture. A new logo has a new address,
/// and the old one stops answering.
///
/// # Arguments
///
/// - `png`: the picture, in base64: a PNG, square, 32 to 512 pixels a side,
///   and at most 256 KiB. The console makes one from whatever is picked.
///
/// # Errors
///
/// `Forbidden` unless the caller is a person who owns the organisation;
/// `Invalid` (`invalid_picture`) for anything but such a PNG.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "account")]
#[rpc::mutation(rate_limit = 30 / 1h, max_body = 400KiB)]
pub async fn set_organization_picture(
	cx: &rpc::MutationCx,
	organization: String,
	png: String,
) -> rpc::Result<OrganizationSummary> {
	crate::server::pictures::set_organization_picture(cx, &organization, &png).await
}

/// Takes an organisation's logo away, so its first letter shows instead.
/// One without a logo stays as it is.
///
/// # Errors
///
/// `Forbidden` unless the caller is a person who owns the organisation.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "account")]
#[rpc::mutation(rate_limit = 30 / 1h)]
pub async fn remove_organization_picture(
	cx: &rpc::MutationCx,
	organization: String,
) -> rpc::Result<OrganizationSummary> {
	crate::server::pictures::remove_organization_picture(cx, &organization).await
}

/// Everyone in an organisation, with their role.
///
/// # Errors
///
/// `NotFound` for an organisation the caller can't see; `Forbidden` for a
/// contributor, who sees the projects they work on and not who else is in
/// it.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "account")]
#[rpc::query]
pub async fn members(cx: &rpc::QueryCx, organization: String) -> rpc::Result<Vec<Member>> {
	crate::server::account::members(cx, &organization).await
}

/// Emails `email` a link that adds them to the organisation with `role`,
/// once they sign in with that address. The link works once and lasts
/// seven days. Inviting the same address again replaces the earlier link.
///
/// # Arguments
///
/// - `role`: what they'll be in the organisation. A `contributor` sees only the
///   projects they're given.
/// - `projects`: the projects they're given a role on when they accept, each by
///   its slug.
///
/// # Errors
///
/// `Forbidden` unless the caller manages members (and, to invite an owner,
/// is one); `Invalid` for an address that isn't one, or a project named
/// twice; `NotFound` (`project_not_found`) for a project the organisation
/// doesn't have; `Conflict` (`already_reaches`) for a role on a project
/// that `role` gives on every one.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "account")]
#[rpc::mutation]
pub async fn invite_member(
	cx: &rpc::MutationCx,
	organization: String,
	email: String,
	role: Role,
	#[serde(default)] projects: Vec<ProjectGrant>,
) -> rpc::Result<PendingInvitation> {
	crate::server::account::invite_member(cx, &organization, email, role, projects).await
}

/// Accepts an invitation with the token from its link, as the signed-in
/// person, who must have verified the invited address. Accepting twice
/// answers the same.
///
/// # Errors
///
/// `NotFound` (`invitation_invalid`) for a token that is unknown, revoked,
/// expired, or used by someone else; `Forbidden` (`wrong_email`) when the
/// caller hasn't verified the invited address.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "account")]
#[rpc::mutation]
pub async fn accept_invitation(
	cx: &rpc::MutationCx,
	token: String,
) -> rpc::Result<OrganizationSummary> {
	crate::server::account::accept_invitation(cx, token).await
}

/// Redeems an invite code (`lki_…`) to admit the signed-in person to an
/// invite-only cloud and create their personal organisation. Redeeming the
/// same code again as the same person answers the same.
///
/// # Errors
///
/// `NotFound` (`invite_invalid`) for a code that is malformed, unknown,
/// revoked, expired, or has no remaining uses; `Forbidden` (`wrong_email`)
/// when the invite is restricted to a different verified primary email
/// address; `Forbidden` (`person_required`) for an API token; `Conflict`
/// (`plan_not_applied`) when the caller is already admitted and the invite
/// carries a plan that cannot be applied over their live non-trial grant or
/// running subscription.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "account")]
#[rpc::mutation]
pub async fn redeem_cloud_invite(
	cx: &rpc::MutationCx,
	code: String,
) -> rpc::Result<OrganizationSummary> {
	Box::pin(crate::server::account::redeem_cloud_invite(cx, code)).await
}

/// Where the caller stands on an invite-only cloud's waitlist.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WaitlistPlace {
	/// Whether they are in: an operator let them in, they redeemed an
	/// invite, or they joined an organisation. Once in, there is nothing to
	/// wait for.
	pub admitted: bool,
	/// When they joined the waitlist; `None` for someone who is in without
	/// having joined it.
	pub joined_at: Option<Timestamp>,
}

/// Puts the signed-in person on an invite-only cloud's waitlist, for an
/// operator to let them in. Joining again answers the same place, and a
/// person who is in already is told so.
///
/// # Errors
///
/// `Conflict` (`waitlist_closed`) when the cloud isn't invite-only;
/// `Forbidden` (`email_required`) without a verified email address, where
/// they hear they're in; `Forbidden` (`person_required`) for an API token.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "account")]
#[rpc::mutation]
pub async fn join_waitlist(cx: &rpc::MutationCx) -> rpc::Result<WaitlistPlace> {
	crate::server::waitlist::join_waitlist(cx).await
}

/// The invitations waiting for an answer.
///
/// # Errors
///
/// `Forbidden` unless the caller manages members.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "account")]
#[rpc::query]
pub async fn invitations(
	cx: &rpc::QueryCx,
	organization: String,
) -> rpc::Result<Vec<PendingInvitation>> {
	crate::server::account::invitations(cx, &organization).await
}

/// Revokes a pending invitation: its link stops working at once.
///
/// # Errors
///
/// `NotFound` for an invitation that isn't this organisation's, or isn't
/// pending.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "account")]
#[rpc::mutation]
pub async fn revoke_invitation(
	cx: &rpc::MutationCx,
	organization: String,
	invitation: Uuid,
) -> rpc::Result<()> {
	crate::server::account::revoke_invitation(cx, &organization, invitation).await
}

/// Changes a member's role. Changing it to the role they have changes
/// nothing.
///
/// # Errors
///
/// `Forbidden` unless the caller manages members, and owns the organisation
/// when the change involves the owner role; `Conflict` (`last_owner`) when
/// it would leave the organisation without an owner.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "account")]
#[rpc::mutation]
pub async fn set_member_role(
	cx: &rpc::MutationCx,
	organization: String,
	account: Uuid,
	role: Role,
) -> rpc::Result<()> {
	crate::server::account::set_member_role(cx, &organization, account, role).await
}

/// Removes someone from the organisation, and revokes the tokens they
/// made in it. Anyone may remove themselves.
///
/// # Errors
///
/// As [`set_member_role`].
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "account")]
#[rpc::mutation]
pub async fn remove_member(
	cx: &rpc::MutationCx,
	organization: String,
	account: Uuid,
) -> rpc::Result<()> {
	crate::server::account::remove_member(cx, &organization, account).await
}
