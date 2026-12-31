//! Self-hosted LeptosKit Cloud ergonomics (`lk cloud self-host init|up`) and
//! CMS template ejection/scaffolding (`lk cloud eject`, `lk new --template`).

use std::path::Path;
use std::path::PathBuf;
use std::process::Command;

use anyhow::Context as _;
use anyhow::Result;
use anyhow::bail;
use anyhow::ensure;
use clap::Subcommand;
use clap::ValueEnum;
use leptoskit_cloud::cms::OFFICIAL_TEMPLATES;
use leptoskit_cloud::cms::OfficialTemplateImage;
use leptoskit_config::LeptoskitConfig;
use serde::Serialize;
use serde_json::Value;
use serde_json::json;

use crate::cms::CmsActor;
use crate::cms::CmsSlotValue;
use crate::cms::SetSlotRequest;
use crate::cms::set_slot;

/// Topology presets for `lk cloud self-host init`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum SelfHostPreset {
	/// Single Hetzner Cloud box running control plane, shared Postgres,
	/// build worker, notifications hub, and CMS hub.
	SingleBox,
	/// Multi-node Hetzner Cloud topology with dedicated platform, build, and
	/// tenant pools.
	Growth,
	/// Bring-your-own Ubuntu 24.04 x86-64 host reachable over SSH (`provider = "existing"`).
	ExistingSsh,
}

/// `lk cloud self-host` subcommands.
#[derive(Debug, Subcommand)]
pub enum SelfHostCommand {
	/// Generates an inspectable `cloud-platform.toml` for running your own
	/// LeptosKit Cloud instance (with control plane, workers, notifications,
	/// and CMS Hub guidance) plus the matching `[cloud]` app snippet.
	Init {
		/// Topology preset.
		#[arg(long, value_enum, default_value_t = SelfHostPreset::SingleBox)]
		preset: SelfHostPreset,
		/// Platform resource prefix.
		#[arg(long, default_value = "my-cloud")]
		name: String,
		/// Public console/API domain (without scheme, for example `cloud.example.com`).
		#[arg(long, default_value = "cloud.example.com")]
		domain: String,
		/// Wildcard base domain for deployed apps (for example `apps.example.com`).
		#[arg(long, default_value = "apps.example.com")]
		apps_domain: String,
		/// Primary region slug.
		#[arg(long, default_value = "eu")]
		region: String,
		/// Administrator CIDR allowed to reach the cluster API & SSH.
		#[arg(long, default_value = "192.0.2.0/24")]
		admin_cidr: String,
		/// Bootstrap operator email address.
		#[arg(long, default_value = "operator@example.com")]
		operator_email: String,
		/// Public IPv4 address used by `--preset existing-ssh`.
		#[arg(long, default_value = "203.0.113.10")]
		host_ip: String,
		/// Output path for the generated platform config.
		#[arg(long, default_value = "cloud-platform.toml")]
		out: PathBuf,
		/// Overwrite an existing `cloud-platform.toml`.
		#[arg(long)]
		force: bool,
	},
	/// Validates `cloud-platform.toml` and plans or runs `leptoskit-cloud-platform up`
	/// in strict phase order (`OpenTofu` -> bootstrap -> add-ons -> control plane & workers).
	Up {
		/// Path to `cloud-platform.toml`.
		#[arg(long, default_value = "cloud-platform.toml")]
		config: PathBuf,
		/// Output directory for generated manifests and `OpenTofu` files.
		#[arg(long, default_value = ".leptoskit/cloud-platform")]
		out: PathBuf,
		/// Print the validated phase plan without executing external tools.
		#[arg(long)]
		dry_run: bool,
		/// Skip `OpenTofu` provisioning (for existing bare-metal/SSH hosts).
		#[arg(long)]
		skip_tofu: bool,
		/// Skip SSH node bootstrap.
		#[arg(long)]
		skip_bootstrap: bool,
		/// Skip kubectl manifest application.
		#[arg(long)]
		skip_apply: bool,
	},
}

