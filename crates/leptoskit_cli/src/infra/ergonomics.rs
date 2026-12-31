//! One-off self-hosted infrastructure ergonomics: `lk infra init` and `lk infra up`.
//!
//! Keeps `lk infra`'s strict saved-plan and zero-credential-in-config guarantees
//! intact while removing manual TOML boilerplate for Hetzner and `DigitalOcean`
//! deployments with optional built-in plugins (`cms`, `apm`, `cache`, `relay`).

use std::fmt::Write as _;
use std::path::Path;
use std::path::PathBuf;

use anyhow::Context as _;
use anyhow::Result;
use anyhow::bail;
use anyhow::ensure;
use clap::ValueEnum;
use leptoskit_config::LeptoskitConfig;
use serde::Serialize;

/// Compute provider selection for `lk infra init`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum InfraInitProvider {
	/// Hetzner Cloud (`HCLOUD_TOKEN`).
	Hetzner,
	/// `DigitalOcean` (`DIGITALOCEAN_TOKEN`).
	Digitalocean,
}

/// Summary returned by [`init_infra_config`].
#[derive(Debug, Clone, Serialize)]
pub struct InfraInitReport {
	pub config_path: String,
	pub provider: String,
	pub domain: String,
	pub location: String,
	pub server_type: String,
	pub plugins: Vec<String>,
}

/// Summary returned by [`plan_or_run_infra_up`].
#[derive(Debug, Clone, Serialize)]
pub struct InfraUpReport {
	pub project_name: String,
	pub domain: String,
	pub provider: String,
	pub cms_enabled: bool,
	pub dry_run: bool,
	pub steps: Vec<String>,
}

/// Generates a validated `[infra]` (and optional `[cms]`) block inside
/// `leptoskit.toml` without writing any credentials into config.
#[allow(clippy::too_many_arguments)]
pub fn init_infra_config(
	dir: &Path,
	provider: InfraInitProvider,
	domain: &str,
	location: Option<&str>,
	server_type: Option<&str>,
	ssh_cidr: &str,
	plugins: &[String],
	out: Option<&Path>,
	force: bool,
) -> Result<InfraInitReport> {
	ensure!(
		!domain.contains("://") && domain.contains('.'),
		"--domain must be a bare hostname such as `app.example.com`"
	);

	let (provider_name, default_loc, default_size) = match provider {
		InfraInitProvider::Hetzner => ("hetzner", "hel1", "cx23"),
		InfraInitProvider::Digitalocean => ("digitalocean", "ams3", "s-2vcpu-4gb"),
	};
	let loc = location.unwrap_or(default_loc);
	let size = server_type.unwrap_or(default_size);

	let mut normalized_plugins = Vec::new();
	for raw in plugins {
		let item = raw.trim().to_ascii_lowercase();
		if item.is_empty() {
			continue;
		}
		ensure!(
			matches!(item.as_str(), "cms" | "apm" | "cache" | "relay"),
			"unknown infra plugin `{item}`; supported values: cms, apm, cache, relay"
		);
		if !normalized_plugins.contains(&item) {
			normalized_plugins.push(item);
		}
	}

	let has_cms = normalized_plugins.iter().any(|p| p == "cms");
	let has_apm = normalized_plugins.iter().any(|p| p == "apm");
	let has_cache = normalized_plugins.iter().any(|p| p == "cache");
	let has_relay = normalized_plugins.iter().any(|p| p == "relay");

	let config_path: PathBuf = match out {
		Some(explicit) if explicit.is_absolute() => explicit.to_path_buf(),
		Some(explicit) => dir.join(explicit),
		None => dir.join(leptoskit_config::CONFIG_FILE),
	};

	let existing = if config_path.is_file() {
		std::fs::read_to_string(&config_path)?
	} else {
		let app_name = dir
			.file_name()
			.and_then(|s| s.to_str())
			.map_or_else(|| "my_app".to_owned(), |s| s.replace('-', "_"));
		format!("[app]\nname = \"{app_name}\"\n")
	};

	if existing.contains("[infra]") && !force {
		bail!(
			"{} already contains `[infra]` (pass `--force` to replace it)",
			config_path.display()
		);
	}

	let base_text = if existing.contains("[infra]") && force {
		existing
			.split("\n[infra]")
			.next()
			.unwrap_or(&existing)
			.trim_end()
			.to_owned()
			+ "\n"
	} else {
		existing
	};

	let prefix = domain
		.split('.')
		.next()
		.unwrap_or("app")
		.to_ascii_lowercase()
		.replace('_', "-");

	let mut section = format!(
		r#"
[infra]
compute = "{provider_name}"
name = "{prefix}-prod"
domain = "{domain}"
updates_domain = "updates.{domain}"
location = "{loc}"
server_type = "{size}"
ssh_key_ids = [1001]
ssh_cidrs = ["{ssh_cidr}"]
account_id = "00000000000000000000000000000000"
zone_id = "00000000000000000000000000000000"
backup_bucket = "{prefix}-backups"
updates_bucket = "{prefix}-updates"
image = "ghcr.io/your-org/{prefix}"
registry = "ghcr.io"
registry_username = "your-org"
"#
	);

	if has_cache || has_relay {
		let _ = write!(
			section,
			"\n[infra.services]\ncache = {has_cache}\nrelay = {has_relay}\n"
		);
	}
	if has_apm {
		section.push_str("\n[infra.plugins.apm]\nversion = 1\nenvironment = \"production\"\n");
	}
	if has_cms && !base_text.contains("[cms]") {
		section.push_str(
			r#"
[cms]
enabled = true
mode = "auto"
locales = ["en"]
default_locale = "en"
strict_keys = true

[cms.workflow]
require_review_for = ["privacy-policy", "terms-of-use"]
allow_agent_publish = false
"#,
		);
	}

	let merged = format!("{}{}", base_text.trim_end(), section);
	// Validate generated leptoskit.toml before writing!
	LeptoskitConfig::from_toml(&merged, config_path.parent().unwrap_or(dir))
		.context("generated `[infra]` configuration failed leptoskit.toml validation")?;

	if let Some(parent) = config_path.parent()
		&& !parent.as_os_str().is_empty()
	{
		std::fs::create_dir_all(parent)?;
	}
	std::fs::write(&config_path, format!("{merged}\n"))?;

	Ok(InfraInitReport {
		config_path: config_path.display().to_string(),
		provider: provider_name.to_owned(),
		domain: domain.to_owned(),
		location: loc.to_owned(),
		server_type: size.to_owned(),
		plugins: normalized_plugins,
	})
}

