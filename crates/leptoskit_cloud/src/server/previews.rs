//! The bodies of [`crate::previews`]'s operations.

use leptoskit_rpc as rpc;

use super::audit;
use super::audit::Actor;
use super::authorize;
use super::config::copy_missing;
use super::identity::client;
use super::projects;
use crate::access::Permission;
use crate::previews::PreparedPreview;
use crate::projects::EnvironmentKind;
use crate::tables::Environment;

/// `Conflict` for an environment that isn't a preview.
fn not_a_preview(environment: &Environment) -> rpc::Error {
	rpc::Error::conflict(format!(
		"not_a_preview: `{}` is a {} environment, not a preview",
		environment.name, environment.kind
	))
}

pub(crate) async fn prepare(
	cx: &rpc::MutationCx,
	organization: &str,
	project: &str,
	name: String,
	from: Option<&str>,
) -> rpc::Result<PreparedPreview> {
	// Whoever may deploy can already run code of theirs in every environment
	// of the project, with its variables and secrets.
	let (access, project) = authorize::project(
		cx.tx(),
		cx.context(),
		organization,
		project,
		Permission::Deploy,
	)
	.await?;
	let from = match from {
		Some(from) => Some(projects::environment(cx.tx(), &project, from).await?),
		None => None,
	};

	if from
		.as_ref()
		.is_some_and(|from| from.kind == EnvironmentKind::Production)
	{
		return Err(rpc::Error::forbidden(
			"production: a preview runs code nobody has merged, so it never gets production's \
			 variables and secrets. Copy them from another environment, such as `staging`",
		));
	}

	let project_id = project.id;
	let found = Environment::query()
		.filter(|row| row.project_id.eq(project_id) & row.name.eq(&name))
		.first(cx.tx())
		.await?;
	let created = found.is_none();
	let environment = match found {
		Some(row) if row.kind != EnvironmentKind::Preview => return Err(not_a_preview(&row)),
		Some(row) => row,
		None => {
			projects::insert_environment(cx, &access, &project, name, EnvironmentKind::Preview)
				.await?
		}
	};
	let copied = match &from {
		Some(from) => copy_missing(cx, &access, &project, from, &environment).await?,
		None => Vec::new(),
	};

	if let Some(from) = from.filter(|_| !copied.is_empty()) {
		audit::record(
			cx.tx(),
			&Actor::from(&access.caller),
			"config.copy",
			Some(access.organization.id),
			Some(project_id),
			Some(format!(
				"{} from {}: {}",
				environment.name,
				from.name,
				copied.join(", ")
			)),
			&client(cx.context()),
		)
		.await?;
	}

	Ok(PreparedPreview {
		environment: projects::environment_summary(&environment),
		created,
		copied,
	})
}

pub(crate) async fn remove(
	cx: &rpc::MutationCx,
	organization: &str,
	project: &str,
	name: &str,
) -> rpc::Result<()> {
	let (access, project) = authorize::project(
		cx.tx(),
		cx.context(),
		organization,
		project,
		Permission::Deploy,
	)
	.await?;
	let row = projects::environment(cx.tx(), &project, name).await?;

	if row.kind != EnvironmentKind::Preview {
		return Err(not_a_preview(&row));
	}

	projects::destroy_environment(cx, &access, &project, row).await
}
