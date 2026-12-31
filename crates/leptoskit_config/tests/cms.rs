//! Configuration parsing, validation, and JSON schema tests for `[cms]`.

use leptoskit_config::CmsEnvironmentBinding;
use leptoskit_config::CmsFreshnessPolicy;
use leptoskit_config::CmsImageFormat;
use leptoskit_config::CmsMode;
use leptoskit_config::CmsSiteTheme;
use leptoskit_config::ConfigError;
use leptoskit_config::LeptoskitConfig;
use leptoskit_config::LintConfig;
use leptoskit_config::LintLevel;

fn parse(toml: &str) -> Result<LeptoskitConfig, ConfigError> {
	let config: LeptoskitConfig = toml::from_str(toml).expect("valid TOML syntax");
	config.validate()?;
	Ok(config)
}

#[test]
fn empty_cms_table_uses_safe_defaults() {
	let config = parse("[cms]\n").expect("empty [cms] table should be valid");
	let cms = config.cms.expect("[cms] present");
	assert!(cms.enabled);
	assert_eq!(cms.mode, CmsMode::Auto);
	assert!(cms.studio_enabled);
	assert_eq!(cms.studio_path, "/_leptoskit/cms");
	assert_eq!(cms.locales, vec!["en"]);
	assert_eq!(cms.default_locale, "en");
	assert!(cms.strict_keys);
	assert!(!cms.workflow.allow_agent_publish);
	assert_eq!(cms.media.bucket, "cms-media");
	assert_eq!(cms.media.max_upload_mb, 25);
	assert_eq!(
		cms.media.formats,
		vec![CmsImageFormat::Avif, CmsImageFormat::Webp]
	);
	assert!(cms.media.strip_exif);
	assert_eq!(cms.cache.s_maxage_seconds, 3600);
	assert_eq!(cms.cache.stale_while_revalidate_seconds, 86_400);
	assert!(cms.cache.edge_purge);
	assert_eq!(
		cms.environments.preview,
		CmsEnvironmentBinding::MirrorProduction
	);
	assert_eq!(
		cms.environments.staging,
		CmsEnvironmentBinding::ForkProduction
	);
	assert!(cms.sites.is_empty());
}

#[test]
fn full_cms_config_with_subdomain_and_mount_sites_validates() {
	let config = parse(
		r#"
[cloud]
project = "acme-site"

[cloud.environments.production]
domains = ["acme.com"]

[cms]
mode = "cloud"
studio_enabled = true
studio_path = "/_leptoskit/cms"
space = "acme-content"
locales = ["en", "fr", "en-gb"]
default_locale = "en"
strict_keys = true

[cms.workflow]
require_review_for = ["privacy-policy", "terms-of-use"]
allow_agent_publish = false

[cms.media]
bucket = "acme-media"
max_upload_mb = 50
formats = ["avif", "webp"]
strip_exif = true

[cms.cache]
s_maxage_seconds = 1800
stale_while_revalidate_seconds = 43200
edge_purge = true

[cms.environments]
preview = "mirror-production"
staging = "fork-production"

[cms.sites.blog]
subdomain = "blog"
template = "blog"
collections = ["posts", "authors"]
theme = "inherit"
og_cards = true
rss = true
sitemap = true
llms_txt = true

[cms.sites.changelog]
mount = "/changelog"
template = "changelog"
theme = "custom"
"#,
	)
	.expect("full CMS config should validate");

	let cms = config.cms.expect("[cms] present");
	assert_eq!(cms.mode, CmsMode::Cloud);
	assert_eq!(cms.sites.len(), 2);
	assert_eq!(cms.sites["blog"].subdomain.as_deref(), Some("blog"));
	assert_eq!(cms.sites["blog"].theme, CmsSiteTheme::Inherit);
	assert_eq!(cms.sites["changelog"].mount.as_deref(), Some("/changelog"));
	assert_eq!(cms.sites["changelog"].theme, CmsSiteTheme::Custom);
}

#[test]
fn cloud_mode_requires_cloud_table() {
	let err = parse(
		r#"
[cms]
mode = "cloud"
"#,
	)
	.unwrap_err();
	assert!(matches!(err, ConfigError::InvalidCms(_)), "{err}");
	assert!(err.to_string().contains("[cloud]"), "{err}");
}

#[test]
fn default_locale_must_exist_in_locales() {
	let err = parse(
		r#"
[cms]
locales = ["fr", "de"]
default_locale = "en"
"#,
	)
	.unwrap_err();
	assert!(err.to_string().contains("default_locale"), "{err}");
}

#[test]
fn invalid_studio_path_is_rejected() {
	for bad in [
		"/_leptoskit/services/cms",
		"/api/cms",
		"/pkg",
		"cms",
		"/cms/",
	] {
		let err = parse(&format!("[cms]\nstudio_path = \"{bad}\"\n")).unwrap_err();
		assert!(
			matches!(err, ConfigError::InvalidCms(_)),
			"expected invalid studio_path for {bad}, got {err}"
		);
	}
}

#[test]
fn site_must_choose_exactly_one_placement() {
	let neither = parse(
		r#"
[cms.sites.blog]
template = "blog"
"#,
	)
	.unwrap_err();
	assert!(neither.to_string().contains("exactly one"), "{neither}");

	let both = parse(
		r#"
[cms.sites.blog]
subdomain = "blog"
mount = "/blog"
template = "blog"
"#,
	)
	.unwrap_err();
	assert!(both.to_string().contains("exactly one"), "{both}");
}