/// Summary returned by [`init_self_host_config`].
#[derive(Debug, Clone, Serialize)]
pub struct SelfHostInitReport {
	pub config_path: String,
	pub preset: String,
	pub control_origin: String,
	pub apps_domain: String,
	pub app_cloud_snippet: String,
}

/// Summary returned by [`plan_or_run_self_host_up`].
#[derive(Debug, Clone, Serialize)]
pub struct SelfHostUpReport {
	pub config_path: String,
	pub output_dir: String,
	pub control_origin: String,
	pub apps_domain: String,
	pub dry_run: bool,
	pub executed: bool,
	pub steps: Vec<String>,
}

/// Summary returned by [`scaffold_cms_template_project`].
#[derive(Debug, Clone, Serialize)]
pub struct TemplateScaffoldReport {
	pub template: String,
	pub package_name: String,
	pub target_dir: String,
	pub domain: String,
	pub space: String,
	pub pinned_image: String,
	pub files: Vec<String>,
}

/// Runs `lk cloud self-host <subcommand>` offline (without requiring hosted cloud auth).
pub fn run_self_host(command: &SelfHostCommand, as_json: bool) -> Result<()> {
	match command {
		SelfHostCommand::Init {
			preset,
			name,
			domain,
			apps_domain,
			region,
			admin_cidr,
			operator_email,
			host_ip,
			out,
			force,
		} => {
			let report = init_self_host_config(
				*preset,
				name,
				domain,
				apps_domain,
				region,
				admin_cidr,
				operator_email,
				host_ip,
				out,
				*force,
			)?;
			if as_json {
				println!("{}", serde_json::to_string_pretty(&report)?);
			} else {
				println!(
					"Wrote self-hosted LeptosKit Cloud config ({}) to {}",
					report.preset, report.config_path
				);
				println!(
					"\nNext:\n  1. Review placeholders (S3 buckets, Cloudflare IDs, pinned image \
					 digests) in {}\n  2. Preview the rollout: `lk cloud self-host up --config {} \
					 --dry-run`\n  3. Point your apps at your cloud by adding to \
					 leptoskit.toml:\n\n{}",
					report.config_path, report.config_path, report.app_cloud_snippet
				);
			}
			Ok(())
		}
		SelfHostCommand::Up {
			config,
			out,
			dry_run,
			skip_tofu,
			skip_bootstrap,
			skip_apply,
		} => {
			let report = plan_or_run_self_host_up(
				config,
				out,
				*dry_run,
				*skip_tofu,
				*skip_bootstrap,
				*skip_apply,
			)?;
			if as_json {
				println!("{}", serde_json::to_string_pretty(&report)?);
			} else {
				println!(
					"Self-hosted LeptosKit Cloud ({}) -> {}",
					report.control_origin, report.apps_domain
				);
				for (i, step) in report.steps.iter().enumerate() {
					println!("  {}. {step}", i + 1);
				}
				if report.dry_run {
					println!("\nDry run complete; no external provider commands were executed.");
				}
			}
			Ok(())
		}
	}
}

