//! Organizations: groups of people who share the app's things, such as a
//! company's workspace. Each member has a role, which says what they may
//! do there; an owner may do everything, and every organization keeps at
//! least one. People make organizations, invite others by email, and
//! choose the one their session works in, which the app scopes what it
//! shows by.
//!
//! An organization's email domains, once proven, let people with an
//! address there join it, or ask to: see the `domains` module.
//!
//! The tables are always there; the routes and methods need the
//! `organizations` feature and [`AuthBuilder::organizations`](crate::AuthBuilder::organizations).

#![cfg_attr(
	not(feature = "organizations"),
	allow(dead_code, reason = "without the feature, only the options are used")
)]

use std::collections::BTreeMap;
use std::time::Duration;

use crate::ADMIN_ROLE;
use crate::AuthError;
use crate::MANAGE_DOMAINS;
use crate::MANAGE_MEMBERS;
use crate::MANAGE_SSO;
use crate::MEMBER_ROLE;
use crate::OWNER_ROLE;
use crate::READ_MEMBERS;
use crate::Result;
use crate::SETUP_ROLE;
use crate::UPDATE_ORGANIZATION;

#[cfg(feature = "organizations")]
mod domains;
mod rows;
pub use rows::InvitationRow;
pub use rows::OrganizationRows;
pub use rows::organization_rows;
#[cfg(feature = "scim")]
mod scim;
#[cfg(feature = "scim")]
pub use scim::MAX_SCIM_BODY;
#[cfg(feature = "scim")]
pub use scim::SCIM_CONTENT_TYPE;
#[cfg(feature = "scim")]
pub use scim::ScimRequest;

#[cfg(feature = "scim")]
pub use scim::ScimResponse;
#[cfg(feature = "organizations")]
mod operate;
#[cfg(feature = "organizations")]
mod policy;
#[cfg(feature = "organizations")]
mod setup;
#[cfg(all(feature = "organizations", feature = "oauth"))]
#[cfg_attr(
	not(feature = "axum"),
	allow(dead_code, reason = "the provider routes finish the test sign-in")
)]
mod sso;
#[cfg(all(feature = "organizations", feature = "oauth"))]
pub(crate) use sso::SsoProvider;
#[cfg(all(feature = "organizations", feature = "saml"))]
pub(crate) use sso::provider_id;
#[cfg(all(feature = "organizations", feature = "oauth"))]
pub(crate) use sso::strong_amr;

/// The DNS-over-HTTPS resolver that reads a domain's records when it's
/// proven by DNS: Cloudflare's.
pub const CLOUDFLARE_DNS: &str = "https://cloudflare-dns.com/dns-query";

/// How organizations work here, for
/// [`AuthBuilder::organizations`](crate::AuthBuilder::organizations).
/// `[auth.organizations]` in `leptoskit.toml` sets them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrganizationOptions {
	/// Whether people may make organizations themselves. On by default;
	/// off, only the app's code makes them, with
	/// [`Auth::create_organization_for`](crate::Auth::create_organization_for).
	pub self_serve: bool,
	/// The most organizations one person may own and make: 10 by default.
	pub max_owned: u32,
	/// How long an invitation's link works: 7 days by default.
	pub invitation_lifetime: Duration,
	/// The app's page an invitation's link opens, with the invitation's
	/// token as its `invitation` parameter: `/join` by default. The
	/// drop-in screens serve it.
	pub invitation_page: String,
	/// The app's page a setup link opens, with the link's token as its
	/// `setup` parameter: `/setup` by default. The drop-in screens serve
	/// it.
	pub setup_page: String,
	/// The role an invitation gives unless it names another: `member` by
	/// default.
	pub default_role: String,
	/// The app's own roles, and its own permissions for the built-in ones,
	/// such as `billing = ["billing:manage", "members:read"]` or
	/// `member = ["projects:read"]`. `admin` always has
	/// [`UPDATE_ORGANIZATION`], [`MANAGE_MEMBERS`], [`READ_MEMBERS`] and
	/// [`MANAGE_DOMAINS`],
	/// `member` has [`READ_MEMBERS`], and `owner` has every permission
	/// named anywhere, [`MANAGE_SSO`] among them, which no other role has
	/// unless the app gives it. The app's own roles have what it lists and
	/// nothing else: one without [`READ_MEMBERS`], such as a contractor's,
	/// doesn't see who's in the organization.
	pub roles: BTreeMap<String, Vec<String>>,
	/// The DNS-over-HTTPS resolver ([RFC 8484](https://www.rfc-editor.org/rfc/rfc8484))
	/// that reads a domain's `TXT` record when an organization proves it
	/// controls the domain: [`CLOUDFLARE_DNS`] by default.
	/// [`AuthBuilder::domain_records`](crate::AuthBuilder::domain_records)
	/// replaces it.
	pub dns_resolver: String,
}

impl Default for OrganizationOptions {
	fn default() -> Self {
		Self {
			self_serve: true,
			max_owned: 10,
			invitation_lifetime: Duration::from_hours(7 * 24),
			invitation_page: "/join".to_owned(),
			setup_page: "/setup".to_owned(),
			default_role: MEMBER_ROLE.to_owned(),
			roles: BTreeMap::new(),
			dns_resolver: CLOUDFLARE_DNS.to_owned(),
		}
	}
}

impl OrganizationOptions {
	/// Why the options can't work, if they can't.
	pub(crate) fn check(&self) -> Result<()> {
		let problem = |message: String| Err(AuthError::Config(message));

		for (role, permissions) in &self.roles {
			if role == OWNER_ROLE {
				return problem(
					"organization roles can't name `owner`, which already has every permission"
						.to_owned(),
				);
			}

			if role == SETUP_ROLE {
				return problem(
					"organization roles can't name `setup`, which stands for an IT admin with a \
					 setup link"
						.to_owned(),
				);
			}

			if !is_role_name(role) {
				return problem(format!(
					"organization role `{role}` must be lowercase letters, digits, `-` and `_`, \
					 starting with a letter"
				));
			}

			if let Some(permission) = permissions
				.iter()
				.find(|permission| !is_permission(permission))
			{
				return problem(format!(
					"organization permission `{permission}` must look like `projects:write`: \
					 lowercase words joined by `:`"
				));
			}
		}

		if !self.knows(&self.default_role) || self.default_role == OWNER_ROLE {
			return problem(format!(
				"the default organization role `{}` must be `admin`, `member`, or one of the \
				 app's roles",
				self.default_role
			));
		}

		if !self.invitation_page.starts_with('/') || self.invitation_page.starts_with("//") {
			return problem("the invitation page must be a path on the site, such as /join".into());
		}

		if !self.setup_page.starts_with('/') || self.setup_page.starts_with("//") {
			return problem("the setup page must be a path on the site, such as /setup".into());
		}

		if self.invitation_lifetime.is_zero() {
			return problem("invitations must last a while".into());
		}

		if !self.dns_resolver.starts_with("https://") {
			return problem(
				"the DNS resolver must be a DNS-over-HTTPS address, such as \
				 https://cloudflare-dns.com/dns-query"
					.into(),
			);
		}

		Ok(())
	}

	/// Whether `role` is one this app has.
	pub(crate) fn knows(&self, role: &str) -> bool {
		matches!(role, OWNER_ROLE | ADMIN_ROLE | MEMBER_ROLE) || self.roles.contains_key(role)
	}

	/// What `role` may do, sorted. An owner may do everything; one of the
	/// app's own roles, what the app lists for it; and a role the app no
	/// longer has, only see who's there.
	pub(crate) fn permissions(&self, role: &str) -> Vec<String> {
		if role == OWNER_ROLE {
			return self.every_permission();
		}

		let built_in: &[&str] = match role {
			ADMIN_ROLE => &[
				UPDATE_ORGANIZATION,
				MANAGE_MEMBERS,
				READ_MEMBERS,
				MANAGE_DOMAINS,
			],

			own if own != MEMBER_ROLE && self.roles.contains_key(own) => &[],
			_ => &[READ_MEMBERS],
		};

		let mut permissions: Vec<String> = built_in.iter().map(|&known| known.to_owned()).collect();
		permissions.extend(self.roles.get(role).into_iter().flatten().cloned());
		permissions.sort();
		permissions.dedup();
		permissions
	}

	/// Whether `role` may do `permission`.
	pub(crate) fn allows(&self, role: &str, permission: &str) -> bool {
		role == OWNER_ROLE
			|| self
				.permissions(role)
				.iter()
				.any(|known| known == permission)
	}

	/// Every permission named anywhere: the built-in ones and the app's.
	fn every_permission(&self) -> Vec<String> {
		let mut permissions: Vec<String> = [
			UPDATE_ORGANIZATION,
			MANAGE_MEMBERS,
			READ_MEMBERS,
			MANAGE_DOMAINS,
			MANAGE_SSO,
		]
		.iter()
		.map(|&known| known.to_owned())
		.chain(self.roles.values().flatten().cloned())
		.collect();
		permissions.sort();
		permissions.dedup();
		permissions
	}
}

