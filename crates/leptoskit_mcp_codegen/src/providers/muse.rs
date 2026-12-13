//! Meta Muse & Muse Code provider plugin (`muse`).
//!
//! Emits `TOOLS.md` documenting every tool's access level, required scopes,
//! and Meta Muse review classification (`read`, `write`, `sensitive write`),
//! and installs into `~/.config/muse/settings.json`.

use std::fmt::Write as _;
use std::path::Path;

use serde_json::json;

use crate::providers::format_tool_access;
use crate::providers::format_tool_annotations;
use crate::providers::one_line;
use crate::types::CodegenError;
use crate::types::GenerateContext;
use crate::types::GeneratedFile;
use crate::types::InstallTarget;
use crate::types::ProviderPlugin;

/// Generates `TOOLS.md` (with Meta Muse review classes) and installs into
/// `~/.config/muse/settings.json`.
#[derive(Debug, Default, Clone, Copy)]
pub struct MuseProvider;

impl ProviderPlugin for MuseProvider {
	fn id(&self) -> &'static str {
		"muse"
	}

	fn display_name(&self) -> &'static str {
		"Meta Muse & Muse Code"
	}

	fn description(&self) -> &'static str {
		"Meta Muse TOOLS.md review contract (read / write / sensitive write) and settings.json installer"
	}

	fn generate(&self, ctx: &GenerateContext<'_>) -> Result<Vec<GeneratedFile>, CodegenError> {
		Ok(vec![GeneratedFile::bundle_text(
			"TOOLS.md",
			render_tools_markdown(ctx),
		)])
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
				.join(".muse/settings.json")
		} else {
			home_dir?.join(".config/muse/settings.json")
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
				"Meta Muse reads `{}/TOOLS.md` for review classes (`read`, `write`, `sensitive \
				 write`). Restart Muse Code to connect to `{}`.",
				ctx.bundle_rel_dir, ctx.endpoint_url
			)),
		})
	}
}

/// Renders the complete `TOOLS.md` reference table with access levels and Meta
/// Muse safety review classes.
#[must_use]
pub fn render_tools_markdown(ctx: &GenerateContext<'_>) -> String {
	let mut out = format!(
		"# {} — MCP Tools Reference\n\n\
		 Endpoint: `{}`  \n\
		 Protocol: `{}`  \n\
		 Authentication: `{}`\n\n",
		ctx.display_name(),
		ctx.endpoint_url,
		ctx.manifest.protocol_version,
		ctx.manifest.auth_mode,
	);

	if !ctx.manifest.levels.is_empty() {
		out.push_str("## Access Levels\n\n");
		out.push_str("| Level | Scope | Default Consent Cap | Description |\n");
		out.push_str("| --- | --- | --- | --- |\n");

		for level in &ctx.manifest.levels {
			let cap = if level.default_cap { "yes" } else { "no" };
			let _ = writeln!(
				out,
				"| **{}** | `{}` | {cap} | {} |",
				level.title,
				level.scope,
				one_line(&level.description)
			);
		}

		out.push('\n');
	}

	out.push_str("## Tool Catalog & Review Classes\n\n");

	if ctx.manifest.tools.is_empty() {
		out.push_str("_No tools published._\n\n");
	} else {
		out.push_str("| Tool | Access Level / Scopes | Review Class | Hints | Description |\n");
		out.push_str("| --- | --- | --- | --- | --- |\n");

		for tool in &ctx.manifest.tools {
			let _ = writeln!(
				out,
				"| `{}` | {} | `{}` | {} | {} |",
				tool.name,
				format_tool_access(ctx, tool),
				tool.review_class.display_label(),
				format_tool_annotations(tool),
				one_line(&tool.description),
			);
		}

		out.push('\n');
	}

	append_resources_and_prompts(&mut out, ctx);

	out.push_str("## Review Policy\n\n");
	out.push_str("- `read`: Safe read-only inspection; may run automatically.\n");
	out.push_str("- `write`: Mutates or proposes changes; review parameters before approving.\n");
	out.push_str(
		"- `sensitive write`: Destructive or irreversible mutation; require explicit user confirmation.\n",
	);
	out
}

fn append_resources_and_prompts(out: &mut String, ctx: &GenerateContext<'_>) {
	if !ctx.manifest.resources.is_empty() || !ctx.manifest.resource_templates.is_empty() {
		out.push_str("## Resources\n\n");

		for res in &ctx.manifest.resources {
			let _ = writeln!(
				out,
				"- `{}` (`{}`): {}",
				res.uri,
				res.name,
				one_line(&res.description)
			);
		}

		for tpl in &ctx.manifest.resource_templates {
			let _ = writeln!(
				out,
				"- `{}` (`{}`): {}",
				tpl.uri_template,
				tpl.name,
				one_line(&tpl.description)
			);
		}

		out.push('\n');
	}

	if !ctx.manifest.prompts.is_empty() {
		out.push_str("## Prompts\n\n");

		for prompt in &ctx.manifest.prompts {
			let _ = writeln!(
				out,
				"- `{}`: {}",
				prompt.name,
				one_line(&prompt.description)
			);
		}

		out.push('\n');
	}
}
