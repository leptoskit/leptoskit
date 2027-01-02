//! The bodies of [`crate::projects`]'s operations.

use leptoskit_db::Json;
use leptoskit_rpc as rpc;

use super::account::check_name;
use super::account::slug_taken;
use super::audit;
use super::audit::Actor;
use super::authorize;
use super::identity::client;
use super::services;
use crate::access::Permission;
use crate::access::ProjectRole;
use crate::access::RESERVED_ENVIRONMENT_NAMES;
use crate::access::RESERVED_PROJECT_SLUGS;
use crate::projects::CollectionChange;
use crate::projects::CollectionSettings;
use crate::projects::CreatedProject;
use crate::projects::Detected;
use crate::projects::EnvironmentKind;
use crate::projects::EnvironmentScale;
use crate::projects::EnvironmentSummary;
use crate::projects::PRODUCTION;
use crate::projects::ProjectDetail;
use crate::projects::ProjectSummary;
use crate::size::Region;
use crate::slug::Slug;
use crate::tables::Environment;
use crate::tables::NewEnvironment;
use crate::tables::NewProject;
use crate::tables::Project;

/// The most environments one project may have.
const MAX_ENVIRONMENTS: u64 = 50;

pub(crate) async fn projects(
	cx: &rpc::QueryCx,
	organization: &str,
) -> rpc::Result<Vec<ProjectSummary>> {
	let access = authorize::organization(
		cx.db(),
		cx.context(),
		organization,
		Permission::ViewOrganization,
	)
	.await?;
	let bound = access.caller.token().and_then(|token| token.project);
	let rows = super::seen::projects(
		cx.db(),
		access.organization.id,
		access.membership,
		access.role,
	)
	.await?;
	let mut pictures =
		super::pictures::of_projects(cx.db(), rows.iter().map(|(project, _)| project.id)).await?;
	Ok(rows
		.iter()
		// A project-bound token sees its project and no other.
		.filter(|(project, _)| bound.is_none_or(|bound| bound == project.id))
		.map(|(project, role)| ProjectSummary {
			picture: pictures.remove(&project.id),
			..summary(project, *role)
		})
		.collect())
}

/// `project`, on which the caller is `role`.
pub(crate) fn summary(project: &Project, role: ProjectRole) -> ProjectSummary {
	ProjectSummary {
		id: project.id.uuid(),
		slug: project.slug.clone(),
		name: project.name.clone(),
		region: project.region.clone(),
		role,
		created_at: project.created_at,
		picture: None,
	}
}

pub(crate) fn environment_summary(environment: &Environment) -> EnvironmentSummary {
	EnvironmentSummary {
		id: environment.id.uuid(),
		name: environment.name.clone(),
		kind: environment.kind,
		scale: environment.scale.0.clone(),
		revision: environment.revision,
		scale_differs: environment.scale_differs,
		restarts: false,
		still_over: Vec::new(),
		created_at: environment.created_at,
		updated_at: environment.updated_at,
	}
}

fn detected(project: &Project) -> Detected {
	Detected {
		targets: project.detected_targets.0.clone(),
		variables: project.detected_variables.0.clone(),
	}
}

/// A project's environments, `production` first and then by age.
async fn environments_of(
	db: &impl leptoskit_db::Read,
	project: &Project,
) -> rpc::Result<Vec<EnvironmentSummary>> {
	let project_id = project.id;
	let mut rows = Environment::query()
		.filter(|environment| environment.project_id.eq(project_id))
		.order_by(|environment| environment.created_at.asc())
		.all(db)
		.await?;
	rows.sort_by_key(|environment| environment.kind != EnvironmentKind::Production);
	Ok(rows.iter().map(environment_summary).collect())
}