/// Whether `name` may name a role.
fn is_role_name(name: &str) -> bool {
	name.len() <= 64
		&& name.starts_with(|c: char| c.is_ascii_lowercase())
		&& name
			.chars()
			.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

/// Whether `permission` looks like `projects:write`.
fn is_permission(permission: &str) -> bool {
	let mut parts = permission.split(':');
	permission.len() <= 100
		&& parts.clone().count() >= 2
		&& parts.all(|part| {
			!part.is_empty()
				&& part
					.chars()
					.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
		})
}

/// The slug a name makes: lowercase letters and digits, with a dash for
/// each run of anything else, at most 48 characters.
pub(crate) fn slug_from(name: &str) -> String {
	let mut slug = String::new();

	for character in name.chars().flat_map(char::to_lowercase) {
		if character.is_ascii_alphanumeric() {
			slug.push(character);
		} else if !slug.is_empty() && !slug.ends_with('-') {
			slug.push('-');
		}
	}

	let mut slug: String = slug.chars().take(48).collect();

	while slug.ends_with('-') {
		slug.pop();
	}

	slug
}

/// `slug`, if it's one: 2 to 48 lowercase letters, digits and single
/// dashes, starting and ending with a letter or digit.
pub(crate) fn checked_slug(slug: &str) -> Result<String> {
	let slug = slug.trim();
	let valid = (2..=48).contains(&slug.len())
		&& slug
			.chars()
			.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
		&& !slug.starts_with('-')
		&& !slug.ends_with('-')
		&& !slug.contains("--");

	if valid {
		Ok(slug.to_owned())
	} else {
		Err(AuthError::organization_refused(
			"a slug is 2 to 48 lowercase letters, digits and dashes, such as acme-labs",
		))
	}
}

/// `name`, trimmed, if it's one.
pub(crate) fn checked_name(name: &str) -> Result<String> {
	let name = name.trim();

	if name.is_empty() || name.chars().count() > 100 {
		Err(AuthError::InvalidName)
	} else {
		Ok(name.to_owned())
	}
}

/// `url`, if it's an `https` address short enough to keep; `None` for an
/// empty one, which removes a logo.
pub(crate) fn checked_image(url: &str) -> Result<Option<String>> {
	let url = url.trim();

	if url.is_empty() {
		return Ok(None);
	}

	let host = url.strip_prefix("https://").unwrap_or_default();

	if url.len() <= 2048 && !host.is_empty() && !url.contains(char::is_whitespace) {
		Ok(Some(url.to_owned()))
	} else {
		Err(AuthError::organization_refused(
			"a logo must be an https address",
		))
	}
}

/// A change to an organization, for the app's [`OnOrganization`] to make
/// its own rows follow, or to refuse. Each says the organization as it
/// will be, and the app reads what it was from the tables, which haven't
/// changed yet, except for [`OrganizationChange::Create`] and
/// [`OrganizationChange::Accept`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum OrganizationChange<'a> {
	/// It was just made, with `owner` as its first member: the app's rows
	/// can point at it now.
	Create {
		/// Its first owner.
		owner: leptoskit_db::Id<crate::Account>,
	},
	/// Its name, slug, or logo is changing to these.
	Update {
		/// Its name.
		name: &'a str,
		/// Its slug.
		slug: &'a str,
		/// Its logo's address, if it has one.
		image_url: Option<&'a str>,
	},
	/// It's being deleted, by an owner or with the account of its only
	/// member, and its memberships, invitations, domains, and connections
	/// with it.
	Delete,
	/// An invitation is going to `email`.
	Invite {
		/// The address it's for.
		email: &'a leptoskit_db::Email,
		/// The role joining gives.
		role: &'a str,
	},
	/// `account` is joining it with `role`.
	Join {
		/// Who's joining.
		account: leptoskit_db::Id<crate::Account>,
		/// The role they'll have.
		role: &'a str,
		/// What lets them in.
		how: Joining,
	},
	/// `account` accepted `invitation`, and has `membership` of it, whether
	/// the invitation just let them in or they were in already: the app's
	/// rows can point at the membership now. It follows the
	/// [`OrganizationChange::Join`] of someone the invitation let in.
	Accept {
		/// Who accepted it.
		account: leptoskit_db::Id<crate::Account>,
		/// Their membership.
		membership: leptoskit_db::Id<crate::Membership>,
		/// The invitation, now closed.
		invitation: leptoskit_db::Id<crate::Invitation>,
	},
	/// `account`'s role is changing.
	Role {
		/// Whose role.
		account: leptoskit_db::Id<crate::Account>,
		/// Their role now.
		from: &'a str,
		/// Their role next.
		to: &'a str,
	},
	/// `account` is leaving it.
	Leave {
		/// Who's leaving.
		account: leptoskit_db::Id<crate::Account>,
		/// The role they had.
		role: &'a str,
		/// Why they're going.
		how: Leaving,
	},
}

/// What lets someone into an organization, in [`OrganizationChange::Join`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Joining {
	/// An invitation they accepted, sent by `invited_by` unless that
	/// account has gone.
	Invitation {
		/// Who sent it.
		invited_by: Option<leptoskit_db::Id<crate::Account>>,
	},
	/// An address of theirs at one of its domains, which lets people in
	/// at once.
	Domain,
	/// Someone who manages its members said yes to their request.
	Request,
	/// They signed in through its single sign-on.
	SingleSignOn,
	/// Its directory provisioned them over SCIM.
	Directory,
}

/// Why someone leaves an organization, in [`OrganizationChange::Leave`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Leaving {
	/// They left.
	Left,
	/// Someone who manages its members took them out.
	Removed,
	/// Its directory turned them off, and the organization doesn't manage
	/// their account, so only the membership ends.
	Directory,
}

/// Keeps the app's own rows in step with its organizations, or refuses a
/// change. Auth calls it for every change it makes to an organization or
/// who's in it, in the transaction that makes the change: an error rolls
/// back all of it, and [`AuthError::organization_refused`] tells the
/// person why. Register one with
/// [`AuthBuilder::on_organization`](crate::AuthBuilder::on_organization).
///
/// `actor` is the account making the change, an operator's included, or
/// `None` when an identity provider, a directory, or the platform hosting
/// the app makes it. Changes the app makes in its own
/// tables don't come through here, and merging accounts, which moves
/// memberships, is [`OnMerge`](crate::OnMerge)'s.
///
/// ```ignore
/// impl auth::OnOrganization for Workspace {
/// 	async fn on_organization(
/// 		tx: &Tx,
/// 		organization: Id<auth::Organization>,
/// 		_actor: Option<Id<auth::Account>>,
/// 		change: auth::OrganizationChange<'_>,
/// 	) -> auth::Result<()> {
/// 		match change {
/// 			auth::OrganizationChange::Create { .. } => {
/// 				NewWorkspace { id: organization.into(), plan: "free".into() }.insert(tx).await?;
/// 			}
/// 			auth::OrganizationChange::Delete => {
/// 				if Project::query().filter(|p| p.organization_id.eq(organization)).exists(tx).await? {
/// 					return Err(auth::AuthError::organization_refused("delete its projects first"));
/// 				}
/// 			}
/// 			_ => {}
/// 		}
/// 		Ok(())
/// 	}
/// }
/// ```
///
/// The transaction bypasses policies.
pub trait OnOrganization {
	/// Makes the app's rows follow `change`, or refuses it with
	/// [`AuthError::organization_refused`].
	fn on_organization(
		tx: &leptoskit_db::Tx,
		organization: leptoskit_db::Id<crate::Organization>,
		actor: Option<leptoskit_db::Id<crate::Account>>,
		change: OrganizationChange<'_>,
	) -> impl Future<Output = Result<()>> + Send;
}

pub(crate) type OrganizationHook =
	for<'a> fn(
		&'a leptoskit_db::Tx,
		leptoskit_db::Id<crate::Organization>,
		Option<leptoskit_db::Id<crate::Account>>,
		OrganizationChange<'a>,
	) -> std::pin::Pin<Box<dyn Future<Output = Result<()>> + Send + 'a>>;

#[cfg(feature = "organizations")]
mod server {
	use chrono::TimeDelta;
	use leptoskit_db::Connection;
	use leptoskit_db::Email;
	use leptoskit_db::Id;
	use leptoskit_db::Tx;

