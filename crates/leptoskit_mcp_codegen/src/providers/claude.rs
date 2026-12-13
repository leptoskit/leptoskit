//! Anthropic Claude Code plugin + marketplace (`claude`) and Claude Desktop
//! `.mcpb` Desktop Extension bundle (`claude-desktop`).

use std::collections::BTreeMap;
use std::path::Path;
use std::path::PathBuf;

use serde_json::Map;
use serde_json::Value;
use serde_json::json;

use crate::providers::insert_common_metadata;
use crate::providers::one_line;
use crate::providers::render_prompt_command_markdown;
use crate::providers::render_skill_markdown;
use crate::types::CodegenError;
use crate::types::GenerateContext;
use crate::types::GeneratedFile;
use crate::types::InstallTarget;
use crate::types::ProviderPlugin;
use crate::types::slugify;
use crate::zip::build_deterministic_zip;

/// Generates the Anthropic Claude Code plugin, `.mcp.json`, skill, slash
/// commands, and optional `.claude-plugin/marketplace.json`.
#[derive(Debug, Default, Clone, Copy)]
pub struct ClaudeProvider;

impl ProviderPlugin for ClaudeProvider {
	fn id(&self) -> &'static str {
		"claude"
	}

	fn display_name(&self) -> &'static str {
		"Claude Code & Claude"
	}

	fn description(&self) -> &'static str {
		"Claude Code plugin (.claude-plugin/plugin.json, .mcp.json, SKILL.md, commands, marketplace)"
	}

	fn generate(&self, ctx: &GenerateContext<'_>) -> Result<Vec<GeneratedFile>, CodegenError> {
		let slug = ctx.slug();
		let skill_slug = ctx.skill_slug();
		let mut files = Vec::new();

		let mut plugin = Map::new();
		plugin.insert("name".to_owned(), Value::String(slug.clone()));
		plugin.insert(
			"version".to_owned(),
			Value::String(ctx.manifest.version.clone()),
		);
		plugin.insert("description".to_owned(), Value::String(ctx.description()));
		insert_common_metadata(&mut plugin, ctx);
		plugin.insert(
			"mcpServers".to_owned(),
			Value::String("./.mcp.json".to_owned()),
		);
		plugin.insert("skills".to_owned(), Value::String("./skills/".to_owned()));

		if !ctx.manifest.prompts.is_empty() {
			plugin.insert(
				"commands".to_owned(),
				Value::String("./commands/".to_owned()),
			);
		}

		files.push(GeneratedFile::bundle_json(
			".claude-plugin/plugin.json",
			&Value::Object(plugin),
		)?);

		let mcp_json = json!({
			"mcpServers": {
				slug: {
					"type": "http",
					"url": ctx.endpoint_url,
				}
			}
		});
		files.push(GeneratedFile::bundle_json(".mcp.json", &mcp_json)?);

		files.push(GeneratedFile::bundle_text(
			format!("skills/{skill_slug}/SKILL.md"),
			render_skill_markdown(ctx),
		));

		for prompt in &ctx.manifest.prompts {
			let cmd_name = slugify(&prompt.name);
			files.push(GeneratedFile::bundle_text(
				format!("commands/{cmd_name}.md"),
				render_prompt_command_markdown(prompt),
			));
		}

		if ctx.include_marketplace {
			let marketplace = json!({
				"name": format!("{}-marketplace", ctx.slug()),
				"metadata": {
					"description": ctx.description(),
					"version": ctx.manifest.version,
				},
				"plugins": [
					{
						"name": ctx.slug(),
						"source": ctx.bundle_rel_dir,
						"description": ctx.description(),
						"version": ctx.manifest.version,
					}
				]
			});
			files.push(GeneratedFile::repo_root_json(
				".claude-plugin/marketplace.json",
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
				.join(".mcp.json")
		} else {
			home_dir?.join(".claude.json")
		};

		Some(InstallTarget::JsonConfigMerge {
			config_path,
			root_key: "mcpServers".to_owned(),
			server_key: ctx.slug(),
			entry: json!({
				"type": "http",
				"url": ctx.endpoint_url,
			}),
			note: Some(format!(
				"Run `claude` and authenticate via OAuth when prompted (or run `claude mcp add \
				 --transport http {} {}`).",
				ctx.slug(),
				ctx.endpoint_url
			)),
		})
	}
}

/// Generates a deterministic Claude Desktop Extension (`.mcpb`) ZIP archive.
#[derive(Debug, Default, Clone, Copy)]
pub struct ClaudeDesktopProvider;

impl ProviderPlugin for ClaudeDesktopProvider {
	fn id(&self) -> &'static str {
		"claude-desktop"
	}

	fn display_name(&self) -> &'static str {
		"Claude Desktop (.mcpb)"
	}

	fn description(&self) -> &'static str {
		"Deterministic one-click .mcpb Desktop Extension archive for Claude Desktop"
	}

	fn generate(&self, ctx: &GenerateContext<'_>) -> Result<Vec<GeneratedFile>, CodegenError> {
		let slug = ctx.slug();
		let manifest = build_mcpb_manifest(ctx);
		let mut manifest_json = serde_json::to_string_pretty(&manifest)?;
		manifest_json.push('\n');

		let readme = format!(
			"# {}\n\n{}\n\nEndpoint: `{}`\n\nDouble-click `{slug}.mcpb` in Claude Desktop to \
			 install this remote MCP server.\n",
			ctx.display_name(),
			ctx.description(),
			ctx.endpoint_url
		);

		let mut entries = BTreeMap::new();
		entries.insert("manifest.json".to_owned(), manifest_json.into_bytes());
		entries.insert("README.md".to_owned(), readme.into_bytes());
		let archive = build_deterministic_zip(&entries)?;

		Ok(vec![GeneratedFile::bundle_bytes(
			format!("{slug}.mcpb"),
			archive,
		)])
	}

	fn install_target(
		&self,
		ctx: &GenerateContext<'_>,
		home_dir: Option<&Path>,
		_project_root: Option<&Path>,
		_local: bool,
	) -> Option<InstallTarget> {
		let desktop_config = claude_desktop_config_path(home_dir);
		let config_hint = desktop_config.map_or_else(
			|| "Claude Desktop -> Settings -> Connectors -> Add custom connector".to_owned(),
			|path| format!("Desktop config path: {}", path.display()),
		);
		Some(InstallTarget::Instructions {
			steps: format!(
				"Install {} in Claude Desktop:\n\
				 1. Open Claude Desktop -> Settings -> Connectors -> Add custom connector\n\
				 2. Enter URL: {}\n\
				 3. Or double-click `{}/{}.mcpb` generated by `leptoskit mcp plugin generate`\n\
				 ({config_hint})",
				ctx.display_name(),
				ctx.endpoint_url,
				ctx.bundle_rel_dir,
				ctx.slug(),
			),
		})
	}
}

