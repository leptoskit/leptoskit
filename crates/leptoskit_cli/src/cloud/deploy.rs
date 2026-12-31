//! First-class `LeptosKit` Cloud shipping workflow: `launch`, `deploy`,
//! `status`, `logs`, `estimate`, and `open`.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::io::IsTerminal as _;
use std::io::Write as _;
use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::Context as _;
use anyhow::Result;
use anyhow::bail;
use leptoskit_cloud::account;
use leptoskit_cloud::archive;
use leptoskit_cloud::deployment::DeploymentState;
use leptoskit_cloud::deployment::Source;
use leptoskit_cloud::deployments;
use leptoskit_cloud::deployments::AppFacts;
use leptoskit_cloud::deployments::DatabaseDialect;
use leptoskit_cloud::deployments::DeployConfig;
use leptoskit_cloud::deployments::HostedService;
use leptoskit_cloud::deployments::ServiceFacts;
use leptoskit_cloud::projects;
use leptoskit_cloud::size::DatabaseExtension;
use leptoskit_config::DbDialect;
use leptoskit_config::DbLiveCapture;
use leptoskit_config::LeptoskitConfig;
use leptoskit_config::ResolvedService;
use leptoskit_config::cli::Provider;
use serde_json::Value;
use serde_json::json;

use super::CloudArgs;
use super::Context;
use super::open_browser;
use super::printable;
use super::ship::announce;
use super::ship::environment;
use super::slug;
use super::stores::refuse_root;
use super::stores::upload;
use super::value;
use super::write_link;

/// How often a followed deployment or log stream polls the control plane.
const POLL: Duration = Duration::from_secs(2);
/// Lines a page of logs holds when `--limit` isn't given: the server's
/// own page.
const LOG_PAGE: u32 = 200;
/// The most pages `lk cloud logs` reads to reach the end of its window.
const MAX_LOG_PAGES: usize = 500;

/// Resolved monorepo build layout for an app being deployed to `LeptosKit`
/// Cloud.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BuildLayout {
	/// Directory packed into the source archive (either the app root, the
	/// explicit `[cloud] context`, or the enclosing Cargo workspace root).
	pub context_root: PathBuf,
	/// App directory relative to `context_root` (POSIX `/`-separated), when
	/// nested inside a parent build context.
	pub app_dir: Option<String>,
	/// Dockerfile path relative to `context_root`, from `[cloud] dockerfile`
	/// or `<app_dir>/Dockerfile`.
	pub dockerfile: Option<String>,
	/// Rust toolchain channel from `rust-toolchain.toml` / `rust-toolchain`.
	pub toolchain: Option<String>,
}

/// Resolves the build context, relative app directory, Dockerfile path, and
/// Rust toolchain for `root` (the directory holding `leptoskit.toml`).
pub(crate) fn resolve_build_layout(root: &Path, config: &LeptoskitConfig) -> Result<BuildLayout> {
	let app_root = root
		.canonicalize()
		.with_context(|| format!("Could not resolve project root {}", root.display()))?;
	let cloud = config.cloud.as_ref();

	let context_root = if let Some(raw_context) = cloud.and_then(|c| c.context.as_deref()) {
		let candidate = app_root.join(raw_context).canonicalize().with_context(|| {
			format!(
				"Could not resolve [cloud].context `{raw_context}` relative to {}",
				app_root.display()
			)
		})?;

		if !candidate.is_dir() {
			bail!("[cloud].context `{raw_context}` is not a directory.");
		}

		if !app_root.starts_with(&candidate) {
			bail!(
				"[cloud].context `{raw_context}` must contain the directory holding \
				 leptoskit.toml."
			);
		}

		candidate
	} else {
		find_cargo_workspace_root(&app_root).unwrap_or_else(|| app_root.clone())
	};

	let rel_app = app_root
		.strip_prefix(&context_root)
		.context("App directory must stay inside build context.")?;
	let app_dir = posix_relative_path(rel_app)?;

	let dockerfile = if let Some(raw_dockerfile) = cloud.and_then(|c| c.dockerfile.as_deref()) {
		let candidate = context_root.join(raw_dockerfile);
		let meta = std::fs::symlink_metadata(&candidate).with_context(|| {
			format!(
				"[cloud].dockerfile `{raw_dockerfile}` does not exist under build context {}",
				context_root.display()
			)
		})?;

		if !meta.file_type().is_file() {
			bail!("[cloud].dockerfile `{raw_dockerfile}` must be a regular file, not a symlink.");
		}

		let canonical = candidate.canonicalize().with_context(|| {
			format!("Could not canonicalize [cloud].dockerfile `{raw_dockerfile}`")
		})?;

		if !canonical.starts_with(&context_root) {
			bail!("[cloud].dockerfile `{raw_dockerfile}` escapes the build context.");
		}

		Some(raw_dockerfile.to_owned())
	} else if let Some(dir) = &app_dir {
		let candidate = app_root.join("Dockerfile");
		std::fs::symlink_metadata(&candidate)
			.is_ok_and(|meta| meta.file_type().is_file())
			.then(|| format!("{dir}/Dockerfile"))
	} else {
		None
	};

	let toolchain = detect_rust_toolchain(&app_root).or_else(|| {
		(context_root != app_root)
			.then(|| detect_rust_toolchain(&context_root))
			.flatten()
	});

	Ok(BuildLayout {
		context_root,
		app_dir,
		dockerfile,
		toolchain,
	})
}

fn posix_relative_path(relative: &Path) -> Result<Option<String>> {
	let mut parts = Vec::new();

	for component in relative.components() {
		match component {
			std::path::Component::CurDir => {}
			std::path::Component::Normal(part) => {
				let segment = part
					.to_str()
					.context("App directory path relative to build context must be UTF-8.")?;
				parts.push(segment);
			}
			_ => bail!("App directory path relative to build context must be a plain sub-path."),
		}
	}

	if parts.is_empty() {
		Ok(None)
	} else {
		Ok(Some(parts.join("/")))
	}
}

fn cargo_manifest_has_workspace(path: &Path) -> bool {
	let Ok(raw) = std::fs::read_to_string(path) else {
		return false;
	};
	toml::from_str::<toml::Value>(&raw).is_ok_and(|value| value.get("workspace").is_some())
}

fn find_cargo_workspace_root(app_root: &Path) -> Option<PathBuf> {
	let own_manifest = app_root.join("Cargo.toml");

	if !own_manifest.is_file() || cargo_manifest_has_workspace(&own_manifest) {
		return None;
	}

	for ancestor in app_root.ancestors().skip(1) {
		let manifest = ancestor.join("Cargo.toml");

		if manifest.is_file() && cargo_manifest_has_workspace(&manifest) {
			return ancestor.canonicalize().ok();
		}

		if ancestor.join(".git").exists() {
			break;
		}
	}

	None
}

fn detect_rust_toolchain(dir: &Path) -> Option<String> {
	let raw = if let Ok(contents) = std::fs::read_to_string(dir.join("rust-toolchain.toml")) {
		toml::from_str::<toml::Value>(&contents)
			.ok()?
			.get("toolchain")?
			.get("channel")?
			.as_str()?
			.trim()
			.to_owned()
	} else if let Ok(contents) = std::fs::read_to_string(dir.join("rust-toolchain")) {
		contents
			.lines()
			.map(str::trim)
			.find(|line| !line.is_empty() && !line.starts_with('#'))?
			.to_owned()
	} else {
		return None;
	};

	let valid = !raw.is_empty()
		&& raw.len() <= leptoskit_cloud::release::MAX_TOOLCHAIN_LEN
		&& raw
			.bytes()
			.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'));
	valid.then_some(raw)
}

/// Derives control-plane [`AppFacts`] from a loaded `leptoskit.toml`.
#[cfg(test)]
#[must_use]
pub(crate) fn app_facts(config: &LeptoskitConfig) -> AppFacts {
	app_facts_with_layout(config, None).unwrap()
}

/// Derives control-plane [`AppFacts`] from a loaded `leptoskit.toml` and an
/// optional resolved monorepo [`BuildLayout`].
pub(crate) fn app_facts_with_layout(
	config: &LeptoskitConfig,
	layout: Option<&BuildLayout>,
) -> Result<AppFacts> {
	let database = config.db.as_ref().map(|db| match db.dialect {
		DbDialect::Sqlite => DatabaseDialect::Sqlite,
		DbDialect::Postgres => DatabaseDialect::Postgres,
	});

	let live = config.rpc.live.relay_url_env.is_some()
		|| config.rpc.live_path.is_some()
		|| config
			.db
			.as_ref()
			.is_some_and(|db| db.live_capture == DbLiveCapture::Replication);
	let services = config
		.services
		.iter()
		.map(|(name, service)| {
			(
				name.clone(),
				ServiceFacts {
					remote: service.url.is_some(),
					public: service.public.unwrap_or(false),
					isolated: service.trust == Some(leptoskit_config::ServiceTrust::Isolated),
					database: service.database.unwrap_or(false),
					share_database: service.share_database.unwrap_or(false),
					// As `[services]` settles it; a table that doesn't
					// resolve is refused when the app is built.
					forward_identity: ResolvedService::merge(name, service, None)
						.is_ok_and(|resolved| resolved.forward_identity),
					hosted: hosted(service),
					port: service.port,
					routes: service.routes.clone().unwrap_or_default(),
					env: service.env.clone(),
					pool: service.pool,
				},
			)
		})
		.collect();
	let extensions = match (&config.db, layout) {
		(Some(db), Some(layout)) if db.dialect == DbDialect::Postgres => {
			let root = layout.app_dir.as_ref().map_or_else(
				|| layout.context_root.clone(),
				|dir| layout.context_root.join(dir),
			);
			migrated_extensions(&root.join(&db.migrations))?
		}
		_ => BTreeSet::new(),
	};
	Ok(AppFacts {
		database,
		extensions,
		live,
		services,
		port: Some(config.serve.port),
		app_dir: layout.and_then(|resolved| resolved.app_dir.clone()),
		dockerfile: layout.and_then(|resolved| resolved.dockerfile.clone()),
		toolchain: layout.and_then(|resolved| resolved.toolchain.clone()),
	})
}