	use super::Joining;
	use super::Leaving;
	use super::OrganizationChange;
	use super::OrganizationOptions;
	use super::checked_image;
	use super::checked_name;
	use super::checked_slug;
	use super::rows::close;
	use super::rows::taken;
	use super::slug_from;
	use crate::ADMIN_ROLE;
	use crate::Account;
	use crate::AccountOrganization;
	use crate::ActiveOrganization;
	use crate::Auth;
	use crate::AuthError;
	use crate::CreateOrganization;
	use crate::EmailAddress;
	use crate::EventKind;
	use crate::Invitation;
	use crate::InvitationInfo;
	use crate::InvitationOutcome;
	use crate::InviteMember;
	use crate::MANAGE_MEMBERS;
	use crate::MEMBER_ROLE;
	use crate::MemberInfo;
	use crate::Membership;
	use crate::NewInvitation;
	use crate::NewMembership;
	use crate::NewOrganization;
	use crate::OWNER_ROLE;
	use crate::Organization;
	use crate::OrganizationInfo;
	use crate::PendingInvitation;
	use crate::READ_MEMBERS;
	use crate::RequestInfo;
	use crate::Result;
	use crate::RoleInfo;
	use crate::Session;
	use crate::SessionToken;
	use crate::SignIn;
	use crate::SignedIn;
	use crate::UPDATE_ORGANIZATION;
	use crate::UpdateOrganization;
	use crate::auth::finish;

	/// Invitations one organization may send in an hour.
	const INVITATIONS_PER_HOUR: u32 = 50;

	/// What a member may do, refused.
	const NOT_PERMITTED: &str = "your role in this organization doesn't let you do that";

	/// What leaving or demoting the last owner is told.
	const LAST_OWNER: &str =
		"an organization needs an owner: make someone else an owner first, or delete it";

	impl Auth {
		/// How organizations work here.
		///
		/// # Errors
		///
		/// [`AuthError::Unsupported`] when the app has none.
		pub(crate) fn organization_options(&self) -> Result<&OrganizationOptions> {
			self.inner
				.organizations
				.as_ref()
				.ok_or(AuthError::Unsupported("this app has no organizations"))
		}

		/// Whether the app has organizations.
		pub fn has_organizations(&self) -> bool {
			self.inner.organizations.is_some()
		}

		/// The roles members may have: `owner`, `admin`, and `member`, then
		/// the app's own by name, each with what it lets them do.
		///
		/// # Errors
		///
		/// [`AuthError::Unsupported`] when the app has no organizations.
		pub fn organization_roles(&self) -> Result<Vec<RoleInfo>> {
			let options = self.organization_options()?;
			let own = options
				.roles
				.keys()
				.filter(|role| !matches!(role.as_str(), ADMIN_ROLE | MEMBER_ROLE))
				.cloned();

			Ok([OWNER_ROLE, ADMIN_ROLE, MEMBER_ROLE]
				.into_iter()
				.map(str::to_owned)
				.chain(own)
				.map(|name| RoleInfo {
					permissions: options.permissions(&name),
					default: name == options.default_role,
					name,
				})
				.collect())
		}

		/// Makes an organization with `me` as its owner, and has their
		/// session work in it.
		///
		/// # Errors
		///
		/// [`AuthError::Unsupported`] when the app has no organizations, or
		/// makes them only itself; [`AuthError::InvalidName`] for an empty
		/// or long name; [`AuthError::OrganizationRefused`] for a bad slug or
		/// when they own as many as they may; [`AuthError::SlugTaken`] when
		/// the slug they chose is another organization's; when the
		/// database fails.
		pub async fn create_organization(
			&self,
			me: &SignedIn,
			new: &CreateOrganization,
			request: &RequestInfo,
		) -> Result<OrganizationInfo> {
			let options = self.organization_options()?;

			if !options.self_serve {
				return Err(AuthError::Unsupported(
					"organizations here are made by the app",
				));
			}

			let owned = Membership::query()
				.filter(|row| row.account_id.eq(me.account) & row.role.eq(OWNER_ROLE))
				.count(&self.inner.db)
				.await?;

			if owned >= u64::from(options.max_owned) {
				return Err(AuthError::organization_refused(
					"you own as many organizations as you may",
				));
			}

			let info = self
				.create_organization_for(me.account, new, request)
				.await?;
			self.choose_organization(me, Some(info.id)).await?;
			Ok(info)
		}

		/// Makes an organization with `owner` as its owner, for the app's
		/// own code: it skips [`OrganizationOptions::self_serve`] and
		/// [`OrganizationOptions::max_owned`], which only limit people.
		///
		/// # Errors
		///
		/// As [`Auth::create_organization`].
		pub async fn create_organization_for(
			&self,
			owner: Id<Account>,
			new: &CreateOrganization,
			request: &RequestInfo,
		) -> Result<OrganizationInfo> {
			let options = self.organization_options()?;
			let name = checked_name(&new.name)?;
			let chosen = new.slug.as_deref().map(checked_slug).transpose()?;

			let slug = match chosen {
				Some(slug) => {
					if self.slug_taken(&slug).await? {
						return Err(AuthError::SlugTaken);
					}

					slug
				}
				None => self.free_slug(&name).await?,
			};

			let tx = self.inner.db.begin().await?;
			let result = async {
				let organization = NewOrganization {
					slug,
					name,
					image_url: None,
					created_by: Some(owner),
					require_sso: false,
					require_second_step: false,
					session_hours: None,
				}
				.insert(&tx)
				.await
				.map_err(taken)?;
				let membership = NewMembership {
					organization_id: organization.id,
					account_id: owner,
					role: OWNER_ROLE.to_owned(),
				}
				.insert(&tx)
				.await?;
				self.changing(
					&tx,
					organization.id,
					Some(owner),
					OrganizationChange::Create { owner },
				)
				.await?;
				self.record(
					&tx,
					Some(owner),
					EventKind::OrganizationCreated,
					Some(&organization.name),
					request,
				)
				.await?;
				Ok(info(options, &organization, &membership, 1))
			}
			.await;
			finish(tx, result).await
		}

		/// Whether another organization has `slug`.
		async fn slug_taken(&self, slug: &str) -> Result<bool> {
			Ok(Organization::query()
				.filter(|row| row.slug.eq(slug))
				.count(&self.inner.db)
				.await? > 0)
		}

		/// A slug from `name` that no organization has: the name's own, or
		/// it with a number after it.
		async fn free_slug(&self, name: &str) -> Result<String> {
			let mut base = slug_from(name);

			if base.len() < 2 {
				base.insert_str(0, "org-");
				base.truncate(base.trim_end_matches('-').len());
			}

			base.truncate(44);
			let base = base.trim_end_matches('-').to_owned();

			for number in 1_u32..=50 {
				let slug = if number == 1 {
					base.clone()
				} else {
					format!("{base}-{number}")
				};

				if !self.slug_taken(&slug).await? {
					return Ok(slug);
				}
			}

			Err(AuthError::SlugTaken)
		}

		/// The organizations `account` is in, with their role in each,
		/// oldest membership first.
		///
		/// # Errors
		///
		/// [`AuthError::Unsupported`] when the app has no organizations;
		/// when the database fails.
		pub async fn organizations_of(
			&self,
			account: Id<Account>,
		) -> Result<Vec<OrganizationInfo>> {
			let options = self.organization_options()?;
			let db = &self.inner.db;
			let memberships = Membership::query()
				.filter(|row| row.account_id.eq(account))
				.order_by(|row| row.created_at.asc())
				.all(db)
				.await?;
			let ids: Vec<Id<Organization>> = memberships
				.iter()
				.map(|membership| membership.organization_id)
				.collect();
			let organizations = Organization::query()
				.filter(|row| row.id.in_list(ids.clone()))
				.all(db)
				.await?;
			let everyone = Membership::query()
				.filter(|row| row.organization_id.in_list(ids))
				.all(db)
				.await?;

			Ok(memberships
				.iter()
				.filter_map(|membership| {
					let organization = organizations
						.iter()
						.find(|row| row.id == membership.organization_id)?;
					let count = everyone
						.iter()
						.filter(|row| row.organization_id == organization.id)
						.count();
					Some(info(options, organization, membership, count as u64))
				})
				.collect())
		}

		/// The organizations `me` is in, as [`Auth::organizations_of`] lists
		/// them, with what their session lacks to work in each.
		///
		/// # Errors
		///
		/// As [`Auth::organizations_of`].
		pub async fn my_organizations(&self, me: &SignedIn) -> Result<Vec<OrganizationInfo>> {
			let mut list = self.organizations_of(me.account).await?;
			let ids: Vec<Id<Organization>> = list.iter().map(|info| info.id).collect();
			let asking = Organization::query()
				.filter(|row| {
					row.id.in_list(ids)
						& (row.require_sso.eq(true)
							| row.require_second_step.eq(true)
							| row.session_hours.is_not_null())
				})
				.all(&self.inner.db)
				.await?;

			for row in &asking {
				if let Some(info) = list.iter_mut().find(|info| info.id == row.id) {
					info.needs = self.need(me, row, &info.role).await?;
				}
			}

			Ok(list)
		}

		/// `organization`, as `me` sees it, with what their session lacks to
		/// work in it, if anything.
		///
		/// # Errors
		///
		/// [`AuthError::NotFound`] when they aren't in it, or it doesn't
		/// exist; as [`Auth::organizations_of`].
		pub async fn organization(
			&self,
			me: &SignedIn,
			organization: Id<Organization>,
		) -> Result<OrganizationInfo> {
			let options = self.organization_options()?;
			let (row, membership) = self.membership_of(me.account, organization).await?;
			let count = self.member_count(organization).await?;
			let mut info = info(options, &row, &membership, count);
			info.needs = self.need(me, &row, &membership.role).await?;
			Ok(info)
		}

