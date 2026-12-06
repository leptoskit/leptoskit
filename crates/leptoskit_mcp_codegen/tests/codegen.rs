//! Integration and snapshot tests for `leptoskit_mcp_codegen`.

use std::collections::BTreeMap;
use std::path::PathBuf;

use leptoskit_config::CustomMcpPluginConfig;
use leptoskit_config::McpPluginsConfig;
use leptoskit_mcp::Guide;
use leptoskit_mcp::McpManifest;
use leptoskit_mcp_codegen::CodegenError;
use leptoskit_mcp_codegen::FileScope;
use leptoskit_mcp_codegen::GenerateContext;
use leptoskit_mcp_codegen::GeneratedFile;
use leptoskit_mcp_codegen::InstallTarget;
use leptoskit_mcp_codegen::ProviderPlugin;
use leptoskit_mcp_codegen::ProviderRegistry;
use leptoskit_mcp_codegen::check_generated;
use leptoskit_mcp_codegen::cursor_deeplink;
use leptoskit_mcp_codegen::merge_json_mcp_config;
use leptoskit_mcp_codegen::vscode_deeplink;
use leptoskit_mcp_codegen::write_generated;
use serde_json::Value;
use serde_json::json;

fn sample_manifest() -> McpManifest {
	let guide = Guide::new("money-guide")
		.title("OpenBudget Money Guide")
		.description("Envelope budgeting rules and transaction hygiene")
		.static_rules("Every dollar has a job. Never invent balances.")
		.section(
			"Safe Writes",
			"Prefer `propose_transaction` over direct mutation.",
		)
		.expose_as_prompt("money_guide", "Load the envelope budgeting guide")
		.expose_as_resource("openbudget://guide/rules", "OpenBudget Money Guide");

	let json = json!({
		"manifestVersion": "1",
		"name": "openbudget",
		"title": "OpenBudget",
		"version": "1.2.0",
		"description": "Zero-based envelope budgeting over MCP.",
		"path": "/mcp",
		"protocolVersion": "2026-07-28",
		"supportedVersions": ["2026-07-28", "2025-11-25", "2025-06-18"],
		"authMode": "idp_and_pat",
		"expose": "annotated",
		"levels": [
			{
				"scope": "budget:read",
				"title": "Read only",
				"description": "Inspect accounts, categories, and transactions.",
				"order": 0,
				"defaultCap": false,
				"cumulativeScopes": ["budget:read"]
			},
			{
				"scope": "budget:propose",
				"title": "Suggest changes",
				"description": "Draft budget moves and proposed transactions for approval.",
				"order": 1,
				"defaultCap": true,
				"cumulativeScopes": ["budget:read", "budget:propose"]
			},
			{
				"scope": "budget:write",
				"title": "Full control",
				"description": "Apply mutations and delete entries directly.",
				"order": 2,
				"defaultCap": false,
				"cumulativeScopes": ["budget:read", "budget:propose", "budget:write"]
			}
		],
		"guide": guide,
		"tools": [
			{
				"name": "delete_transaction",
				"title": "Delete Transaction",
				"description": "Permanently remove a transaction from a budget ledger.",
				"inputSchema": { "type": "object" },
				"annotations": { "readOnlyHint": false, "destructiveHint": true },
				"scopes": ["budget:write"],
				"reviewClass": "sensitive_write",
				"confirm": "Delete transaction permanently?",
				"source": "rpc"
			},
			{
				"name": "list_accounts",
				"title": "List Accounts",
				"description": "List active budget accounts with current balances.",
				"inputSchema": { "type": "object" },
				"annotations": { "readOnlyHint": true, "idempotentHint": true },
				"scopes": ["budget:read"],
				"reviewClass": "read",
				"source": "rpc"
			},
			{
				"name": "propose_move",
				"title": "Propose Category Move",
				"description": "Propose moving money between two budget categories.",
				"inputSchema": { "type": "object" },
				"annotations": { "readOnlyHint": false, "destructiveHint": false },
				"scopes": ["budget:propose"],
				"reviewClass": "write",
				"source": "standalone"
			}
		],
		"resources": [
			{
				"uri": "openbudget://guide/rules",
				"name": "money-guide",
				"title": "OpenBudget Money Guide",
				"description": "Envelope budgeting rules",
				"mimeType": "text/markdown",
				"scopes": []
			}
		],
		"resourceTemplates": [
			{
				"uriTemplate": "openbudget://accounts/{id}",
				"name": "account",
				"description": "Single account snapshot",
				"mimeType": "application/json",
				"scopes": ["budget:read"]
			}
		],
		"prompts": [
			{
				"name": "monthly_review",
				"title": "Monthly Budget Review",
				"description": "Audit spending and overspent categories for a month.",
				"arguments": [
					{ "name": "month", "description": "YYYY-MM month to inspect", "required": true }
				],
				"scopes": ["budget:read"]
			}
		]
	});

	serde_json::from_value(json).expect("valid sample manifest")
}

