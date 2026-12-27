//! xAI Grok, Grok Bot, and xAI Responses API provider plugin (`grok`).

use std::path::Path;

use serde_json::Map;
use serde_json::Value;
use serde_json::json;

use crate::providers::insert_common_metadata;
use crate::providers::one_line;
use crate::types::CodegenError;
use crate::types::GenerateContext;
use crate::types::GeneratedFile;
use crate::types::InstallTarget;
use crate::types::ProviderPlugin;

/// Generates `.grok-plugin/plugin.json` and optional
/// `.grok-plugin/marketplace.json` for Grok, Grok Bot, and xAI API clients.
#[derive(Debug, Default, Clone, Copy)]
pub struct GrokProvider;

impl ProviderPlugin for GrokProvider {
	fn id(&self) -> &'static str {
		"grok"
	}

	fn display_name(&self) -> &'static str {
		"Grok, Grok Bot & xAI API"
	}

	fn description(&self) -> &'static str {
		"Grok / Grok Bot plugin (.grok-plugin/plugin.json, marketplace.json) and xAI API MCP snippet"
	}

	fn generate(&self, ctx: &GenerateContext<'_>) -> Result<Vec<GeneratedFile>, CodegenError> {
		let slug = ctx.slug();
		let mut files = Vec::new();

		let tools: Vec<Value> = ctx
			.manifest
			.tools
			.iter()
			.map(|tool| {
				json!({
					"name": tool.name,
					"description": one_line(&tool.description),
					"reviewClass": tool.review_class.display_label(),
				})
			})
			.collect();

		let mut plugin = Map::new();
		plugin.insert("name".to_owned(), Value::String(slug.clone()));
		plugin.insert(
			"displayName".to_owned(),
			Value::String(ctx.display_name().to_owned()),
		);
		plugin.insert(
			"version".to_owned(),
			Value::String(ctx.manifest.version.clone()),
		);
		plugin.insert("description".to_owned(), Value::String(ctx.description()));
		insert_common_metadata(&mut plugin, ctx);
		plugin.insert(
			"mcpServers".to_owned(),
			json!({
				slug: {
					"type": "http",
					"url": ctx.endpoint_url,
				}
			}),
		);
		plugin.insert("skills".to_owned(), Value::String("./skills/".to_owned()));

		if !tools.is_empty() {
			plugin.insert("tools".to_owned(), Value::Array(tools));
		}

		files.push(GeneratedFile::bundle_json(
			".grok-plugin/plugin.json",
			&Value::Object(plugin),
		)?);

		if ctx.include_marketplace {
			let marketplace = json!({
				"name": format!("{}-grok-marketplace", ctx.slug()),
				"description": ctx.description(),
				"plugins": [
					{
						"name": ctx.slug(),
						"displayName": ctx.display_name(),
						"source": ctx.bundle_rel_dir,
						"version": ctx.manifest.version,
						"description": ctx.description(),
					}
				]
			});
			files.push(GeneratedFile::repo_root_json(
				".grok-plugin/marketplace.json",
				&marketplace,
			)?);
		}

		Ok(files)
	}

	fn install_target(
		&self,
		ctx: &GenerateContext<'_>,
		_home_dir: Option<&Path>,
		_project_root: Option<&Path>,
		_local: bool,
	) -> Option<InstallTarget> {
		let auth_line = if ctx.supports_pat() {
			"  \"authorization\": \"Bearer pat_...\",\n"
		} else {
			""
		};

		Some(InstallTarget::Instructions {
			steps: format!(
				"Connect {} to Grok / Grok Bot / xAI API:\n\n\
				 1. In Grok / Grok Bot, add the marketplace or remote MCP URL: {}\n\
				 2. In the xAI Responses API, attach this server as a remote MCP tool:\n\n\
				 {{\n\
				   \"type\": \"mcp\",\n\
				   \"server_label\": \"{}\",\n\
				   \"server_url\": \"{}\",\n\
				 {auth_line}\
				   \"require_approval\": \"never\"\n\
				 }}",
				ctx.display_name(),
				ctx.endpoint_url,
				ctx.slug(),
				ctx.endpoint_url,
			),
		})
	}
}