		/// `me`'s membership of `organization`, when their session meets its
		/// policy.
		///
		/// # Errors
		///
		/// [`AuthError::NotFound`] when they aren't in it;
		/// [`AuthError::OrganizationPolicy`] when the session doesn't meet
		/// its policy; when the database fails.
		pub(super) async fn membership_for(
			&self,
			me: &SignedIn,
			organization: Id<Organization>,
		) -> Result<(Organization, Membership)> {
			let (row, membership) = self.membership_of(me.account, organization).await?;

			match self.need(me, &row, &membership.role).await? {
				Some(need) => Err(AuthError::OrganizationPolicy(need)),
				None => Ok((row, membership)),
			}
		}

		/// `account`'s role in `organization`, or `None` when they aren't in
		/// it: for the app's own checks, with
		/// [`Auth::organization_allows`].
		///
		/// # Errors
		///
		/// [`AuthError::Unsupported`] when the app has no organizations;
		/// when the database fails.
		pub async fn organization_role(
			&self,
			account: Id<Account>,
			organization: Id<Organization>,
		) -> Result<Option<String>> {
			self.organization_options()?;
			Ok(Membership::query()
				.filter(|row| row.organization_id.eq(organization) & row.account_id.eq(account))
				.first(&self.inner.db)
				.await?
				.map(|membership| membership.role))
		}

		/// Whether `account` is in `organization` with a role that may do
		/// `permission`, such as `projects:write`.
		///
		/// ```ignore
		/// if !auth.organization_allows(me.account, project.organization_id, "projects:write").await? {
		/// 	return Err(AppError::Forbidden);
		/// }
		/// ```
		///
		/// # Errors
		///
		/// As [`Auth::organization_role`].
		pub async fn organization_allows(
			&self,
			account: Id<Account>,
			organization: Id<Organization>,
			permission: &str,
		) -> Result<bool> {
			let options = self.organization_options()?;
			Ok(self
				.organization_role(account, organization)
				.await?
				.is_some_and(|role| options.allows(&role, permission)))
		}

		/// Changes `organization`'s name, slug, or logo.
		///
		/// # Errors
		///
		/// [`AuthError::NotFound`] when `me` isn't in it;
		/// [`AuthError::OrganizationRefused`] when their role may not, or
		/// for a bad slug or logo; [`AuthError::InvalidName`];
		/// [`AuthError::SlugTaken`]; when the database fails.
		pub async fn update_organization(
			&self,
			me: &SignedIn,
			organization: Id<Organization>,
			changes: &UpdateOrganization,
		) -> Result<OrganizationInfo> {
			let options = self.organization_options()?;
			let (row, membership) = self.membership_for(me, organization).await?;
			permit(options, &membership, UPDATE_ORGANIZATION)?;
			let name = changes.name.as_deref().map(checked_name).transpose()?;
			let slug = changes.slug.as_deref().map(checked_slug).transpose()?;
			let image = changes
				.image_url
				.as_deref()
				.map(checked_image)
				.transpose()?;

			if let Some(slug) = slug.as_ref().filter(|slug| **slug != row.slug)
				&& self.slug_taken(slug).await?
			{
				return Err(AuthError::SlugTaken);
			}

			let name = name.unwrap_or(row.name);
			let slug = slug.unwrap_or(row.slug);
			let image = image.unwrap_or(row.image_url);
			let tx = self.inner.db.begin().await?;
			let result = async {
				self.changing(
					&tx,
					organization,
					Some(me.account),
					OrganizationChange::Update {
						name: &name,
						slug: &slug,
						image_url: image.as_deref(),
					},
				)
				.await?;
				Organization::update()
					.filter(|update| update.id.eq(organization))
					.set(|update| update.name, name.clone())
					.set(|update| update.slug, slug.clone())
					.set(|update| update.image_url, image.clone())
					.run(&tx)
					.await
					.map_err(taken)?;
				Ok(())
			}
			.await;
			finish(tx, result).await?;
			self.organization(me, organization).await
		}

		/// Deletes `organization`, with its memberships and invitations: only
		/// an owner may, after proving who they are again, as for changing
		/// how they sign in. The app's rows that point at it go as their
		/// foreign keys say.
		///
		/// # Errors
		///
		/// [`AuthError::NotFound`] when `me` isn't in it;
		/// [`AuthError::OrganizationRefused`] when they aren't an owner;
		/// [`AuthError::StepUpRequired`] or [`AuthError::Reauthenticate`]
		/// until they prove who they are; when the database fails.
		pub async fn delete_organization(
			&self,
			me: &SignedIn,
			organization: Id<Organization>,
			request: &RequestInfo,
		) -> Result<()> {
			self.organization_options()?;
			let (row, membership) = self.membership_for(me, organization).await?;

			if membership.role != OWNER_ROLE {
				return Err(AuthError::organization_refused(
					"only an owner may delete an organization",
				));
			}

			self.require_fresh(&self.inner.db, me).await?;
			self.delete_organization_by(&row, Some(me.account), request)
				.await
		}

		/// Deletes `organization` for `actor`, once the app's hook agrees.
		pub(super) async fn delete_organization_by(
			&self,
			organization: &Organization,
			actor: Option<Id<Account>>,
			request: &RequestInfo,
		) -> Result<()> {
			let id = organization.id;
			let tx = self.inner.db.begin().await?;
			let result = async {
				self.changing(&tx, id, actor, OrganizationChange::Delete)
					.await?;
				Organization::query()
					.filter(|update| update.id.eq(id))
					.delete(&tx)
					.await?;
				self.record(
					&tx,
					actor,
					EventKind::OrganizationDeleted,
					Some(&organization.name),
					request,
				)
				.await
			}
			.await;
			finish(tx, result).await
		}

		/// Who's in `organization`, owners first, then by when they joined.
		///
		/// # Errors
		///
		/// [`AuthError::NotFound`] when `me` isn't in it;
		/// [`AuthError::OrganizationRefused`] when their role may not see
		/// its members; when the database fails.
		pub async fn members(
			&self,
			me: &SignedIn,
			organization: Id<Organization>,
		) -> Result<Vec<MemberInfo>> {
			let options = self.organization_options()?;
			let (_, membership) = self.membership_for(me, organization).await?;
			permit(options, &membership, READ_MEMBERS)?;
			self.members_of(organization, Some(me.account)).await
		}

		/// Who's in `organization`, as [`Auth::members`] lists them, `you`
		/// marking `you`.
		pub(super) async fn members_of(
			&self,
			organization: Id<Organization>,
			you: Option<Id<Account>>,
		) -> Result<Vec<MemberInfo>> {
			let db = &self.inner.db;
			let mut members = Membership::query()
				.filter(|row| row.organization_id.eq(organization))
				.order_by(|row| row.created_at.asc())
				.all(db)
				.await?;
			members.sort_by_key(|member| member.role != OWNER_ROLE);
			let accounts: Vec<Id<Account>> =
				members.iter().map(|member| member.account_id).collect();
			let primary = EmailAddress::query()
				.filter(|email| email.account_id.in_list(accounts) & email.is_primary.eq(true))
				.all(db)
				.await?;

			Ok(members
				.into_iter()
				.map(|member| MemberInfo {
					account_id: member.account_id,
					email: primary
						.iter()
						.find(|email| email.account_id == member.account_id)
						.map(|email| email.address.clone()),
					you: Some(member.account_id) == you,
					role: member.role,
					joined_at: member.created_at,
				})
				.collect())
		}

		/// Gives `account` the role `role` in `organization`. Only an owner
		/// may make someone an owner or change an owner's role, and the
		/// last owner keeps theirs.
		///
		/// # Errors
		///
		/// [`AuthError::NotFound`] when `me` or `account` isn't in it;
		/// [`AuthError::OrganizationRefused`] when `me`'s role may not, the
		/// role is unknown, or it would leave no owner; when the database
		/// fails.
		pub async fn set_member_role(
			&self,
			me: &SignedIn,
			organization: Id<Organization>,
			account: Id<Account>,
			role: &str,
			request: &RequestInfo,
		) -> Result<MemberInfo> {
			let options = self.organization_options()?;
			let role = role.trim();

			if !options.knows(role) {
				return Err(AuthError::organization_refused(
					"that isn't a role this app has",
				));
			}

			let (row, mine) = self.membership_for(me, organization).await?;
			permit(options, &mine, MANAGE_MEMBERS)?;
			let (_, theirs) = self.membership_of(account, organization).await?;
			let touches_owner = theirs.role == OWNER_ROLE || role == OWNER_ROLE;

			if touches_owner && mine.role != OWNER_ROLE {
				return Err(AuthError::organization_refused(
					"only an owner may make someone an owner, or change an owner's role",
				));
			}

			self.change_role(&row, &theirs, role, Some(me.account), request)
				.await?;
			self.member(me, organization, account).await
		}