/// The extensions the migrations in `directory` create that the cloud must
/// create for them. An app may not have a migration yet.
fn migrated_extensions(directory: &Path) -> Result<BTreeSet<DatabaseExtension>> {
	let mut extensions = BTreeSet::new();

	if !directory.is_dir() {
		return Ok(extensions);
	}

	for entry in std::fs::read_dir(directory)
		.with_context(|| format!("Could not read {}.", directory.display()))?
	{
		let file = entry?.path().join("migration.sql");

		if file.is_file() {
			let sql = std::fs::read_to_string(&file)
				.with_context(|| format!("Could not read {}.", file.display()))?;
			extensions.extend(DatabaseExtension::created_by(&sql));
		}
	}

	Ok(extensions)
}

/// The service the cloud serves itself that `service` is, if any: a
/// registry `crate` it knows, fetched from the registry rather than Git or a
/// path, and run by the cloud rather than elsewhere.
fn hosted(service: &leptoskit_config::ServiceConfig) -> Option<HostedService> {
	if service.url.is_some()
		|| service.git.is_some()
		|| service.path.is_some()
		|| service.package.is_some()
	{
		return None;
	}

	service.krate.as_deref().and_then(HostedService::for_crate)
}

fn load_full_config(context: &Context) -> Result<(LeptoskitConfig, &Path)> {
	let file = context
		.file
		.as_deref()
		.context("Run this in the app's folder, the one with leptoskit.toml.")?;
	let root = file
		.parent()
		.context("Could not resolve project root from leptoskit.toml.")?;
	let config = LeptoskitConfig::load_from(root)?;
	Ok((config, root))
}

fn local_hostname() -> Option<String> {
	let raw = std::env::var("HOSTNAME")
		.ok()
		.or_else(|| std::fs::read_to_string("/etc/hostname").ok())?;
	let cleaned = raw.trim();
	deployments::check_host(cleaned)
		.ok()
		.map(|()| cleaned.to_owned())
}

/// Estimates cost and shows the resolved release plan without deploying.
pub(super) fn estimate(args: &CloudArgs, context: &Context) -> Result<Value> {
	let (full_config, root) = load_full_config(context)?;
	let cloud = full_config.cloud.clone().unwrap_or_default();
	let resolved = cloud
		.resolved(&full_config)
		.map_err(|error| anyhow::anyhow!("Invalid [cloud] configuration: {error}"))?;
	let layout = resolve_build_layout(root, &full_config).ok();

	let project = args
		.project
		.clone()
		.or_else(|| cloud.project.as_ref().map(ToString::to_string));

	// If linked to a project and authenticated, ask the control plane for the
	// live price catalogue preview; otherwise return the local resolved plan.
	if let Some(project) = project
		&& let Ok(organization) = context.organization(args)
	{
		let environment = environment(args);
		if let Ok(preview) = context.client.preview_release(deployments::PreviewRelease {
			organization,
			project,
			environment,
			config: Some(DeployConfig {
				cloud: cloud.clone(),
				app: app_facts_with_layout(&full_config, layout.as_ref())?,
			}),
			rollback_to: None,
		}) {
			return value(preview);
		}
	}

	Ok(json!({
		"mode": "local_plan",
		"resolved": resolved,
		"note": "Sign in (`lk cloud login`) and link a project (`lk cloud launch`) for live pricing from the control plane's price catalogue."
	}))
}

/// First-time launch: creates & links the cloud project if needed, previews
/// the release, and ships the first deployment.
pub(super) fn launch(
	args: &CloudArgs,
	context: &Context,
	name: Option<&str>,
	region: Option<&str>,
	yes: bool,
	detach: bool,
) -> Result<Value> {
	let (full_config, root) = load_full_config(context)?;
	refuse_root(root)?;
	let mut cloud = full_config.cloud.clone().unwrap_or_default();
	cloud
		.resolved(&full_config)
		.map_err(|error| anyhow::anyhow!("Invalid [cloud] configuration: {error}"))?;
	let layout = resolve_build_layout(root, &full_config)?;
	refuse_root(&layout.context_root)?;

	let organization = context.organization(args)?;
	let summary = context
		.client
		.organizations(account::Organizations {})?
		.into_iter()
		.find(|org| org.slug == organization);
	let personal = summary.as_ref().is_some_and(|org| org.personal);
	// Whether this person may delete the project a cancelled launch made.
	let may_delete = summary.as_ref().is_none_or(|org| {
		org.role
			.allows(leptoskit_cloud::access::Permission::DeleteProject)
	});

	let made = args.project.is_none() && cloud.project.is_none();
	let project_slug = if let Some(existing) = args
		.project
		.clone()
		.or_else(|| cloud.project.as_ref().map(ToString::to_string))
	{
		existing
	} else {
		let display_name = name.unwrap_or(&full_config.app.name);
		let desired_slug = slug(display_name);

		if !args.json {
			anstream::eprintln!(
				"Creating project {}/{}…",
				printable(&organization),
				printable(&desired_slug)
			);
		}

		let created = context.client.create_project(projects::CreateProject {
			organization: organization.clone(),
			slug: desired_slug.clone(),
			name: display_name.to_owned(),
			region: region
				.map(str::to_owned)
				.or_else(|| cloud.region.as_ref().map(ToString::to_string)),
			detected: projects::Detected {
				targets: full_config
					.app
					.platforms
					.iter()
					.map(|platform| format!("{platform:?}").to_lowercase())
					.collect(),
				variables: Vec::new(),
			},
		})?;
		let file = context
			.file
			.as_ref()
			.context("Launch from the app's folder, the one with leptoskit.toml.")?;
		write_link(
			file,
			&organization,
			&created.project.slug,
			&context.url,
			personal,
			false,
		)?;
		cloud.project = Some(
			created
				.project
				.slug
				.parse()
				.map_err(|error| anyhow::anyhow!("Invalid project slug: {error}"))?,
		);
		created.project.slug
	};

	let env_name = environment(args);
	let deploy_config = DeployConfig {
		cloud,
		app: app_facts_with_layout(&full_config, Some(&layout))?,
	};

	let preview = context
		.client
		.preview_release(deployments::PreviewRelease {
			organization: organization.clone(),
			project: project_slug.clone(),
			environment: env_name.clone(),
			config: Some(deploy_config.clone()),
			rollback_to: None,
		})?;

	if !yes && !args.json && std::io::stdin().is_terminal() && std::io::stdout().is_terminal() {
		anstream::eprintln!(
			"Launch plan for {}/{}/{}:",
			printable(&organization),
			printable(&project_slug),
			printable(&env_name)
		);
		anstream::eprint!("{}", launch_plan_text(&preview));
		anstream::eprint!("Continue with launch? [y/N] ");
		std::io::stderr().flush()?;
		let mut answer = String::new();
		std::io::stdin().read_line(&mut answer)?;

		let trimmed = answer.trim().to_ascii_lowercase();

		if trimmed != "y" && trimmed != "yes" {
			if made {
				// The project was made and linked before the question:
				// say what's left, and the ways on from it.
				let project = printable(&project_slug);
				let flags = env_flags(args);
				let delete = if may_delete {
					format!(
						"\nOr delete it, then take `project` out of `[cloud]` in `leptoskit.toml`: \
						 `lk cloud project delete {project} --confirm {project}{}`",
						super::scope_flags(args)
					)
				} else {
					// Who may delete it is said, as the console's project
					// page says it.
					format!(
						"\nOr ask one of the {} of `{}` to delete it, then take `project` out of \
						 `[cloud]` in `leptoskit.toml`.",
						leptoskit_cloud::access::who_may(
							leptoskit_cloud::access::Permission::DeleteProject
						)
						.replace(" and ", " or "),
						printable(&organization)
					)
				};

				// The person's own "no" isn't a failure: said plainly.
				return Err(crate::ui::Declined(format!(
					"Launch cancelled: nothing shipped. The project `{project}` was made and linked \
					 in `leptoskit.toml`, and counts toward the plan's projects.\nShip it later, in \
					 this folder: `lk cloud deploy{flags}`{delete}"
				))
				.into());
			}
			return Err(
				crate::ui::Declined("Launch cancelled: nothing shipped.".to_owned()).into(),
			);
		}
	}

	ship(
		args,
		context,
		&layout,
		&full_config,
		&organization,
		&project_slug,
		&env_name,
		deploy_config,
		detach,
	)
}

/// Packs, uploads, and deploys the current project to `LeptosKit` Cloud.
pub(super) fn deploy(args: &CloudArgs, context: &Context, detach: bool) -> Result<Value> {
	let (full_config, root) = load_full_config(context)?;
	refuse_root(root)?;
	let cloud = full_config.cloud.clone().unwrap_or_default();
	cloud
		.resolved(&full_config)
		.map_err(|error| anyhow::anyhow!("Invalid [cloud] configuration: {error}"))?;
	let layout = resolve_build_layout(root, &full_config)?;
	refuse_root(&layout.context_root)?;
	let organization = context.organization(args)?;
	let project = context.project(args)?;

	let env_name = environment(args);
	let deploy_config = DeployConfig {
		cloud,
		app: app_facts_with_layout(&full_config, Some(&layout))?,
	};

	ship(
		args,
		context,
		&layout,
		&full_config,
		&organization,
		&project,
		&env_name,
		deploy_config,
		detach,
	)
}

