//! Organisations, who is in them, and their invitations, which live in
//! auth's tables (`auth.organizations`, `auth.memberships`, and
//! `auth.invitations`), so single sign-on, directory sync, verified
//! domains, and setup links work on them too. The cloud keeps the rest of
//! what it knows about one, its plan and whose personal organisation it
//! is, in its own [`Tenant`] row with the same ID.
//!
//! Auth's tables show a request only the person's own memberships, and no
//! invitations at all, since auth's own methods check who may see what.
//! The cloud's operations make those checks themselves, in [`authorize`]
//! and here, so they read and write the tables as the system, in the
//! request's own transaction: [`Directory`].
//!
//! [`authorize`]: super::authorize

use leptoskit_auth::Account;
use leptoskit_auth::AuthError;
use leptoskit_auth::Membership;
use leptoskit_auth::Organization;
use leptoskit_auth::organization_rows;
use leptoskit_db::Db;
use leptoskit_db::Id;
use leptoskit_db::Read;
use leptoskit_db::SystemTx;
use leptoskit_db::Timestamp;
use leptoskit_db::Tracked;
use leptoskit_db::Tx;
use leptoskit_rpc as rpc;

use crate::access::Role;
use crate::tables::NewTenant;
use crate::tables::Tenant;

/// Why the cloud reads and writes auth's organisation tables as the
/// system, for the audit log.
const REASON: &str = "cloud: organisations, members, and invitations live in auth's tables";

/// A connection the cloud reads auth's organisation tables through, as
/// the system, once its own checks allow it: a request's transaction, the
/// database a query reads, or the system's own handle.
pub(crate) trait Directory: Read {
	/// The same connection, bypassing auth's policies.
	type System<'a>: Read
	where
		Self: 'a;

	/// The same connection, bypassing auth's policies.
	///
	/// # Errors
	///
	/// When the transaction is under row-level security, which the cloud
	/// doesn't use.
	fn directory(&self) -> leptoskit_db::Result<Self::System<'_>>;
}

impl Directory for Tx {
	type System<'a> = SystemTx<'a>;

	fn directory(&self) -> leptoskit_db::Result<SystemTx<'_>> {
		self.system(REASON)
	}
}

impl Directory for Db {
	type System<'a> = Db;

	fn directory(&self) -> leptoskit_db::Result<Db> {
		Ok(self.system(REASON))
	}
}

impl Directory for Tracked<Db> {
	type System<'a> = Db;

	fn directory(&self) -> leptoskit_db::Result<Db> {
		Ok(self.connection().system(REASON))
	}
}

impl<D: Directory> Directory for &D {
	type System<'a>
		= D::System<'a>
	where
		Self: 'a;

	fn directory(&self) -> leptoskit_db::Result<D::System<'_>> {
		(**self).directory()
	}
}

/// A request's transaction, to change auth's organisation tables with.
///
/// # Errors
///
/// As [`Directory::directory`].
pub(crate) fn writing(tx: &Tx) -> leptoskit_db::Result<SystemTx<'_>> {
	tx.directory()
}

/// An organisation as the cloud works with it: auth's row, with its slug
/// and name, and the cloud's [`Tenant`], with its plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Org {
	pub(crate) id: Id<Organization>,
	/// What `/<org>` and `--org` call it, unique across the cloud.
	pub(crate) slug: String,
	/// What the console shows.
	pub(crate) name: String,
	/// The plan it is on, such as `hobby`.
	pub(crate) plan: String,
	pub(crate) overrides: crate::operator::LimitOverrides,
	/// The person whose personal organisation this is.
	pub(crate) personal_owner: Option<Id<Account>>,
	pub(crate) created_at: Timestamp,
	/// Whether its sign-in policy asks anything of a session: its single
	/// sign-on, a second step, or a recent sign-in.
	pub(crate) asks_sign_in: bool,
}

/// An organisation for [`Org::create`] to make.
#[derive(Clone, Copy, Debug)]
pub(crate) struct NewOrg<'a> {
	pub(crate) slug: &'a str,
	pub(crate) name: &'a str,
	pub(crate) plan: &'a str,
	/// The person whose personal organisation it is, when it's one.
	pub(crate) personal_owner: Option<Id<Account>>,
	/// Who makes it, and owns it.
	pub(crate) owner: Id<Account>,
}

