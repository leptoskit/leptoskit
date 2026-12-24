//! `OpenAI` `ChatGPT` Apps SDK & Codex portable Agent Plugin (`chatgpt`).

use std::path::Path;

use serde_json::Map;
use serde_json::Value;
use serde_json::json;

use crate::providers::insert_common_metadata;
use crate::types::CodegenError;
use crate::types::GenerateContext;
use crate::types::GeneratedFile;
use crate::types::InstallTarget;
use crate::types::ProviderPlugin;

/// Portable Agent Plugin schema URL (used by `OpenAI` Codex & portable plugins).
pub const AGENT_PLUGIN_SCHEMA_URL: &str = "https://agent-plugins.org/schemas/1.0.0/plugin.json";

/// Generates the portable `plugin.json`, `mcp.json`, and optional
/// `.agents/plugins/marketplace.json` for `ChatGPT` and `OpenAI` Codex.
#[derive(Debug, Default, Clone, Copy)]
pub struct ChatGptProvider;

impl ProviderPlugin for ChatGptProvider {
	fn id(&self) -> &'static str {
		"chatgpt"
	}

	fn display_name(&self) -> &'static str {
		"ChatGPT & OpenAI Codex"
	}

	fn description(&self) -> &'static str {
		"Portable Agent Plugin (plugin.json, mcp.json, .agents/plugins/marketplace.json)"
	}

	fn generate(&self, ctx: &GenerateContext<'_>) -> Result<Vec<GeneratedFile>, CodegenError> {
		let slug = ctx.slug();
		let mut files = Vec::new();

		let mut plugin = Map::new();
		plugin.insert(
			"$schema".to_owned(),
			Value::String(AGENT_PLUGIN_SCHEMA_URL.to_owned()),
		);
		plugin.insert("name".to_owned(), Value::String(slug.clone()));
		plugin.insert(
			"version".to_owned(),
			Value::String(ctx.manifest.version.clone()),
		);
		plugin.insert("description".to_owned(), Value::String(ctx.description()));
		insert_common_metadata(&mut plugin, ctx);
		plugin.insert("skills".to_owned(), Value::String("./skills/".to_owned()));
		plugin.insert(
			"mcpServers".to_owned(),
			Value::String("./mcp.json".to_owned()),
		);

		let mut interface = Map::new();
		interface.insert(
			"displayName".to_owned(),
			Value::String(ctx.display_name().to_owned()),
		);
		interface.insert(
			"shortDescription".to_owned(),
			Value::String(ctx.description()),
		);

		if let Some(privacy) = &ctx.plugins.privacy_policy {
			interface.insert(
				"privacyPolicyURL".to_owned(),
				Value::String(privacy.clone()),
			);
		}

		if let Some(support) = &ctx.plugins.support_url {
			interface.insert("supportURL".to_owned(), Value::String(support.clone()));
		}

		plugin.insert("interface".to_owned(), Value::Object(interface));

		files.push(GeneratedFile::bundle_json(
			"plugin.json",
			&Value::Object(plugin),
		)?);

		let mcp_json = json!({
			"mcpServers": {
				slug: {
					"type": "streamable-http",
					"url": ctx.endpoint_url,
				}
			}
		});
		files.push(GeneratedFile::bundle_json("mcp.json", &mcp_json)?);

		if ctx.include_marketplace {
			let marketplace = json!({
				"name": format!("{}-plugins", ctx.slug()),
				"interface": {
					"displayName": ctx.display_name(),
				},
				"plugins": [
					{
						"name": ctx.slug(),
						"source": {
							"source": "local",
							"path": ctx.bundle_rel_dir,
						},
						"policy": {
							"installation": "AVAILABLE",
							"authentication": if ctx.supports_oauth() { "ON_USE" } else { "NONE" },
						},
					}
				]
			});
			files.push(GeneratedFile::repo_root_json(
				".agents/plugins/marketplace.json",
				&marketplace,
			)?);
		}

		Ok(files)
	}

	fn install_target(
		&self,
		ctx: &GenerateContext<'_>,
		home_dir: Option<&Path>,
		project_root: Option<&Path>,
		local: bool,
	) -> Option<InstallTarget> {
		let config_path = if local {
			project_root
				.unwrap_or_else(|| Path::new("."))
				.join(".agents/mcp.json")
		} else {
			home_dir?.join(".agents/mcp.json")
		};

		Some(InstallTarget::JsonConfigMerge {
			config_path,
			root_key: "mcpServers".to_owned(),
			server_key: ctx.slug(),
			entry: json!({
				"type": "streamable-http",
				"url": ctx.endpoint_url,
			}),
			note: Some(format!(
				"For ChatGPT web/mobile Connectors, add `{}` under Settings -> Apps & Connectors \
				 -> Create, and configure `[mcp.providers.openai].domain_challenge_env` to verify \
				 domain ownership at `/.well-known/openai-apps-challenge`.",
				ctx.endpoint_url
			)),
		})
	}
}
