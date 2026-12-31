//! Projects and their environments.
//!
//! A project is one app; [`create_project`] makes it with a `production`
//! environment, which always exists and can't be deleted. An environment's
//! scale is stored state that [`update_environment`] changes only from the
//! revision it was read at, so two people changing it at once can't
//! silently undo each other.

use std::collections::BTreeMap;

use leptoskit_db::Timestamp;
use leptoskit_rpc as rpc;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;
use uuid::Uuid;

use crate::access::ProjectRole;
use crate::size::Scale;
use crate::size::Size;
use crate::size::Sleep;

/// The environment every project has, and nobody may delete.
pub const PRODUCTION: &str = "production";

/// The most targets `create_project` stores.
pub const MAX_TARGETS: usize = 16;

/// The most variable names `create_project` stores.
pub const MAX_VARIABLES: usize = 200;

/// The longest variable name, in bytes.
pub const MAX_VARIABLE_LEN: usize = 128;

/// The most services an environment's scale names.
pub const MAX_SERVICES: usize = 32;

/// Project-wide settings for the managed service. Only the two collection
/// flags authorize ingestion. A pending project shows suggested choices.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CollectionSettings {
	pub analytics: bool,
	pub crashes: bool,
	pub pending: bool,
	pub retention_days: u16,
	pub revision: i64,
}

impl Default for CollectionSettings {
	fn default() -> Self {
		Self {
			analytics: false,
			crashes: false,
			pending: false,
			retention_days: 90,
			revision: 0,
		}
	}
}

/// Only supplied choices change. Enabling either requires confirmation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CollectionChange {
	pub analytics: Option<bool>,
	pub crashes: Option<bool>,
	pub retention_days: Option<u16>,
}

/// Updates the managed service's collection policy as an organisation
/// owner. Send the project ID and revision from the same read. To start
/// either stream, also confirm with the project's slug.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "projects")]
#[rpc::mutation]
pub async fn set_project_collection(
	cx: &rpc::MutationCx,
	organization: String,
	project: String,
	project_id: Uuid,
	revision: i64,
	change: CollectionChange,
	confirm: Option<String>,
) -> rpc::Result<CollectionSettings> {
	crate::server::projects::set_project_collection(
		cx,
		&organization,
		&project,
		project_id,
		revision,
		change,
		confirm.as_deref(),
	)
	.await
}

/// What an environment is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, leptoskit_db::Enum)]
pub enum EnvironmentKind {
	/// What people use. Every project has exactly one, named `production`.
	#[db(rename = "production")]
	Production,
	/// A long-lived copy for trying things before production.
	#[db(rename = "staging")]
	Staging,
	/// A short-lived copy, such as one per pull request.
	#[db(rename = "preview")]
	Preview,
}

/// One process's scale: its size, its replicas, and whether it sleeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProcessScale {
	pub size: Size,
	pub min: u32,
	pub max: u32,
	pub sleep: Sleep,
}

impl ProcessScale {
	/// What `[cloud]` gives a process it says nothing about: `xs`, no
	/// replicas while idle, at most one, sleeping when idle.
	#[must_use]
	pub const fn sleeping() -> Self {
		Self {
			size: Size::Xs,
			min: 0,
			max: 1,
			sleep: Sleep::WhenIdle,
		}
	}

	/// The scale nearest this one that a plan allows, given its largest
	/// size, its most instances and whether it asks every process to sleep
	/// when idle: the same range where it fits, the size brought down to
	/// the largest, the most to the plan's, and the fewest to none where
	/// the plan asks for sleep. The console's over-the-limits card and the
	/// server's refusal offer it alike.
	#[must_use]
	pub fn within(&self, largest: Size, most: u32, sleeps: bool) -> Self {
		let max = self.max.clamp(1, most.max(1));
		let min = if sleeps { 0 } else { self.min.min(max) };
		Self {
			size: self.size.min(largest),
			min,
			max,
			sleep: Sleep::for_min(min),
		}
	}