impl Org {
	/// Makes `new` in auth's tables, with the cloud's [`Tenant`] and its
	/// owner as its only member.
	///
	/// # Errors
	///
	/// [`AuthError::SlugTaken`] when the slug is in use, and
	/// [`AuthError::Db`] with a conflict when the person has a personal
	/// organisation already; [`AuthError::InvalidName`] and
	/// [`AuthError::OrganizationRefused`] for a name or slug auth won't
	/// keep; when the database fails.
	pub(crate) async fn create(tx: &Tx, new: NewOrg<'_>) -> Result<Self, AuthError> {
		let organization = organization_rows(&writing(tx)?)
			.create(new.slug, new.name, new.owner)
			.await?;
		let tenant = NewTenant {
			limit_overrides: None,
			id: organization.id,
			plan: new.plan.to_owned(),
			personal_owner: new.personal_owner,
			created_by: new.owner,
		}
		.insert(tx)
		.await?;
		Ok(Self::of(organization, tenant))
	}

	/// Auth's row and the cloud's for one organisation.
	pub(super) fn of(organization: Organization, tenant: Tenant) -> Self {
		Self {
			id: organization.id,
			slug: organization.slug,
			name: organization.name,
			plan: tenant.plan,
			overrides: tenant.limit_overrides.map(|v| v.0).unwrap_or_default(),
			personal_owner: tenant.personal_owner,
			created_at: organization.created_at,
			asks_sign_in: organization.require_sso
				|| organization.require_second_step
				|| organization.session_hours.is_some(),
		}
	}

	/// The organisation `id`, if it's the cloud's.
	///
	/// # Errors
	///
	/// When the database fails.
	pub(crate) async fn find(
		db: &impl Directory,
		id: Id<Organization>,
	) -> leptoskit_db::Result<Option<Self>> {
		let Some(tenant) = Tenant::query()
			.filter(|row| row.id.eq(id))
			.first(db)
			.await?
		else {
			return Ok(None);
		};
		let organization = Organization::query()
			.filter(|row| row.id.eq(id))
			.first(&db.directory()?)
			.await?;
		Ok(organization.map(|organization| Self::of(organization, tenant)))
	}

	/// The organisation `id`, which must be there.
	///
	/// # Errors
	///
	/// [`DbError::NotFound`](leptoskit_db::DbError::NotFound) when it isn't
	/// the cloud's; when the database fails.
	pub(crate) async fn one(
		db: &impl Directory,
		id: Id<Organization>,
	) -> leptoskit_db::Result<Self> {
		Self::find(db, id)
			.await?
			.ok_or_else(|| leptoskit_db::DbError::NotFound {
				table: "tenants".to_owned(),
			})
	}

	/// The organisation `id`.
	///
	/// # Errors
	///
	/// `NotFound` when it isn't the cloud's; when the database fails.
	pub(crate) async fn get(db: &impl Directory, id: Id<Organization>) -> rpc::Result<Self> {
		Self::find(db, id).await?.ok_or_else(|| {
			rpc::Error::not_found(format!(
				"organization_not_found: there is no organisation {id}"
			))
		})
	}

	/// The organisation whose slug is `slug`, if it's the cloud's.
	///
	/// # Errors
	///
	/// When the database fails.
	pub(crate) async fn by_slug(
		db: &impl Directory,
		slug: &str,
	) -> leptoskit_db::Result<Option<Self>> {
		let Some(organization) = Organization::query()
			.filter(|row| row.slug.eq(slug))
			.first(&db.directory()?)
			.await?
		else {
			return Ok(None);
		};
		let id = organization.id;
		let tenant = Tenant::query()
			.filter(|row| row.id.eq(id))
			.first(db)
			.await?;
		Ok(tenant.map(|tenant| Self::of(organization, tenant)))
	}

	/// `account`'s personal organisation, if they have one.
	///
	/// # Errors
	///
	/// When the database fails.
	pub(crate) async fn personal(
		db: &impl Directory,
		account: Id<Account>,
	) -> leptoskit_db::Result<Option<Self>> {
		let Some(tenant) = Tenant::query()
			.filter(|row| row.personal_owner.eq(Some(account)))
			.first(db)
			.await?
		else {
			return Ok(None);
		};
		let id = tenant.id;
		let organization = Organization::query()
			.filter(|row| row.id.eq(id))
			.first(&db.directory()?)
			.await?;
		Ok(organization.map(|organization| Self::of(organization, tenant)))
	}

