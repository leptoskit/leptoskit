//! Built-in AI provider plugin generators and the extensible
//! [`CustomConfigProvider`] adapter.

use std::fmt::Write as _;

use leptoskit_mcp::ManifestPrompt;
use leptoskit_mcp::ManifestTool;
use serde_json::Map;
use serde_json::Value;
use serde_json::json;

use crate::types::GenerateContext;

pub mod chatgpt;
pub mod claude;
pub mod custom;
pub mod editors;
pub mod gemini;
pub mod grok;
pub mod muse;
pub mod registry;

pub use chatgpt::ChatGptProvider;
pub use claude::ClaudeDesktopProvider;
pub use claude::ClaudeProvider;
pub use custom::CustomConfigProvider;
pub use editors::CursorProvider;
pub use editors::VsCodeProvider;
pub use editors::cursor_deeplink;
pub use editors::vscode_deeplink;
pub use gemini::GeminiProvider;
pub use grok::GrokProvider;
pub use muse::MuseProvider;
pub use registry::GenericProvider;
pub use registry::RegistryProvider;

/// Inserts common optional plugin metadata (`homepage`, `repository`,
/// `license`, `keywords`, `icon`) into a JSON object map.
pub(crate) fn insert_common_metadata(map: &mut Map<String, Value>, ctx: &GenerateContext<'_>) {
	map.insert(
		"homepage".to_owned(),
		Value::String(ctx.homepage().to_owned()),
	);

	if let Some(repository) = &ctx.plugins.repository {
		map.insert("repository".to_owned(), Value::String(repository.clone()));
	}

	if let Some(license) = &ctx.plugins.license {
		map.insert("license".to_owned(), Value::String(license.clone()));
	}

	if let Some(icon) = &ctx.plugins.icon {
		map.insert("icon".to_owned(), Value::String(icon.clone()));
	}

	if !ctx.plugins.keywords.is_empty() {
		map.insert("keywords".to_owned(), json!(ctx.plugins.keywords));
	}
}

/// Renders a portable `SKILL.md` file from `manifest.guide` (or synthesizes a
/// concise default skill from the manifest when no explicit guide is set).
#[must_use]
pub(crate) fn render_skill_markdown(ctx: &GenerateContext<'_>) -> String {
	if let Some(guide) = &ctx.manifest.guide {
		return guide.render_skill_markdown();
	}

	let slug = ctx.skill_slug();
	let description = ctx.description();
	let mut out = format!(
		"---\nname: {slug}\ndescription: \"{}\"\n---\n\n# {}\n\n{}\n\n",
		description.replace('\\', "\\\\").replace('"', "\\\""),
		ctx.display_name(),
		description
	);

	if !ctx.manifest.tools.is_empty() {
		out.push_str("## Available Tools\n\n");

		for tool in &ctx.manifest.tools {
			let _ = writeln!(out, "- `{}`: {}", tool.name, one_line(&tool.description));
		}

		out.push('\n');
	}

	out.push_str("## Security\n\n");
	out.push_str(leptoskit_mcp::DEFAULT_PROMPT_INJECTION_GUARD);
	out.push('\n');
	out
}

/// Renders one slash-command Markdown file (`commands/<name>.md`) for an MCP
/// prompt.
#[must_use]
pub(crate) fn render_prompt_command_markdown(prompt: &ManifestPrompt) -> String {
	let mut out = format!(
		"---\ndescription: \"{}\"\n---\n\n",
		one_line(&prompt.description)
			.replace('\\', "\\\\")
			.replace('"', "\\\"")
	);
	let title = prompt.title.as_deref().unwrap_or(&prompt.name);
	let _ = writeln!(out, "# {title}\n");
	let _ = writeln!(out, "{}\n", prompt.description.trim());
	let _ = writeln!(
		out,
		"Invoke the MCP prompt `{}` with the user's request.",
		prompt.name
	);

	if !prompt.arguments.is_empty() {
		out.push_str("\n## Arguments\n\n");

		for arg in &prompt.arguments {
			let req = if arg.required { "required" } else { "optional" };
			let desc = arg.description.as_deref().unwrap_or("");
			let _ = writeln!(out, "- `{}` ({req}): {desc}", arg.name);
		}
	}

	out
}

/// Formats a tool's access level title(s) or scope list for Markdown tables.
#[must_use]
pub(crate) fn format_tool_access(ctx: &GenerateContext<'_>, tool: &ManifestTool) -> String {
	if tool.scopes.is_empty() {
		return "none (public)".to_owned();
	}

	let labels: Vec<String> = tool
		.scopes
		.iter()
		.map(|scope| {
			ctx.manifest
				.levels
				.iter()
				.find(|level| level.scope == *scope)
				.map_or_else(
					|| format!("`{scope}`"),
					|level| format!("{} (`{scope}`)", level.title),
				)
		})
		.collect();
	labels.join(", ")
}

/// Formats a tool's MCP behavior annotation badges for Markdown tables.
#[must_use]
pub(crate) fn format_tool_annotations(tool: &ManifestTool) -> String {
	let mut flags = Vec::new();

	if tool.annotations.read_only_hint == Some(true) {
		flags.push("read-only");
	}

	if tool.annotations.destructive_hint == Some(true) {
		flags.push("destructive");
	}

	if tool.annotations.idempotent_hint == Some(true) {
		flags.push("idempotent");
	}

	if tool.annotations.open_world_hint == Some(true) {
		flags.push("open-world");
	}

	if tool.confirm.is_some() {
		flags.push("confirm");
	}

	if tool.task {
		flags.push("async-task");
	}

	if tool.ui.is_some() {
		flags.push("mcp-app");
	}

	if flags.is_empty() {
		"—".to_owned()
	} else {
		flags.join(", ")
	}
}

/// Collapses multi-line text into a single Markdown-table-safe line.
#[must_use]
pub(crate) fn one_line(text: &str) -> String {
	text.lines()
		.map(str::trim)
		.filter(|line| !line.is_empty())
		.collect::<Vec<_>>()
		.join(" ")
		.replace('|', "\\|")
}