/// The container files of an app that has no Dockerfile, by their names in the
/// app's directory. They are made here because the build worker can't: it
/// would run Cargo on the project beside its own credentials, and a project's
/// Cargo configuration names programs to run.
///
/// # Errors
///
/// When the app isn't one a Dockerfile can be generated for.
fn generated_container_files(
	layout: &BuildLayout,
	config: &LeptoskitConfig,
) -> Result<BTreeMap<String, Vec<u8>>> {
	let app_root = layout
		.context_root
		.join(layout.app_dir.as_deref().unwrap_or_default());
	let exists = |path: PathBuf| path.symlink_metadata().is_ok();

	if layout.dockerfile.is_some()
		|| exists(app_root.join("Dockerfile"))
		|| exists(layout.context_root.join("Dockerfile"))
	{
		return Ok(BTreeMap::new());
	}

	let (context, files) = crate::deploy::container_files(&app_root, config)?;
	anyhow::ensure!(
		context == layout.context_root,
		"it would build from {}, but [cloud].context is {}",
		context.display(),
		layout.context_root.display()
	);

	Ok(files
		.into_iter()
		// An ignore file the app already has is its own to decide.
		.filter(|(name, _)| !exists(app_root.join(name)))
		.map(|(name, contents)| (name, contents.into_bytes()))
		.collect())
}

/// Packs the project's source with the files `generated` for its app.
pub(crate) fn pack_project(
	layout: &BuildLayout,
	config: &LeptoskitConfig,
	mut generated: BTreeMap<String, Vec<u8>>,
) -> Result<archive::Packed> {
	let downloads = if config.cli.publish.provider == Provider::Cloud {
		let root = layout
			.context_root
			.join(layout.app_dir.as_deref().unwrap_or_default());
		// The Cloud web build selects the project's default frontend.
		let inputs = config.resolve_target(None)?.build.inputs;
		let prefix = posix_relative_path(&inputs.assets.join("cli"))?
			.context("Invalid CLI assets directory")?;
		crate::app_cli::downloads::assets(&root, config, &prefix)
			.context("Could not verify Cloud CLI downloads. Check [cli.publish] and run lk cli publish before deploying")?
	} else {
		BTreeMap::new()
	};

	generated.extend(downloads);
	archive::pack_with_app_assets(
		&layout.context_root,
		layout.app_dir.as_deref(),
		&archive::PackOptions::default(),
		generated,
	)
	.map_err(|error| anyhow::anyhow!("Could not pack the project: {error}."))
}

#[expect(
	clippy::too_many_arguments,
	reason = "internal helper taking resolved org/project/env/config"
)]
fn ship(
	args: &CloudArgs,
	context: &Context,
	layout: &BuildLayout,
	full_config: &LeptoskitConfig,
	organization: &str,
	project: &str,
	env_name: &str,
	config: DeployConfig,
	detach: bool,
) -> Result<Value> {
	announce(args, organization, project, env_name, "Deploying");
	let generated = generated_container_files(layout, full_config).unwrap_or_else(|error| {
		if !args.json {
			anstream::eprintln!(
				"This app has no Dockerfile, and LeptosKit couldn't generate one: {error:#}. The \
				 build will compile its server alone."
			);
		}

		BTreeMap::new()
	});
	let packed = pack_project(layout, full_config, generated)?;

	if !args.json {
		anstream::eprintln!(
			"Packed {} files ({} bytes) as {}.",
			packed.files.len(),
			packed.bytes.len(),
			packed.digest.as_str()
		);
	}

	upload(context, organization, project, &packed)?;

	let summary = context.client.deploy(deployments::Deploy {
		organization: organization.to_owned(),
		project: project.to_owned(),
		environment: env_name.to_owned(),
		source: Source::Upload {
			archive: packed.digest,
		},
		config,
		host: local_hostname(),
	})?;
	let said = super::logo::offer(
		&context.client,
		&layout
			.context_root
			.join(layout.app_dir.as_deref().unwrap_or_default()),
		&layout.context_root,
		full_config,
		organization,
		project,
	);

	if !args.json {
		for line in said {
			anstream::eprintln!("{}", printable(&line));
		}
	}

	if detach {
		return value(summary);
	}

	if !args.json {
		// Ctrl-C leaves it running; what stops it is named, for this
		// environment.
		let cancel = super::transport::scope_environment_commands(
			&format!("`lk cloud cancel {}`", summary.number),
			&super::scope_flags(args),
			&super::environment_flag(args),
		);
		anstream::eprintln!(
			"Deployment #{} queued. Following build and rollout (Ctrl-C stops watching, not the \
			 deployment; {cancel} stops it while it's queued or building)…",
			summary.number
		);
	}

	follow_deployment(
		args,
		context,
		organization,
		project,
		env_name,
		summary.number,
	)
}

pub(super) fn print_lines(page: &deployments::LogPage) {
	for line in &page.lines {
		anstream::eprintln!("{}", printable(&line.text));
	}
}

/// Moves `after` past a page of a log, and answers whether another page is
/// waiting. The last page moves it too: the log is read again while a release
/// rolls out, and would otherwise end with the same lines each time.
pub(super) fn read_on(page: &deployments::LogPage, after: &mut Option<u64>) -> bool {
	let Some(last) = page.lines.last() else {
		return false;
	};

	*after = Some(last.n);
	page.next.is_some()
}

fn follow_deployment(
	args: &CloudArgs,
	context: &Context,
	organization: &str,
	project: &str,
	env_name: &str,
	number: u64,
) -> Result<Value> {
	let mut after = None;

	loop {
		let sheet = context.client.deployment(deployments::Deployment {
			organization: organization.to_owned(),
			project: project.to_owned(),
			environment: env_name.to_owned(),
			number,
		})?;

		loop {
			let page = context.client.build_logs(deployments::BuildLogs {
				organization: organization.to_owned(),
				project: project.to_owned(),
				environment: env_name.to_owned(),
				number,
				after,
				limit: None,
			})?;

			if !args.json {
				print_lines(&page);
			}

			if !read_on(&page, &mut after) {
				break;
			}
		}

		match &sheet.deployment.state {
			DeploymentState::Live | DeploymentState::Superseded => {
				let status = context
					.client
					.environment_status(projects::EnvironmentStatus {
						organization: organization.to_owned(),
						project: project.to_owned(),
						environment: env_name.to_owned(),
					})
					.ok();
				let url = status
					.as_ref()
					.and_then(|s| s.hostname.as_deref())
					.map(|host| format!("https://{host}"));
				if !args.json {
					if let Some(url) = &url {
						anstream::eprintln!("Live at {url}");
					} else {
						anstream::eprintln!("Deployment #{number} is live.");
					}
				}
				return Ok(json!({
					"deployment": sheet.deployment,
					"url": url,
				}));
			}
			DeploymentState::Failed { stage, blocker } => {
				bail!(
					"{}",
					failed_text(
						number,
						*stage,
						*blocker,
						&sheet.lines,
						env_name,
						&env_flags(args),
						&standing(context, organization, project, env_name, number),
					)
				);
			}
			DeploymentState::Cancelled => {
				// As `lk cloud cancel` says it, whoever stopped it.
				bail!(
					"Deployment #{number} of `{}` is cancelled: nothing it built ships.",
					printable(env_name)
				);
			}
			DeploymentState::Queued
			| DeploymentState::Building
			| DeploymentState::Migrating
			| DeploymentState::RollingOut => {
				std::thread::sleep(POLL);
			}
		}
	}
}

/// What a launch will ship, line by line, and what a month of it is
/// expected to cost, on the plan named as the console names it.
pub(super) fn launch_plan_text(preview: &deployments::ReleasePreview) -> String {
	let mut text = String::new();

	for line in &preview.lines {
		let _ = writeln!(
			text,
			"  {}: {}",
			printable(&line.title),
			printable(line.detail.trim_end_matches('.'))
		);
	}

	match &preview.cost {
		deployments::PreviewCost::Estimate(estimate) => {
			let money = |minor| leptoskit_cloud::billing::money(&estimate.currency, minor);
			let plan = if estimate.plan_name.is_empty() {
				let mut letters = estimate.plan.chars();
				letters.next().map_or_else(String::new, |first| {
					first.to_uppercase().chain(letters).collect()
				})
			} else {
				estimate.plan_name.clone()
			};

			let plan = printable(&plan);
			// Nothing to pay is said as such, with the usage the plan
			// covers, rather than as "$0.00".
			let _ = match (estimate.total, estimate.usage) {
				(0, 0) => writeln!(text, "Expected to cost nothing on the {plan} plan."),
				(0, usage) => writeln!(
					text,
					"Expected to cost nothing on the {plan} plan: the app's {} of usage a month is \
					 within what {plan} includes.",
					money(usage)
				),
				(total, _) => writeln!(
					text,
					"Expected to cost {} a month on the {plan} plan.",
					money(total)
				),
			};
		}
		deployments::PreviewCost::Unpriced { reason } => {
			let _ = writeln!(
				text,
				"No estimate of its cost: {}.",
				printable(reason.trim().trim_end_matches('.'))
			);
		}
	}

	text
}

/// The flags that name this environment again in a command printed for
/// it: `--org`, `--project`, and `--environment` when they were given.
fn env_flags(args: &CloudArgs) -> String {
	super::scope_flags(args) + &super::environment_flag(args)
}