		/// Gives `theirs`'s holder `role` in `organization`, for `actor`,
		/// unless they have it: the last owner keeps theirs.
		pub(super) async fn change_role(
			&self,
			organization: &Organization,
			theirs: &Membership,
			role: &str,
			actor: Option<Id<Account>>,
			request: &RequestInfo,
		) -> Result<()> {
			if theirs.role == role {
				return Ok(());
			}

			let account = theirs.account_id;
			let tx = self.inner.db.begin().await?;
			let result = async {
				if theirs.role == OWNER_ROLE {
					require_another_owner(&tx, organization.id, account).await?;
				}

				self.changing(
					&tx,
					organization.id,
					actor,
					OrganizationChange::Role {
						account,
						from: &theirs.role,
						to: role,
					},
				)
				.await?;
				Membership::update()
					.filter(|update| update.id.eq(theirs.id))
					.set(|update| update.role, role.to_owned())
					.run(&tx)
					.await?;
				let detail = format!("{}: {role}", organization.name);
				self.record(
					&tx,
					Some(account),
					EventKind::OrganizationRoleChanged,
					Some(&detail),
					request,
				)
				.await
			}
			.await;
			finish(tx, result).await
		}

		/// One member, as [`Auth::members`] lists them.
		async fn member(
			&self,
			me: &SignedIn,
			organization: Id<Organization>,
			account: Id<Account>,
		) -> Result<MemberInfo> {
			self.members(me, organization)
				.await?
				.into_iter()
				.find(|member| member.account_id == account)
				.ok_or(AuthError::NotFound)
		}

		/// Takes `account` out of `organization`. Their sessions working in
		/// it stop. Only an owner may remove an owner; removing themself is
		/// [`Auth::leave_organization`].
		///
		/// # Errors
		///
		/// As [`Auth::set_member_role`].
		pub async fn remove_member(
			&self,
			me: &SignedIn,
			organization: Id<Organization>,
			account: Id<Account>,
			request: &RequestInfo,
		) -> Result<()> {
			if account == me.account {
				return self.leave_organization(me, organization, request).await;
			}

			let options = self.organization_options()?;
			let (row, mine) = self.membership_for(me, organization).await?;
			permit(options, &mine, MANAGE_MEMBERS)?;
			let (_, theirs) = self.membership_of(account, organization).await?;

			if theirs.role == OWNER_ROLE && mine.role != OWNER_ROLE {
				return Err(AuthError::organization_refused(
					"only an owner may remove an owner",
				));
			}

			self.remove_from(&row, &theirs, Some(me.account), request)
				.await
		}

		/// Takes `theirs`'s holder out of `organization`, for `actor`: the
		/// last owner stays.
		pub(super) async fn remove_from(
			&self,
			organization: &Organization,
			theirs: &Membership,
			actor: Option<Id<Account>>,
			request: &RequestInfo,
		) -> Result<()> {
			let account = theirs.account_id;
			let tx = self.inner.db.begin().await?;
			let result = async {
				if theirs.role == OWNER_ROLE {
					require_another_owner(&tx, organization.id, account).await?;
				}

				self.end_membership(&tx, theirs, Leaving::Removed, actor)
					.await?;
				// Their address may be at one of its domains: it stops
				// offering the organization to them, until an invitation.
				super::rows::turn_away(&tx, organization.id, account).await?;
				self.record(
					&tx,
					Some(account),
					EventKind::OrganizationRemoved,
					Some(&organization.name),
					request,
				)
				.await
			}
			.await;
			finish(tx, result).await
		}

		/// Takes `me` out of `organization`. Its last owner can't leave
		/// while anyone else is in it, and its only member deletes it
		/// instead.
		///
		/// # Errors
		///
		/// [`AuthError::NotFound`] when they aren't in it;
		/// [`AuthError::OrganizationRefused`] when they're its last owner;
		/// when the database fails.
		pub async fn leave_organization(
			&self,
			me: &SignedIn,
			organization: Id<Organization>,
			request: &RequestInfo,
		) -> Result<()> {
			self.organization_options()?;
			let (row, mine) = self.membership_of(me.account, organization).await?;
			let tx = self.inner.db.begin().await?;
			let result = async {
				if mine.role == OWNER_ROLE {
					require_another_owner(&tx, organization, me.account).await?;
				}

				self.end_membership(&tx, &mine, Leaving::Left, Some(me.account))
					.await?;
				self.record(
					&tx,
					Some(me.account),
					EventKind::OrganizationLeft,
					Some(&row.name),
					request,
				)
				.await
			}
			.await;
			finish(tx, result).await
		}

		/// Emails `invite.email` an invitation to join `organization`, with
		/// `invite.role` or the app's default role. An earlier invitation
		/// to the same address there stops working. The link opens the
		/// app's [`invitation_page`](OrganizationOptions::invitation_page).
		///
		/// # Errors
		///
		/// [`AuthError::NotFound`] when `me` isn't in it;
		/// [`AuthError::OrganizationRefused`] when their role may not
		/// invite, may not give that role, or the address's account is
		/// already in it; [`AuthError::InvalidEmail`];
		/// [`AuthError::AddressNotAllowed`] when the app's address rules
		/// refuse it; [`AuthError::RateLimited`] past 50 an hour for the
		/// organization; [`AuthError::Config`] without an origin;
		/// [`AuthError::Mail`] when it couldn't be sent; when the database
		/// fails.
		pub async fn invite(
			&self,
			me: &SignedIn,
			organization: Id<Organization>,
			invite: &InviteMember,
			request: &RequestInfo,
		) -> Result<InvitationInfo> {
			let options = self.organization_options()?;
			let origin = self.inner.origin.clone().ok_or_else(|| {
				AuthError::Config("invitations link to the site: set `[auth] origin`".into())
			})?;
			let address = Email::parse(&invite.email).map_err(|_| AuthError::InvalidEmail)?;
			self.check_address(&address)?;
			let role = invite.role.as_deref().map_or_else(
				|| options.default_role.clone(),
				|role| role.trim().to_owned(),
			);

			if !options.knows(&role) {
				return Err(AuthError::organization_refused(
					"that isn't a role this app has",
				));
			}

			let db = &self.inner.db;
			let (row, mine) = self.membership_for(me, organization).await?;
			permit(options, &mine, MANAGE_MEMBERS)?;

			if role == OWNER_ROLE && mine.role != OWNER_ROLE {
				return Err(AuthError::organization_refused(
					"only an owner may invite an owner",
				));
			}

			if let Some(theirs) = EmailAddress::query()
				.filter(|email| email.address.eq(&address) & email.verified_at.is_not_null())
				.first(db)
				.await? && self
				.organization_role(theirs.account_id, organization)
				.await?
				.is_some()
			{
				return Err(AuthError::organization_refused(
					"they're already in this organization",
				));
			}

			let id = organization.uuid();
			self.limit(
				&[b"organization-invitations", id.as_bytes()],
				crate::Limit::new(INVITATIONS_PER_HOUR, std::time::Duration::from_hours(1)),
			)
			.await?;
			let token = SessionToken::generate()?;
			let lifetime = TimeDelta::from_std(options.invitation_lifetime)
				.map_err(|_| AuthError::Config("invitations last too long".into()))?;
			let tx = db.begin().await?;
			let result = async {
				// One invitation per address and organization: a new one
				// replaces the old, so only the newest link works.
				Invitation::query()
					.filter(|old| {
						old.organization_id.eq(organization)
							& old.email.eq(&address)
							& old.closed_at.is_null()
					})
					.delete(&tx)
					.await?;
				self.changing(
					&tx,
					organization,
					Some(me.account),
					OrganizationChange::Invite {
						email: &address,
						role: &role,
					},
				)
				.await?;
				let invitation = NewInvitation {
					organization_id: organization,
					email: address.clone(),
					role: role.clone(),
					token_hash: token.hash(),
					expires_at: leptoskit_db::now() + lifetime,
					invited_by: Some(me.account),
					closed_at: None,
					outcome: None,
				}
				.insert(&tx)
				.await?;
				self.record(
					&tx,
					Some(me.account),
					EventKind::OrganizationInvited,
					Some(&row.name),
					request,
				)
				.await?;
				Ok(invitation)
			}
			.await;
			let invitation = finish(tx, result).await?;
			let inviter = crate::mfa::primary_email(db, me.account).await?;
			let page = &options.invitation_page;
			let separator = if page.contains('?') { '&' } else { '?' };
			let link = format!(
				"{}{page}{separator}invitation={}",
				origin.trim_end_matches('/'),
				token.expose()
			);
			let days = options.invitation_lifetime.as_secs().div_ceil(24 * 60 * 60);
			let rendered =
				self.inner
					.email_renderer
					.organization_invitation(&crate::InvitationEmail {
						app_name: &self.inner.app_name,
						recipient: address.as_str(),
						organization: &row.name,
						inviter: inviter.as_deref(),
						role: &role,
						link: &link,
						expires_days: days,
					});
			self.inner
				.mailer
				.send(crate::Mail {
					to: address.to_string(),
					subject: rendered.subject,
					text: rendered.text,
					html: rendered.html,
				})
				.await?;

			Ok(InvitationInfo {
				id: invitation.id,
				email: invitation.email,
				role: invitation.role,
				expires_at: invitation.expires_at,
				invited_by: inviter.and_then(|inviter| Email::parse(&inviter).ok()),
				created_at: invitation.created_at,
			})
		}

