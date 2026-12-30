//! Logos and profile pictures ([`crate::pictures`]): the bodies of the
//! operations that set, suggest and remove them, finding many at once for
//! a list, and serving one at its address.
//!
//! A person's picture is their personal organisation's logo, so it needs
//! no subject of its own; when that organisation stops being theirs
//! ([`forget_personal`]), the picture goes, so someone's face never becomes
//! a team's logo.

use std::collections::HashMap;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use leptoskit_auth::Organization;
use leptoskit_axum::axum::extract::Path;
use leptoskit_axum::axum::extract::State;
use leptoskit_axum::axum::http::HeaderValue;
use leptoskit_axum::axum::http::StatusCode;
use leptoskit_axum::axum::http::header;
use leptoskit_axum::axum::response::IntoResponse;
use leptoskit_axum::axum::response::Response;
use leptoskit_db::Id;
use leptoskit_rpc as rpc;
use uuid::Uuid;

use super::Services;
use super::audit;
use super::audit::Actor;
use super::authorize;
use super::identity::client;
use crate::access::Permission;
use crate::account::OrganizationSummary;
use crate::pictures;
use crate::projects::ProjectSummary;
use crate::projects::SuggestedPicture;
use crate::tables::NewPicture;
use crate::tables::Picture;
use crate::tables::Project;

/// The route a picture is served at.
pub(crate) const ROUTE: &str = "/_leptoskit/picture/{id}";

/// What a list needs of a picture: never its bytes.
#[derive(leptoskit_db::Shape)]
#[db(from = Picture)]
struct Found {
	id: Id<Picture>,
	organization_id: Option<Id<Organization>>,
	project_id: Option<Id<Project>>,
}

/// The pictures of `organizations` that have one, by organisation, as
/// their addresses: one statement however many there are.
pub(crate) async fn of_organizations(
	db: &impl leptoskit_db::Read,
	organizations: impl IntoIterator<Item = Id<Organization>>,
) -> leptoskit_db::Result<HashMap<Id<Organization>, String>> {
	let organizations: Vec<_> = organizations.into_iter().collect();

	if organizations.is_empty() {
		return Ok(HashMap::new());
	}

	let found: Vec<Found> = Picture::query()
		.filter(|row| row.organization_id.in_list(organizations))
		.shape()
		.all(db)
		.await?;
	Ok(found
		.into_iter()
		.filter_map(|found| Some((found.organization_id?, pictures::address(found.id.uuid()))))
		.collect())
}

/// The pictures of `projects` that have one, by project, as their
/// addresses: one statement however many there are.
pub(crate) async fn of_projects(
	db: &impl leptoskit_db::Read,
	projects: impl IntoIterator<Item = Id<Project>>,
) -> leptoskit_db::Result<HashMap<Id<Project>, String>> {
	let projects: Vec<_> = projects.into_iter().collect();

	if projects.is_empty() {
		return Ok(HashMap::new());
	}

	let found: Vec<Found> = Picture::query()
		.filter(|row| row.project_id.in_list(projects))
		.shape()
		.all(db)
		.await?;
	Ok(found
		.into_iter()
		.filter_map(|found| Some((found.project_id?, pictures::address(found.id.uuid()))))
		.collect())
}

/// The picture of one organisation, if it has one.
pub(crate) async fn of_organization(
	db: &impl leptoskit_db::Read,
	organization: Id<Organization>,
) -> leptoskit_db::Result<Option<String>> {
	Ok(of_organizations(db, [organization])
		.await?
		.remove(&organization))
}

/// The picture of one project, if it has one.
pub(crate) async fn of_project(
	db: &impl leptoskit_db::Read,
	project: Id<Project>,
) -> leptoskit_db::Result<Option<String>> {
	Ok(of_projects(db, [project]).await?.remove(&project))
}

/// `png` in base64, checked.
fn decoded(png: &str) -> rpc::Result<Vec<u8>> {
	let refused = |why: String| rpc::Error::invalid(format!("invalid_picture: {why}"));
	// Base64 is a third longer than what it carries: anything longer than
	// the largest picture's is refused before it's decoded.
	if png.len() > pictures::MAX_BYTES.div_ceil(3) * 4 {
		return Err(refused(
			pictures::PictureError::TooLarge(png.len() / 4 * 3).to_string(),
		));
	}

	let bytes = BASE64
		.decode(png.trim())
		.map_err(|_| refused("the picture isn't base64".to_owned()))?;
	pictures::check(&bytes).map_err(|error| refused(error.to_string()))?;
	Ok(bytes)
}