pub(crate) async fn project(
	cx: &rpc::QueryCx,
	organization: &str,
	project: &str,
) -> rpc::Result<ProjectDetail> {
	let (access, project) = authorize::project(
		cx.db(),
		cx.context(),
		organization,
		project,
		Permission::ViewProjects,
	)
	.await?;
	Ok(ProjectDetail {
		collection: collection(&project)?,
		environments: environments_of(cx.db(), &project).await?,
		detected: detected(&project),
		project: ProjectSummary {
			picture: super::pictures::of_project(cx.db(), project.id).await?,
			..summary(&project, access.on_project())
		},
	})
}

/// Checks a slug: the slug rules, and not one of `reserved`.
fn check_slug(slug: &str, reserved: &[&str], what: &str) -> rpc::Result<()> {
	Slug::parse(slug).map_err(|error| rpc::Error::invalid(format!("invalid_slug: {error}")))?;

	if reserved.contains(&slug) {
		return Err(rpc::Error::invalid(format!(
			"invalid_slug: `{slug}` is one of the console's own addresses, so it can't name \
			 {what}"
		)));
	}

	Ok(())
}

/// Checks a slug a project is to have.
pub(crate) fn check_project_slug(slug: &str) -> rpc::Result<()> {
	check_slug(slug, &RESERVED_PROJECT_SLUGS, "a project")
}

pub(crate) async fn create_project(
	cx: &rpc::MutationCx,
	organization: &str,
	slug: String,
	name: String,
	region: Option<String>,
	detected: Detected,
) -> rpc::Result<CreatedProject> {
	let mut access = authorize::organization(
		cx.tx(),
		cx.context(),
		organization,
		Permission::CreateProject,
	)
	.await?;
	// A grant past its date decides no limit or cap checked here.
	let services = &super::plans::settle_for_check(cx, &mut access.organization).await?;
	check_project_slug(&slug)?;
	let name = check_name(&name)?;

	let region = match region {
		Some(region) => region,
		None => services.default_region().to_owned(),
	};

	let region = Region::parse(&region)
		.map_err(|error| rpc::Error::invalid(format!("invalid_region: {error}")))?;
	let detected = detected
		.checked()
		.map_err(|error| rpc::Error::invalid(format!("invalid_detected: {error}")))?;
	let organization_id = access.organization.id;
	super::billing::refuse_another_project(
		cx.tx(),
		services.shipping(),
		&access.organization,
		access.role,
		access.caller.account(),
	)
	.await?;

	let project = NewProject {
		organization_id,
		slug: slug.clone(),
		name,
		region: region.as_str().to_owned(),
		detected_targets: Json(detected.targets.clone()),
		detected_variables: Json(detected.variables.clone()),
		home_id: None,
		picture_removed: false,
		collection_pending: true,
		collect_analytics: false,
		collect_crashes: false,
		analytics_retention_days: 90,
		collection_revision: 0,
	}
	.insert(cx.tx())
	.await
	.map_err(|error| slug_taken(error, &slug))?;
	let environment = NewEnvironment {
		project_id: project.id,
		name: PRODUCTION.to_owned(),
		kind: EnvironmentKind::Production,
		scale: Json(EnvironmentScale::sleeping()),
		scale_differs: false,
	}
	.insert(cx.tx())
	.await?;
	audit::record(
		cx.tx(),
		&Actor::from(&access.caller),
		"project.create",
		Some(organization_id),
		Some(project.id),
		Some(slug),
		&client(cx.context()),
	)
	.await?;

	Ok(CreatedProject {
		project: summary(&project, access.on_project()),
		environment: environment_summary(&environment),
		detected,
	})
}

/// `Invalid` (`confirmation_mismatch`) unless `confirm` is `expected`, typed
/// back: the `what` (`slug` or `name`) of what is about to be `done`, such as
/// "delete the project". The command line adds the flag that takes it.
pub(crate) fn confirmed(confirm: &str, expected: &str, done: &str, what: &str) -> rpc::Result<()> {
	if confirm != expected {
		return Err(rpc::Error::invalid(format!(
			"confirmation_mismatch: to {done}, confirm with its {what}, `{expected}`"
		)));
	}

	Ok(())
}