/// Generates a `cloud-platform.toml` compatible with `leptoskit_cloud_platform`.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub fn init_self_host_config(
	preset: SelfHostPreset,
	name: &str,
	domain: &str,
	apps_domain: &str,
	region: &str,
	admin_cidr: &str,
	operator_email: &str,
	host_ip: &str,
	out: &Path,
	force: bool,
) -> Result<SelfHostInitReport> {
	ensure!(!name.trim().is_empty(), "--name must not be empty");
	ensure!(
		!domain.contains("://") && domain.contains('.'),
		"--domain must be a bare hostname such as `cloud.example.com`"
	);
	ensure!(
		!apps_domain.contains("://") && apps_domain.contains('.'),
		"--apps-domain must be a bare hostname such as `apps.example.com`"
	);
	if out.exists() && !force {
		bail!(
			"{} already exists (pass `--force` to overwrite)",
			out.display()
		);
	}

	let version = env!("CARGO_PKG_VERSION");
	let control_origin = format!("https://{domain}");
	let (preset_label, cluster_block, isolation_platform, allow_shared_build) = match preset {
		SelfHostPreset::SingleBox => (
			"single-box",
			format!(
				r#"[regions.{region}.clusters.launch]
distribution = "k3s"
pod_cidr = "10.42.0.0/16"
service_cidr = "10.43.0.0/16"
private_cidr = "10.20.0.0/16"
network_zone = "eu-central"

[regions.{region}.clusters.launch.nodes.box]
provider = "hetzner-cloud"
role = "server"
pool = "tenant"
server_type = "cx33"
location = "fsn1"
count = 1
ssh_key_ids = [1001]
"#
			),
			"systrap",
			true,
		),
		SelfHostPreset::Growth => (
			"growth",
			format!(
				r#"[regions.{region}.clusters.launch]
distribution = "k3s"
pod_cidr = "10.42.0.0/16"
service_cidr = "10.43.0.0/16"
private_cidr = "10.20.0.0/16"
network_zone = "eu-central"

[regions.{region}.clusters.launch.nodes.platform]
provider = "hetzner-cloud"
role = "server"
pool = "platform"
server_type = "cx33"
location = "fsn1"
count = 3
ssh_key_ids = [1001]

[regions.{region}.clusters.launch.nodes.tenant]
provider = "hetzner-cloud"
role = "agent"
pool = "tenant"
server_type = "cx43"
location = "fsn1"
count = 2
ssh_key_ids = [1001]

[regions.{region}.clusters.launch.nodes.build]
provider = "hetzner-cloud"
role = "agent"
pool = "build"
server_type = "cx43"
location = "fsn1"
count = 1
ssh_key_ids = [1001]
"#
			),
			"systrap",
			false,
		),
		SelfHostPreset::ExistingSsh => (
			"existing-ssh",
			format!(
				r#"[regions.{region}.clusters.launch]
distribution = "k3s"
pod_cidr = "10.42.0.0/16"
service_cidr = "10.43.0.0/16"

[regions.{region}.clusters.launch.nodes.box]
provider = "existing"
role = "server"
pool = "tenant"
public_address = "{host_ip}"
"#
			),
			"kvm",
			true,
		),
	};

	let toml_text = format!(
		r#"# Self-hosted LeptosKit Cloud configuration ({preset_label} preset).
# Generated by `lk cloud self-host init` (LeptosKit v{version}).
# Replace placeholder S3 buckets, Cloudflare IDs, SSH key IDs, and pinned image
# digests before running `lk cloud self-host up`.

name = "{name}"
control_origin = "{control_origin}"
apps_domain = "{apps_domain}"
default_region = "{region}"
admin_cidrs = ["{admin_cidr}"]

{cluster_block}
[isolation]
platform = "{isolation_platform}"
release = "20261116.0"
sha512 = "a34261504066142b6c1cc4d1813bb2d092761675416e350edc98c4cc66469b63b6f41acdeed09681b6c717c00e80e437f5f2f9c8d37705b8a9260632867c2b7d"
denied_egress_cidrs = ["10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16", "169.254.0.0/16"]

[postgres]
instances = 1
storage_size = "100Gi"
storage_class = "local-path"
wal_bucket = "{name}-backups"
retention_days = 30

[object_storage]
endpoint = "https://s3.example.com"
region = "auto"
sources = "{name}-sources"
build_logs = "{name}-logs"
web_assets = "{name}-assets"
bundles = "{name}-bundles"
backups = "{name}-backups"
registry = "{name}-registry"

[object_storage.credentials]
kind = "kubernetes-secret"
name = "object-storage"
access_key = "ACCESS_KEY_ID"
secret_key = "SECRET_ACCESS_KEY"

[edge]
account_id = "00000000000000000000000000000000"
zone_id = "00000000000000000000000000000000"
mode = "tunnel"
cluster = "launch"
custom_domains = "cloudflare-saas"

[registry]
kind = "cloud"

[addons]
cloudnative_pg = "0.29.2"
keda = "2.21.1"
keda_http = "0.16.0"
cert_manager = "v1.21.3"
traefik = "42.4.1"
zot = "0.1.134"
acme_email = "{operator_email}"
cloudflare_api_secret = "cloudflare-dns"

[control_plane]
image = "ghcr.io/leptoskit/leptoskit/leptoskit-cloud-control:v{version}"
replicas = 1
db_instances = 1
db_storage_size = "20Gi"
bootstrap_operator_email = "{operator_email}"

[workers]
cluster_image = "ghcr.io/leptoskit/leptoskit/leptoskit-cloud-worker:v{version}"
build_image = "ghcr.io/leptoskit/leptoskit/leptoskit-cloud-builder:v{version}"
build_cache_size = "40Gi"
allow_build_on_shared_node = {allow_shared_build}
notifications_image = "ghcr.io/leptoskit/leptoskit/leptoskit-cloud-notifications:v{version}"
"#
	);

	if let Some(parent) = out.parent()
		&& !parent.as_os_str().is_empty()
	{
		std::fs::create_dir_all(parent)?;
	}
	std::fs::write(out, toml_text)?;

	let app_cloud_snippet = format!(
		"[cloud]\nurl = \"{control_origin}\"\nproject = \"my-app\"\n\n[cms]\nmode = \"auto\"\n"
	);
	Ok(SelfHostInitReport {
		config_path: out.display().to_string(),
		preset: preset_label.to_owned(),
		control_origin,
		apps_domain: apps_domain.to_owned(),
		app_cloud_snippet,
	})
}

