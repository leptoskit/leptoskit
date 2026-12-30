//! What someone can see, read in one statement each: the organisation and
//! project an operation names, the organisations they're in, and the
//! projects of one of them. Every operation starts with one of these, so
//! each is one round trip to the database however much it joins, through
//! unique indexes all the way: an organisation's slug, its tenant's key,
//! `(organization_id, account_id)` on memberships, `(organization_id, slug)`
//! on projects, and `(membership_id, project_id)` on project access.
//!
//! The statements join auth's tables, which only the system reads whole,
//! to the cloud's, so they run through [`Directory`] and say here who is
//! asking: each is bound to one account, and answers nothing of an
//! organisation they aren't in.

use leptoskit_auth::Account;
use leptoskit_auth::Membership;
use leptoskit_auth::Organization;
use leptoskit_db::Column;
use leptoskit_db::DbError;
use leptoskit_db::Dialect;
use leptoskit_db::Id;
use leptoskit_db::Read;
use leptoskit_db::Statement;
use leptoskit_db::Table;
use leptoskit_db::Value;

use super::organizations::Directory;
use super::organizations::Org;
use crate::access::ProjectRole;
use crate::access::Role;
use crate::tables::Project;
use crate::tables::ProjectAccess;
use crate::tables::Tenant;

/// An organisation someone is in, and the project asked for there.
#[derive(Debug)]
pub(crate) struct Seen {
	pub(crate) organization: Org,
	/// Their membership of it.
	pub(crate) membership: Id<Membership>,
	/// Their role in it.
	pub(crate) role: Role,
	/// The project asked for, when the organisation has it. They may not
	/// be allowed to see it: [`on_project`](Self::on_project) says.
	pub(crate) project: Option<Project>,
	/// The role they were given on that project, if any.
	pub(crate) given: Option<ProjectRole>,
}

impl Seen {
	/// What they are on the project asked for: the stronger of what their
	/// role in the organisation makes them and what they were given there.
	/// `None` when they can't see it.
	pub(crate) const fn on_project(&self) -> Option<ProjectRole> {
		ProjectRole::stronger(self.role.in_projects(), self.given)
	}
}

/// The organisation `slug`, if `account` is in it, with their role there,
/// and its project `project` when one is named.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn organization(
	db: &impl Directory,
	account: Id<Account>,
	slug: &str,
	project: Option<&str>,
) -> leptoskit_db::Result<Option<Seen>> {
	let db = db.directory()?;
	let dialect = db.dialect();
	let mut binds = Binds::new(dialect);
	let (slug, account) = (binds.text(slug), binds.id(account)?);
	let mut select = columns_of_an_organization();
	let mut from = format!(
		"{organizations} AS o JOIN {tenants} AS t ON t.id = o.id JOIN {memberships} AS m ON \
		 m.organization_id = o.id AND m.account_id = {account}",
		organizations = name_of::<Organization>(dialect),
		tenants = name_of::<Tenant>(dialect),
		memberships = name_of::<Membership>(dialect),
	);

	if let Some(project) = project {
		let project = binds.text(project);
		select = format!("{select}, {}, a.role", columns::<Project>("p"));
		from = format!(
			"{from} LEFT JOIN {projects} AS p ON p.organization_id = o.id AND p.slug = {project} \
			 LEFT JOIN {access} AS a ON a.membership_id = m.id AND a.project_id = p.id",
			projects = name_of::<Project>(dialect),
			access = name_of::<ProjectAccess>(dialect),
		);
	}

	let rows = binds
		.statement(format!("SELECT {select} FROM {from} WHERE o.slug = {slug}"))
		.reads::<Organization>()
		.reads::<Tenant>()
		.reads::<Membership>()
		.reads::<Project>()
		.reads::<ProjectAccess>()
		.fetch(&db)
		.await?;
	let Some(row) = rows.into_iter().next() else {
		return Ok(None);
	};
	let mut row = row.into_iter();
	let (organization, membership, role) = an_organization(&mut row)?;
	let (project, given) = if project.is_some() {
		(maybe(&mut row)?, project_role(&mut row)?)
	} else {
		(None, None)
	};

	Ok(Some(Seen {
		organization,
		membership,
		role,
		project,
		given,
	}))
}