	/// [`within`](Self::within) a plan's limits as the catalogue states
	/// them: a plan without a largest size allows `xl`, and one without a
	/// most allows the cloud's own ([`MAX_REPLICAS`](crate::size::MAX_REPLICAS)).
	/// The one way back within a plan that the server's refusal, the
	/// console's over-the-limits card and its scale row all offer.
	#[must_use]
	pub fn within_plan(
		&self,
		max_size: Option<Size>,
		max_replicas: Option<u32>,
		require_sleep: bool,
	) -> Self {
		self.within(
			max_size.unwrap_or(Size::Xl),
			max_replicas.unwrap_or(crate::size::MAX_REPLICAS),
			require_sleep,
		)
	}

	/// The flags of `lk cloud env update` that set this scale:
	/// `--size s --min 0 --max 1 --sleep when-idle`.
	#[must_use]
	pub fn flags(&self) -> String {
		format!(
			"--size {} --min {} --max {} --sleep {}",
			self.size, self.min, self.max, self.sleep
		)
	}

	/// The `leptoskit.toml` keys that change this scale into `to`, as
	/// they're written there and quoted as code: `` `size = "xs"` ``,
	/// `` `min = 0` ``. A service has no `sleep` key (`app` is false): it
	/// sleeps as the app does. The server's refusals and the console's
	/// scale row both name them, from here.
	#[must_use]
	pub fn keys_to(&self, to: &Self, app: bool) -> Vec<String> {
		let mut keys = Vec::new();

		if self.size != to.size {
			keys.push(format!("`size = \"{}\"`", to.size));
		}

		if self.min != to.min {
			keys.push(format!("`min = {}`", to.min));
		}

		if self.max != to.max {
			keys.push(format!("`max = {}`", to.max));
		}

		if app && self.sleep != to.sleep {
			keys.push(format!("`sleep = \"{}\"`", to.sleep));
		}

		keys
	}

	/// Checks the `[cloud]` rules: `min <= max`, `1 <= max <= 20`, and
	/// sleeping exactly when `min = 0`.
	///
	/// # Errors
	///
	/// Which rule it breaks, as `[cloud]` would say it.
	pub fn check(&self) -> Result<(), String> {
		let scale = Scale::new(self.min, self.max).map_err(|error| error.to_string())?;
		crate::size::check_sleep(self.sleep, scale).map_err(|error| error.to_string())
	}
}

/// An environment's scale: the app's, and each service's by name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EnvironmentScale {
	pub app: ProcessScale,
	#[serde(default)]
	pub services: BTreeMap<String, ProcessScale>,
}

impl EnvironmentScale {
	/// What a new environment starts with: the app sleeping when idle, and
	/// no service named.
	#[must_use]
	pub fn sleeping() -> Self {
		Self {
			app: ProcessScale::sleeping(),
			services: BTreeMap::new(),
		}
	}

	/// Checks every process's rules, and the services' names.
	///
	/// # Errors
	///
	/// The first process that breaks one, named.
	pub fn check(&self) -> Result<(), String> {
		self.app.check().map_err(|error| format!("app: {error}"))?;

		if self.services.len() > MAX_SERVICES {
			return Err(format!(
				"an environment scales at most {MAX_SERVICES} services"
			));
		}

		for (name, scale) in &self.services {
			if !is_service_name(name) {
				return Err(format!(
					"`{name}` isn't a service name: lower-case letters, digits, and hyphens, \
					 starting with a letter"
				));
			}

			scale.check().map_err(|error| format!("{name}: {error}"))?;
		}

		Ok(())
	}
}

/// Whether `name` can name a service, as `[services.<name>]` does.
fn is_service_name(name: &str) -> bool {
	let mut characters = name.chars();
	name.len() <= 64
		&& characters
			.next()
			.is_some_and(|first| first.is_ascii_lowercase())
		&& characters.all(|character| {
			character.is_ascii_lowercase() || character.is_ascii_digit() || character == '-'
		})
}

/// What `lk cloud launch` found in a project: its targets and the names of
/// the variables in its `.env`. Never a value: a name must look like an
/// environment variable's, which no `KEY=value` line does.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Detected {
	/// Such as `server`, `web`, `ios`, or `android`.
	#[serde(default)]
	pub targets: Vec<String>,
	/// Such as `DATABASE_URL`.
	#[serde(default)]
	pub variables: Vec<String>,
}