/// Validates `cloud-platform.toml` and previews or invokes `leptoskit-cloud-platform up`.
#[allow(clippy::fn_params_excessive_bools)]
pub fn plan_or_run_self_host_up(
	config: &Path,
	out: &Path,
	dry_run: bool,
	skip_tofu: bool,
	skip_bootstrap: bool,
	skip_apply: bool,
) -> Result<SelfHostUpReport> {
	ensure!(
		config.is_file(),
		"platform config not found at {} (run `lk cloud self-host init` first)",
		config.display()
	);
	let raw = std::fs::read_to_string(config)?;
	let parsed: toml::Value =
		toml::from_str(&raw).with_context(|| format!("invalid TOML in {}", config.display()))?;

	for required in [
		"name",
		"control_origin",
		"apps_domain",
		"default_region",
		"admin_cidrs",
		"regions",
		"control_plane",
		"workers",
	] {
		ensure!(
			parsed.get(required).is_some(),
			"{} is missing required section or field `{required}`",
			config.display()
		);
	}

	let control_origin = parsed["control_origin"]
		.as_str()
		.unwrap_or("https://cloud.example.com")
		.to_owned();
	let apps_domain = parsed["apps_domain"]
		.as_str()
		.unwrap_or("apps.example.com")
		.to_owned();

	let mut steps = vec![format!(
		"Generate OpenTofu & Kubernetes manifests into {}",
		out.display()
	)];
	if !skip_tofu {
		steps.push(
			"Run OpenTofu init/plan/apply to provision cluster nodes and edge tunnel".to_owned(),
		);
	}
	if !skip_bootstrap {
		steps.push("Bootstrap k3s + gVisor sandbox isolation on target nodes over SSH".to_owned());
	}
	if !skip_apply {
		steps.push(
			"Apply CNPG Postgres, Traefik, KEDA, cert-manager, control plane, workers, \
			 notifications hub, and CMS hub manifests"
				.to_owned(),
		);
	}
	steps.push(format!(
		"Verify cluster health and print login endpoint ({control_origin})"
	));

	let mut executed = false;
	if !dry_run {
		let mut cmd = Command::new("leptoskit-cloud-platform");
		cmd.arg("up")
			.arg("--config")
			.arg(config)
			.arg("--out")
			.arg(out);
		if skip_tofu {
			cmd.arg("--skip-tofu");
		}
		if skip_bootstrap {
			cmd.arg("--skip-bootstrap");
		}
		if skip_apply {
			cmd.arg("--skip-apply");
		}
		let status = cmd.status().with_context(|| {
			"could not execute `leptoskit-cloud-platform`; install `leptoskit_cloud_platform` \
			 on PATH or re-run with `--dry-run`"
		})?;
		ensure!(
			status.success(),
			"`leptoskit-cloud-platform up` exited with status {status}"
		);
		executed = true;
	}

	Ok(SelfHostUpReport {
		config_path: config.display().to_string(),
		output_dir: out.display().to_string(),
		control_origin,
		apps_domain,
		dry_run,
		executed,
		steps,
	})
}