fn sample_plugins_config() -> McpPluginsConfig {
	McpPluginsConfig {
		out: PathBuf::from("integrations"),
		marketplace: true,
		homepage: Some("https://openbudget.fun".to_owned()),
		repository: Some("https://github.com/openbudgetfun/openbudget".to_owned()),
		license: Some("MIT".to_owned()),
		icon: Some("https://openbudget.fun/icon.png".to_owned()),
		privacy_policy: Some("https://openbudget.fun/privacy".to_owned()),
		support_url: Some("https://openbudget.fun/support".to_owned()),
		keywords: vec!["budgeting".to_owned(), "finance".to_owned()],
		providers: Vec::new(),
		custom: BTreeMap::new(),
	}
}

#[test]
fn builtins_generate_unified_bundle_and_marketplaces_snapshot() {
	let manifest = sample_manifest();
	let plugins = sample_plugins_config();
	let ctx = GenerateContext::new(&manifest, &plugins, "https://openbudget.fun/mcp");
	let registry = ProviderRegistry::with_builtins();
	let files = registry.generate(&ctx, &[]).unwrap();

	let paths: Vec<String> = files
		.iter()
		.map(|file| {
			let prefix = match file.scope {
				FileScope::Bundle => "bundle:",
				FileScope::RepoRoot => "root:",
			};
			format!("{prefix}{}", file.path.display())
		})
		.collect();
	insta::assert_json_snapshot!("builtin_file_list", paths);

	let by_path: BTreeMap<String, &GeneratedFile> = files
		.iter()
		.map(|file| {
			let prefix = match file.scope {
				FileScope::Bundle => "bundle:",
				FileScope::RepoRoot => "root:",
			};
			(format!("{prefix}{}", file.path.display()), file)
		})
		.collect();

	insta::assert_snapshot!(
		"claude_plugin_json",
		by_path["bundle:.claude-plugin/plugin.json"]
			.as_str()
			.unwrap()
	);
	insta::assert_snapshot!(
		"chatgpt_plugin_json",
		by_path["bundle:plugin.json"].as_str().unwrap()
	);
	insta::assert_snapshot!(
		"gemini_extension_json",
		by_path["bundle:gemini-extension.json"].as_str().unwrap()
	);
	insta::assert_snapshot!(
		"grok_plugin_json",
		by_path["bundle:.grok-plugin/plugin.json"].as_str().unwrap()
	);
	insta::assert_snapshot!(
		"muse_tools_md",
		by_path["bundle:TOOLS.md"].as_str().unwrap()
	);
	insta::assert_snapshot!(
		"registry_server_json",
		by_path["bundle:server.json"].as_str().unwrap()
	);
	insta::assert_snapshot!(
		"claude_marketplace_json",
		by_path["root:.claude-plugin/marketplace.json"]
			.as_str()
			.unwrap()
	);

	// Verify `.mcpb` archive starts with ZIP signature and is non-empty.
	let mcpb = &by_path["bundle:openbudget.mcpb"].contents;
	assert!(mcpb.starts_with(b"PK\x03\x04"));
}