	/// The organisations `ids` names that are the cloud's, in no order.
	///
	/// # Errors
	///
	/// When the database fails.
	pub(crate) async fn all_of(
		db: &impl Directory,
		ids: Vec<Id<Organization>>,
	) -> leptoskit_db::Result<Vec<Self>> {
		if ids.is_empty() {
			return Ok(Vec::new());
		}

		let tenants = Tenant::query()
			.filter(|row| row.id.in_list(ids.clone()))
			.all(db)
			.await?;
		let mut organizations = Organization::query()
			.filter(|row| row.id.in_list(ids))
			.all(&db.directory()?)
			.await?;
		Ok(tenants
			.into_iter()
			.filter_map(|tenant| {
				let at = organizations.iter().position(|row| row.id == tenant.id)?;
				Some(Self::of(organizations.swap_remove(at), tenant))
			})
			.collect())
	}
}

impl Role {
	/// The role as auth's tables keep it. The cloud's viewers are auth's
	/// built-in `member`s, who may only look.
	#[must_use]
	pub(crate) const fn auth_name(self) -> &'static str {
		match self {
			Self::Owner => leptoskit_auth::OWNER_ROLE,
			Self::Admin => leptoskit_auth::ADMIN_ROLE,
			Self::Developer => "developer",
			Self::Billing => "billing",
			Self::Viewer => leptoskit_auth::MEMBER_ROLE,
			Self::Contributor => "contributor",
		}
	}

	/// The role auth's tables keep as `name`. One the cloud doesn't have
	/// reads as a contributor's, which reaches nothing by itself.
	#[must_use]
	pub(crate) fn from_auth_name(name: &str) -> Self {
		Self::ALL
			.into_iter()
			.find(|role| role.auth_name() == name)
			.unwrap_or(Self::Contributor)
	}
}

/// Whether an organisation in auth's tables, the cloud's or not, has the
/// slug `slug`.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn slug_in_use(db: &impl Directory, slug: &str) -> leptoskit_db::Result<bool> {
	Ok(Organization::query()
		.filter(|row| row.slug.eq(slug))
		.count(&db.directory()?)
		.await?
		> 0)
}

/// Whether `account` is in any organisation.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn is_in_any(
	db: &impl Directory,
	account: Id<Account>,
) -> leptoskit_db::Result<bool> {
	Ok(Membership::query()
		.filter(|row| row.account_id.eq(account))
		.count(&db.directory()?)
		.await?
		> 0)
}

/// `account`'s membership of `organization`, with the cloud's role for it.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn membership_of(
	db: &impl Directory,
	organization: Id<Organization>,
	account: Id<Account>,
) -> leptoskit_db::Result<Option<(Membership, Role)>> {
	Ok(Membership::query()
		.filter(|row| row.organization_id.eq(organization) & row.account_id.eq(account))
		.first(&db.directory()?)
		.await?
		.map(|row| {
			let role = Role::from_auth_name(&row.role);
			(row, role)
		}))
}

/// Everyone in `organization`, with their role, oldest first.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn members_of(
	db: &impl Directory,
	organization: Id<Organization>,
) -> leptoskit_db::Result<Vec<(Membership, Role)>> {
	Ok(Membership::query()
		.filter(|row| row.organization_id.eq(organization))
		.order_by(|row| row.created_at.asc())
		.all(&db.directory()?)
		.await?
		.into_iter()
		.map(|row| {
			let role = Role::from_auth_name(&row.role);
			(row, role)
		})
		.collect())
}

/// How many of `organization`'s members have `role`.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn count_with(
	db: &impl Directory,
	organization: Id<Organization>,
	role: Role,
) -> leptoskit_db::Result<u64> {
	Membership::query()
		.filter(|row| row.organization_id.eq(organization) & row.role.eq(role.auth_name()))
		.count(&db.directory()?)
		.await
}

/// An organisation `slug` on `plan` for a test, owned by someone made for
/// it.
///
/// # Panics
///
/// When the database fails.
#[cfg(test)]
pub(crate) async fn made(db: &Db, slug: &str, plan: &str) -> Org {
	let db = db.system("test: an organisation");
	let address =
		leptoskit_db::Email::parse(format!("{slug}-owner@example.com")).expect("an address");
	let owner = leptoskit_auth::ensure_verified_email_account(&db, &address)
		.await
		.expect("an owner");
	let tx = db.begin().await.expect("a transaction");
	let organization = Org::create(
		&tx,
		NewOrg {
			slug,
			name: slug,
			plan,
			personal_owner: None,
			owner,
		},
	)
	.await
	.expect("an organisation");
	tx.commit().await.expect("committed");
	organization
}