/// Validates `--template` and returns its pinned image metadata JSON for
/// `lk cloud launch --template <name>`.
pub fn resolve_template_launch_plan(
	template: &str,
	name: Option<&str>,
	domain: Option<&str>,
) -> Result<Value> {
	let image =
		OfficialTemplateImage::resolve_slug(template).map_err(|err| anyhow::anyhow!("{err}"))?;
	let source = OfficialTemplateImage::source_for_template(template)
		.map_err(|err| anyhow::anyhow!("{err}"))?;
	let project_slug = name.map_or_else(|| format!("my-{}", image.template), str::to_owned);
	let site_domain = domain.map_or_else(|| format!("{project_slug}.leptoskit.app"), str::to_owned);
	Ok(json!({
		"mode": "template_launch",
		"template": image.template,
		"source": source,
		"image": image.image,
		"version": image.version,
		"project": project_slug,
		"domain": site_domain,
		"cms_hub": "auto",
		"eject_command": format!("lk cloud eject {} --name {} --domain {}", image.template, project_slug.replace('-', "_"), site_domain),
	}))
}

/// Materializes an editable local Rust + `leptoskit.toml` + `.leptoskit/cms-store.json`
/// project for any official CMS template (`blog`, `docs`, `changelog`, `landing`, `portfolio`).
///
/// Used by both `lk cloud eject <template>` and `lk new <dir> --template <template>`.
pub fn scaffold_cms_template_project(
	template: &str,
	target_dir: &Path,
	name_override: Option<&str>,
	domain_override: Option<&str>,
	space_override: Option<&str>,
	force: bool,
) -> Result<TemplateScaffoldReport> {
	let image =
		OfficialTemplateImage::resolve_slug(template).map_err(|err| anyhow::anyhow!("{err}"))?;
	let pkg_name = name_override
		.map(str::to_owned)
		.or_else(|| {
			target_dir
				.file_name()
				.and_then(|s| s.to_str())
				.map(|s| s.replace('-', "_"))
		})
		.unwrap_or_else(|| format!("{}_site", image.template));
	ensure!(
		!pkg_name.is_empty()
			&& pkg_name
				.bytes()
				.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'),
		"package name `{pkg_name}` must use lowercase ASCII letters, digits, and underscores"
	);

	let manifest_path = target_dir.join(leptoskit_config::CONFIG_FILE);
	if manifest_path.exists() && !force {
		bail!(
			"{} already exists (pass `--force` to overwrite)",
			manifest_path.display()
		);
	}

	let domain =
		domain_override.map_or_else(|| format!("{}.example.com", image.template), str::to_owned);
	let space = space_override.map_or_else(
		|| format!("{}-cms", pkg_name.replace('_', "-")),
		str::to_owned,
	);
	let slug = image.template.as_str();
	let collections = match slug {
		"blog" => r#"["posts", "authors"]"#,
		"docs" => r#"["docs"]"#,
		"changelog" => r#"["releases"]"#,
		"portfolio" => r#"["projects"]"#,
		_ => r#"["pages"]"#,
	};
	let version = env!("CARGO_PKG_VERSION");

	let leptoskit_toml = format!(
		r##"[app]
name = "{pkg_name}"
display_name = "{pkg_name}"
platforms = ["web"]
render = "ssr"

[theme.colors]
brand = "#2563eb"
surface = "#ffffff"
ink = "#0f172a"

[cms]
enabled = true
mode = "auto"
space = "{space}"
locales = ["en"]
default_locale = "en"
strict_keys = true

[cms.workflow]
require_review_for = ["privacy-policy", "terms-of-use"]
allow_agent_publish = false

[cms.media]
bucket = "{space}-media"
max_upload_mb = 25
formats = ["avif", "webp"]
strip_exif = true

[cms.cache]
default_freshness = "stale-while-revalidate"
s_maxage_seconds = 3600
stale_while_revalidate_seconds = 86400
edge_purge = true
client_persist = true
loading_delay_ms = 200

[cms.sites.{slug}]
domain = "{domain}"
template = "{slug}"
collections = {collections}
theme = "inherit"
og_cards = true
rss = true
sitemap = true
llms_txt = true
"##
	);

	// Validate generated config strictly before writing to disk.
	LeptoskitConfig::from_toml(&leptoskit_toml, target_dir)
		.context("generated template leptoskit.toml failed validation")?;

	let cargo_toml = format!(
		r#"[package]
name = "{pkg_name}"
version = "0.1.0"
edition = "2024"

[dependencies]
leptoskit = "{version}"
"#
	);

	let main_rs = format!(
		r#"//! Editable `{slug}` CMS template scaffolded by LeptosKit.

use leptoskit::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, cms::Slots)]
pub enum SiteSlots {{
	#[cms(key = "{slug}.hero-title", fallback = "Welcome to {pkg_name}")]
	HeroTitle,
	#[cms(key = "{slug}.hero-subtitle", fallback = "Managed by LeptosKit CMS without code deploys.")]
	HeroSubtitle,
}}

