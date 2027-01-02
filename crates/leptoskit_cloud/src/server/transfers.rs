//! The body of [`transfer_project`](crate::projects::transfer_project): a
//! project moves to another organisation with everything in it, and what it
//! runs keeps running.
//!
//! Almost everything in a project hangs off its own ID or its
//! environments', so it moves by changing whose the project is: its
//! environments, variables, domains, placements, logs, and the clusters'
//! namespaces ([`Project::made_in`]). What this does beside that, all in the
//! one transaction that moves it:
//!
//! - what is sealed with the old organisation's data key is opened and sealed
//!   again with the new one's, bound to its new place: secrets, the
//!   passwords of managed databases, and what hosted notifications and
//!   managed analytics share;
//! - the rows that name the organisation beside the project follow it:
//!   deployments, databases and their backups, notifications, and analytics;
//! - what let the old organisation's people and programs in stops: the API
//!   tokens bound to the project, and the roles given on it. The new
//!   organisation's roles decide from then on.
//!
//! What it used before stays the old organisation's to pay for, since
//! `usage_totals` names both, and so do the source archives it was built
//! from and the logs already counted, until they expire. Its next build
//! starts from empty caches, as the caches of one organisation never serve
//! another.
//!
//! Nothing is sent to a cluster and nothing restarts, so a transfer is as
//! quick as its transaction, and that takes no more statements for a
//! project with a thousand deployments and secrets than for one with ten.

use std::collections::HashMap;

use leptoskit_db::Connection;
use leptoskit_db::Id;
use leptoskit_db::Statement;
use leptoskit_db::Table as _;
use leptoskit_db::Tx;
use leptoskit_db::Value;
use leptoskit_rpc as rpc;

use super::Shipping;
use super::audit;
use super::audit::Actor;
use super::authorize;
use super::authorize::Access;
use super::billing;
use super::deployments;
use super::identity::client;
use super::organizations::Org;
use super::projects;
use super::vault;
use super::vault::Place;
use super::vault::Unwrapped;
use super::vault::Vault;
use crate::access::Permission;
use crate::operator::JobState;
use crate::projects::TransferredProject;
use crate::tables::AnalyticsTenant;
use crate::tables::ApiToken;
use crate::tables::Database;
use crate::tables::DatabaseBackup;
use crate::tables::Deployment;
use crate::tables::Domain;
use crate::tables::Environment;
use crate::tables::InvitationProject;
use crate::tables::Job;
use crate::tables::NotificationTenant;
use crate::tables::Placement;
use crate::tables::Project;
use crate::tables::ProjectAccess;
use crate::tables::Secret;

/// The most secrets one statement writes again: two values each, well
/// under what either database binds in one.
const SEALED_AT_ONCE: usize = 400;

pub(crate) async fn transfer_project(
	cx: &rpc::MutationCx,
	organization: &str,
	project: &str,
	to: &str,
	slug: Option<String>,
	confirm: &str,
) -> rpc::Result<TransferredProject> {
	let tx = cx.tx();
	let (from, project) = authorize::project(
		tx,
		cx.context(),
		organization,
		project,
		Permission::TransferProject,
	)
	.await?;
	let mut into = authorize::organization(tx, cx.context(), to, Permission::CreateProject).await?;

	if into.organization.id == from.organization.id {
		return Err(rpc::Error::invalid(format!(
			"same_organization: `{}` is in `{to}` already",
			project.slug
		)));
	}

	projects::confirmed(confirm, &project.slug, "transfer the project", "slug")?;

	let slug = match slug {
		Some(slug) => {
			projects::check_project_slug(&slug)?;
			slug
		}
		None => project.slug.clone(),
	};

	let project_id = project.id;
	let environments = Environment::query()
		.filter(|row| row.project_id.eq(project_id))
		.all(tx)
		.await?;
	refuse_while_busy(tx, &project, &environments).await?;
	refuse_a_taken_slug(tx, &into.organization, &from.organization, &project, &slug).await?;
	// A grant past its date decides no limit or cap checked here.
	let services = super::plans::settle_for_check(cx, &mut into.organization).await?;
	refuse_over_limits(tx, services.shipping(), &into, &project, &environments).await?;

	let old_slug = project.slug.clone();
	let moved = Moving {
		tx,
		from: &from.organization,
		into: &into.organization,
		environments: &environments,
	}
	.carry_out(&services.shipping().vault, project, &slug)
	.await?;

	for (organization, target) in [
		(
			&from.organization,
			format!(
				"{old_slug} to {}/{slug}; API tokens revoked: {}; roles on it removed: {}",
				into.organization.slug, moved.tokens, moved.roles
			),
		),
		(
			&into.organization,
			format!("{slug} from {}/{old_slug}", from.organization.slug),
		),
	] {
		audit::record(
			tx,
			&Actor::from(&from.caller),
			"project.transfer",
			Some(organization.id),
			Some(project_id),
			Some(target),
			&client(cx.context()),
		)
		.await?;
	}

	Ok(TransferredProject {
		organization: into.organization.slug.clone(),
		// Its logo stays with it.
		project: crate::projects::ProjectSummary {
			picture: super::pictures::of_project(cx.tx(), moved.project.id).await?,
			..projects::summary(&moved.project, into.on_project())
		},
		revoked_tokens: moved.tokens,
		removed_roles: moved.roles,
	})
}