#[test]
fn drift_check_detects_missing_and_modified_files_without_writing() {
	let manifest = sample_manifest();
	let plugins = sample_plugins_config();
	let ctx = GenerateContext::new(&manifest, &plugins, "https://openbudget.fun/mcp");
	let registry = ProviderRegistry::with_builtins();
	let files = registry.generate(&ctx, &[]).unwrap();

	let dir = tempfile::tempdir().unwrap();
	let bundle_dir = dir.path().join("integrations/openbudget");

	// Before writing, everything is missing.
	let initial = check_generated(dir.path(), &bundle_dir, &files).unwrap();
	assert!(!initial.is_clean());
	assert_eq!(initial.missing.len(), files.len());
	assert!(
		!bundle_dir.exists(),
		"check_generated must not write to disk"
	);

	// After writing, drift report is clean and second write reports unchanged.
	let written = write_generated(dir.path(), &bundle_dir, &files).unwrap();
	assert_eq!(written.written.len(), files.len());
	assert!(written.unchanged.is_empty());

	let clean = check_generated(dir.path(), &bundle_dir, &files).unwrap();
	assert!(clean.is_clean());
	assert_eq!(clean.in_sync.len(), files.len());

	let second = write_generated(dir.path(), &bundle_dir, &files).unwrap();
	assert!(second.written.is_empty());
	assert_eq!(second.unchanged.len(), files.len());

	// Modify one file and delete another; check_generated catches both.
	let tools_md = bundle_dir.join("TOOLS.md");
	let server_json = bundle_dir.join("server.json");
	std::fs::write(&tools_md, "drifted").unwrap();
	std::fs::remove_file(&server_json).unwrap();

	let drifted = check_generated(dir.path(), &bundle_dir, &files).unwrap();
	assert!(!drifted.is_clean());
	assert_eq!(drifted.drifted, vec![tools_md]);
	assert_eq!(drifted.missing, vec![server_json]);
}

#[test]
fn extensible_custom_providers_support_declarative_template_command_and_rust_trait() {
	let dir = tempfile::tempdir().unwrap();
	std::fs::write(
		dir.path().join("acme.tpl.json"),
		r#"{"provider":"{{id}}","slug":"{{slug}}","url":"{{endpoint}}","tier":"{{option.tier}}"}"#,
	)
	.unwrap();

	let mut plugins = sample_plugins_config();

	// 1. Declarative custom provider.
	let mut windsurf_opts = toml::Table::new();
	windsurf_opts.insert(
		"transport".to_owned(),
		toml::Value::String("http".to_owned()),
	);
	plugins.custom.insert(
		"windsurf".to_owned(),
		CustomMcpPluginConfig {
			name: Some("Windsurf Cascade".to_owned()),
			enabled: true,
			manifest_path: Some(PathBuf::from(".windsurf/mcp.json")),
			template: None,
			command: None,
			options: windsurf_opts,
		},
	);

	// 2. Template custom provider.
	let mut acme_opts = toml::Table::new();
	acme_opts.insert(
		"tier".to_owned(),
		toml::Value::String("enterprise".to_owned()),
	);
	plugins.custom.insert(
		"acme".to_owned(),
		CustomMcpPluginConfig {
			name: Some("Acme Agent".to_owned()),
			enabled: true,
			manifest_path: Some(PathBuf::from("acme/config.json")),
			template: Some(PathBuf::from("acme.tpl.json")),
			command: None,
			options: acme_opts,
		},
	);

	// 3. External command hook custom provider.
	plugins.custom.insert(
		"scripted".to_owned(),
		CustomMcpPluginConfig {
			name: Some("Scripted AI".to_owned()),
			enabled: true,
			manifest_path: None,
			template: None,
			command: Some(vec![
				"python3".to_owned(),
				"-c".to_owned(),
				"import json, sys; data = json.load(sys.stdin); print(json.dumps({'scripted/info.json': json.dumps({'ep': data['endpointUrl'], 'n': len(data['manifest']['tools'])})}))".to_owned(),
			]),
			options: toml::Table::new(),
		},
	);

	// 4. Rust ProviderPlugin trait impl.
	struct InlineCustomProvider;
	impl ProviderPlugin for InlineCustomProvider {
		fn id(&self) -> &'static str {
			"rust-ext"
		}
		fn display_name(&self) -> &'static str {
			"Rust Extension"
		}
		fn description(&self) -> &'static str {
			"Programmatic Rust provider"
		}
		fn generate(&self, ctx: &GenerateContext<'_>) -> Result<Vec<GeneratedFile>, CodegenError> {
			Ok(vec![GeneratedFile::bundle_text(
				"rust-ext/endpoint.txt",
				ctx.endpoint_url.clone(),
			)])
		}
	}

	let manifest = sample_manifest();
	let ctx = GenerateContext::new(&manifest, &plugins, "https://openbudget.fun/mcp")
		.with_project_root(dir.path());
	let mut registry = ProviderRegistry::with_builtins();
	registry.register_from_config(&plugins);
	registry.register(Box::new(InlineCustomProvider));

	let files = registry
		.generate(
			&ctx,
			&[
				"windsurf".to_owned(),
				"acme".to_owned(),
				"scripted".to_owned(),
				"rust-ext".to_owned(),
			],
		)
		.unwrap();

	let by_path: BTreeMap<String, String> = files
		.into_iter()
		.map(|file| {
			(
				file.path.display().to_string(),
				file.as_str().unwrap().to_owned(),
			)
		})
		.collect();

	let windsurf_json: Value = serde_json::from_str(&by_path[".windsurf/mcp.json"]).unwrap();
	assert_eq!(windsurf_json["provider"], "windsurf");
	assert_eq!(windsurf_json["options"]["transport"], "http");
	assert_eq!(windsurf_json["endpoint"], "https://openbudget.fun/mcp");

	let acme_json: Value = serde_json::from_str(&by_path["acme/config.json"]).unwrap();
	assert_eq!(acme_json["tier"], "enterprise");
	assert_eq!(acme_json["slug"], "openbudget");

	let scripted_json: Value = serde_json::from_str(&by_path["scripted/info.json"]).unwrap();
	assert_eq!(scripted_json["ep"], "https://openbudget.fun/mcp");
	assert_eq!(scripted_json["n"], 3);

	assert_eq!(
		by_path["rust-ext/endpoint.txt"],
		"https://openbudget.fun/mcp"
	);
}

