//! Operators and organizations: an app's support staff, or the platform
//! hosting it, look organizations up, see who's in them and how they sign
//! in, and fix what their owners can't: change a member's role, such as
//! making someone an owner after the last one left, take someone out, make
//! or end the setup link for their IT admin, and delete one. Every change
//! needs the operator to have proved who they are recently, as for
//! accounts, and names them on the audit trail. Operators can't change
//! their own memberships, so working as an operator never makes them an
//! organization's owner.

use leptoskit_db::Id;

use super::policy::policy_of;
use crate::Account;
use crate::AuthError;
use crate::CreateSetupLink;
use crate::MemberInfo;
use crate::Operator;
use crate::Organization;
use crate::OrganizationOverview;
use crate::OrganizationSummary;
use crate::PlatformOperation;
use crate::RequestInfo;
use crate::Result;
use crate::SetupLinkMade;
use crate::SetupParts;

/// The most organizations one search lists.
const SEARCH_LIMIT: u64 = 50;

/// What an operator changing their own membership is told.
const OWN_MEMBERSHIP: &str =
	"operators can't change their own membership: ask one of the organization's owners";

impl Operator {
	/// Organizations whose name or slug contains `query`, ignoring case,
	/// or the organization whose ID it is; the newest when it's empty. 50
	/// at most, newest first. `before`, the last organization the previous
	/// page listed, reads the next page.
	///
	/// # Errors
	///
	/// [`AuthError::Unsupported`] when the app has no organizations; when
	/// the database fails.
	pub async fn search_organizations(
		&self,
		query: &str,
		before: Option<Id<Organization>>,
	) -> Result<Vec<OrganizationSummary>> {
		self.permits(PlatformOperation::Read)?;
		let auth = self.auth();
		auth.organization_options()?;
		let db = &auth.inner.db;
		let query = query.trim();

		// IDs are made in time order, so they page by when an organization
		// was made.
		let rows = if let Ok(id) = Id::<Organization>::parse(query) {
			match before {
				Some(_) => Vec::new(),
				None => Organization::find(db, id).await?.into_iter().collect(),
			}
		} else {
			let mut found = Organization::query();

			if !query.is_empty() {
				// `%` and `\` would change what the pattern means; `_` only
				// widens it.
				let needle: String = query
					.chars()
					.filter(|character| !matches!(character, '%' | '\\'))
					.collect();
				let pattern = format!("%{needle}%");
				found = found.filter(|row| row.name.ilike(&pattern) | row.slug.ilike(&pattern));
			}

			if let Some(before) = before {
				found = found.filter(|row| row.id.lt(before));
			}

			found
				.order_by(|row| row.id.desc())
				.limit(SEARCH_LIMIT)
				.all(db)
				.await?
		};

		let mut list = Vec::with_capacity(rows.len());

		for row in rows {
			list.push(OrganizationSummary {
				members: auth.member_count(row.id).await?,
				id: row.id,
				slug: row.slug,
				name: row.name,
				image_url: row.image_url,
				created_at: row.created_at,
			});
		}

		Ok(list)
	}

	/// Everything about `organization` an operator sees: who's in it,
	/// who's invited, its domains, how its people sign in, and its setup
	/// link.
	///
	/// # Errors
	///
	/// [`AuthError::NotFound`] when there's no such organization;
	/// [`AuthError::Unsupported`] when the app has none; when the database
	/// fails.
	pub async fn organization_overview(
		&self,
		organization: Id<Organization>,
	) -> Result<OrganizationOverview> {
		self.permits(PlatformOperation::Read)?;
		let auth = self.auth();
		auth.organization_options()?;
		let row = Organization::find(&auth.inner.db, organization)
			.await?
			.ok_or(AuthError::NotFound)?;

		#[cfg(feature = "oauth")]
		let sso = auth.sso_connection(organization).await?;
		#[cfg(not(feature = "oauth"))]
		let sso = None;
		#[cfg(feature = "scim")]
		let directory = auth.directory_info(organization).await?;
		#[cfg(not(feature = "scim"))]
		let directory = None;

		Ok(OrganizationOverview {
			members: auth.members_of(organization, self.account()).await?,
			invitations: auth.invitations_to(organization).await?,
			domains: auth.domains_of(organization).await?,
			policy: policy_of(&row),
			sso,
			directory,
			setup_link: auth.current_link(organization).await?,
			offers: SetupParts {
				domains: true,
				sso: cfg!(feature = "oauth"),
				directory: cfg!(feature = "scim"),
			},
			id: row.id,
			slug: row.slug,
			name: row.name,
			image_url: row.image_url,
			created_at: row.created_at,
		})
	}