impl Detected {
	/// Checks the lists and returns them sorted and without repeats.
	///
	/// # Errors
	///
	/// A target or variable name that isn't one, or too many of either.
	pub fn checked(self) -> Result<Self, String> {
		let mut targets = self.targets;
		targets.sort_unstable();
		targets.dedup();
		let mut variables = self.variables;
		variables.sort_unstable();
		variables.dedup();

		if targets.len() > MAX_TARGETS {
			return Err(format!("at most {MAX_TARGETS} targets"));
		}

		if variables.len() > MAX_VARIABLES {
			return Err(format!("at most {MAX_VARIABLES} variable names"));
		}

		if let Some(target) = targets.iter().find(|target| !is_target(target)) {
			return Err(format!(
				"`{target}` isn't a target name: 2 to 32 lower-case letters, digits, and hyphens"
			));
		}

		// A name that isn't one may be a value sent by mistake, so the
		// error never repeats it.
		if !variables.iter().all(|variable| is_variable_name(variable)) {
			return Err(format!(
				"a variable name must be upper-case letters, digits, and underscores, starting \
				 with a letter or underscore, at most {MAX_VARIABLE_LEN} characters: send names, \
				 never values"
			));
		}

		Ok(Self { targets, variables })
	}
}

/// Whether `name` can name a target.
fn is_target(name: &str) -> bool {
	(2..=32).contains(&name.len())
		&& name.starts_with(|first: char| first.is_ascii_lowercase())
		&& name.chars().all(|character| {
			character.is_ascii_lowercase() || character.is_ascii_digit() || character == '-'
		})
}

/// Whether `name` looks like an environment variable's name.
pub(crate) fn is_variable_name(name: &str) -> bool {
	(1..=MAX_VARIABLE_LEN).contains(&name.len())
		&& name.starts_with(|first: char| first.is_ascii_uppercase() || first == '_')
		&& name.chars().all(|character| {
			character.is_ascii_uppercase() || character.is_ascii_digit() || character == '_'
		})
}

/// A project, without its environments.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectSummary {
	pub id: Uuid,
	pub slug: String,
	pub name: String,
	pub region: String,
	/// What the caller is on it: the stronger of what their role in the
	/// organisation makes them and the role they were given here.
	pub role: ProjectRole,
	pub created_at: Timestamp,
	/// Its logo's address on the control plane, when it has one
	/// ([`crate::pictures::address`]).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub picture: Option<String>,
}

/// An environment and its scale.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EnvironmentSummary {
	pub id: Uuid,
	pub name: String,
	pub kind: EnvironmentKind,
	pub scale: EnvironmentScale,
	/// Pass this back to [`update_environment`]; it changes with every
	/// write.
	pub revision: i64,
	/// Whether the scale was changed here since the last deployment's
	/// `leptoskit.toml`.
	pub scale_differs: bool,
	/// Set by [`update_environment`] when it queued a release at the new
	/// scale, which restarts the environment at it now; otherwise the scale
	/// takes effect at the next deployment.
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub restarts: bool,
	/// Set by [`update_environment`] on an environment the cloud stopped
	/// over its plan's limits: each process still over them after the
	/// change, with a scale the plan allows.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub still_over: Vec<ProcessOver>,
	pub created_at: Timestamp,
	pub updated_at: Timestamp,
}

/// A process over its plan's limits, and the scale nearest its own that
/// the plan allows ([`ProcessScale::within_plan`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProcessOver {
	/// `app`, or a service's name.
	pub process: String,
	pub fits: ProcessScale,
}

/// A project with its environments, and what `lk cloud launch` found.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectDetail {
	/// The managed service. Older servers grant no collection.
	#[serde(default)]
	pub collection: CollectionSettings,
	pub project: ProjectSummary,
	pub environments: Vec<EnvironmentSummary>,
	pub detected: Detected,
}

/// A new project, its `production` environment, and what was stored of
/// what `lk cloud launch` found.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CreatedProject {
	pub project: ProjectSummary,
	pub environment: EnvironmentSummary,
	pub detected: Detected,
}