/// Every organisation of the cloud's that `account` is in, with their role
/// there, the first they joined first.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn organizations(
	db: &impl Directory,
	account: Id<Account>,
) -> leptoskit_db::Result<Vec<(Org, Role)>> {
	let db = db.directory()?;
	let dialect = db.dialect();
	let mut binds = Binds::new(dialect);
	let account = binds.id(account)?;
	let rows = binds
		.statement(format!(
			"SELECT {select} FROM {memberships} AS m JOIN {organizations} AS o ON o.id = \
			 m.organization_id JOIN {tenants} AS t ON t.id = o.id WHERE m.account_id = {account} \
			 ORDER BY m.created_at, m.id",
			select = columns_of_an_organization(),
			organizations = name_of::<Organization>(dialect),
			tenants = name_of::<Tenant>(dialect),
			memberships = name_of::<Membership>(dialect),
		))
		.reads::<Organization>()
		.reads::<Tenant>()
		.reads::<Membership>()
		.fetch(&db)
		.await?;

	rows.into_iter()
		.map(|row| {
			let (organization, _, role) = an_organization(&mut row.into_iter())?;
			Ok((organization, role))
		})
		.collect()
}

/// The projects of `organization` that the member `membership`, whose role
/// there is `role`, can see, by slug, with what they are on each.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn projects(
	db: &impl Directory,
	organization: Id<Organization>,
	membership: Id<Membership>,
	role: Role,
) -> leptoskit_db::Result<Vec<(Project, ProjectRole)>> {
	let db = db.directory()?;
	let dialect = db.dialect();
	let everywhere = role.in_projects();
	let mut binds = Binds::new(dialect);
	let (organization, membership) = (binds.id(organization)?, binds.id(membership)?);
	// Someone who sees no project by their role in the organisation sees
	// the ones they were given, which the inner join finds from their
	// membership, however many projects the organisation has.
	let join = if everywhere.is_some() {
		"LEFT JOIN"
	} else {
		"JOIN"
	};

	let rows = binds
		.statement(format!(
			"SELECT {select}, a.role FROM {projects} AS p {join} {access} AS a ON a.project_id = \
			 p.id AND a.membership_id = {membership} WHERE p.organization_id = {organization} \
			 ORDER BY p.slug",
			select = columns::<Project>("p"),
			projects = name_of::<Project>(dialect),
			access = name_of::<ProjectAccess>(dialect),
		))
		.reads::<Project>()
		.reads::<ProjectAccess>()
		.fetch(&db)
		.await?;
	let mut seen = Vec::with_capacity(rows.len());

	for row in rows {
		let mut row = row.into_iter();
		let project = one(&mut row)?;

		if let Some(role) = ProjectRole::stronger(everywhere, project_role(&mut row)?) {
			seen.push((project, role));
		}
	}

	Ok(seen)
}

/// A role given on a project: to whom, and on the project of which slug.
pub(crate) struct Given {
	pub(crate) account: Id<Account>,
	pub(crate) project: String,
	pub(crate) access: ProjectAccess,
}

/// Every role given on a project of `organization`, by project and then the
/// first given first.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn access_in(
	db: &impl Directory,
	organization: Id<Organization>,
) -> leptoskit_db::Result<Vec<Given>> {
	let db = db.directory()?;
	let dialect = db.dialect();
	let mut binds = Binds::new(dialect);
	let organization = binds.id(organization)?;
	let rows = binds
		.statement(format!(
			"SELECT {access_columns}, m.account_id, p.slug FROM {projects} AS p JOIN {access} AS a \
			 ON a.project_id = p.id JOIN {memberships} AS m ON m.id = a.membership_id WHERE \
			 p.organization_id = {organization} ORDER BY p.slug, a.created_at, a.id",
			access_columns = columns::<ProjectAccess>("a"),
			projects = name_of::<Project>(dialect),
			access = name_of::<ProjectAccess>(dialect),
			memberships = name_of::<Membership>(dialect),
		))
		.reads::<Project>()
		.reads::<ProjectAccess>()
		.reads::<Membership>()
		.fetch(&db)
		.await?;

	rows.into_iter()
		.map(|row| {
			let mut row = row.into_iter();
			let access: ProjectAccess = one(&mut row)?;
			Ok(Given {
				account: Id::from_value(row.next().unwrap_or(Value::Null))?,
				project: String::from_value(row.next().unwrap_or(Value::Null))?,
				access,
			})
		})
		.collect()
}