/// What stood around a failed deployment, as the cloud says it: whether a
/// deployment was live before it, and still serves; whether there is one a
/// rollback could return to; and, stopped at the cap, the state in the
/// console's words.
#[derive(Clone, Debug, Default)]
pub(super) struct Standing {
	/// `None` when nothing was live before it; `Some(false)` when one was
	/// but doesn't serve (the cloud stopped it, or its app is down).
	pub serving: Option<bool>,
	/// Whether a deployment went live and was replaced, so a rollback has
	/// somewhere to go ([`EnvironmentStatus::can_roll_back`]).
	///
	/// [`EnvironmentStatus::can_roll_back`]: leptoskit_cloud::deployments::EnvironmentStatus::can_roll_back
	pub roll_back: bool,
	/// Stopped at the cap, its state as the console's title names it:
	/// "Hobby is used up", "spend cap reached" ([`cap_words`]).
	pub at_cap: Option<String>,
}

/// Why deployment `number` failed, in words, and what to run next for that
/// reason: whether the deployment before it keeps serving, and a rollback
/// where there's one to go back to ([`Standing`]), unless the
/// organisation can't ship at all this month (its usage, a payment), where
/// `lk cloud status` gives the cloud's own words for what lifts it.
/// `environment` is the environment's name; `flags` name it again in each
/// command printed (`--org`, `--project`, `--environment`, as given).
/// The secrets a release couldn't start without, as the cloud names them
/// in its failed line ("`staging` no longer has `STRIPE_KEY`, `MAIL_KEY`").
fn secrets_missing(lines: &[deployments::Line]) -> Vec<String> {
	lines
		.iter()
		.filter(|line| line.stamp == deployments::Stamp::Failed)
		.find_map(|line| {
			line.detail
				.split_once(" no longer has ")
				.map(|(_, names)| names)
		})
		.map(|names| {
			names
				.split(". ")
				.next()
				.unwrap_or_default()
				.trim_end_matches('.')
				.split(", ")
				.map(|name| name.trim().trim_matches('`').to_owned())
				.filter(|name| {
					!name.is_empty()
						&& name
							.chars()
							.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
				})
				.collect()
		})
		.unwrap_or_default()
}

/// The line that reports the Cloud-managed rollout conflict, if this failure
/// is one: the runtime's confirmed conflict error as the worker writes it on
/// the failed process line (`never became ready: the cluster: …`). Only a
/// failed server or service line counts, never runtime app logs.
fn conflict_line(lines: &[deployments::Line]) -> Option<&deployments::Line> {
	lines.iter().find(|line| is_conflict_line(line))
}

fn is_conflict_line(line: &deployments::Line) -> bool {
	if line.stamp != deployments::Stamp::Failed || !is_managed_conflict(&line.detail) {
		return false;
	}

	matches!(
		line.kind,
		deployments::LineKind::Server | deployments::LineKind::Service { .. }
	)
}

/// Whether `detail` is the runtime's confirmed conflict error with the
/// worker's known `never became ready: the cluster: ` or `the cluster: `
/// prefix.
fn is_managed_conflict(detail: &str) -> bool {
	const CONFLICT: &str =
		"the environment already holds a different release; reconcile it before applying";
	const PREFIXES: [&str; 2] = ["never became ready: the cluster: ", "the cluster: "];

	let detail = detail.trim().trim_end_matches('.');
	let Some(error) = PREFIXES
		.iter()
		.find_map(|prefix| detail.strip_prefix(prefix))
	else {
		return false;
	};

	error == CONFLICT || is_named_conflict(error)
}

/// Whether `error` is one of the runtime's named conflicts: an ASCII-letter
/// object kind and name with one of its fixed reasons. Unrecognized error
/// prose is left to the app startup path.
fn is_named_conflict(error: &str) -> bool {
	if error
		== "an object of the environment is in conflict: it was changed at the same moment; \
		    try again"
	{
		return true;
	}

	let Some((object, reason)) = error.split_once(" is in conflict: ") else {
		return false;
	};
	let Some((kind, name)) = object.split_once('/') else {
		return false;
	};

	!kind.is_empty()
		&& kind.chars().all(|c| c.is_ascii_alphabetic())
		&& !name.is_empty()
		&& name
			.chars()
			.all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_'))
		&& is_conflict_reason(reason)
}

/// The stable reasons the runtime's named conflicts carry.
fn is_conflict_reason(reason: &str) -> bool {
	const OWNERSHIP: &str = "something else has set fields that this release sets too. Contact \
	                          LeptosKit Cloud support with this message: ";

	matches!(
		reason,
		"it was changed while the release was applied; deploy again"
			| "it is at zero replicas, and something other than the runtime decides how many it has. \
			   Contact LeptosKit Cloud support with this message"
	) || reason
		.strip_prefix(OWNERSHIP)
		.is_some_and(|fields| !fields.trim().is_empty())
}

pub(super) fn failed_text(
	number: u64,
	stage: leptoskit_cloud::deployment::Stage,
	blocker: leptoskit_cloud::deployment::Blocker,
	lines: &[deployments::Line],
	environment: &str,
	flags: &str,
	standing: &Standing,
) -> String {
	use leptoskit_cloud::access::Permission;
	use leptoskit_cloud::access::who_may;
	use leptoskit_cloud::deployment::Blocker;

	// At the cap, the state as the console and `lk cloud status` name it.
	let why = match (blocker, &standing.at_cap) {
		(Blocker::SpendCapReached, Some(cap)) => cap.clone(),
		_ => blocker.words().to_owned(),
	};
	let conflict = if blocker == Blocker::NotReady {
		conflict_line(lines)
	} else {
		None
	};

	let mut text = if conflict.is_some() {
		format!(
			"Deployment #{number} failed {}: a Cloud rollout conflict.",
			stage.words()
		)
	} else {
		format!("Deployment #{number} failed {}: {why}.", stage.words())
	};
	for line in lines.iter().filter(|line| {
		// The conflict line is replaced by the headline; a line that only
		// says the headline's reason again adds nothing.
		line.stamp == deployments::Stamp::Failed
			&& !(conflict.is_some() && is_conflict_line(line))
			&& !line
				.detail
				.trim()
				.trim_end_matches('.')
				.eq_ignore_ascii_case(why.trim_end_matches('.'))
	}) {
		// As the plan's lines are: "Server: the build failed at …".
		let _ = write!(
			text,
			"\n  {}: {}.",
			printable(&line.title),
			printable(line.detail.trim().trim_end_matches('.'))
		);
	}

	let deploy = format!("`lk cloud deploy{flags}`");

	let next = match blocker {
		// Nothing ships, a rollback included: the cloud's own words for
		// what lifts it are in the status.
		Blocker::SpendCapReached => {
			return format!(
				"{text}\nNothing ships until that changes, a rollback included.\nWhy, and what \
				 lifts it: `lk cloud status{flags}`"
			);
		}
		Blocker::PaymentRequired => {
			let who = who_may(Permission::ManageBilling);
			let mut letters = who.chars();
			let who: String = letters
				.next()
				.map(|first| first.to_uppercase().chain(letters).collect())
				.unwrap_or_default();
			return format!(
				"{text}\nNothing ships until it has one, a rollback included. {who} add one in the \
				 console's Billing (`lk cloud org members{flags}` lists them), then deploy again: \
				 {deploy}"
			);
		}
		// The page that says what the plan allows comes first, so the line
		// after it is the step to take, and a rollback follows that step.
		Blocker::QuotaExceeded => format!(
			"What the plan allows, and the way to one that allows more, are in the console's \
			 Billing.\nAsk for what the plan allows in `leptoskit.toml`, under \
			 `[cloud.environments.{}]` (a service under its `services.<name>`), then deploy again: \
			 {deploy}",
			printable(environment)
		),
		Blocker::BuildFailed => {
			format!("The build's log is above. Fix what it says, then deploy again: {deploy}")
		}
		Blocker::BuilderUnavailable => format!(
			"Nothing was built: no build worker asked for the job. Deploy again in a while \
			 ({deploy}). If it happens again, this cloud's build worker is stopped, or it has \
			 none: its operators see which with `lk cloud operator workers`."
		),
		Blocker::SchemaIncompatible => format!(
			"Add the migration the new code needs (`lk db migration create <name>`), then deploy again: \
			 {deploy}"
		),
		Blocker::MigrationFailed => {
			format!("Fix the migration it names, then deploy again: {deploy}")
		}
		Blocker::NotReady if conflict.is_some() => format!(
			"See the environment and its deployments: `lk cloud status{flags}` and \
			 `lk cloud deployments{flags}`\nIf it persists, contact LeptosKit Cloud support with \
			 deployment #{number}."
		),
		Blocker::NotReady => format!(
			"See what the app printed as it started: `lk cloud logs --since-minutes 60{flags}`\nFix \
			 it, then deploy again: {deploy}"
		),
		Blocker::ClusterUnavailable | Blocker::Interrupted => {
			format!("Deploy again: {deploy}")
		}
		// The cloud names the secrets it no longer has, where that's why:
		// the command to set one names it.
		Blocker::SecretUnavailable => match secrets_missing(lines).as_slice() {
			[name] => format!(
				"See the secrets it has: `lk cloud secret list{flags}`\nSet {name} again \
				 (`lk cloud secret set {name}{flags}`), then deploy again: {deploy}"
			),
			[] => format!(
				"See the secrets it has: `lk cloud secret list{flags}`\nSet the one it needs again \
				 (`lk cloud secret set <NAME>{flags}`), then deploy again: {deploy}"
			),
			names => format!(
				"See the secrets it has: `lk cloud secret list{flags}`\nSet {} again, each with \
				 `lk cloud secret set <NAME>{flags}`, then deploy again: {deploy}",
				super::and_list(names)
			),
		},
	};

	// What was live before it is said as it is: serving, or in place but
	// not answering; with nothing before it, nothing is said. A rollback is
	// offered only where the cloud would take one.
	let mut out = text;

	match standing.serving {
		Some(true) => out.push_str("\nThe deployment that was live before it keeps serving."),
		Some(false) => {
			let _ = write!(
				out,
				"\nThe deployment that was live before it stays in place, though it isn't serving: \
				 `lk cloud status{flags}` says why."
			);
		}
		None => {}
	}

	out.push('\n');
	out.push_str(&next);

	if standing.roll_back && conflict.is_none() {
		let _ = write!(
			out,
			"\nOr go back to an earlier deployment that ran: `lk cloud deployments{flags}` finds \
			 its number, `lk cloud rollback <number>{flags}` rolls back."
		);
	}

	out
}