pub(crate) async fn delete_project(
	cx: &rpc::MutationCx,
	organization: &str,
	project: &str,
	confirm: &str,
) -> rpc::Result<()> {
	let (access, row) = authorize::project(
		cx.tx(),
		cx.context(),
		organization,
		project,
		Permission::DeleteProject,
	)
	.await?;
	confirmed(confirm, &row.slug, "delete the project", "slug")?;
	let organization_id = access.organization.id;
	let project_id = row.id;
	let removals = before_removal(cx, &access.organization, &row).await?;
	let target = format!("{} {}", row.id, row.slug);
	super::images::forget_project(cx.tx(), project_id).await?;
	// Its environments and the tokens bound to it go with it.
	row.destroy(cx.tx()).await?;
	audit::record(
		cx.tx(),
		&Actor::from(&access.caller),
		"project.delete",
		Some(organization_id),
		Some(project_id),
		Some(target),
		&client(cx.context()),
	)
	.await?;
	wake_after(cx, removals)
}

pub(crate) async fn environments(
	cx: &rpc::QueryCx,
	organization: &str,
	project: &str,
) -> rpc::Result<Vec<EnvironmentSummary>> {
	let (_, project) = authorize::project(
		cx.db(),
		cx.context(),
		organization,
		project,
		Permission::ViewProjects,
	)
	.await?;
	environments_of(cx.db(), &project).await
}

/// The environment `name` in `project`, or `NotFound`.
pub(crate) async fn environment(
	db: &impl leptoskit_db::Read,
	project: &Project,
	name: &str,
) -> rpc::Result<Environment> {
	let project_id = project.id;
	Environment::query()
		.filter(|environment| environment.project_id.eq(project_id) & environment.name.eq(name))
		.first(db)
		.await?
		.ok_or_else(|| {
			rpc::Error::not_found(format!(
				"environment_not_found: `{}` has no environment `{name}`",
				project.slug
			))
		})
}

pub(crate) async fn create_environment(
	cx: &rpc::MutationCx,
	organization: &str,
	project: &str,
	name: String,
	kind: EnvironmentKind,
) -> rpc::Result<EnvironmentSummary> {
	let (access, project) = authorize::project(
		cx.tx(),
		cx.context(),
		organization,
		project,
		Permission::ManageEnvironments,
	)
	.await?;
	let environment = insert_environment(cx, &access, &project, name, kind).await?;
	Ok(environment_summary(&environment))
}

/// Makes the environment `name` in `project`, asleep and without a release.
/// The caller has checked that `access` may.
///
/// # Errors
///
/// `Invalid` for a name or a kind it can't have, and `Conflict` when the
/// name is taken or the project is full.
pub(crate) async fn insert_environment(
	cx: &rpc::MutationCx,
	access: &authorize::Access,
	project: &Project,
	name: String,
	kind: EnvironmentKind,
) -> rpc::Result<Environment> {
	if kind == EnvironmentKind::Production || name == PRODUCTION {
		return Err(rpc::Error::invalid(
			"invalid_environment: a project has one production environment, `production`, which \
			 it was made with",
		));
	}

	check_slug(&name, &RESERVED_ENVIRONMENT_NAMES, "an environment")?;
	let project_id = project.id;
	let count = Environment::query()
		.filter(|environment| environment.project_id.eq(project_id))
		.count(cx.tx())
		.await?;

	if count >= MAX_ENVIRONMENTS {
		return Err(rpc::Error::conflict(format!(
			"too_many_environments: `{}` has {MAX_ENVIRONMENTS} environments",
			project.slug
		)));
	}

	let environment = NewEnvironment {
		project_id,
		name: name.clone(),
		kind,
		scale: Json(EnvironmentScale::sleeping()),
		scale_differs: false,
	}
	.insert(cx.tx())
	.await
	.map_err(|error| match error {
		leptoskit_db::DbError::Conflict { .. } => rpc::Error::conflict(format!(
			"name_taken: `{}` already has an environment `{name}`",
			project.slug
		)),
		other => other.into(),
	})?;

	audit::record(
		cx.tx(),
		&Actor::from(&access.caller),
		"environment.create",
		Some(access.organization.id),
		Some(project_id),
		Some(format!("{name} ({kind})")),
		&client(cx.context()),
	)
	.await?;
	Ok(environment)
}