/// `Conflict` (`deployment_in_flight`) while anything is under way in the
/// project: a deployment, or a job a worker was given or is about to be,
/// which names the organisation it is for.
async fn refuse_while_busy(
	tx: &Tx,
	project: &Project,
	environments: &[Environment],
) -> rpc::Result<()> {
	let project_id = project.id;
	let named = |id: Id<Environment>| environments.iter().find(|row| row.id == id);

	if let Some(shipping) = Deployment::query()
		.filter(|row| row.project_id.eq(project_id) & row.in_flight_environment.is_not_null())
		.first(tx)
		.await?
		&& let Some(environment) = named(shipping.environment_id)
	{
		deployments::refuse_in_flight(tx, environment).await?;
	}

	let under_way = Job::query()
		.filter(|job| {
			job.environment_id
				.in_list(environments.iter().map(|row| Some(row.id)))
				& (job.state.eq(JobState::Queued)
					| job.state.eq(JobState::Leased)
					| job.state.eq(JobState::Unknown))
		})
		.first(tx)
		.await?;

	match under_way.and_then(|job| job.environment_id).and_then(named) {
		Some(environment) => Err(deployments::still_busy(environment)),
		None => Ok(()),
	}
}

/// `Conflict` (`slug_taken`) when `into` has a project called `slug`.
async fn refuse_a_taken_slug(
	tx: &Tx,
	into: &Org,
	from: &Org,
	project: &Project,
	slug: &str,
) -> rpc::Result<()> {
	let organization_id = into.id;
	let taken = Project::query()
		.filter(|row| row.organization_id.eq(organization_id) & row.slug.eq(slug))
		.exists(tx)
		.await?;

	if !taken {
		return Ok(());
	}

	Err(rpc::Error::conflict(format!(
		"slug_taken: `{}` has a project `{slug}` already: give this one another slug there (`lk \
		 cloud project transfer {project} --org {} --to {} --slug <slug> --confirm {project}`)",
		into.slug,
		from.slug,
		into.slug,
		project = project.slug,
	)))
}

/// `Forbidden` when the plan `into`'s organisation is on wouldn't allow
/// the project as it is, so that moving it never stops what it runs: one
/// more project, the scale of each environment, its custom domains, and,
/// where it runs anything, the spend cap.
async fn refuse_over_limits(
	tx: &Tx,
	shipping: &Shipping,
	into: &Access,
	project: &Project,
	environments: &[Environment],
) -> rpc::Result<()> {
	let organization = &into.organization;
	billing::refuse_another_project(tx, shipping, organization, into.role, into.caller.account())
		.await?;

	for environment in environments {
		billing::refuse_scale_above_plan(
			shipping,
			organization,
			&environment.scale.0,
			billing::ScaleFrom::Saved(&environment.name),
		)?;
	}

	let ids: Vec<Id<Environment>> = environments.iter().map(|row| row.id).collect();
	let domains = Domain::query()
		.filter(|row| row.environment_id.in_list(ids.clone()))
		.count(tx)
		.await?;
	billing::refuse_domains_moving_in(tx, shipping, organization, &project.slug, domains).await?;

	let project_id = project.id;
	let live: HashMap<Id<Environment>, Deployment> = Deployment::query()
		.filter(|row| row.project_id.eq(project_id) & row.live_environment.is_not_null())
		.all(tx)
		.await?
		.into_iter()
		.map(|row| (row.environment_id, row))
		.collect();

	if live.is_empty() {
		return Ok(());
	}

	billing::refuse_over_cap(tx, shipping, into).await?;

	for placement in Placement::query()
		.filter(|row| row.environment_id.in_list(ids))
		.all(tx)
		.await?
	{
		let environment = environments
			.iter()
			.find(|row| row.id == placement.environment_id);

		if let (Some(environment), Some(live)) = (environment, live.get(&placement.environment_id))
		{
			billing::refuse_plan_limits_for_live(
				tx,
				shipping,
				organization,
				environment,
				&placement,
				live,
			)
			.await?;
		}
	}

	Ok(())
}