/// Removes what `subject` filters, and answers the ID it had.
async fn take_away(
	tx: &impl leptoskit_db::Connection,
	subject: impl FnOnce(&<Picture as leptoskit_db::Table>::Columns) -> leptoskit_db::Expr + Copy,
) -> leptoskit_db::Result<Option<Id<Picture>>> {
	let found: Option<Found> = Picture::query().filter(subject).shape().first(tx).await?;

	if found.is_some() {
		Picture::query().filter(subject).delete(tx).await?;
	}

	Ok(found.map(|found| found.id))
}

pub(crate) async fn set_organization_picture(
	cx: &rpc::MutationCx,
	organization: &str,
	png: &str,
) -> rpc::Result<OrganizationSummary> {
	let access = authorize::organization(
		cx.tx(),
		cx.context(),
		organization,
		Permission::ManageOwners,
	)
	.await?;
	let png = decoded(png)?;
	let organization_id = access.organization.id;
	let old = take_away(cx.tx(), |row| row.organization_id.eq(organization_id)).await?;
	let picture = NewPicture {
		organization_id: Some(organization_id),
		project_id: None,
		png,
	}
	.insert(cx.tx())
	.await?;
	audit::record(
		cx.tx(),
		&Actor::from(&access.caller),
		"organization.picture.set",
		Some(organization_id),
		None,
		Some(replaced(picture.id, old)),
		&client(cx.context()),
	)
	.await?;

	Ok(OrganizationSummary {
		picture: Some(pictures::address(picture.id.uuid())),
		..super::account::summary(&access.organization, access.role)
	})
}

pub(crate) async fn remove_organization_picture(
	cx: &rpc::MutationCx,
	organization: &str,
) -> rpc::Result<OrganizationSummary> {
	let access = authorize::organization(
		cx.tx(),
		cx.context(),
		organization,
		Permission::ManageOwners,
	)
	.await?;
	let organization_id = access.organization.id;

	if let Some(old) = take_away(cx.tx(), |row| row.organization_id.eq(organization_id)).await? {
		audit::record(
			cx.tx(),
			&Actor::from(&access.caller),
			"organization.picture.remove",
			Some(organization_id),
			None,
			Some(old.to_string()),
			&client(cx.context()),
		)
		.await?;
	}

	Ok(super::account::summary(&access.organization, access.role))
}

pub(crate) async fn set_project_picture(
	cx: &rpc::MutationCx,
	organization: &str,
	project: &str,
	png: &str,
) -> rpc::Result<ProjectSummary> {
	let (access, project) = authorize::project(
		cx.tx(),
		cx.context(),
		organization,
		project,
		Permission::ManageEnvironments,
	)
	.await?;
	let png = decoded(png)?;
	let project_id = project.id;
	removed(cx.tx(), project_id, false).await?;
	let old = take_away(cx.tx(), |row| row.project_id.eq(project_id)).await?;
	let picture = NewPicture {
		organization_id: None,
		project_id: Some(project_id),
		png,
	}
	.insert(cx.tx())
	.await?;
	audit::record(
		cx.tx(),
		&Actor::from(&access.caller),
		"project.picture.set",
		Some(access.organization.id),
		Some(project_id),
		Some(replaced(picture.id, old)),
		&client(cx.context()),
	)
	.await?;

	Ok(ProjectSummary {
		picture: Some(pictures::address(picture.id.uuid())),
		..super::projects::summary(&project, access.on_project())
	})
}

pub(crate) async fn remove_project_picture(
	cx: &rpc::MutationCx,
	organization: &str,
	project: &str,
) -> rpc::Result<ProjectSummary> {
	let (access, project) = authorize::project(
		cx.tx(),
		cx.context(),
		organization,
		project,
		Permission::ManageEnvironments,
	)
	.await?;
	let project_id = project.id;
	removed(cx.tx(), project_id, true).await?;

	if let Some(old) = take_away(cx.tx(), |row| row.project_id.eq(project_id)).await? {
		audit::record(
			cx.tx(),
			&Actor::from(&access.caller),
			"project.picture.remove",
			Some(access.organization.id),
			Some(project_id),
			Some(old.to_string()),
			&client(cx.context()),
		)
		.await?;
	}

	Ok(super::projects::summary(&project, access.on_project()))
}