		/// The invitations to `organization` still waiting for an answer,
		/// newest first, for those who may manage its members.
		///
		/// # Errors
		///
		/// As [`Auth::invite`], without the mail.
		pub async fn invitations(
			&self,
			me: &SignedIn,
			organization: Id<Organization>,
		) -> Result<Vec<InvitationInfo>> {
			let options = self.organization_options()?;
			let (_, mine) = self.membership_for(me, organization).await?;
			permit(options, &mine, MANAGE_MEMBERS)?;
			self.invitations_to(organization).await
		}

		/// The invitations to `organization` still waiting, as
		/// [`Auth::invitations`] lists them.
		pub(super) async fn invitations_to(
			&self,
			organization: Id<Organization>,
		) -> Result<Vec<InvitationInfo>> {
			let db = &self.inner.db;
			let now = leptoskit_db::now();
			let invitations = Invitation::query()
				.filter(|row| {
					row.organization_id.eq(organization)
						& row.closed_at.is_null()
						& row.expires_at.gt(now)
				})
				.order_by(|row| row.created_at.desc())
				.all(db)
				.await?;
			let inviters = addresses_of(
				db,
				invitations
					.iter()
					.filter_map(|invitation| invitation.invited_by)
					.collect(),
			)
			.await?;

			Ok(invitations
				.into_iter()
				.map(|invitation| InvitationInfo {
					id: invitation.id,
					invited_by: inviter_of(&inviters, invitation.invited_by),
					email: invitation.email,
					role: invitation.role,
					expires_at: invitation.expires_at,
					created_at: invitation.created_at,
				})
				.collect())
		}

		/// Takes back an invitation to `organization`: its link stops
		/// working.
		///
		/// # Errors
		///
		/// [`AuthError::NotFound`] when there's no such invitation waiting;
		/// as [`Auth::invitations`].
		pub async fn revoke_invitation(
			&self,
			me: &SignedIn,
			organization: Id<Organization>,
			invitation: Id<Invitation>,
		) -> Result<()> {
			let options = self.organization_options()?;
			let (_, mine) = self.membership_for(me, organization).await?;
			permit(options, &mine, MANAGE_MEMBERS)?;
			let closed = Invitation::update()
				.filter(|row| {
					row.id.eq(invitation)
						& row.organization_id.eq(organization)
						& row.closed_at.is_null()
				})
				.set(|row| row.closed_at, Some(leptoskit_db::now()))
				.set(|row| row.outcome, Some(InvitationOutcome::Revoked))
				.run(&self.inner.db)
				.await?;

			if closed == 0 {
				return Err(AuthError::NotFound);
			}

			Ok(())
		}

		/// The invitations waiting for `me`: those sent to any of their
		/// confirmed addresses, newest first.
		///
		/// # Errors
		///
		/// [`AuthError::Unsupported`] when the app has no organizations;
		/// when the database fails.
		pub async fn my_invitations(&self, me: &SignedIn) -> Result<Vec<PendingInvitation>> {
			self.organization_options()?;
			let db = &self.inner.db;
			let addresses: Vec<Email> = EmailAddress::query()
				.filter(|email| email.account_id.eq(me.account) & email.verified_at.is_not_null())
				.all(db)
				.await?
				.into_iter()
				.map(|email| email.address)
				.collect();
			let now = leptoskit_db::now();
			let invitations = Invitation::query()
				.filter(|row| {
					row.email.in_list(addresses) & row.closed_at.is_null() & row.expires_at.gt(now)
				})
				.order_by(|row| row.created_at.desc())
				.all(db)
				.await?;
			self.pending(invitations).await
		}

		/// The invitation an emailed link names, for the page it opens to
		/// show before the person signs in or joins.
		///
		/// # Errors
		///
		/// [`AuthError::InvalidInvitation`] when the link is wrong, used, or
		/// expired; [`AuthError::Unsupported`] when the app has no
		/// organizations; when the database fails.
		pub async fn invitation_for_link(&self, token: &str) -> Result<PendingInvitation> {
			self.organization_options()?;
			let invitation = self.waiting_invitation(token).await?;
			self.pending(vec![invitation])
				.await?
				.pop()
				.ok_or(AuthError::InvalidInvitation)
		}

		/// Joins the organization an emailed link invites `me` to, and has
		/// their session work in it. The invitation must be to one of their
		/// confirmed addresses.
		///
		/// # Errors
		///
		/// [`AuthError::InvalidInvitation`] when the link is wrong, used, or
		/// expired; [`AuthError::OrganizationRefused`] when it's for an
		/// address they haven't confirmed; when the database fails.
		pub async fn accept_invitation(
			&self,
			me: &SignedIn,
			token: &str,
			request: &RequestInfo,
		) -> Result<OrganizationInfo> {
			self.organization_options()?;
			let invitation = self.waiting_invitation(token).await?;
			self.join(me, invitation, request).await
		}

		/// Joins the organization of one of [`Auth::my_invitations`].
		///
		/// # Errors
		///
		/// [`AuthError::InvalidInvitation`] when it isn't one of theirs, or
		/// has been answered or expired; when the database fails.
		pub async fn accept_invitation_by_id(
			&self,
			me: &SignedIn,
			invitation: Id<Invitation>,
			request: &RequestInfo,
		) -> Result<OrganizationInfo> {
			let invitation = self.my_invitation(me, invitation).await?;
			self.join(me, invitation, request).await
		}

		/// Says no to one of [`Auth::my_invitations`]: its link stops
		/// working.
		///
		/// # Errors
		///
		/// As [`Auth::accept_invitation_by_id`].
		pub async fn decline_invitation(
			&self,
			me: &SignedIn,
			invitation: Id<Invitation>,
		) -> Result<()> {
			let invitation = self.my_invitation(me, invitation).await?;
			close(&self.inner.db, invitation.id, InvitationOutcome::Declined).await?;
			Ok(())
		}

		/// One of `me`'s waiting invitations.
		async fn my_invitation(
			&self,
			me: &SignedIn,
			invitation: Id<Invitation>,
		) -> Result<Invitation> {
			self.organization_options()?;
			let row = Invitation::find(&self.inner.db, invitation)
				.await?
				.filter(|row| row.closed_at.is_none() && row.expires_at > leptoskit_db::now())
				.ok_or(AuthError::InvalidInvitation)?;

			if !self.has_confirmed(me.account, &row.email).await? {
				return Err(AuthError::InvalidInvitation);
			}

			Ok(row)
		}

		/// The waiting invitation whose link token is `token`.
		async fn waiting_invitation(&self, token: &str) -> Result<Invitation> {
			let hash = SessionToken::new(token.trim()).hash();
			Invitation::query()
				.filter(|row| row.token_hash.eq(hash))
				.first(&self.inner.db)
				.await?
				.filter(|row| row.closed_at.is_none() && row.expires_at > leptoskit_db::now())
				.ok_or(AuthError::InvalidInvitation)
		}

		/// Whether `account` has confirmed `address`.
		pub(super) async fn has_confirmed(
			&self,
			account: Id<Account>,
			address: &Email,
		) -> Result<bool> {
			Ok(EmailAddress::query()
				.filter(|email| {
					email.account_id.eq(account)
						& email.address.eq(address)
						& email.verified_at.is_not_null()
				})
				.count(&self.inner.db)
				.await? > 0)
		}

		/// Puts `me` in `invitation`'s organization, closing it.
		async fn join(
			&self,
			me: &SignedIn,
			invitation: Invitation,
			request: &RequestInfo,
		) -> Result<OrganizationInfo> {
			if !self.has_confirmed(me.account, &invitation.email).await? {
				return Err(AuthError::organization_refused(
					"this invitation is for another address: sign in with it, or add it to your \
					 account first",
				));
			}

			let organization = invitation.organization_id;
			let tx = self.inner.db.begin().await?;
			let result = async {
				close(&tx, invitation.id, InvitationOutcome::Accepted).await?;
				super::rows::forget_request(&tx, organization, me.account).await?;
				let already = Membership::query()
					.filter(|row| {
						row.organization_id.eq(organization) & row.account_id.eq(me.account)
					})
					.first(&tx)
					.await?;

				let membership = if let Some(already) = already {
					already.id
				} else {
					let joined = self
						.add_member(
							&tx,
							organization,
							me.account,
							&invitation.role,
							Joining::Invitation {
								invited_by: invitation.invited_by,
							},
							Some(me.account),
						)
						.await?;
					let name = Organization::find(&tx, organization)
						.await?
						.map(|row| row.name)
						.unwrap_or_default();
					self.record(
						&tx,
						Some(me.account),
						EventKind::OrganizationJoined,
						Some(&name),
						request,
					)
					.await?;
					joined.id
				};

				self.changing(
					&tx,
					organization,
					Some(me.account),
					OrganizationChange::Accept {
						account: me.account,
						membership,
						invitation: invitation.id,
					},
				)
				.await
			}
			.await;
			finish(tx, result).await?;
			self.enter(me, organization).await?;
			self.organization(me, organization).await
		}