pub(crate) async fn update_environment(
	cx: &rpc::MutationCx,
	organization: &str,
	project: &str,
	environment_name: &str,
	revision: i64,
	scale: EnvironmentScale,
) -> rpc::Result<EnvironmentSummary> {
	let (mut access, project) = authorize::project(
		cx.tx(),
		cx.context(),
		organization,
		project,
		Permission::ManageEnvironments,
	)
	.await?;
	// A grant past its date decides no limit or cap checked here.
	let services = &super::plans::settle_for_check(cx, &mut access.organization).await?;
	let mut row = environment(cx.tx(), &project, environment_name).await?;
	let out_of_date = || {
		rpc::Error::conflict(format!(
			"stale_revision: `{environment_name}` changed since revision {revision}; read it \
			 again and retry"
		))
	};

	if row.revision != revision {
		return Err(out_of_date());
	}

	scale
		.check()
		.map_err(|error| rpc::Error::invalid(format!("invalid_scale: {error}")))?;
	super::billing::refuse_changed_scale_above_plan(
		services.shipping(),
		&access.organization,
		Some(&row.scale.0),
		&scale,
		super::billing::ScaleFrom::Saved(environment_name),
	)?;

	let mut restarts = false;

	if row.scale.0 != scale {
		row.scale = Json(scale);
		// The console's scale now differs from the last deployment's
		// `leptoskit.toml` until the next deployment reads it.
		row.scale_differs = true;
		row.save(cx.tx()).await.map_err(|error| {
			if error.is_stale() {
				out_of_date()
			} else {
				error.into()
			}
		})?;
		restarts = access.require(Permission::Deploy).is_ok()
			&& Box::pin(super::deployments::apply_live_scale(
				cx, services, &access, &project, &row,
			))
			.await?;
		audit::record(
			cx.tx(),
			&Actor::from(&access.caller),
			"environment.update",
			Some(access.organization.id),
			Some(project.id),
			Some(format!("{environment_name} revision {}", row.revision)),
			&client(cx.context()),
		)
		.await?;
	}

	// Stopped over the limits after the change, the processes still over
	// them, so the reply names what to change next.
	let environment_id = row.id;
	let still_over = if crate::tables::Placement::query()
		.filter(|placement| placement.environment_id.eq(environment_id))
		.first(cx.tx())
		.await?
		.is_some_and(|placement| {
			placement.suspended_reason.as_deref() == Some("plan_limit_exceeded")
		}) {
		super::billing::over_limits(services.shipping(), &access.organization, &row.scale.0)
	} else {
		Vec::new()
	};

	Ok(EnvironmentSummary {
		restarts,
		still_over,
		..environment_summary(&row)
	})
}

pub(crate) async fn delete_environment(
	cx: &rpc::MutationCx,
	organization: &str,
	project: &str,
	environment_name: &str,
	confirm: &str,
) -> rpc::Result<()> {
	let (access, project) = authorize::project(
		cx.tx(),
		cx.context(),
		organization,
		project,
		Permission::DeleteEnvironment,
	)
	.await?;
	let row = environment(cx.tx(), &project, environment_name).await?;

	if row.kind == EnvironmentKind::Production {
		return Err(rpc::Error::forbidden(
			"production: a project's production environment can't be deleted; delete the project",
		));
	}

	confirmed(confirm, &row.name, "delete the environment", "name")?;
	destroy_environment(cx, &access, &project, row).await
}