/// A project where it went, and what stopped reaching it on the way.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TransferredProject {
	/// The slug of the organisation it is in now.
	pub organization: String,
	pub project: ProjectSummary,
	/// How many API tokens bound to it were revoked.
	pub revoked_tokens: u64,
	/// How many roles people had been given on it were taken back.
	pub removed_roles: u64,
}

/// The organisation's projects that the caller can see: all of them, the
/// ones a contributor was given, or a project-bound token's one.
///
/// # Errors
///
/// `NotFound` for an organisation the caller can't see.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "projects")]
#[rpc::query]
pub async fn projects(cx: &rpc::QueryCx, organization: String) -> rpc::Result<Vec<ProjectSummary>> {
	crate::server::projects::projects(cx, &organization).await
}

/// One project, its environments, and what `lk cloud launch` found.
///
/// # Errors
///
/// `NotFound` for a project the caller can't see.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "projects")]
#[rpc::query]
pub async fn project(
	cx: &rpc::QueryCx,
	organization: String,
	// Named `project` on the wire; the macro's locals would shadow the
	// function with that name here.
	#[serde(rename = "project")] slug: String,
) -> rpc::Result<ProjectDetail> {
	crate::server::projects::project(cx, &organization, &slug).await
}

/// Makes a project and its `production` environment.
///
/// # Arguments
///
/// - `slug`: 3 to 40 lower-case letters, digits, and hyphens, starting with a
///   letter, unique in the organisation.
/// - `name`: what the console shows.
/// - `region`: where it runs; the cloud's default when left out.
/// - `detected`: the targets and `.env` variable names `lk cloud launch` found,
///   to show what's still to do. Names only, never values.
///
/// # Errors
///
/// `Invalid` for a slug, name, region, or detected name that breaks the
/// rules; `Conflict` (`slug_taken`) when the organisation has the slug.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "projects")]
#[rpc::mutation]
pub async fn create_project(
	cx: &rpc::MutationCx,
	organization: String,
	slug: String,
	name: String,
	#[serde(default)] region: Option<String>,
	#[serde(default)] detected: Detected,
) -> rpc::Result<CreatedProject> {
	crate::server::projects::create_project(cx, &organization, slug, name, region, detected).await
}

/// Deletes a project and everything in it. Type its slug back as
/// `confirm`.
///
/// # Errors
///
/// `Invalid` (`confirmation_mismatch`) when `confirm` isn't the slug.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "projects")]
#[rpc::mutation]
pub async fn delete_project(
	cx: &rpc::MutationCx,
	organization: String,
	project: String,
	confirm: String,
) -> rpc::Result<()> {
	crate::server::projects::delete_project(cx, &organization, &project, &confirm).await
}

/// Moves a project to another organisation the caller is in, with its
/// environments, deployments, variables, secrets, databases and their
/// backups, and domains. What it runs keeps running where it is.
///
/// The API tokens bound to it are revoked, and the roles people were given
/// on it are taken back: the new organisation's roles decide who reaches
/// it. What it used before stays the old organisation's to pay for.
///
/// # Arguments
///
/// - `to`: the slug of the organisation it goes to, where the caller may
///   create projects.
/// - `slug`: its slug there; the one it has when left out.
/// - `confirm`: its slug now, typed back.
///
/// # Errors
///
/// `Forbidden` unless the caller is a person who is an owner or admin of
/// the organisation it is in; `Invalid` (`confirmation_mismatch`,
/// `same_organization`); `Conflict` (`slug_taken`) when the other
/// organisation has a project of that slug, and (`deployment_in_flight`)
/// while anything is being deployed, backed up, restored or published;
/// `Forbidden` (`quota_exceeded`, `spend_cap_reached`) when the other
/// organisation's plan wouldn't allow the project as it is.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "projects")]
#[rpc::mutation]
pub async fn transfer_project(
	cx: &rpc::MutationCx,
	organization: String,
	project: String,
	to: String,
	#[serde(default)] slug: Option<String>,
	confirm: String,
) -> rpc::Result<TransferredProject> {
	Box::pin(crate::server::transfers::transfer_project(
		cx,
		&organization,
		&project,
		&to,
		slug,
		&confirm,
	))
	.await
}