/// What stood around failed deployment `number` of `environment`, as the
/// cloud says it ([`Standing`]): what can't be read is left unsaid, so no
/// sentence claims what isn't known.
fn standing(
	context: &Context,
	organization: &str,
	project: &str,
	environment: &str,
	number: u64,
) -> Standing {
	use leptoskit_cloud::deployment::DeploymentState;
	use leptoskit_cloud::workers::SuspendReason;

	let live_before = context
		.client
		.deployments(deployments::Deployments {
			organization: organization.to_owned(),
			project: project.to_owned(),
			environment: Some(environment.to_owned()),
			before: None,
			limit: Some(50),
		})
		.is_ok_and(|list| {
			list.iter().any(|deployment| {
				deployment.number != number && deployment.state == DeploymentState::Live
			})
		});
	let Ok(status) = context
		.client
		.environment_status(projects::EnvironmentStatus {
			organization: organization.to_owned(),
			project: project.to_owned(),
			environment: environment.to_owned(),
		})
	else {
		return Standing::default();
	};
	Standing {
		serving: live_before.then(|| status.suspended.is_none() && !app_failed(&status)),
		roll_back: status.can_roll_back && status.suspended != Some(SuspendReason::SpendCapReached),
		at_cap: (status.suspended == Some(SuspendReason::SpendCapReached))
			.then(|| cap_words(&status)),
	}
}

/// Whether the process that serves the app's address failed, as the
/// console's `app_failed` says it.
fn app_failed(status: &deployments::EnvironmentStatus) -> bool {
	use leptoskit_cloud::deployments::ProcessCondition;

	status.processes.iter().any(|process| {
		process.name == "app" && matches!(process.state, ProcessCondition::Failed { .. })
	})
}

/// Stopped at the cap, its state as the console's title names it
/// (`stop_reason`): "spend cap reached" past a raised cap, the plan by
/// name where it's used up ("Hobby is used up"), and "usage ran out" where
/// the cloud doesn't say.
fn cap_words(status: &deployments::EnvironmentStatus) -> String {
	use leptoskit_cloud::billing::PastTheCap;

	match (status.past_the_cap, &status.plan) {
		(Some(PastTheCap::CapRaised), _) => "spend cap reached".to_owned(),
		(Some(_), Some(plan)) => format!("{} is used up", printable(plan)),
		// Without the plan's name, as the console says it when it can't
		// tell which way past the cap there is.
		(Some(_), None) | (None, _) => "usage ran out".to_owned(),
	}
}

/// What `lk cloud status` and `deployments` offer the caller, as the
/// console offers it to their role ([`offers`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Offers {
	/// The commands that ship or wake it: the role may deploy.
	pub deploy: bool,
	/// A rollback: the role may deploy, a deployment ran there before and
	/// was replaced, and it isn't stopped at the spend cap.
	pub roll_back: bool,
}

impl Offers {
	/// Everything, for someone who may do it all.
	pub(super) const EVERY: Self = Self {
		deploy: true,
		roll_back: true,
	};
}

/// What `lk cloud status` and `deployments` offer ([`Offers`]): the
/// caller's role in the organisation must let them deploy, as the console
/// offers those commands only then; a rollback also needs a deployment that
/// ran there before and was replaced, so there's one to go back to, and
/// the environment not stopped at the spend cap, where the cloud refuses
/// one. What can't be read offers it, and the cloud says if not.
pub(super) fn offers(args: &CloudArgs, context: &Context) -> Offers {
	use leptoskit_cloud::access::Permission;
	use leptoskit_cloud::workers::SuspendReason;

	let Ok(organization) = context.organization(args) else {
		return Offers::EVERY;
	};
	let role = context
		.client
		.organizations(account::Organizations {})
		.ok()
		.and_then(|organizations| {
			organizations
				.into_iter()
				.find(|summary| summary.slug == organization)
		})
		.map(|summary| summary.role);

	if role.is_some_and(|role| !role.allows(Permission::Deploy)) {
		return Offers {
			deploy: false,
			roll_back: false,
		};
	}

	let Ok(project) = context.project(args) else {
		return Offers::EVERY;
	};
	let roll_back = context
		.client
		.environment_status(projects::EnvironmentStatus {
			organization,
			project,
			environment: environment(args),
		})
		.map_or(true, |status| {
			status.can_roll_back && status.suspended != Some(SuspendReason::SpendCapReached)
		});

	Offers {
		deploy: true,
		roll_back,
	}
}

pub(super) fn status(args: &CloudArgs, context: &Context) -> Result<Value> {
	let organization = context.organization(args)?;
	let project = context.project(args)?;
	let env_name = environment(args);
	value(
		context
			.client
			.environment_status(projects::EnvironmentStatus {
				organization,
				project,
				environment: env_name,
			})?,
	)
}

/// `lk cloud status` in words, as the console's environment page says it:
/// the title it gives the state ("Now running", "Stopped: over the plan's
/// limits"), where it answers, each process's state, and when its cluster
/// last reported. Every command it prints names what was asked about:
/// `scope` (` --org acme --project shop`) and `environment`
/// (` --environment staging`) as given; what ships, wakes or rolls it back
/// only as `offers` says ([`offers`]), and who does it otherwise. The
/// `--json` result keeps every field.
pub(super) fn status_text(
	result: &Value,
	scope: &str,
	environment: &str,
	offers: Offers,
) -> String {
	use leptoskit_cloud::access::Permission;
	use leptoskit_cloud::access::who_may;
	use leptoskit_cloud::deployments::EnvironmentStatus;
	use leptoskit_cloud::deployments::ProcessCondition;
	use leptoskit_cloud::workers::SuspendReason;

	let Ok(status) = serde_json::from_value::<EnvironmentStatus>(result.clone()) else {
		return super::human(result);
	};
	let name = printable(&status.environment);
	let failed = status
		.processes
		.iter()
		.filter(|process| matches!(process.state, ProcessCondition::Failed { .. }))
		.count();
	let app_failed = app_failed(&status);
	// Who ships and wakes it, for someone who may not: as the console's
	// terminal card says it.
	let deployers = {
		let who = who_may(Permission::Deploy);
		let mut letters = who.chars();
		letters
			.next()
			.map(|first| first.to_uppercase().chain(letters).collect::<String>())
			.unwrap_or_default()
	};
	let title = if status.hostname.is_none() {
		if offers.deploy {
			"Not running yet: nothing has shipped to it. `lk cloud deploy`, in the app's folder, \
			 ships it."
				.to_owned()
		} else {
			format!(
				"Not running yet: nothing has shipped to it. {deployers} ship it: `lk cloud org \
				 members` lists them."
			)
		}
	} else if let Some(reason) = status.suspended {
		match reason {
			SuspendReason::IdleHibernation if offers.deploy => format!(
				"Hibernating: it went unused for a long time, so the cloud hibernated it. A visit \
				 won't wake it; `lk cloud env wake {name}` does. Its data, domains and secrets are \
				 kept."
			),
			SuspendReason::IdleHibernation => format!(
				"Hibernating: it went unused for a long time, so the cloud hibernated it. A visit \
				 won't wake it. {deployers} wake it: `lk cloud org members` lists them. Its data, \
				 domains and secrets are kept."
			),
			SuspendReason::PlanLimitExceeded => "Stopped: over the plan's limits.".to_owned(),
			// The console's title (`stop_reason`): the plan by name.
			SuspendReason::SpendCapReached => format!("Stopped: {}.", cap_words(&status)),
		}
	} else if app_failed {
		"Down: the app failed.".to_owned()
	} else if failed > 0 && failed == status.processes.len() {
		"Down: it failed.".to_owned()
	} else if failed > 0 {
		"Partly running.".to_owned()
	} else {
		"Now running.".to_owned()
	};

	let mut lines = vec![format!("{name}: {title}")];
	// Why, and the way on, in the server's own words: the refusal a
	// deployment to it gets.
	if let Some(stopped) = &status.stopped {
		lines.push(super::transport::sentence(stopped));
	}

	// While the cloud has it stopped, or its app is down, its address
	// answers nothing, and what its processes last reported is history:
	// said as the console says it.
	let silent = match status.suspended {
		Some(SuspendReason::IdleHibernation) => Some("while it's hibernating"),
		Some(_) => Some("while it's stopped"),

		None if app_failed => Some("while its app is down"),
		None => None,
	};

	if let Some(hostname) = &status.hostname {
		lines.push(match silent {
			Some(silent) => format!("{} isn't answering {silent}.", printable(hostname)),
			None => format!("Address: https://{}", printable(hostname)),
		});
	}
	let instances = |count: u32| if count == 1 { "instance" } else { "instances" };
	let processes = if status.suspended.is_some() {
		&[][..]
	} else {
		&status.processes[..]
	};

	for process in processes {
		let state = match &process.state {
			ProcessCondition::Ready => format!(
				"ready: {} of {} {}",
				process.ready,
				process.desired,
				instances(process.desired)
			),
			ProcessCondition::Sleeping => "asleep: the next request wakes it".to_owned(),
			ProcessCondition::Pending => format!(
				"starting: {} of {} {} ready",
				process.ready,
				process.desired,
				instances(process.desired)
			),
			// As the console says it (`lower_first`): "failed: exited with
			// code 1".
			ProcessCondition::Failed { reason } => {
				let reason = printable(reason.trim().trim_end_matches('.'));
				let mut letters = reason.chars();
				let reason: String = letters
					.next()
					.map(|first| first.to_lowercase().chain(letters).collect())
					.unwrap_or_default();
				format!("failed: {reason}")
			}
		};

		let restarts = match process.restarts {
			0 => String::new(),
			1 => " (restarted once)".to_owned(),
			count => format!(" (restarted {count} times)"),
		};

		lines.push(format!("`{}` {state}{restarts}.", printable(&process.name)));
		// What the console's failed card offers under it: its last lines
		// from the past day (the default window is an hour, and a failure
		// may be older), by process when there are several.
		if matches!(process.state, ProcessCondition::Failed { .. }) {
			let which = if processes.len() > 1 {
				format!(" --process {}", printable(&process.name))
			} else {
				String::new()
			};

			lines.push(format!(
				"  Its last lines from the past day say why: `lk cloud logs --since-minutes \
				 1440{which}`"
			));
		}
	}

	if offers.roll_back
		&& status.can_roll_back
		&& processes
			.iter()
			.any(|process| matches!(process.state, ProcessCondition::Failed { .. }))
	{
		lines.push(
			"To go back to an earlier deployment that ran: `lk cloud deployments` finds its \
			 number, `lk cloud rollback <number>` rolls back."
				.to_owned(),
		);
	}
	// While it's stopped, what starts it again is said above: a saved scale
	// waiting for a deployment isn't the next thing to know.
	if status.scale_pending && status.suspended.is_none() {
		lines.push("Its saved scale waits for its next deployment.".to_owned());
	}

	match result["reported_at"].as_str() {
		Some(at) => lines.push(format!("Reported {}.", when(at))),

		None if status.hostname.is_some() => {
			lines.push("Not heard from yet.".to_owned());
		}

		None => {}
	}

	super::transport::scope_environment_commands(&lines.join("\n"), scope, environment)
}