fn build_mcpb_manifest(ctx: &GenerateContext<'_>) -> Value {
	let tools: Vec<Value> = ctx
		.manifest
		.tools
		.iter()
		.map(|tool| {
			json!({
				"name": tool.name,
				"description": one_line(&tool.description),
			})
		})
		.collect();

	let prompts: Vec<Value> = ctx
		.manifest
		.prompts
		.iter()
		.map(|prompt| {
			json!({
				"name": prompt.name,
				"description": one_line(&prompt.description),
			})
		})
		.collect();

	let mut manifest = Map::new();
	manifest.insert(
		"manifest_version".to_owned(),
		Value::String("0.3".to_owned()),
	);
	manifest.insert("name".to_owned(), Value::String(ctx.slug()));
	manifest.insert(
		"display_name".to_owned(),
		Value::String(ctx.display_name().to_owned()),
	);
	manifest.insert(
		"version".to_owned(),
		Value::String(ctx.manifest.version.clone()),
	);
	manifest.insert("description".to_owned(), Value::String(ctx.description()));
	insert_common_metadata(&mut manifest, ctx);
	manifest.insert(
		"server".to_owned(),
		json!({
			"type": "http",
			"url": ctx.endpoint_url,
		}),
	);

	if !tools.is_empty() {
		manifest.insert("tools".to_owned(), Value::Array(tools));
	}

	if !prompts.is_empty() {
		manifest.insert("prompts".to_owned(), Value::Array(prompts));
	}

	manifest.insert(
		"compatibility".to_owned(),
		json!({
			"platforms": ["darwin", "win32", "linux"],
			"mcp_protocol_version": ctx.manifest.protocol_version,
		}),
	);
	Value::Object(manifest)
}

fn claude_desktop_config_path(home_dir: Option<&Path>) -> Option<PathBuf> {
	let home = home_dir?;

	if cfg!(target_os = "macos") {
		Some(home.join("Library/Application Support/Claude/claude_desktop_config.json"))
	} else if cfg!(target_os = "windows") {
		Some(home.join("AppData/Roaming/Claude/claude_desktop_config.json"))
	} else {
		Some(home.join(".config/Claude/claude_desktop_config.json"))
	}
}
