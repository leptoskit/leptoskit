//! First-class `LeptosKit` Cloud shipping workflow: `launch`, `deploy`,
//! `status`, `logs`, `estimate`, and `open`.

use std::collections::BTreeMap;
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
	app_facts_with_layout(config, None)
}

/// Derives control-plane [`AppFacts`] from a loaded `leptoskit.toml` and an
/// optional resolved monorepo [`BuildLayout`].
#[must_use]
pub(crate) fn app_facts_with_layout(
	config: &LeptoskitConfig,
	layout: Option<&BuildLayout>,
) -> AppFacts {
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
	AppFacts {
		database,
		live,
		services,
		port: Some(config.serve.port),
		app_dir: layout.and_then(|resolved| resolved.app_dir.clone()),
		dockerfile: layout.and_then(|resolved| resolved.dockerfile.clone()),
		toolchain: layout.and_then(|resolved| resolved.toolchain.clone()),
	}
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
		.context("Run this command inside a LeptosKit project containing leptoskit.toml.")?;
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
				app: app_facts_with_layout(&full_config, layout.as_ref()),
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
	let personal = context
		.client
		.organizations(account::Organizations {})?
		.iter()
		.any(|org| org.slug == organization && org.personal);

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
			.context("leptoskit.toml is required to record [cloud].project")?;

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
		app: app_facts_with_layout(&full_config, Some(&layout)),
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

		for line in &preview.lines {
			anstream::eprintln!("  - {:?}", line.kind);
		}

		match &preview.cost {
			deployments::PreviewCost::Estimate(estimate) => {
				anstream::eprintln!(
					"  Estimated monthly total ({}): {} {}",
					estimate.plan,
					estimate.total,
					estimate.currency
				);
			}
			deployments::PreviewCost::Unpriced { reason } => {
				anstream::eprintln!("  Pricing: {}", printable(reason));
			}
		}

		anstream::eprint!("Continue with launch? [y/N] ");
		std::io::stderr().flush()?;
		let mut answer = String::new();
		std::io::stdin().read_line(&mut answer)?;

		let trimmed = answer.trim().to_ascii_lowercase();

		if trimmed != "y" && trimmed != "yes" {
			bail!("Launch cancelled.");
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
		app: app_facts_with_layout(&full_config, Some(&layout)),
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

	if detach {
		return value(summary);
	}

	if !args.json {
		anstream::eprintln!(
			"Deployment #{} queued. Following build and rollout (Ctrl-C stops watching, not the \
			 deployment)…",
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
				for line in &page.lines {
					anstream::eprintln!("{}", printable(&line.text));
				}
			}

			match page.next {
				Some(next) if !page.lines.is_empty() => after = Some(next),
				_ => break,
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
				bail!("Deployment #{number} failed during {stage:?} ({blocker:?}).");
			}
			DeploymentState::Cancelled => {
				bail!("Deployment #{number} was cancelled.");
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

/// Shows observed process status and hostname for an environment.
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

/// Reads (and optionally follows) runtime logs for an environment.
pub(super) fn logs(
	args: &CloudArgs,
	context: &Context,
	follow: bool,
	process: Option<String>,
	since_minutes: Option<u32>,
	contains: Option<String>,
	limit: Option<u32>,
) -> Result<Value> {
	let organization = context.organization(args)?;
	let project = context.project(args)?;
	let env_name = environment(args);

	if !follow {
		return value(context.client.runtime_logs(deployments::RuntimeLogs {
			organization,
			project,
			environment: env_name,
			process,
			since_minutes,
			contains,
			after: None,
			limit,
		})?);
	}

	let mut after = None;

	loop {
		let page = context.client.runtime_logs(deployments::RuntimeLogs {
			organization: organization.clone(),
			project: project.clone(),
			environment: env_name.clone(),
			process: process.clone(),
			since_minutes,
			contains: contains.clone(),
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

		if let Some(next) = page.next
			&& !page.lines.is_empty()
		{
			after = Some(next);
		}
		std::thread::sleep(POLL);
	}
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
			environment: env_name,
		})?;
	let host = status
		.hostname
		.context("This environment does not have a live hostname yet. Run `lk cloud deploy`.")?;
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

		let facts = app_facts_with_layout(&auto_cfg, Some(&auto_layout));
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