		/// Has `me`'s session work in `organization`, which they just
		/// joined, when it meets its policy; otherwise the organization they
		/// see says what it asks.
		pub(super) async fn enter(
			&self,
			me: &SignedIn,
			organization: Id<Organization>,
		) -> Result<()> {
			match self.choose_organization(me, Some(organization)).await {
				Ok(_) | Err(AuthError::OrganizationPolicy(_)) => Ok(()),
				Err(error) => Err(error),
			}
		}

		/// `invitations`, as their invitee sees them.
		async fn pending(&self, invitations: Vec<Invitation>) -> Result<Vec<PendingInvitation>> {
			let db = &self.inner.db;
			let ids: Vec<Id<Organization>> = invitations
				.iter()
				.map(|invitation| invitation.organization_id)
				.collect();
			let organizations = Organization::query()
				.filter(|row| row.id.in_list(ids))
				.all(db)
				.await?;
			let inviters = addresses_of(
				db,
				invitations
					.iter()
					.filter_map(|invitation| invitation.invited_by)
					.collect(),
			)
			.await?;

			Ok(invitations
				.into_iter()
				.filter_map(|invitation| {
					let organization = organizations
						.iter()
						.find(|row| row.id == invitation.organization_id)?;
					Some(PendingInvitation {
						id: invitation.id,
						organization_id: organization.id,
						organization: organization.name.clone(),
						image_url: organization.image_url.clone(),
						invited_by: inviter_of(&inviters, invitation.invited_by),
						email: invitation.email,
						role: invitation.role,
						expires_at: invitation.expires_at,
					})
				})
				.collect())
		}

		/// Has `me`'s session work in `organization`, or in none.
		///
		/// # Errors
		///
		/// [`AuthError::NotFound`] when they aren't in it;
		/// [`AuthError::OrganizationPolicy`] when the session doesn't meet
		/// its policy; when the database fails.
		pub async fn choose_organization(
			&self,
			me: &SignedIn,
			organization: Option<Id<Organization>>,
		) -> Result<Option<ActiveOrganization>> {
			let active = if let Some(organization) = organization {
				let info = self.organization(me, organization).await?;

				if let Some(need) = info.needs {
					return Err(AuthError::OrganizationPolicy(need));
				}

				Some(info)
			} else {
				self.organization_options()?;
				None
			};

			Session::update()
				.filter(|row| row.id.eq(me.session))
				.set(|row| row.organization_id, organization)
				.run(&self.inner.db)
				.await?;
			Ok(active.map(ActiveOrganization::from))
		}

		/// The organization `me`'s session works in, while they're still in
		/// it and the session meets its policy.
		///
		/// # Errors
		///
		/// When the database fails.
		pub async fn active_organization(
			&self,
			me: &SignedIn,
		) -> Result<Option<ActiveOrganization>> {
			if !self.has_organizations() {
				return Ok(None);
			}

			let Some(organization) = Session::find(&self.inner.db, me.session)
				.await?
				.and_then(|session| session.organization_id)
			else {
				return Ok(None);
			};

			match self.organization(me, organization).await {
				Ok(info) if info.needs.is_none() => Ok(Some(info.into())),
				Ok(_) | Err(AuthError::NotFound) => Ok(None),
				Err(error) => Err(error),
			}
		}

		/// The organization a new session of `account` starts in: the one
		/// its latest session worked in, while it's still in it.
		pub(crate) async fn starting_organization(
			&self,
			connection: &impl Connection,
			account: Id<Account>,
		) -> Result<Option<Id<Organization>>> {
			if !self.has_organizations() {
				return Ok(None);
			}

			let Some(organization) = Session::query()
				.filter(|row| row.account_id.eq(account) & row.organization_id.is_not_null())
				.order_by(|row| row.created_at.desc())
				.first(connection)
				.await?
				.and_then(|session| session.organization_id)
			else {
				return Ok(None);
			};
			let member = Membership::query()
				.filter(|row| row.organization_id.eq(organization) & row.account_id.eq(account))
				.count(connection)
				.await? > 0;
			Ok(member.then_some(organization))
		}

		/// Has a new session that signed in through `organization`'s single
		/// sign-on work in it, while its account is in it, which its policy
		/// may ask for.
		pub(crate) async fn work_in(
			&self,
			tx: &Tx,
			sign_in: &mut SignIn,
			organization: Id<Organization>,
		) -> Result<()> {
			let member = Membership::query()
				.filter(|row| {
					row.organization_id.eq(organization)
						& row.account_id.eq(sign_in.session.account_id)
				})
				.count(tx)
				.await?;

			if member == 0 {
				return Ok(());
			}

			Session::update()
				.filter(|row| row.id.eq(sign_in.session.id))
				.set(|row| row.organization_id, Some(organization))
				.set(|row| row.sso_organization_id, Some(organization))
				.run(tx)
				.await?;
			sign_in.session.organization_id = Some(organization);
			sign_in.session.sso_organization_id = Some(organization);
			Ok(())
		}

		/// `organization` and `account`'s membership of it.
		pub(super) async fn membership_of(
			&self,
			account: Id<Account>,
			organization: Id<Organization>,
		) -> Result<(Organization, Membership)> {
			let db = &self.inner.db;
			let membership = Membership::query()
				.filter(|row| row.organization_id.eq(organization) & row.account_id.eq(account))
				.first(db)
				.await?
				.ok_or(AuthError::NotFound)?;
			let row = Organization::find(db, organization)
				.await?
				.ok_or(AuthError::NotFound)?;
			Ok((row, membership))
		}

		/// The organizations `account` is in, the oldest membership first,
		/// as an operator sees them: none when the app has none.
		pub(crate) async fn account_organizations(
			&self,
			account: Id<Account>,
		) -> Result<Vec<AccountOrganization>> {
			if !self.has_organizations() {
				return Ok(Vec::new());
			}

			let db = &self.inner.db;
			let memberships = Membership::query()
				.filter(|row| row.account_id.eq(account))
				.order_by(|row| row.created_at.asc())
				.all(db)
				.await?;
			let ids: Vec<Id<Organization>> = memberships
				.iter()
				.map(|membership| membership.organization_id)
				.collect();
			let organizations = Organization::query()
				.filter(|row| row.id.in_list(ids))
				.all(db)
				.await?;

			Ok(memberships
				.into_iter()
				.filter_map(|membership| {
					let organization = organizations
						.iter()
						.find(|row| row.id == membership.organization_id)?;
					Some(AccountOrganization {
						id: organization.id,
						slug: organization.slug.clone(),
						name: organization.name.clone(),
						role: membership.role,
						joined_at: membership.created_at,
					})
				})
				.collect())
		}

		/// How many people are in `organization`.
		pub(super) async fn member_count(&self, organization: Id<Organization>) -> Result<u64> {
			Ok(Membership::query()
				.filter(|row| row.organization_id.eq(organization))
				.count(&self.inner.db)
				.await?)
		}

		/// Before `account` is deleted: the organizations it alone is in go
		/// with it, and it may not leave any without an owner.
		pub(crate) async fn organizations_before_deleting(
			&self,
			tx: &Tx,
			account: Id<Account>,
		) -> Result<()> {
			let memberships = Membership::query()
				.filter(|row| row.account_id.eq(account))
				.all(tx)
				.await?;

			for membership in memberships {
				let organization = membership.organization_id;
				let others = Membership::query()
					.filter(|row| row.organization_id.eq(organization) & row.account_id.ne(account))
					.all(tx)
					.await?;

				if others.is_empty() {
					self.changing(tx, organization, Some(account), OrganizationChange::Delete)
						.await?;
					Organization::query()
						.filter(|row| row.id.eq(organization))
						.delete(tx)
						.await?;
				} else if membership.role == OWNER_ROLE
					&& !others.iter().any(|other| other.role == OWNER_ROLE)
				{
					let name = Organization::find(tx, organization)
						.await?
						.map(|row| row.name)
						.unwrap_or_default();
					return Err(AuthError::DeleteRefused(format!(
						"you're the only owner of {name}: make someone else an owner, or delete \
						 it, first"
					)));
				}
			}

			Ok(())
		}