/// The columns [`an_organization`] reads, from `o`, `t`, and `m`.
fn columns_of_an_organization() -> String {
	format!(
		"{}, {}, {}",
		columns::<Organization>("o"),
		columns::<Tenant>("t"),
		columns::<Membership>("m")
	)
}

/// An organisation and a membership of it, from
/// [`columns_of_an_organization`].
fn an_organization(
	row: &mut impl Iterator<Item = Value>,
) -> leptoskit_db::Result<(Org, Id<Membership>, Role)> {
	let organization = Org::of(one(row)?, one(row)?);
	let membership: Membership = one(row)?;
	Ok((
		organization,
		membership.id,
		Role::from_auth_name(&membership.role),
	))
}

/// Every column of `T`, from the row `alias` names.
fn columns<T: Table>(alias: &str) -> String {
	let columns: Vec<String> = T::COLUMNS
		.iter()
		.map(|column| format!("{alias}.\"{column}\""))
		.collect();
	columns.join(", ")
}

/// `T`'s name, as `dialect` keeps it: a pack's tables have a schema of
/// their own on Postgres, and a prefix on SQLite.
fn name_of<T: Table>(dialect: Dialect) -> String {
	match (dialect, T::NAMESPACE) {
		(Dialect::Postgres, Some(namespace)) => format!("\"{namespace}\".\"{}\"", T::NAME),
		_ => format!("\"{}\"", T::flat_name()),
	}
}

/// The next columns of `row`, as a `T`.
fn one<T: Table>(row: &mut impl Iterator<Item = Value>) -> leptoskit_db::Result<T> {
	Ok(T::from_values(row.take(T::COLUMNS.len()).collect())?)
}

/// The next columns of `row`, as a `T`, or `None` where the join found
/// none, which leaves every one of them null.
fn maybe<T: Table>(row: &mut impl Iterator<Item = Value>) -> leptoskit_db::Result<Option<T>> {
	let values: Vec<Value> = row.take(T::COLUMNS.len()).collect();

	if values.iter().all(|value| matches!(value, Value::Null)) {
		return Ok(None);
	}

	Ok(Some(T::from_values(values)?))
}

/// The next column of `row`, as the role someone was given on a project.
fn project_role(
	row: &mut impl Iterator<Item = Value>,
) -> leptoskit_db::Result<Option<ProjectRole>> {
	Ok(Option::<ProjectRole>::from_value(
		row.next().unwrap_or(Value::Null),
	)?)
}

/// The values a statement binds, each answering its placeholder.
struct Binds {
	dialect: Dialect,
	values: Vec<Value>,
}

impl Binds {
	const fn new(dialect: Dialect) -> Self {
		Self {
			dialect,
			values: Vec::new(),
		}
	}

	fn text(&mut self, text: &str) -> String {
		self.bind(Value::Text(text.to_owned()))
	}

	fn id<T>(&mut self, id: Id<T>) -> leptoskit_db::Result<String>
	where
		Id<T>: Column,
	{
		let value = id.to_value().map_err(DbError::from)?;
		Ok(self.bind(value))
	}

	fn bind(&mut self, value: Value) -> String {
		self.values.push(value);

		let mark = match self.dialect {
			Dialect::Postgres => '$',
			Dialect::Sqlite => '?',
		};

		format!("{mark}{}", self.values.len())
	}

	fn statement(self, sql: String) -> Statement {
		Statement::new(sql, self.values)
	}
}