#[test]
fn site_rejects_overlapping_mounts_and_duplicate_subdomains() {
	let dup_sub = parse(
		r#"
[cms.sites.blog]
subdomain = "blog"
template = "blog"

[cms.sites.news]
subdomain = "blog"
template = "blog"
"#,
	)
	.unwrap_err();
	assert!(dup_sub.to_string().contains("already claimed"), "{dup_sub}");

	let overlap = parse(
		r#"
[cms.sites.blog]
mount = "/blog"
template = "blog"

[cms.sites.guides]
mount = "/blog/guides"
template = "docs"
"#,
	)
	.unwrap_err();
	assert!(overlap.to_string().contains("overlaps"), "{overlap}");
}

#[test]
fn site_rejects_unknown_frontend_and_unknown_template() {
	let bad_frontend = parse(
		r#"
[cms.sites.blog]
subdomain = "blog"
frontend = "missing_frontend"
"#,
	)
	.unwrap_err();
	assert!(
		bad_frontend.to_string().contains("[frontends]"),
		"{bad_frontend}"
	);

	let bad_template = parse(
		r#"
[cms.sites.blog]
subdomain = "blog"
template = "wordpress"
"#,
	)
	.unwrap_err();
	assert!(
		bad_template.to_string().contains("built-in template"),
		"{bad_template}"
	);
}

#[test]
fn strict_keys_elevates_cms_no_raw_key_unless_overridden() {
	let dir =
		std::env::temp_dir().join(format!("leptoskit-config-cms-test-{}", std::process::id()));
	std::fs::create_dir_all(&dir).expect("create temp dir");

	let strict_path = dir.join("strict.toml");
	std::fs::write(&strict_path, "[cms]\n").unwrap();
	let lint = LintConfig::load_from_file(&strict_path).unwrap();
	assert_eq!(lint.rules.cms_no_raw_key, LintLevel::Deny);

	let relaxed_path = dir.join("relaxed.toml");
	std::fs::write(&relaxed_path, "[cms]\nstrict_keys = false\n").unwrap();
	let lint = LintConfig::load_from_file(&relaxed_path).unwrap();
	assert_eq!(lint.rules.cms_no_raw_key, LintLevel::Warn);

	let override_path = dir.join("override.toml");
	std::fs::write(
		&override_path,
		"[cms]\nstrict_keys = true\n[lint.rules]\ncms_no_raw_key = \"allow\"\n",
	)
	.unwrap();
	let lint = LintConfig::load_from_file(&override_path).unwrap();
	assert_eq!(lint.rules.cms_no_raw_key, LintLevel::Allow);

	let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(feature = "schema")]
#[test]
fn cms_config_validates_against_generated_json_schema() {
	let schema = serde_json::to_value(leptoskit_config::schema::configuration(
		&leptoskit_config::schema_url(),
	))
	.expect("schema");
	let validator = jsonschema::validator_for(&schema).expect("validator");

	let raw = r#"
[cms]
mode = "auto"
locales = ["en", "fr"]
default_locale = "en"

[cms.workflow]
require_review_for = ["privacy-policy"]
allow_agent_publish = false

[cms.sites.blog]
subdomain = "blog"
template = "blog"
og_cards = true
"#;
	let value: toml::Value = toml::from_str(raw).unwrap();
	let json = serde_json::to_value(value).unwrap();
	validator
		.validate(&json)
		.expect("[cms] matches JSON schema");
}

#[test]
fn cache_freshness_policy_and_live_only_slots_validate_and_match() {
	let config = parse(
		r#"
[cms]
mode = "auto"

[cms.cache]
default_freshness = "stale-while-revalidate"
s_maxage_seconds = 3600
stale_while_revalidate_seconds = 86400
edge_purge = true
client_persist = true
loading_delay_ms = 200
live_only_slots = ["pricing.pro-monthly", "inventory.*"]
"#,
	)
	.expect("valid instant-first cache config");

	let cache = &config.cms.expect("[cms]").cache;
	assert_eq!(
		cache.default_freshness,
		CmsFreshnessPolicy::StaleWhileRevalidate
	);
	assert!(cache.client_persist);
	assert_eq!(cache.loading_delay_ms, 200);
	assert!(cache.is_live_only_slot("pricing.pro-monthly"));
	assert!(cache.is_live_only_slot("inventory.sku-123"));
	assert!(!cache.is_live_only_slot("inventory_other.sku"));
	assert!(!cache.is_live_only_slot("blog.hero"));

	// `no-stale` alias parses cleanly to `LiveOnly`.
	let live_default = parse(
		r#"
[cms.cache]
default_freshness = "no-stale"
"#,
	)
	.expect("no-stale alias should parse");
	let live_cache = &live_default.cms.expect("[cms]").cache;
	assert_eq!(live_cache.default_freshness, CmsFreshnessPolicy::LiveOnly);
	assert!(live_cache.is_live_only_slot("anything.at-all"));

	let bad_delay = parse(
		r"
[cms.cache]
loading_delay_ms = 9000
",
	)
	.unwrap_err();
	assert!(
		bad_delay.to_string().contains("loading_delay_ms"),
		"{bad_delay}"
	);

	let bad_pattern = parse(
		r#"
[cms.cache]
live_only_slots = ["Pricing.Bad*"]
"#,
	)
	.unwrap_err();
	assert!(
		bad_pattern.to_string().contains("live_only_slots"),
		"{bad_pattern}"
	);
}