/// Gives a project a logo, in place of any it had. A new logo has a new
/// address, and the old one stops answering. It stays with the project
/// when it moves to another organisation.
///
/// # Arguments
///
/// - `png`: the picture, in base64: a PNG, square, 32 to 512 pixels a side,
///   and at most 256 KiB. The console makes one from whatever is picked.
///
/// # Errors
///
/// `Forbidden` unless the caller may change the project's environments;
/// `Invalid` (`invalid_picture`) for anything but such a PNG.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "projects")]
#[rpc::mutation(rate_limit = 30 / 1h, max_body = 400KiB)]
pub async fn set_project_picture(
	cx: &rpc::MutationCx,
	organization: String,
	project: String,
	png: String,
) -> rpc::Result<ProjectSummary> {
	crate::server::pictures::set_project_picture(cx, &organization, &project, &png).await
}

/// What came of a logo a deploy offered ([`suggest_project_picture`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SuggestedPicture {
	/// Whether the project took it as its logo.
	pub used: bool,
	/// The project, with the logo it has now.
	pub project: ProjectSummary,
}

/// Offers a project a logo, such as the app's own icon, which `lk cloud
/// deploy` sends. The project keeps it only when it has no logo and nobody
/// has taken one away; otherwise nothing changes and the answer says so.
/// It never replaces a logo.
///
/// # Arguments
///
/// - `png`: as [`set_project_picture`] takes it.
///
/// # Errors
///
/// `Forbidden` unless the caller may deploy the project; `Invalid`
/// (`invalid_picture`) for anything [`set_project_picture`] refuses.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "projects")]
#[rpc::mutation(rate_limit = 30 / 1h, max_body = 400KiB)]
pub async fn suggest_project_picture(
	cx: &rpc::MutationCx,
	organization: String,
	project: String,
	png: String,
) -> rpc::Result<SuggestedPicture> {
	crate::server::pictures::suggest_project_picture(cx, &organization, &project, &png).await
}

/// Takes a project's logo away, so its first letter shows instead. One
/// without a logo stays as it is. A deploy doesn't offer it the app's icon
/// afterwards, until someone gives it a logo again.
///
/// # Errors
///
/// `Forbidden` unless the caller may change the project's environments.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "projects")]
#[rpc::mutation(rate_limit = 30 / 1h)]
pub async fn remove_project_picture(
	cx: &rpc::MutationCx,
	organization: String,
	project: String,
) -> rpc::Result<ProjectSummary> {
	crate::server::pictures::remove_project_picture(cx, &organization, &project).await
}

/// A project's environments, `production` first.
///
/// # Errors
///
/// `NotFound` for a project the caller can't see.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "projects")]
#[rpc::query]
pub async fn environments(
	cx: &rpc::QueryCx,
	organization: String,
	project: String,
) -> rpc::Result<Vec<EnvironmentSummary>> {
	crate::server::projects::environments(cx, &organization, &project).await
}

/// Makes an environment, sleeping when idle until its scale is changed.
///
/// # Arguments
///
/// - `name`: a slug, unique in the project.
/// - `kind`: `staging` or `preview`; a project has one production.
///
/// # Errors
///
/// `Invalid` for a name that breaks the rules or a second production;
/// `Conflict` (`name_taken`) when the project has the name.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "projects")]
#[rpc::mutation]
pub async fn create_environment(
	cx: &rpc::MutationCx,
	organization: String,
	project: String,
	name: String,
	kind: EnvironmentKind,
) -> rpc::Result<EnvironmentSummary> {
	crate::server::projects::create_environment(cx, &organization, &project, name, kind).await
}

/// Changes an environment's scale, from the `revision` it was read at.
///
/// # Errors
///
/// `Conflict` (`stale_revision`) when someone changed it since; `Invalid`
/// for a scale that breaks the `[cloud]` rules.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "projects")]
#[rpc::mutation]
pub async fn update_environment(
	cx: &rpc::MutationCx,
	organization: String,
	project: String,
	environment: String,
	revision: i64,
	scale: EnvironmentScale,
) -> rpc::Result<EnvironmentSummary> {
	Box::pin(crate::server::projects::update_environment(
		cx,
		&organization,
		&project,
		&environment,
		revision,
		scale,
	))
	.await
}