/// An RFC 3339 time as the CLI prints one: `2026-12-10 00:18 UTC`.
pub(super) fn when(at: &str) -> String {
	match (at.get(..10), at.get(11..16)) {
		(Some(day), Some(time)) if at.ends_with('Z') => format!("{day} {time} UTC"),
		_ => printable(at),
	}
}

/// Reads (and optionally follows) runtime logs for an environment.
pub(super) fn logs(
	args: &CloudArgs,
	context: &Context,
	follow: bool,
	process: Option<&str>,
	since_minutes: Option<u32>,
	contains: Option<&str>,
	limit: Option<u32>,
) -> Result<Value> {
	let organization = context.organization(args)?;
	let project = context.project(args)?;
	let env_name = environment(args);

	if !follow {
		// The most recent lines in the window: pages come oldest first, so
		// read on to the window's end and keep the last page's worth. A
		// window a week wide, as a stopped environment's is read with,
		// shows the lines it wrote last, not the week's first.
		let keep = usize::try_from(limit.unwrap_or(LOG_PAGE)).unwrap_or(usize::MAX);
		let mut last = std::collections::VecDeque::new();
		let mut after = None;
		let mut retention_days = 0;

		for _ in 0..MAX_LOG_PAGES {
			let page = context.client.runtime_logs(deployments::RuntimeLogs {
				organization: organization.clone(),
				project: project.clone(),
				environment: env_name.clone(),
				process: process.map(str::to_owned),
				since_minutes,
				contains: contains.map(str::to_owned),
				after,
				limit,
			})?;
			retention_days = page.retention_days;
			let more = page.next.filter(|_| !page.lines.is_empty());

			last.extend(page.lines);

			while last.len() > keep {
				last.pop_front();
			}

			match more {
				Some(next) => after = Some(next),
				None => break,
			}
		}
		return value(deployments::LogPage {
			lines: last.into(),
			next: None,
			retention_days,
		});
	}

	let mut after = None;

	loop {
		let page = context.client.runtime_logs(deployments::RuntimeLogs {
			organization: organization.clone(),
			project: project.clone(),
			environment: env_name.clone(),
			process: process.map(str::to_owned),
			since_minutes,
			contains: contains.map(str::to_owned),
			after,
			limit,
		})?;

		for line in &page.lines {
			if args.json {
				anstream::println!("{}", serde_json::to_string(line)?);
			} else {
				let prefix = line.process.as_deref().unwrap_or("app");
				anstream::println!("[{prefix}] {}", printable(&line.text));
			}
		}

		// The next poll starts after the last line shown: the server only
		// says `next` for a full page, so a quiet app's lines would
		// otherwise print again on every poll.
		if let Some(line) = page.lines.last() {
			after = Some(line.n);
		}

		std::thread::sleep(POLL);
	}
}

/// `lk cloud logs` without `--follow`, as a person reads it: each line led
/// by its process, as `--follow` prints them, or a sentence when the window
/// holds none.
pub(super) fn logs_text(result: &Value, since_minutes: Option<u32>) -> String {
	let lines = result
		.get("lines")
		.and_then(Value::as_array)
		.map(Vec::as_slice)
		.unwrap_or_default();

	if lines.is_empty() {
		// The server reads no further back than it keeps logs, whatever
		// `--since-minutes` asks, so the hint says how far that is, and
		// says nothing of reading further once the window holds all of it.
		let kept = result.get("retention_days").and_then(Value::as_u64);

		if let (Some(days @ 1..), Some(minutes)) = (kept, since_minutes)
			&& u64::from(minutes) >= days * 24 * 60
		{
			return if days == 1 {
				"No log lines in the past day, which is all this cloud keeps.".to_owned()
			} else {
				format!("No log lines in the past {days} days, which is all this cloud keeps.")
			};
		}

		return match kept {
			Some(1) => "No log lines in that window. This cloud keeps a day of them; pass \
			            `--since-minutes` to read further back within it."
				.to_owned(),
			Some(days @ 2..) => format!(
				"No log lines in that window. This cloud keeps {days} days of them; pass \
				 `--since-minutes` to read further back within those."
			),
			_ => "No log lines in that window. Pass `--since-minutes` to read further back."
				.to_owned(),
		};
	}

	lines
		.iter()
		.map(|line| {
			let process = line.get("process").and_then(Value::as_str).unwrap_or("app");
			let text = line.get("text").and_then(Value::as_str).unwrap_or_default();
			format!("[{process}] {}", printable(text))
		})
		.collect::<Vec<_>>()
		.join("\n")
}

/// Opens (or prints) the live URL of the selected environment.
pub(super) fn open(args: &CloudArgs, context: &Context, print_only: bool) -> Result<Value> {
	let organization = context.organization(args)?;
	let project = context.project(args)?;
	let env_name = environment(args);
	let status = context
		.client
		.environment_status(projects::EnvironmentStatus {
			organization,
			project,
			environment: env_name.clone(),
		})?;
	// Shipping is offered only to a role that may deploy.
	let Some(host) = status.hostname else {
		let nothing = format!(
			"Nothing has shipped to {} yet, so it has no address to open.",
			printable(&env_name)
		);

		if offers(args, context).deploy {
			bail!("{nothing} `lk cloud deploy`, in the app's folder, ships it.");
		}

		bail!("{nothing}");
	};
	let url = format!("https://{host}");

	if !print_only
		&& !args.json
		&& std::io::stdin().is_terminal()
		&& std::io::stdout().is_terminal()
	{
		open_browser(&url);
	}
	Ok(json!({ "url": url }))
}

#[cfg(test)]
mod tests {
	use super::*;

	fn failed_server_line(detail: &str) -> deployments::Line {
		deployments::Line {
			kind: deployments::LineKind::Server,
			title: "Server".to_owned(),
			detail: detail.to_owned(),
			stamp: deployments::Stamp::Failed,
			stamped_at: None,
			steps: Vec::new(),
		}
	}

	fn conflict_text(serving: Option<bool>, roll_back: bool, flags: &str) -> String {
		use leptoskit_cloud::deployment::Blocker;
		use leptoskit_cloud::deployment::Stage;

		failed_text(
			15,
			Stage::RollingOut,
			Blocker::NotReady,
			&[failed_server_line(
				"never became ready: the cluster: the environment already holds a different \
				 release; reconcile it before applying",
			)],
			"production",
			flags,
			&Standing {
				serving,
				roll_back,
				at_cap: None,
			},
		)
	}

	#[test]
	fn managed_rollout_conflict_defers_to_cloud_support_without_app_or_rollback_advice() {
		let out = conflict_text(
			Some(true),
			true,
			" --org acme --project shop --environment production",
		);

		assert!(
			out.starts_with("Deployment #15 failed while rolling out: a Cloud rollout conflict.")
		);
		assert!(out.contains("The deployment that was live before it keeps serving."));
		assert!(
			out.contains("`lk cloud status --org acme --project shop --environment production`")
		);
		assert!(
			out.contains(
				"`lk cloud deployments --org acme --project shop --environment production`"
			)
		);
		assert!(out.contains("LeptosKit Cloud support with deployment #15"));

		for forbidden in [
			"different release",
			"See what the app printed",
			"Fix it",
			"deploy again",
			"rollback",
			"roll back",
			"reconcile",
			"belongs to",
			"with this message",
			"kubectl",
			"patch",
			"secret",
		] {
			assert!(
				!out.contains(forbidden),
				"must not say `{forbidden}`:\n{out}"
			);
		}
	}

	#[test]
	fn managed_rollout_conflict_reports_previous_live_status_accurately() {
		let down = conflict_text(Some(false), false, " --environment staging");
		assert!(down.contains(
			"The deployment that was live before it stays in place, though it isn't serving: \
			 `lk cloud status --environment staging` says why."
		));
		assert!(!down.contains("keeps serving"));
		assert!(!down.contains("different release"));

		let first = conflict_text(None, false, "");
		assert!(!first.contains("The deployment that was live before it"));
	}