		/// Moves `absorbed`'s memberships to `survivor` as the accounts
		/// merge. Where both are in an organization, the survivor keeps its
		/// role, or becomes an owner if the absorbed account was one.
		pub(crate) async fn merge_memberships(
			&self,
			tx: &Tx,
			survivor: Id<Account>,
			absorbed: Id<Account>,
		) -> Result<()> {
			let theirs = Membership::query()
				.filter(|row| row.account_id.eq(absorbed))
				.all(tx)
				.await?;

			for membership in theirs {
				let kept = Membership::query()
					.filter(|row| {
						row.organization_id.eq(membership.organization_id)
							& row.account_id.eq(survivor)
					})
					.first(tx)
					.await?;

				match kept {
					Some(kept) => {
						if membership.role == OWNER_ROLE && kept.role != OWNER_ROLE {
							Membership::update()
								.filter(|row| row.id.eq(kept.id))
								.set(|row| row.role, OWNER_ROLE.to_owned())
								.run(tx)
								.await?;
						}

						Membership::query()
							.filter(|row| row.id.eq(membership.id))
							.delete(tx)
							.await?;
					}
					None => {
						Membership::update()
							.filter(|row| row.id.eq(membership.id))
							.set(|row| row.account_id, survivor)
							.run(tx)
							.await?;
					}
				}
			}

			Ok(())
		}
	}

	/// The API's view of `organization`, for `membership`'s holder.
	pub(super) fn info(
		options: &OrganizationOptions,
		organization: &Organization,
		membership: &Membership,
		members: u64,
	) -> OrganizationInfo {
		OrganizationInfo {
			id: organization.id,
			slug: organization.slug.clone(),
			name: organization.name.clone(),
			image_url: organization.image_url.clone(),
			permissions: options.permissions(&membership.role),
			role: membership.role.clone(),
			members,
			created_at: organization.created_at,
			needs: None,
		}
	}

	/// Refuses unless `membership`'s role may do `permission`.
	pub(super) fn permit(
		options: &OrganizationOptions,
		membership: &Membership,
		permission: &str,
	) -> Result<()> {
		if options.allows(&membership.role, permission) {
			Ok(())
		} else {
			Err(AuthError::organization_refused(NOT_PERMITTED))
		}
	}

	/// Refuses unless `organization` has an owner besides `account`.
	pub(super) async fn require_another_owner(
		tx: &Tx,
		organization: Id<Organization>,
		account: Id<Account>,
	) -> Result<()> {
		let others = Membership::query()
			.filter(|row| {
				row.organization_id.eq(organization)
					& row.account_id.ne(account)
					& row.role.eq(OWNER_ROLE)
			})
			.count(tx)
			.await?;

		if others == 0 {
			return Err(AuthError::organization_refused(LAST_OWNER));
		}

		Ok(())
	}

	impl Auth {
		/// Tells the app's [`OnOrganization`](crate::OnOrganization) about
		/// `change`, which may refuse it.
		pub(super) async fn changing(
			&self,
			tx: &Tx,
			organization: Id<Organization>,
			actor: Option<Id<Account>>,
			change: OrganizationChange<'_>,
		) -> Result<()> {
			(self.inner.on_organization)(tx, organization, actor, change).await
		}

		/// Puts `account` in `organization` with `role`, once the app's
		/// hook agrees.
		pub(super) async fn add_member(
			&self,
			tx: &Tx,
			organization: Id<Organization>,
			account: Id<Account>,
			role: &str,
			how: Joining,
			actor: Option<Id<Account>>,
		) -> Result<Membership> {
			self.changing(
				tx,
				organization,
				actor,
				OrganizationChange::Join { account, role, how },
			)
			.await?;
			Ok(NewMembership {
				organization_id: organization,
				account_id: account,
				role: role.to_owned(),
			}
			.insert(tx)
			.await?)
		}

		/// Ends `membership`, once the app's hook agrees, and stops its
		/// holder's sessions working in its organization.
		pub(super) async fn end_membership(
			&self,
			tx: &Tx,
			membership: &Membership,
			how: Leaving,
			actor: Option<Id<Account>>,
		) -> Result<()> {
			self.changing(
				tx,
				membership.organization_id,
				actor,
				OrganizationChange::Leave {
					account: membership.account_id,
					role: &membership.role,
					how,
				},
			)
			.await?;
			super::rows::end_membership(tx, membership).await
		}
	}

	/// The primary addresses of `accounts`.
	pub(super) async fn addresses_of(
		connection: &impl Connection,
		accounts: Vec<Id<Account>>,
	) -> Result<Vec<EmailAddress>> {
		Ok(EmailAddress::query()
			.filter(|email| email.account_id.in_list(accounts) & email.is_primary.eq(true))
			.all(connection)
			.await?)
	}

	/// The address of `inviter`, among `addresses`.
	fn inviter_of(addresses: &[EmailAddress], inviter: Option<Id<Account>>) -> Option<Email> {
		let inviter = inviter?;
		addresses
			.iter()
			.find(|email| email.account_id == inviter)
			.map(|email| email.address.clone())
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn slugs_come_from_names() {
		assert_eq!(slug_from("Acme Labs, Inc."), "acme-labs-inc");
		assert_eq!(slug_from("  ÉCOLE 42 "), "cole-42");
		assert_eq!(slug_from("!!!"), "");
		assert_eq!(slug_from(&"a".repeat(60)).len(), 48);
		assert!(checked_slug("acme-labs").is_ok());
		assert!(checked_slug("a").is_err());
		assert!(checked_slug("-acme").is_err());
		assert!(checked_slug("acme--labs").is_err());

		assert!(checked_slug("Acme").is_err());
	}

	#[test]
	fn roles_say_what_they_may_do() {
		let options = OrganizationOptions {
			roles: [
				(
					"billing".to_owned(),
					vec!["billing:manage".to_owned(), READ_MEMBERS.to_owned()],
				),
				("member".to_owned(), vec!["projects:read".to_owned()]),
				("contractor".to_owned(), Vec::new()),
			]
			.into(),
			..OrganizationOptions::default()
		};
		assert!(options.check().is_ok());
		// One of the app's own roles has what the app lists, and no more.
		assert!(options.permissions("contractor").is_empty());
		assert!(!options.allows("contractor", READ_MEMBERS));
		assert!(options.allows(OWNER_ROLE, "billing:manage"));
		assert!(options.allows(OWNER_ROLE, "anything:at-all"));
		assert!(options.allows(ADMIN_ROLE, MANAGE_MEMBERS));
		assert!(options.allows(ADMIN_ROLE, MANAGE_DOMAINS));

		assert!(!options.allows(ADMIN_ROLE, "billing:manage"));
		assert!(options.allows(MEMBER_ROLE, "projects:read"));

		assert!(!options.allows(MEMBER_ROLE, MANAGE_MEMBERS));
		assert!(!options.allows(MEMBER_ROLE, MANAGE_DOMAINS));
		assert_eq!(
			options.permissions("billing"),
			["billing:manage", READ_MEMBERS]
		);
		assert_eq!(options.permissions("gone"), [READ_MEMBERS]);
		assert_eq!(
			options.permissions(OWNER_ROLE),
			[
				"billing:manage",
				MANAGE_DOMAINS,
				MANAGE_MEMBERS,
				MANAGE_SSO,
				READ_MEMBERS,
				UPDATE_ORGANIZATION,
				"projects:read"
			]
			.map(str::to_owned)
			.into_iter()
			.collect::<std::collections::BTreeSet<_>>()
			.into_iter()
			.collect::<Vec<_>>()
		);
	}

	#[test]
	fn bad_options_say_why() {
		let with = |role: &str, permission: &str| OrganizationOptions {
			roles: [(role.to_owned(), vec![permission.to_owned()])].into(),
			..OrganizationOptions::default()
		};
		assert!(with("owner", "a:b").check().is_err());
		assert!(
			with("setup", "a:b").check().is_err(),
			"it stands for a setup link's IT admin"
		);
		assert!(with("Billing", "a:b").check().is_err());
		assert!(with("billing", "manage").check().is_err());
		assert!(with("billing", "Billing:manage").check().is_err());
		let options = OrganizationOptions {
			default_role: "owner".to_owned(),
			..OrganizationOptions::default()
		};
		assert!(options.check().is_err());

		let options = OrganizationOptions {
			invitation_page: "https://elsewhere.example/join".to_owned(),
			..OrganizationOptions::default()
		};
		assert!(options.check().is_err());
		let options = OrganizationOptions {
			setup_page: "//elsewhere.example/setup".to_owned(),
			..OrganizationOptions::default()
		};
		assert!(options.check().is_err());
	}

	#[test]
	fn logos_are_https_addresses() {
		assert_eq!(
			checked_image("https://cdn.example/logo.png").unwrap(),
			Some("https://cdn.example/logo.png".to_owned())
		);
		assert_eq!(checked_image("  ").unwrap(), None);
		assert!(checked_image("http://cdn.example/logo.png").is_err());
		assert!(checked_image("javascript:alert(1)").is_err());
	}
}