/// Deletes `row`, an environment of `project`, and queues its removal from
/// its cluster. The caller has checked that `access` may, and that it isn't
/// production.
///
/// # Errors
///
/// `Conflict` (`deployment_in_flight`) while a release is under way.
pub(crate) async fn destroy_environment(
	cx: &rpc::MutationCx,
	access: &authorize::Access,
	project: &Project,
	row: Environment,
) -> rpc::Result<()> {
	let removal =
		super::deployments::before_removal(cx.tx(), &access.organization, project, &row).await?;
	let target = format!("{} {}", row.id, row.name);
	row.destroy(cx.tx()).await?;
	audit::record(
		cx.tx(),
		&Actor::from(&access.caller),
		"environment.delete",
		Some(access.organization.id),
		Some(project.id),
		Some(target),
		&client(cx.context()),
	)
	.await?;
	wake_after(cx, usize::from(removal.is_some()))
}

/// Readies every environment of `project` for deletion, as
/// [`before_removal`](super::deployments::before_removal) does; answers how
/// many removals it queued.
async fn before_removal(
	cx: &rpc::MutationCx,
	organization: &super::organizations::Org,
	project: &Project,
) -> rpc::Result<usize> {
	let project_id = project.id;
	let environments = Environment::query()
		.filter(|environment| environment.project_id.eq(project_id))
		.all(cx.tx())
		.await?;
	let mut queued = 0;

	for environment in &environments {
		queued += usize::from(
			super::deployments::before_removal(cx.tx(), organization, project, environment)
				.await?
				.is_some(),
		);
	}

	Ok(queued)
}

/// Wakes the cluster workers waiting to claim once the deletion commits,
/// when it queued removals.
fn wake_after(cx: &rpc::MutationCx, removals: usize) -> rpc::Result<()> {
	if removals > 0 {
		let waker = services(cx.context())?.clone();
		cx.after_commit(async move { super::jobs::wake(&waker) });
	}

	Ok(())
}

/// What `row`'s owner allows to be collected.
pub(crate) fn collection(row: &Project) -> rpc::Result<CollectionSettings> {
	let retention_days = u16::try_from(row.analytics_retention_days)
		.ok()
		.filter(|days| *days > 0)
		.ok_or_else(|| rpc::Error::server("invalid analytics retention"))?;
	Ok(CollectionSettings {
		analytics: row.collect_analytics && !row.collection_pending,
		crashes: row.collect_crashes && !row.collection_pending,
		pending: row.collection_pending,
		retention_days,
		revision: row.collection_revision,
	})
}