/// A project on its way from one organisation to another, once nothing
/// stands in its way.
struct Moving<'a> {
	tx: &'a Tx,
	from: &'a Org,
	into: &'a Org,
	environments: &'a [Environment],
}

/// The project where it is now, and what stopped on the way.
struct Moved {
	project: Project,
	tokens: u64,
	roles: u64,
}

impl Moving<'_> {
	async fn carry_out(
		&self,
		vault: &Vault,
		mut project: Project,
		slug: &str,
	) -> rpc::Result<Moved> {
		self.seal_again(vault, &project).await?;
		self.rename_owner(&project).await?;
		let (tokens, roles) = self.close_doors(&project).await?;

		project.home_id = Some(project.made_in());
		project.organization_id = self.into.id;
		// The previous organisation cannot consent for the new owner.
		project.collect_analytics = false;
		project.collect_crashes = false;
		project.collection_pending = false;
		project.collection_revision += 1;
		slug.clone_into(&mut project.slug);
		project
			.save(self.tx)
			.await
			.map_err(|error| super::account::slug_taken(error, slug))?;

		Ok(Moved {
			project,
			tokens,
			roles,
		})
	}

	fn environment_ids(&self) -> Vec<Id<Environment>> {
		self.environments.iter().map(|row| row.id).collect()
	}

	/// Opens what is sealed with the old organisation's data key, and seals
	/// it with the new one's, bound to the new organisation.
	async fn seal_again(&self, vault: &Vault, project: &Project) -> rpc::Result<()> {
		let tx = self.tx;
		let ids = self.environment_ids();
		let secrets = Secret::query()
			.filter(|row| row.environment_id.in_list(ids.clone()))
			.all(tx)
			.await?;
		let databases = Database::query()
			.filter(|row| row.environment_id.in_list(ids.clone()))
			.all(tx)
			.await?;
		let tenants = NotificationTenant::query()
			.filter(|row| row.environment_id.in_list(ids.clone()))
			.all(tx)
			.await?;
		let analytics = AnalyticsTenant::query()
			.filter(|row| row.environment_id.in_list(ids))
			.all(tx)
			.await?;

		if secrets.is_empty() && databases.is_empty() && tenants.is_empty() && analytics.is_empty()
		{
			return Ok(());
		}

		let keys = Rekeying {
			old: vault
				.data_key(tx, self.from.id)
				.await?
				.ok_or_else(vault::unavailable)?,
			new: vault.data_key_for_writing(tx, self.into.id).await?,
			from: self.from.id,
			into: self.into.id,
		};
		let secrets = secrets
			.iter()
			.map(|row| Ok((row.id, keys.secret(project, row)?)))
			.collect::<rpc::Result<Vec<_>>>()?;

		for batch in secrets.chunks(SEALED_AT_ONCE) {
			write_sealed(tx, batch).await?;
		}

		for mut row in databases {
			super::databases::seal_again(&mut row, &keys)?;
			row.save(tx).await?;
		}

		for mut row in tenants {
			super::notifications::seal_again(&mut row, &keys)?;
			row.save(tx).await?;
		}

		for mut row in analytics {
			super::analytics::seal_again(&mut row, &keys)?;
			row.save(tx).await?;
		}

		Ok(())
	}

	/// The rows that name the organisation beside the project, or beside one
	/// of its environments, name the new one. Written as SQL, so that when
	/// each last changed stays.
	async fn rename_owner(&self, project: &Project) -> rpc::Result<()> {
		let [into, of] = bound(self.tx, 1);

		for (table, belongs) in [
			(Deployment::NAME, format!("\"project_id\" = {of}")),
			(
				DatabaseBackup::NAME,
				format!(
					"\"environment_id\" IN (SELECT \"id\" FROM \"{}\" WHERE \"project_id\" = {of})",
					Environment::NAME
				),
			),
		] {
			self.tx
				.execute(Statement::new(
					format!("UPDATE \"{table}\" SET \"organization_id\" = {into} WHERE {belongs}"),
					vec![
						Value::Uuid(self.into.id.uuid()),
						Value::Uuid(project.id.uuid()),
					],
				))
				.await?;
		}

		Ok(())
	}

	/// Revokes the API tokens bound to the project and takes back the roles
	/// given on it, and those its open invitations would give; how many
	/// tokens, and how many roles people had.
	async fn close_doors(&self, project: &Project) -> rpc::Result<(u64, u64)> {
		let project_id = project.id;
		let tokens = ApiToken::update()
			.filter(|row| row.project_id.eq(Some(project_id)) & row.revoked_at.is_null())
			.set(|row| row.revoked_at, Some(leptoskit_db::now()))
			.run(self.tx)
			.await?;
		let roles = ProjectAccess::query()
			.filter(|row| row.project_id.eq(project_id))
			.delete(self.tx)
			.await?;
		InvitationProject::query()
			.filter(|row| row.project_id.eq(project_id))
			.delete(self.tx)
			.await?;
		Ok((tokens, roles))
	}
}