	#[test]
	fn managed_rollout_conflict_recognizes_confirmed_server_messages_only() {
		use leptoskit_cloud::deployment::Blocker;
		use leptoskit_cloud::deployment::Stage;

		let text = |blocker, lines: &[deployments::Line]| {
			failed_text(
				15,
				Stage::RollingOut,
				blocker,
				lines,
				"production",
				"",
				&Standing {
					serving: Some(true),
					roll_back: true,
					at_cap: None,
				},
			)
		};

		for detail in [
			"never became ready: the cluster: the environment already holds a different release; \
			 reconcile it before applying",
			"the cluster: the environment already holds a different release; reconcile it before \
			 applying.",
		] {
			let out = text(Blocker::NotReady, &[failed_server_line(detail)]);
			assert!(
				out.starts_with(
					"Deployment #15 failed while rolling out: a Cloud rollout conflict."
				),
				"{detail}\n{out}"
			);
			assert!(!out.contains("lk cloud rollback"), "{detail}\n{out}");
		}

		// Unprefixed or unrelated messages, other sheet lines and non-rollout
		// blockers aren't Cloud-managed conflicts.
		let unrelated = [
			failed_server_line(
				"the environment already holds a different release; reconcile it before applying",
			),
			failed_server_line(
				"never became ready: the environment already holds a different release; reconcile \
				 it before applying",
			),
			failed_server_line(
				"CrashLoopBackOff: the environment already holds a different release; reconcile it \
				 before applying",
			),
			deployments::Line {
				kind: deployments::LineKind::Migrations,
				title: "Migrations".to_owned(),
				detail: "never became ready: the cluster: the environment already holds a \
				         different release; reconcile it before applying"
					.to_owned(),
				stamp: deployments::Stamp::Failed,
				stamped_at: None,
				steps: Vec::new(),
			},
			deployments::Line {
				kind: deployments::LineKind::Server,
				title: "Server".to_owned(),
				detail: "never became ready: the cluster: the environment already holds a \
				         different release; reconcile it before applying"
					.to_owned(),
				stamp: deployments::Stamp::Pending,
				stamped_at: None,
				steps: Vec::new(),
			},
		];
		for line in &unrelated {
			let out = text(Blocker::NotReady, std::slice::from_ref(line));
			assert!(!out.contains("Cloud rollout conflict"), "{line:?}\n{out}");
			assert!(
				out.contains("See what the app printed as it started"),
				"{line:?}\n{out}"
			);
			assert!(out.contains("Fix it, then deploy again"), "{line:?}\n{out}");
			assert!(out.contains("lk cloud rollback"), "{line:?}\n{out}");
		}

		let build = text(
			Blocker::BuildFailed,
			&[failed_server_line(
				"never became ready: the cluster: the environment already holds a different \
				 release; reconcile it before applying",
			)],
		);
		assert!(!build.contains("Cloud rollout conflict"), "{build}");
	}

	#[test]
	fn managed_rollout_conflict_recognizes_named_conflicts_without_leaking_details() {
		use leptoskit_cloud::deployment::Blocker;
		use leptoskit_cloud::deployment::Stage;

		let render = |lines: &[deployments::Line]| {
			failed_text(
				15,
				Stage::RollingOut,
				Blocker::NotReady,
				lines,
				"production",
				"",
				&Standing {
					serving: Some(true),
					roll_back: true,
					at_cap: None,
				},
			)
		};

		let ownership = "never became ready: the cluster: Deployment/app is in conflict: something \
		 else has set fields that this release sets too. Contact LeptosKit Cloud support with this \
		 message: `.spec.template.spec.containers[name=\"app\"].image` belongs to \
		 `kubectl-edit`, `.spec.template.spec.containers[name=\"app\"].env[name=\"PGSSLROOTCERT\"].value` \
		 belongs to `kubectl-edit`";
		let out = render(&[
			failed_server_line(ownership),
			deployments::Line {
				kind: deployments::LineKind::Migrations,
				title: "Migrations".to_owned(),
				detail: "the new server may have applied them before it stopped".to_owned(),
				stamp: deployments::Stamp::Failed,
				stamped_at: None,
				steps: Vec::new(),
			},
		]);
		assert!(
			out.starts_with("Deployment #15 failed while rolling out: a Cloud rollout conflict.")
		);
		assert!(!out.contains(".spec"), "{out}");
		assert!(!out.contains("kubectl-edit"), "{out}");
		assert!(!out.contains("belongs to"), "{out}");
		assert!(!out.contains("with this message"), "{out}");
		assert!(!out.contains("deploy again"), "{out}");
		assert!(!out.contains("lk cloud rollback"), "{out}");
		assert!(
			out.contains("  Migrations: the new server may have applied them before it stopped."),
			"{out}"
		);

		let long = format!(
			"never became ready: the cluster: Deployment/app is in conflict: something else has \
			 set fields that this release sets too. Contact LeptosKit Cloud support with this \
			 message: {}",
			"`.spec.template.spec.containers[name=\"app\"].env[name=\"TOKEN\"]` belongs to \
			 `kubectl-edit`, "
				.repeat(8)
		);
		let truncated = format!("{}…", long.get(..500).unwrap());
		assert!(truncated.contains("with this message: "), "{truncated}");
		let out = render(&[failed_server_line(&truncated)]);
		assert!(
			out.starts_with("Deployment #15 failed while rolling out: a Cloud rollout conflict."),
			"{truncated}\n{out}"
		);
		assert!(!out.contains("kubectl-edit"), "{truncated}\n{out}");
		assert!(!out.contains("belongs to"), "{truncated}\n{out}");
		assert!(!out.contains("lk cloud rollback"), "{truncated}\n{out}");

		for detail in [
			"never became ready: the cluster: Deployment/app is in conflict: it was changed while \
			 the release was applied; deploy again",
			"the cluster: Secret/app-secrets is in conflict: something else has set fields that this \
			 release sets too. Contact LeptosKit Cloud support with this message: \
			 `.data.DATABASE_URL` belongs to `kubectl-patch`.",
			"never became ready: the cluster: Deployment/app is in conflict: it is at zero \
			 replicas, and something other than the runtime decides how many it has. Contact \
			 LeptosKit Cloud support with this message",
			"never became ready: the cluster: an object of the environment is in conflict: it was \
			 changed at the same moment; try again",
		] {
			let out = render(&[failed_server_line(detail)]);
			assert!(
				out.starts_with(
					"Deployment #15 failed while rolling out: a Cloud rollout conflict."
				),
				"{detail}\n{out}"
			);
			assert!(!out.contains("belongs to"), "{detail}\n{out}");
			assert!(!out.contains("with this message"), "{detail}\n{out}");
			assert!(!out.contains("kubectl"), "{detail}\n{out}");
			assert!(!out.contains("lk cloud rollback"), "{detail}\n{out}");
		}
	}

	#[test]
	fn named_conflict_lookalikes_keep_app_startup_advice() {
		use leptoskit_cloud::deployment::Blocker;
		use leptoskit_cloud::deployment::Stage;

		for detail in [
			"never became ready: CrashLoopBackOff: Deployment/app is in conflict: something else \
			 has set fields that this release sets too. Contact LeptosKit Cloud support with \
			 this message: `.spec.replicas` belongs to `kubectl-edit`",
			"never became ready: the cluster: Deployment/app is in conflict: app exited with code 1",
			"never became ready: the cluster: Deployment/app is in conflict: it was changed while \
			 the release was applied; deploy again and tell the app",
			"never became ready: the cluster: Deployment2/app is in conflict: it was changed while \
			 the release was applied; deploy again",
			"never became ready: the cluster: Deployment is in conflict: it was changed while the \
			 release was applied; deploy again",
			"never became ready: the cluster: Deployment/app is in conflict: something else has set \
			 fields that this release sets too. Contact LeptosKit Cloud support with this \
			 message:",
		] {
			let out = failed_text(
				15,
				Stage::RollingOut,
				Blocker::NotReady,
				&[failed_server_line(detail)],
				"production",
				"",
				&Standing {
					serving: Some(true),
					roll_back: true,
					at_cap: None,
				},
			);
			assert!(!out.contains("Cloud rollout conflict"), "{detail}\n{out}");
			assert!(
				out.contains("See what the app printed as it started"),
				"{detail}\n{out}"
			);
			assert!(out.contains("Fix it, then deploy again"), "{detail}\n{out}");
			assert!(out.contains("lk cloud rollback"), "{detail}\n{out}");
		}
	}

	#[test]
	fn managed_rollout_conflict_preserves_other_failed_lines() {
		use leptoskit_cloud::deployment::Blocker;
		use leptoskit_cloud::deployment::Stage;

		let out = failed_text(
			15,
			Stage::RollingOut,
			Blocker::NotReady,
			&[
				failed_server_line(
					"never became ready: the cluster: the environment already holds a different \
					 release; reconcile it before applying",
				),
				deployments::Line {
					kind: deployments::LineKind::Migrations,
					title: "Migrations".to_owned(),
					detail: "the new server may have applied them before it stopped".to_owned(),
					stamp: deployments::Stamp::Failed,
					stamped_at: None,
					steps: Vec::new(),
				},
			],
			"production",
			"",
			&Standing::default(),
		);

		assert!(!out.contains("reconcile"), "{out}");
		assert!(
			out.contains("  Migrations: the new server may have applied them before it stopped."),
			"{out}"
		);
	}

