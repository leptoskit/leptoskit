//! Validation and round-trip tests for `[mcp]` and MCP-oriented `[auth.idp]` settings.

use std::path::Path;

use leptoskit_config::ConfigError;
use leptoskit_config::LeptoskitConfig;
use leptoskit_config::McpAuthMode;
use leptoskit_config::McpExpose;
use leptoskit_config::McpScopeVisibility;

#[test]
fn minimal_mcp_table_uses_secure_defaults() {
	let config = LeptoskitConfig::from_toml("[mcp]\n", Path::new("notes")).unwrap();
	let mcp = config.mcp.expect("mcp table parsed");

	assert!(mcp.enabled);
	assert_eq!(mcp.path, "/mcp");
	assert_eq!(mcp.expose, McpExpose::Annotated);
	assert_eq!(mcp.auth, McpAuthMode::Auto);
	assert_eq!(mcp.scope_visibility, McpScopeVisibility::Filtered);
	assert_eq!(mcp.max_body_bytes, 1_048_576);
	assert_eq!(mcp.rate_limit_per_minute, 120);
	assert!(mcp.apps);

	assert!(mcp.tasks);
	assert!(!mcp.events);
	assert!(mcp.serve_connect_metadata);
	assert!(mcp.providers.google.non_rotating_refresh);
	assert!(mcp.plugins.marketplace);
	assert_eq!(mcp.plugins.out, Path::new("integrations"));
}

#[test]
fn full_mcp_and_custom_plugins_round_trip() {
	let toml = r#"
[auth]
origin = "https://notes.example"

[auth.idp]
dynamic_registration = true
client_documents = true
redirect_schemes = ["zed", "antigravity"]
trusted_proxy_hops = 1
oauth_rate_limits = true
gemini_non_rotating_refresh = true

[mcp]
path = "/mcp"
name = "notes"
title = "Notes"
description = "Personal notes over MCP."
instructions = "Read notes before modifying them."
expose = "scoped"
exclude = ["admin.purge"]
tags = ["notes", "search"]
auth = "idp_and_pat"
scope_visibility = "all"
allowed_origins = ["https://notes.example", "https://claude.ai"]
max_body_bytes = 524288
rate_limit_per_minute = 240
apps = true
tasks = true
events = true

[mcp.providers.openai]
domain_challenge_env = "OPENAI_APPS_CHALLENGE"

[mcp.providers.google]
non_rotating_refresh = true

[mcp.providers.extra.acme]
workspace_header = "X-Acme-Workspace"

[mcp.plugins]
out = "integrations"
marketplace = true
homepage = "https://notes.example"
repository = "https://github.com/example/notes"
license = "MIT"
icon = "https://notes.example/icon.png"
privacy_policy = "https://notes.example/privacy"
support_url = "https://notes.example/support"
keywords = ["notes", "mcp"]
providers = ["claude", "chatgpt", "gemini", "grok", "muse", "acme"]

[mcp.plugins.custom.acme]
name = "Acme Agent"
manifest_path = ".acme-plugin/plugin.json"
template = "templates/acme.json.tmpl"
command = ["node", "scripts/acme-plugin.mjs"]

[mcp.plugins.custom.acme.options]
schema_version = "2"
strict = true
"#;

	let config = LeptoskitConfig::from_toml(toml, Path::new("notes")).unwrap();
	let idp = config.auth.as_ref().unwrap().idp.as_ref().unwrap();
	assert_eq!(idp.redirect_schemes, ["zed", "antigravity"]);
	assert_eq!(idp.trusted_proxy_hops, 1);

	let mcp = config.mcp.as_ref().unwrap();
	assert_eq!(mcp.expose, McpExpose::Scoped);
	assert_eq!(mcp.auth, McpAuthMode::IdpAndPat);
	assert_eq!(mcp.scope_visibility, McpScopeVisibility::All);
	assert_eq!(mcp.allowed_origins.len(), 2);
	assert_eq!(
		mcp.providers.openai.domain_challenge_env.as_deref(),
		Some("OPENAI_APPS_CHALLENGE")
	);
	assert!(mcp.providers.extra.contains_key("acme"));

	let custom = mcp.plugins.custom.get("acme").unwrap();
	assert_eq!(custom.name.as_deref(), Some("Acme Agent"));
	assert_eq!(
		custom.manifest_path.as_deref(),
		Some(Path::new(".acme-plugin/plugin.json"))
	);
	assert_eq!(
		custom
			.options
			.get("schema_version")
			.and_then(|v| v.as_str()),
		Some("2")
	);

	// Serializes and parses back identically.
	let serialized = toml::to_string(&config).unwrap();
	let reparsed = LeptoskitConfig::from_toml(&serialized, Path::new("notes")).unwrap();
	assert_eq!(reparsed.mcp, config.mcp);
}

#[test]
fn invalid_mcp_settings_are_rejected() {
	let cases = [
		("[mcp]\npath = \"/\"\n", "sub-path"),
		("[mcp]\npath = \"mcp\"\n", "sub-path"),
		("[mcp]\npath = \"//evil\"\n", "sub-path"),
		("[mcp]\nmax_body_bytes = 128\n", "max_body_bytes"),
		(
			"[mcp]\nrate_limit_per_minute = 0\n",
			"rate_limit_per_minute",
		),
		("[mcp]\nallowed_origins = [\"*\"]\n", "cannot use `*`"),
		(
			"[mcp]\nallowed_origins = [\"https://notes.example/path\"]\n",
			"allowed_origins",
		),
		("[mcp]\nauth = \"idp\"\n", "requires an [auth.idp] table"),
		(
			"[mcp]\nauth = \"idp_and_pat\"\n",
			"requires an [auth.idp] table",
		),
		(
			"[mcp.providers.openai]\ndomain_challenge_env = \"\"\n",
			"domain_challenge_env",
		),
		("[mcp.plugins]\nout = \"../escape\"\n", "plugins.out"),
		(
			"[mcp.plugins]\nhomepage = \"ftp://notes.example\"\n",
			"plugins.homepage",
		),
		(
			"[mcp.plugins.custom.acme]\nmanifest_path = \"/etc/passwd\"\n",
			"manifest_path",
		),
		(
			"[mcp.plugins.custom.acme]\ncommand = []\n",
			"command must name a program",
		),
	];

	for (toml, expected) in cases {
		let error = LeptoskitConfig::from_toml(toml, Path::new("notes")).unwrap_err();
		assert!(
			matches!(error, ConfigError::InvalidMcp(ref message) if message.contains(expected)),
			"for `{toml}`, expected InvalidMcp containing `{expected}`, got {error:?}"
		);
	}
}

#[test]
fn invalid_idp_redirect_schemes_and_proxy_hops_are_rejected() {
	for scheme in [
		"javascript",
		"intent",
		"ms-settings",
		"http",
		"https",
		"1bad",
		"bad scheme",
	] {
		let toml = format!("[auth.idp]\nredirect_schemes = [\"{scheme}\"]\n");
		let error = LeptoskitConfig::from_toml(&toml, Path::new("notes")).unwrap_err();
		assert!(
			matches!(error, ConfigError::InvalidAuth(_)),
			"expected InvalidAuth for scheme `{scheme}`, got {error:?}"
		);
	}

	let toml = "[auth.idp]\ntrusted_proxy_hops = 32\n";
	let error = LeptoskitConfig::from_toml(toml, Path::new("notes")).unwrap_err();
	assert!(matches!(error, ConfigError::InvalidAuth(_)), "{error:?}");
}