/// The two organisations' data keys, while what one sealed is sealed again
/// with the other.
pub(crate) struct Rekeying {
	pub(crate) old: Unwrapped,
	pub(crate) new: Unwrapped,
	pub(crate) from: Id<leptoskit_auth::Organization>,
	pub(crate) into: Id<leptoskit_auth::Organization>,
}

impl Rekeying {
	/// `row`'s value, sealed to its place in the new organisation.
	fn secret(&self, project: &Project, row: &Secret) -> rpc::Result<Vec<u8>> {
		let place = Place {
			organization: self.from,
			project: project.id,
			environment: row.environment_id,
			secret: row.id,
			name: &row.name,
			version: row.version,
		};
		let value = self.old.open(&place, &row.sealed)?;
		self.new.seal(
			&Place {
				organization: self.into,
				..place
			},
			&value,
		)
	}
}

/// Writes each secret's sealed value in one statement. Nothing else about
/// it changes, when it was last set included.
async fn write_sealed(tx: &Tx, sealed: &[(Id<Secret>, Vec<u8>)]) -> rpc::Result<()> {
	// Postgres takes a value it can't tell the type of for text.
	let bytes_type = match tx.dialect() {
		leptoskit_db::Dialect::Postgres => "bytea",
		leptoskit_db::Dialect::Sqlite => "blob",
	};

	let mut binds = Vec::with_capacity(sealed.len() * 2);
	let mut cases = String::new();
	let mut ids = Vec::with_capacity(sealed.len());

	for (row, bytes) in sealed {
		let [id, new] = bound(tx, binds.len() + 1);
		binds.push(Value::Uuid(row.uuid()));
		binds.push(Value::Bytes(bytes.clone()));
		cases.extend([" WHEN ", &id, " THEN CAST(", &new, " AS ", bytes_type, ")"]);
		ids.push(id);
	}

	tx.execute(Statement::new(
		format!(
			"UPDATE \"{table}\" SET \"sealed\" = CASE \"id\"{cases} END WHERE \"id\" IN ({ids})",
			table = Secret::NAME,
			ids = ids.join(", ")
		),
		binds,
	))
	.await?;
	Ok(())
}

/// The names, in `tx`'s SQL, of the value bound at `first` and of the one
/// after it.
fn bound(tx: &Tx, first: usize) -> [String; 2] {
	let mark = match tx.dialect() {
		leptoskit_db::Dialect::Postgres => '$',
		leptoskit_db::Dialect::Sqlite => '?',
	};

	[first, first + 1].map(|at| format!("{mark}{at}"))
}