	/// A log's last page comes without a `next`, and is read past all the same:
	/// the lines of a build were printed again and again while it rolled out.
	#[test]
	fn a_log_is_read_past_its_last_page() {
		let page = |lines: &[u64], next| deployments::LogPage {
			lines: lines
				.iter()
				.map(|n| deployments::LogEntry {
					n: *n,
					at: "2026-12-28T20:15:02Z".parse().unwrap(),
					attempt: None,
					process: None,
					pod: None,
					text: "a line".into(),
				})
				.collect(),
			next,
			retention_days: 30,
		};
		let mut after = None;

		assert!(read_on(&page(&[0, 1], Some(1)), &mut after));
		assert_eq!(after, Some(1));
		assert!(!read_on(&page(&[2], None), &mut after));
		assert_eq!(after, Some(2));
		assert!(!read_on(&page(&[], None), &mut after));
		assert_eq!(after, Some(2));
	}

	#[test]
	fn deploy_skips_managed_cli_output_without_cloud_opt_in() {
		let root = tempfile::tempdir().unwrap();
		let dir = root.path().join(".leptoskit/cli/releases/app-v1.0.0");
		std::fs::create_dir_all(&dir).unwrap();
		std::fs::write(dir.join("manifest.json"), "untrusted").unwrap();
		let raw = "[app]\nname = 'app'\nversion = '1.0.0'\n[cli]\nenabled = true";
		std::fs::write(root.path().join("leptoskit.toml"), raw).unwrap();
		let config = LeptoskitConfig::load_from(root.path()).unwrap();
		let layout = resolve_build_layout(root.path(), &config).unwrap();

		let packed = pack_project(&layout, &config, BTreeMap::new()).unwrap();
		assert_eq!(packed.files, ["leptoskit.toml"]);
		assert_eq!(
			packed,
			archive::pack(root.path(), &archive::PackOptions::default()).unwrap()
		);
	}

	/// Writes a server package called `app` at `dir`.
	fn write_app(dir: &Path) -> LeptoskitConfig {
		std::fs::create_dir_all(dir.join("src")).unwrap();
		std::fs::write(
			dir.join("Cargo.toml"),
			"[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
		)
		.unwrap();
		std::fs::write(dir.join("src/main.rs"), "fn main() {}\n").unwrap();
		std::fs::write(dir.join("leptoskit.toml"), "[app]\nname = \"app\"\n").unwrap();
		LeptoskitConfig::load_from(dir).unwrap()
	}

	/// The names of the container files generated for the app at `dir`, and
	/// of every file packed with them.
	fn generated_and_packed(dir: &Path, config: &LeptoskitConfig) -> (Vec<String>, Vec<String>) {
		let layout = resolve_build_layout(dir, config).unwrap();
		let generated = generated_container_files(&layout, config).unwrap();
		let names = generated.keys().cloned().collect();

		(
			names,
			pack_project(&layout, config, generated).unwrap().files,
		)
	}

	#[test]
	fn an_app_without_a_dockerfile_is_sent_with_a_generated_one() {
		let root = tempfile::tempdir().unwrap();
		let config = write_app(root.path());
		let (generated, packed) = generated_and_packed(root.path(), &config);
		assert_eq!(generated, [".dockerignore", "Dockerfile"]);
		assert!(packed.contains(&"Dockerfile".to_owned()), "{packed:?}");
		assert!(!root.path().join("Dockerfile").exists(), "only sent");

		std::fs::write(root.path().join(".dockerignore"), "notes\n").unwrap();
		assert_eq!(
			generated_and_packed(root.path(), &config).0,
			["Dockerfile"],
			"the app's own ignore file is kept"
		);

		std::fs::write(root.path().join("Dockerfile"), "FROM scratch\n").unwrap();
		assert_eq!(
			generated_and_packed(root.path(), &config).0,
			Vec::<String>::new(),
			"and so is its own Dockerfile"
		);
	}

	#[test]
	fn a_generated_dockerfile_goes_beside_the_app_in_its_workspace() {
		let root = tempfile::tempdir().unwrap();
		std::fs::write(
			root.path().join("Cargo.toml"),
			"[workspace]\nresolver = \"3\"\nmembers = [\"services/app\"]\n",
		)
		.unwrap();
		let app = root.path().join("services/app");
		let config = write_app(&app);
		let (generated, packed) = generated_and_packed(&app, &config);
		assert_eq!(generated, ["Dockerfile", "Dockerfile.dockerignore"]);
		assert!(
			packed.contains(&"services/app/Dockerfile".to_owned()),
			"{packed:?}"
		);
	}

	#[test]
	fn no_dockerfile_is_generated_for_something_cargo_does_not_build() {
		let root = tempfile::tempdir().unwrap();
		std::fs::write(
			root.path().join("leptoskit.toml"),
			"[app]\nname = \"app\"\n",
		)
		.unwrap();
		let config = LeptoskitConfig::load_from(root.path()).unwrap();
		let layout = resolve_build_layout(root.path(), &config).unwrap();
		generated_container_files(&layout, &config).unwrap_err();
	}

	#[test]
	fn app_facts_extracts_database_live_and_services() {
		let toml = r#"
schema_version = 0

[app]
name = "demo"

[db]
dialect = "postgres"
live_capture = "replication"

[services.worker]
package = "demo_worker"
public = true
database = true
trust = "isolated"

[services.external]
url = "https://api.example.com"
"#;
		let config = LeptoskitConfig::from_toml(toml, Path::new(".")).unwrap();
		let facts = app_facts(&config);
		assert_eq!(facts.database, Some(DatabaseDialect::Postgres));
		assert!(facts.live);
		let worker = facts.services.get("worker").expect("worker service");
		assert!(!worker.remote);
		assert!(worker.public);
		assert!(worker.isolated);

		assert!(worker.database);
		let external = facts.services.get("external").expect("external service");
		assert!(external.remote);
		assert!(!external.public);
	}

	#[test]
	fn app_facts_name_the_extensions_postgres_migrations_create() {
		let dir = tempfile::tempdir().unwrap();
		let root = dir.path();
		let migration = root.join("backend/migrations/20261224T080000_places");
		std::fs::create_dir_all(&migration).unwrap();
		std::fs::write(
			migration.join("migration.sql"),
			"CREATE EXTENSION IF NOT EXISTS postgis;\n",
		)
		.unwrap();
		let extensions = |dialect: &str| {
			let toml = format!(
				"schema_version = 0\n[app]\nname = \"demo\"\n[db]\ndialect = \
				 \"{dialect}\"\nmigrations = \"backend/migrations\"\n"
			);
			let config = LeptoskitConfig::from_toml(&toml, root).unwrap();
			let layout = resolve_build_layout(root, &config).unwrap();
			app_facts_with_layout(&config, Some(&layout))
				.unwrap()
				.extensions
		};
		assert_eq!(
			extensions("postgres"),
			BTreeSet::from([DatabaseExtension::Postgis])
		);
		assert_eq!(extensions("sqlite"), BTreeSet::new());
	}

	#[test]
	fn resolve_build_layout_handles_explicit_context_and_workspace_auto_detection() {
		let dir = tempfile::tempdir().unwrap();
		let root = dir.path();
		std::fs::write(
			root.join("Cargo.toml"),
			"[workspace]\nmembers = [\"services/cloud\"]\n",
		)
		.unwrap();
		std::fs::write(
			root.join("rust-toolchain.toml"),
			"[toolchain]\nchannel = \"1.96.0\"\n",
		)
		.unwrap();

		let cloud_dir = root.join("services/cloud");
		std::fs::create_dir_all(&cloud_dir).unwrap();
		std::fs::write(
			cloud_dir.join("Cargo.toml"),
			"[package]\nname = \"canvist_cloud\"\nversion = \"0.1.0\"\n",
		)
		.unwrap();
		std::fs::write(cloud_dir.join("Dockerfile"), "FROM scratch\n").unwrap();

		// Implicit Cargo workspace detection + nested Dockerfile + root toolchain.
		let auto_cfg = LeptoskitConfig::from_toml(
			r#"
schema_version = 0
[app]
name = "canvist_cloud"
[serve]
port = 8080
[cloud]
project = "canvist-cloud"
"#,
			&cloud_dir,
		)
		.unwrap();
		let auto_layout = resolve_build_layout(&cloud_dir, &auto_cfg).unwrap();
		assert_eq!(auto_layout.context_root, root.canonicalize().unwrap());
		assert_eq!(auto_layout.app_dir.as_deref(), Some("services/cloud"));
		assert_eq!(
			auto_layout.dockerfile.as_deref(),
			Some("services/cloud/Dockerfile")
		);
		assert_eq!(auto_layout.toolchain.as_deref(), Some("1.96.0"));

		let facts = app_facts_with_layout(&auto_cfg, Some(&auto_layout)).unwrap();
		assert_eq!(facts.port, Some(8080));
		assert_eq!(facts.app_dir.as_deref(), Some("services/cloud"));
		assert_eq!(
			facts.dockerfile.as_deref(),
			Some("services/cloud/Dockerfile")
		);
		assert_eq!(facts.toolchain.as_deref(), Some("1.96.0"));

		// Explicit `[cloud]` context + dockerfile for a non-Cargo app (e.g. website).
		let web_dir = root.join("website");
		std::fs::create_dir_all(&web_dir).unwrap();
		std::fs::write(web_dir.join("Dockerfile"), "FROM caddy:alpine\n").unwrap();
		let web_cfg = LeptoskitConfig::from_toml(
			r#"
schema_version = 0
[app]
name = "canvist-website"
[serve]
port = 8080
[cloud]
project = "canvist-website"
context = ".."
dockerfile = "website/Dockerfile"
"#,
			&web_dir,
		)
		.unwrap();
		let web_layout = resolve_build_layout(&web_dir, &web_cfg).unwrap();
		assert_eq!(web_layout.context_root, root.canonicalize().unwrap());
		assert_eq!(web_layout.app_dir.as_deref(), Some("website"));
		assert_eq!(web_layout.dockerfile.as_deref(), Some("website/Dockerfile"));
	}
}