#[component]
pub fn SiteHome() -> Element {{
	View()
		.class("mx-auto max-w-4xl gap-6 px-6 py-12")
		.child(cms::Slot(SiteSlots::HeroTitle))
		.child(cms::Slot(SiteSlots::HeroSubtitle))
}}
"#
	);

	std::fs::create_dir_all(target_dir.join("src"))?;
	std::fs::write(&manifest_path, leptoskit_toml)?;
	std::fs::write(target_dir.join("Cargo.toml"), cargo_toml)?;
	std::fs::write(target_dir.join("src").join("main.rs"), main_rs)?;

	let _ = set_slot(
		target_dir,
		None,
		&SetSlotRequest {
			key: format!("{slug}.hero-title"),
			locale: Some("en".to_owned()),
			value: CmsSlotValue::Text(format!("Welcome to {pkg_name}")),
			draft_only: false,
			actor: CmsActor::System,
			review_approved: false,
			note: Some(format!("Initialized from official `{slug}` template")),
		},
	)?;

	Ok(TemplateScaffoldReport {
		template: image.template,
		package_name: pkg_name,
		target_dir: target_dir.display().to_string(),
		domain,
		space,
		pinned_image: image.image,
		files: vec![
			"leptoskit.toml".to_owned(),
			"Cargo.toml".to_owned(),
			"src/main.rs".to_owned(),
			crate::cms::DEFAULT_STORE_REL_PATH.to_owned(),
		],
	})
}

/// Validates a `--template` CLI flag value for clap.
pub fn parse_official_template(raw: &str) -> Result<String, String> {
	OfficialTemplateImage::resolve_slug(raw)
		.map(|resolved| resolved.template)
		.map_err(|_| {
			format!(
				"unknown CMS template `{raw}`; expected one of: {}",
				OFFICIAL_TEMPLATES.join(", ")
			)
		})
}