/// Deletes an environment other than `production`. Type its name back as
/// `confirm`.
///
/// # Errors
///
/// `Invalid` (`confirmation_mismatch`) when `confirm` isn't the name;
/// `Forbidden` (`production`) for `production`.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "projects")]
#[rpc::mutation]
pub async fn delete_environment(
	cx: &rpc::MutationCx,
	organization: String,
	project: String,
	environment: String,
	confirm: String,
) -> rpc::Result<()> {
	crate::server::projects::delete_environment(cx, &organization, &project, &environment, &confirm)
		.await
}

/// What an environment runs, as its cluster worker last reported it: each
/// process's ready and desired replicas, whether it sleeps, restarts, and
/// out-of-memory kills, and when the worker was last heard from. Subscribe
/// to it to watch.
///
/// # Errors
///
/// `NotFound` for an environment the caller can't see.
#[rpc::api(scope = crate::OAuthScope::Cloud, tag = "projects")]
#[rpc::query]
pub async fn environment_status(
	cx: &rpc::QueryCx,
	organization: String,
	project: String,
	environment: String,
) -> rpc::Result<crate::deployments::EnvironmentStatus> {
	crate::server::status::environment_status(cx, &organization, &project, &environment).await
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_scale_within_a_plan_keeps_what_fits() {
		let big = ProcessScale {
			size: Size::L,
			min: 2,
			max: 5,
			sleep: Sleep::Never,
		};
		// A sleep-only plan of one `xs` instance.
		let hobby = big.within_plan(Some(Size::Xs), Some(1), true);
		assert_eq!(hobby.flags(), "--size xs --min 0 --max 1 --sleep when-idle");
		assert!(hobby.check().is_ok());
		// No instance limit: the instances are kept, the size brought down.
		let roomy = big.within_plan(Some(Size::M), None, false);
		assert_eq!(roomy.flags(), "--size m --min 2 --max 5 --sleep never");
		// No limits at all: nothing changes.
		assert_eq!(big.within_plan(None, None, false), big);
	}

	#[test]
	fn detected_names_are_names_never_values() {
		let checked = Detected {
			targets: vec!["web".into(), "server".into(), "web".into()],
			variables: vec!["DATABASE_URL".into(), "_TOKEN".into()],
		}
		.checked()
		.expect("names");
		assert_eq!(checked.targets, ["server", "web"]);
		assert_eq!(checked.variables, ["DATABASE_URL", "_TOKEN"]);

		for bad in ["API_KEY=hunter2", "api_key", "1KEY", "KEY VALUE", ""] {
			let error = Detected {
				targets: Vec::new(),
				variables: vec![bad.into()],
			}
			.checked()
			.expect_err(bad);
			// What might be a value is never repeated back.
			assert!(!error.contains("hunter2"), "{error}");
			assert!(bad.is_empty() || !error.contains(bad), "{error}");
		}

		assert!(
			Detected {
				targets: vec!["Web".into()],
				variables: Vec::new(),
			}
			.checked()
			.is_err()
		);
	}

	#[test]
	fn scales_follow_the_cloud_table_rules() {
		assert_eq!(EnvironmentScale::sleeping().check(), Ok(()));

		let mut scale = EnvironmentScale::sleeping();
		scale.app = ProcessScale {
			size: Size::S,
			min: 1,
			max: 3,
			sleep: Sleep::Never,
		};
		assert_eq!(scale.check(), Ok(()));

		scale.app.min = 4;
		assert!(scale.check().is_err());

		let mut services = EnvironmentScale::sleeping();
		services.app.sleep = Sleep::Never;
		assert!(services.check().unwrap_err().starts_with("app: "));

		let mut named = EnvironmentScale::sleeping();
		named
			.services
			.insert("Search".into(), ProcessScale::sleeping());
		assert!(named.check().is_err());
	}
}