/// Apply only explicit changes against the revision the owner saw. A
/// retention-only edit must neither confirm nor dismiss the suggestions.
pub(crate) async fn set_project_collection(
	cx: &rpc::MutationCx,
	organization: &str,
	project: &str,
	project_id: uuid::Uuid,
	revision: i64,
	change: CollectionChange,
	confirm: Option<&str>,
) -> rpc::Result<CollectionSettings> {
	let (access, row) = authorize::project(
		cx.tx(),
		cx.context(),
		organization,
		project,
		Permission::ManageCollection,
	)
	.await?;
	let old = collection(&row)?;
	let stale = || rpc::Error::conflict("stale_revision: reload the project's collection settings");

	// A transfer frees the slug. Its new occupant can have the same revision.
	if row.id.uuid() != project_id || revision != old.revision {
		return Err(stale());
	}

	let next = CollectionSettings {
		analytics: change.analytics.unwrap_or(old.analytics),
		crashes: change.crashes.unwrap_or(old.crashes),
		pending: old.pending && change.analytics.is_none() && change.crashes.is_none(),
		retention_days: change.retention_days.unwrap_or(old.retention_days),
		revision: old.revision,
	};

	if next.retention_days == 0 {
		return Err(rpc::Error::invalid(
			"invalid_retention: keep events for at least one day",
		));
	}

	if next == old {
		return Ok(old);
	}

	if (next.analytics && !old.analytics) || (next.crashes && !old.crashes) {
		confirmed(
			confirm.unwrap_or_default(),
			project,
			"start collection",
			"slug",
		)?;
	}

	let next = CollectionSettings {
		revision: revision + 1,
		..next
	};
	let id = row.id;
	let owner = access.organization.id;
	let changed = Project::update()
		.filter(|row| {
			row.id.eq(id) & row.organization_id.eq(owner) & row.collection_revision.eq(revision)
		})
		.set(|row| row.collect_analytics, next.analytics)
		.set(|row| row.collect_crashes, next.crashes)
		.set(|row| row.collection_pending, next.pending)
		.set(
			|row| row.analytics_retention_days,
			i32::from(next.retention_days),
		)
		.set(|row| row.collection_revision, next.revision)
		.run(cx.tx())
		.await?;

	if changed != 1 {
		return Err(stale());
	}

	super::analytics::policy_changed(cx.tx(), id).await?;
	audit::record(
		cx.tx(),
		&Actor::from(&access.caller),
		"project.collection",
		Some(owner),
		Some(id),
		Some(format!(
			"analytics={} crashes={} retention_days={}",
			next.analytics, next.crashes, next.retention_days
		)),
		&client(cx.context()),
	)
	.await?;
	Ok(next)
}

/// The managed service for one trusted project binding. The host must
/// supply a separate, migrated analytics database and caller verifier per
/// project. Never choose these from a client-supplied slug or token alone.
/// A removed project or unavailable control plane permits no writes.
#[cfg(feature = "managed-analytics")]
pub fn analytics_routes(
	control: leptoskit_db::Db,
	project: leptoskit_db::Id<Project>,
	events: leptoskit_db::Db,
	origin: Option<&str>,
	config: leptoskit_analytics::service::IngestConfig,
	callers: impl rpc::server::Identify,
) -> (leptoskit_axum::axum::Router, rpc::server::Live) {
	use leptoskit_analytics::service::managed;

	use leptoskit_db::Dialect;
	use leptoskit_db::Read as _;
	use leptoskit_db::Statement;
	use leptoskit_db::Value;

	let reader = control.clone();
	let source = managed::Source::new(
		move || {
			let db = reader.clone();
			async move { collection_policy(&db, project).await }
		},
		move || {
			let db = control.clone();
			async move {
				let tx = db.begin().await?;

				// SQLite already owns the writer via BEGIN IMMEDIATE. PostgreSQL
				// collectors can share this project's lock with one another.
				if tx.dialect() == Dialect::Postgres {
					tx.fetch(Statement::new(
						"SELECT id FROM projects WHERE id = $1 FOR SHARE",
						vec![Value::Uuid(project.uuid())],
					))
					.await?;
				}

				let policy = collection_policy(&tx, project).await?;
				Ok((policy, tx))
			}
		},
	);
	managed::routes(events, origin, config, callers, source)
}

#[cfg(feature = "managed-analytics")]
async fn collection_policy(
	db: &impl leptoskit_db::Read,
	project: leptoskit_db::Id<Project>,
) -> rpc::Result<leptoskit_analytics::service::managed::Policy> {
	let row = Project::query()
		.filter(|row| row.id.eq(project))
		.one(db)
		.await?;
	let saved = collection(&row)?;
	Ok(leptoskit_analytics::service::managed::Policy {
		project: row.id.uuid(),
		owner: row.organization_id.uuid(),
		revision: saved.revision,
		analytics: saved.analytics,
		crashes: saved.crashes,
		retention_days: std::num::NonZeroU16::new(saved.retention_days)
			.ok_or_else(|| rpc::Error::server("invalid analytics retention"))?,
	})
}