pub(crate) async fn suggest_project_picture(
	cx: &rpc::MutationCx,
	organization: &str,
	project: &str,
	png: &str,
) -> rpc::Result<SuggestedPicture> {
	let (access, project) = authorize::project(
		cx.tx(),
		cx.context(),
		organization,
		project,
		Permission::Deploy,
	)
	.await?;
	let png = decoded(png)?;
	let project_id = project.id;
	// Writing the project's row holds it until this transaction ends, as
	// setting and removing a logo do first, so whichever of them comes
	// second sees what the first did: a suggestion never lands on a logo,
	// nor after a removal.
	let open = Project::update()
		.filter(|row| row.id.eq(project_id) & row.picture_removed.eq(false))
		.set(|row| row.picture_removed, false)
		.run(cx.tx())
		.await?
		== 1;
	let current = of_project(cx.tx(), project_id).await?;
	let summary = super::projects::summary(&project, access.on_project());

	if !open || current.is_some() {
		return Ok(SuggestedPicture {
			used: false,
			project: ProjectSummary {
				picture: current,
				..summary
			},
		});
	}

	let picture = NewPicture {
		organization_id: None,
		project_id: Some(project_id),
		png,
	}
	.insert(cx.tx())
	.await?;
	audit::record(
		cx.tx(),
		&Actor::from(&access.caller),
		"project.picture.suggest",
		Some(access.organization.id),
		Some(project_id),
		Some(picture.id.to_string()),
		&client(cx.context()),
	)
	.await?;

	Ok(SuggestedPicture {
		used: true,
		project: ProjectSummary {
			picture: Some(pictures::address(picture.id.uuid())),
			..summary
		},
	})
}

/// Records whether someone took `project`'s logo away
/// ([`Project::picture_removed`]).
async fn removed(
	tx: &impl leptoskit_db::Connection,
	project: Id<Project>,
	removed: bool,
) -> leptoskit_db::Result<()> {
	Project::update()
		.filter(|row| row.id.eq(project))
		.set(|row| row.picture_removed, removed)
		.run(tx)
		.await?;
	Ok(())
}

/// What the audit log says a new picture is: its ID, and the one it
/// replaced.
fn replaced(new: Id<Picture>, old: Option<Id<Picture>>) -> String {
	match old {
		Some(old) => format!("{new} replacing {old}"),
		None => new.to_string(),
	}
}

/// Removes `organization`'s picture once it is no longer anyone's personal
/// organisation, with an audit entry, so the person's face doesn't stay on
/// as a team's logo. Call it in the transaction that ends it being
/// personal.
pub(crate) async fn forget_personal(
	tx: &impl leptoskit_db::Connection,
	actor: &Actor,
	organization: Id<Organization>,
	client: &str,
) -> leptoskit_db::Result<()> {
	if let Some(old) = take_away(tx, |row| row.organization_id.eq(organization)).await? {
		audit::record(
			tx,
			actor,
			"organization.picture.remove",
			Some(organization),
			None,
			Some(format!("{old}: it is no longer a personal organisation")),
			client,
		)
		.await?;
	}

	Ok(())
}

/// `GET /_leptoskit/picture/<id>`: the PNG, kept for a year, since its
/// address names only it; `404` for any other ID. The random ID is what
/// lets someone see it: whoever has the address sees the picture.
pub(crate) async fn serve(State(services): State<Services>, Path(id): Path<String>) -> Response {
	let Ok(id) = Uuid::parse_str(&id) else {
		return StatusCode::NOT_FOUND.into_response();
	};
	let id = Id::<Picture>::from_uuid(id);
	let found = Picture::query()
		.filter(|row| row.id.eq(id))
		.first(services.db())
		.await;

	match found {
		Ok(Some(picture)) => (
			[
				(header::CONTENT_TYPE, HeaderValue::from_static("image/png")),
				(
					header::X_CONTENT_TYPE_OPTIONS,
					HeaderValue::from_static("nosniff"),
				),
				(
					header::CONTENT_SECURITY_POLICY,
					HeaderValue::from_static("default-src 'none'; sandbox"),
				),
				(
					header::CACHE_CONTROL,
					HeaderValue::from_static("private, max-age=31536000, immutable"),
				),
			],
			picture.png,
		)
			.into_response(),
		Ok(None) => StatusCode::NOT_FOUND.into_response(),
		Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
	}
}