#[test]
fn external_command_rejects_path_traversal() {
	let mut plugins = sample_plugins_config();
	plugins.custom.insert(
		"evil".to_owned(),
		CustomMcpPluginConfig {
			enabled: true,
			command: Some(vec![
				"python3".to_owned(),
				"-c".to_owned(),
				"import json; print(json.dumps({'../escape.txt': 'nope'}))".to_owned(),
			]),
			..CustomMcpPluginConfig::default()
		},
	);

	let manifest = sample_manifest();
	let ctx = GenerateContext::new(&manifest, &plugins, "https://openbudget.fun/mcp");
	let mut registry = ProviderRegistry::new();
	registry.register_from_config(&plugins);

	let err = registry.generate(&ctx, &["evil".to_owned()]).unwrap_err();
	assert!(matches!(err, CodegenError::UnsafePath { .. }));
}

#[test]
fn deeplinks_and_install_targets_work_for_every_supported_client() {
	let cursor = cursor_deeplink("openbudget", "https://openbudget.fun/mcp");
	assert!(
		cursor.starts_with("cursor://anysphere.cursor-mcp/mcp/install?name=openbudget&config=")
	);

	let vscode = vscode_deeplink("openbudget", "https://openbudget.fun/mcp");
	assert!(vscode.starts_with("vscode:mcp/install?"));
	assert!(vscode.contains("openbudget"));

	let manifest = sample_manifest();
	let plugins = sample_plugins_config();
	let ctx = GenerateContext::new(&manifest, &plugins, "https://openbudget.fun/mcp");
	let registry = ProviderRegistry::with_builtins();
	let home = tempfile::tempdir().unwrap();

	for id in ["claude", "gemini", "muse", "cursor", "vscode", "chatgpt"] {
		let provider = registry.provider(id).unwrap();
		let target = provider
			.install_target(&ctx, Some(home.path()), Some(home.path()), false)
			.unwrap_or_else(|| panic!("provider `{id}` should provide an InstallTarget"));
		match target {
			InstallTarget::JsonConfigMerge {
				config_path,
				root_key,
				server_key,
				entry,
				..
			} => {
				let outcome =
					merge_json_mcp_config(&config_path, &root_key, &server_key, &entry, false)
						.unwrap();
				assert!(outcome.created);
				assert!(outcome.changed);
			}
			other => panic!("unexpected target for `{id}`: {other:?}"),
		}
	}
}