/// Validates `[infra]` and prints the safe end-to-end rollout sequence
/// (`generate -> plan -> review -> apply -> prepare -> deploy`).
///
/// Refuses unattended apply without `--dry-run` or `--yes` so `OpenTofu` plans
/// are never applied silently.
pub fn plan_or_run_infra_up(
	config: &LeptoskitConfig,
	dry_run: bool,
	yes: bool,
	version: Option<&str>,
) -> Result<InfraUpReport> {
	let infra = config
		.infra
		.as_ref()
		.and_then(leptoskit_config::infra::InfraConfig::as_managed)
		.context("`[infra]` is not configured in leptoskit.toml (run `lk infra init` first)")?;

	let provider = format!("{:?}", infra.compute).to_ascii_lowercase();
	let cms_enabled = config.cms.as_ref().is_some_and(|c| c.enabled);
	let tag = version.unwrap_or("v0.1.0");

	let mut steps = vec![
		"lk infra generate  # write inspectable main.tf.json and Kamal config".to_owned(),
		"lk infra plan      # initialize OpenTofu and save a verified plan (plan.sha256)"
			.to_owned(),
		"lk infra apply     # apply the exact saved plan".to_owned(),
		"lk infra prepare   # prepare private Postgres, tunnel, and backup worker".to_owned(),
	];
	if cms_enabled {
		steps.push(
			"lk cms audit --deny-warnings  # verify typed CMS slots before first deploy".to_owned(),
		);
	}
	steps.push(format!(
		"lk deploy --setup --version {tag}  # release application container and run migrations"
	));

	if !dry_run && !yes {
		bail!(
			"`lk infra up` preserves OpenTofu saved-plan review: run with `--dry-run` to inspect \
			 the rollout plan, or run `lk infra generate && lk infra plan` and review the saved \
			 plan before `lk infra apply` (or pass `--yes` after reviewing)"
		);
	}

	Ok(InfraUpReport {
		project_name: infra.name.clone(),
		domain: infra.domain.clone(),
		provider,
		cms_enabled,
		dry_run,
		steps,
	})
}
