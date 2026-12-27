//! Google Gemini App & Gemini CLI extension (`gemini`).

use std::fmt::Write as _;
use std::path::Path;

use serde_json::json;

use crate::providers::format_tool_access;
use crate::providers::one_line;
use crate::types::CodegenError;
use crate::types::GenerateContext;
use crate::types::GeneratedFile;
use crate::types::InstallTarget;
use crate::types::ProviderPlugin;

/// Generates `gemini-extension.json` and `GEMINI.md` for Gemini CLI and
/// Antigravity, plus local `~/.gemini/settings.json` merging.
#[derive(Debug, Default, Clone, Copy)]
pub struct GeminiProvider;

impl ProviderPlugin for GeminiProvider {
	fn id(&self) -> &'static str {
		"gemini"
	}

	fn display_name(&self) -> &'static str {
		"Google Gemini & Gemini CLI"
	}

	fn description(&self) -> &'static str {
		"Gemini CLI extension (gemini-extension.json, GEMINI.md) and settings.json installer"
	}

	fn generate(&self, ctx: &GenerateContext<'_>) -> Result<Vec<GeneratedFile>, CodegenError> {
		let slug = ctx.slug();
		let extension = json!({
			"name": slug,
			"version": ctx.manifest.version,
			"description": ctx.description(),
			"contextFileName": "GEMINI.md",
			"mcpServers": {
				ctx.slug(): {
					"httpUrl": ctx.endpoint_url,
				}
			}
		});

		Ok(vec![
			GeneratedFile::bundle_json("gemini-extension.json", &extension)?,
			GeneratedFile::bundle_text("GEMINI.md", render_gemini_md(ctx)),
		])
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
				.join(".gemini/settings.json")
		} else {
			home_dir?.join(".gemini/settings.json")
		};

		Some(InstallTarget::JsonConfigMerge {
			config_path,
			root_key: "mcpServers".to_owned(),
			server_key: ctx.slug(),
			entry: json!({
				"httpUrl": ctx.endpoint_url,
			}),
			note: Some(format!(
				"Gemini CLI picks up `{}` from `mcpServers` automatically. For Gemini Connected \
				 Apps, register a confidential OAuth client with Google's redirect URI; \
				 `[mcp.providers.google].non_rotating_refresh` stays enabled by default.",
				ctx.endpoint_url
			)),
		})
	}
}

fn render_gemini_md(ctx: &GenerateContext<'_>) -> String {
	let mut out = format!("# {}\n\n{}\n\n", ctx.display_name(), ctx.description());

	if let Some(guide) = &ctx.manifest.guide {
		if !guide.static_rules.trim().is_empty() {
			out.push_str(guide.static_rules.trim());
			out.push_str("\n\n");
		}

		for section in &guide.sections {
			let _ = writeln!(
				out,
				"## {}\n\n{}\n",
				section.heading.trim(),
				section.body.trim()
			);
		}
	}

	if !ctx.manifest.levels.is_empty() {
		out.push_str("## Access Levels\n\n");

		for level in &ctx.manifest.levels {
			let _ = writeln!(
				out,
				"- **{}** (`{}`): {}",
				level.title,
				level.scope,
				one_line(&level.description)
			);
		}

		out.push('\n');
	}

	if !ctx.manifest.tools.is_empty() {
		out.push_str("## Tools\n\n");
		out.push_str("| Tool | Access | Description |\n| --- | --- | --- |\n");

		for tool in &ctx.manifest.tools {
			let _ = writeln!(
				out,
				"| `{}` | {} | {} |",
				tool.name,
				format_tool_access(ctx, tool),
				one_line(&tool.description)
			);
		}

		out.push('\n');
	}

	out.push_str("## Security\n\n");
	out.push_str(leptoskit_mcp::DEFAULT_PROMPT_INJECTION_GUARD);
	out.push('\n');
	out
}