	/// Gives `account` the role `role` in `organization`, such as `owner`
	/// when its last owner left. Its last owner keeps theirs.
	///
	/// # Errors
	///
	/// [`AuthError::OrganizationRefused`] for a role the app doesn't have,
	/// or one that would leave it with no owner;
	/// [`AuthError::OperatorRefused`] for the operator's own membership;
	/// [`AuthError::StepUpRequired`] or [`AuthError::Reauthenticate`] until
	/// the operator proves who they are again;
	/// [`AuthError::NotFound`] when `account` isn't in it; the app's
	/// [`OnOrganization`](crate::OnOrganization) hook's refusal; when the
	/// database fails.
	pub async fn set_member_role(
		&self,
		organization: Id<Organization>,
		account: Id<Account>,
		role: &str,
		request: &RequestInfo,
	) -> Result<MemberInfo> {
		let auth = self.auth();
		let options = auth.organization_options()?;
		let role = role.trim();

		if !options.knows(role) {
			return Err(AuthError::organization_refused(
				"that isn't a role this app has",
			));
		}

		let request = self.may_manage(account, request).await?;
		let (row, theirs) = auth.membership_of(account, organization).await?;
		auth.change_role(&row, &theirs, role, self.account(), &request)
			.await?;
		auth.members_of(organization, self.account())
			.await?
			.into_iter()
			.find(|member| member.account_id == account)
			.ok_or(AuthError::NotFound)
	}

	/// Takes `account` out of `organization`: its sessions working in it
	/// stop. Its last owner stays.
	///
	/// # Errors
	///
	/// As [`Operator::set_member_role`].
	pub async fn remove_member(
		&self,
		organization: Id<Organization>,
		account: Id<Account>,
		request: &RequestInfo,
	) -> Result<()> {
		let auth = self.auth();
		auth.organization_options()?;
		let request = self.may_manage(account, request).await?;
		let (row, theirs) = auth.membership_of(account, organization).await?;
		auth.remove_from(&row, &theirs, self.account(), &request)
			.await
	}

	/// Makes a setup link for `organization`'s IT admin, as its owners may,
	/// and emails it to [`CreateSetupLink::email`] when there is one. The
	/// link and its email name the app, not the operator. It replaces the
	/// organization's older link.
	///
	/// # Errors
	///
	/// [`AuthError::NotFound`] when there's no such organization;
	/// [`AuthError::StepUpRequired`] or [`AuthError::Reauthenticate`] until
	/// the operator proves who they are again; as
	/// [`Auth::create_setup_link`](crate::Auth::create_setup_link).
	pub async fn create_setup_link(
		&self,
		organization: Id<Organization>,
		new: &CreateSetupLink,
		request: &RequestInfo,
	) -> Result<SetupLinkMade> {
		let auth = self.auth();
		let address = auth.checked_setup_link(new)?;
		let request = self
			.may_do(PlatformOperation::ManageSetupLinks, request)
			.await?;
		let row = Organization::find(&auth.inner.db, organization)
			.await?
			.ok_or(AuthError::NotFound)?;
		auth.make_setup_link(&row, new.parts, address, None, &request)
			.await
	}

	/// Ends `organization`'s setup link before it expires.
	///
	/// # Errors
	///
	/// [`AuthError::NotFound`] when it has none; as
	/// [`Operator::create_setup_link`].
	pub async fn revoke_setup_link(
		&self,
		organization: Id<Organization>,
		request: &RequestInfo,
	) -> Result<()> {
		let auth = self.auth();
		auth.organization_options()?;
		let request = self
			.may_do(PlatformOperation::ManageSetupLinks, request)
			.await?;
		let row = Organization::find(&auth.inner.db, organization)
			.await?
			.ok_or(AuthError::NotFound)?;
		auth.end_link(
			self.account(),
			&row,
			None,
			crate::EventKind::SetupLinkRevoked,
			&request,
		)
		.await
	}

	/// Deletes `organization`, with its memberships, invitations, and
	/// setup: the app's rows that point at it go as their foreign keys say,
	/// once its [`OnOrganization`](crate::OnOrganization) hook agrees.
	///
	/// # Errors
	///
	/// [`AuthError::NotFound`] when there's no such organization;
	/// [`AuthError::StepUpRequired`] or [`AuthError::Reauthenticate`] until
	/// the operator proves who they are again; the hook's refusal; when the
	/// database fails.
	pub async fn delete_organization(
		&self,
		organization: Id<Organization>,
		request: &RequestInfo,
	) -> Result<()> {
		let auth = self.auth();
		auth.organization_options()?;
		let request = self
			.may_do(PlatformOperation::DeleteOrganization, request)
			.await?;
		let row = Organization::find(&auth.inner.db, organization)
			.await?
			.ok_or(AuthError::NotFound)?;
		auth.delete_organization_by(&row, self.account(), &request)
			.await
	}

	/// Checks the operator may change `account`'s membership now: never
	/// their own.
	async fn may_manage(&self, account: Id<Account>, request: &RequestInfo) -> Result<RequestInfo> {
		if Some(account) == self.account() {
			return Err(AuthError::OperatorRefused(OWN_MEMBERSHIP));
		}

		self.may_do(PlatformOperation::ManageMembers, request).await
	}
}
