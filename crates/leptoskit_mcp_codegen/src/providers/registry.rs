//! Official MCP Registry (`server.json`) and unified human-readable `README.md`
//! (`generic`) providers.

use std::fmt::Write as _;
use std::path::Path;

use serde_json::Map;
use serde_json::Value;
use serde_json::json;

use crate::providers::editors::cursor_deeplink;
use crate::providers::editors::vscode_deeplink;
use crate::types::CodegenError;
use crate::types::GenerateContext;
use crate::types::GeneratedFile;
use crate::types::InstallTarget;
use crate::types::ProviderPlugin;

/// Official MCP Registry JSON Schema URL (`2025-12-11`).
pub const MCP_REGISTRY_SCHEMA_URL: &str =
	"https://static.modelcontextprotocol.io/schemas/2025-12-11/server.schema.json";

/// Generates `server.json` for publishing to the Official MCP Registry.
#[derive(Debug, Default, Clone, Copy)]
pub struct RegistryProvider;

impl ProviderPlugin for RegistryProvider {
	fn id(&self) -> &'static str {
		"registry"
	}

	fn display_name(&self) -> &'static str {
		"Official MCP Registry"
	}

	fn description(&self) -> &'static str {
		"Official MCP Registry manifest (server.json, 2025-12-11 schema)"
	}

	fn generate(&self, ctx: &GenerateContext<'_>) -> Result<Vec<GeneratedFile>, CodegenError> {
		let mut doc = Map::new();
		doc.insert(
			"$schema".to_owned(),
			Value::String(MCP_REGISTRY_SCHEMA_URL.to_owned()),
		);
		doc.insert(
			"name".to_owned(),
			Value::String(reverse_dns_server_name(ctx)),
		);
		doc.insert(
			"title".to_owned(),
			Value::String(ctx.display_name().to_owned()),
		);
		doc.insert("description".to_owned(), Value::String(ctx.description()));
		doc.insert(
			"version".to_owned(),
			Value::String(ctx.manifest.version.clone()),
		);
		doc.insert(
			"websiteUrl".to_owned(),
			Value::String(ctx.homepage().to_owned()),
		);

		if let Some(repository) = &ctx.plugins.repository {
			doc.insert(
				"repository".to_owned(),
				json!({
					"url": repository,
					"source": repository_source(repository),
				}),
			);
		}

		if let Some(icon) = &ctx.plugins.icon {
			doc.insert("icons".to_owned(), json!([{ "src": icon }]));
		}

		doc.insert(
			"remotes".to_owned(),
			json!([
				{
					"type": "streamable-http",
					"url": ctx.endpoint_url,
				}
			]),
		);

		Ok(vec![GeneratedFile::bundle_json(
			"server.json",
			&Value::Object(doc),
		)?])
	}

	fn install_target(
		&self,
		ctx: &GenerateContext<'_>,
		_home_dir: Option<&Path>,
		_project_root: Option<&Path>,
		_local: bool,
	) -> Option<InstallTarget> {
		Some(InstallTarget::Instructions {
			steps: format!(
				"Publish `{}/server.json` to the Official MCP Registry:\n\
				 1. Install `mcp-publisher`\n\
				 2. Authenticate for namespace `{}`\n\
				 3. Run `mcp-publisher publish` from `{}`",
				ctx.bundle_rel_dir,
				reverse_dns_server_name(ctx),
				ctx.bundle_rel_dir,
			),
		})
	}
}

/// Generates a unified `README.md` covering setup for every supported AI
/// provider and Personal Access Token (PAT) usage.
#[derive(Debug, Default, Clone, Copy)]
pub struct GenericProvider;

impl ProviderPlugin for GenericProvider {
	fn id(&self) -> &'static str {
		"generic"
	}

	fn display_name(&self) -> &'static str {
		"Generic / Unified README"
	}

	fn description(&self) -> &'static str {
		"Unified README.md with setup instructions for all AI providers and PAT clients"
	}

	fn generate(&self, ctx: &GenerateContext<'_>) -> Result<Vec<GeneratedFile>, CodegenError> {
		Ok(vec![GeneratedFile::bundle_text(
			"README.md",
			render_unified_readme(ctx),
		)])
	}
}

fn reverse_dns_server_name(ctx: &GenerateContext<'_>) -> String {
	let slug = ctx.slug();
	let host = url::Url::parse(ctx.homepage())
		.ok()
		.and_then(|url| url.host_str().map(str::to_owned))
		.filter(|host| {
			!matches!(host.as_str(), "localhost" | "127.0.0.1" | "::1") && host.contains('.')
		});

	match host {
		Some(host) => {
			let reversed: Vec<&str> = host.split('.').rev().collect();
			format!("{}/{slug}", reversed.join("."))
		}
		None => format!("io.leptoskit/{slug}"),
	}
}

fn repository_source(url: &str) -> &'static str {
	if url.contains("gitlab.com") {
		"gitlab"
	} else if url.contains("codeberg.org") {
		"codeberg"
	} else {
		"github"
	}
}

fn render_unified_readme(ctx: &GenerateContext<'_>) -> String {
	let slug = ctx.slug();
	let endpoint = &ctx.endpoint_url;
	let cursor_link = cursor_deeplink(&slug, endpoint);
	let vscode_link = vscode_deeplink(&slug, endpoint);

	let mut out = format!(
		"# {} — AI & MCP Integration\n\n\
		 {}\n\n\
		 - **MCP Endpoint:** `{endpoint}`\n\
		 - **Protocol:** `{}` (plus backward-compatible stateless HTTP)\n\
		 - **Authentication:** `{}`\n\
		 - **Tools Published:** {}\n\n\
		 ## Quick Connect\n\n\
		 ### Claude Code\n\n\
		 ```bash\n\
		 claude mcp add --transport http {slug} {endpoint}\n\
		 ```\n\n\
		 ### Claude Desktop\n\n\
		 Double-click `{slug}.mcpb` in this directory, or add `{endpoint}` under **Settings -> \
		 Connectors -> Add custom connector**.\n\n\
		 ### ChatGPT & OpenAI Codex\n\n\
		 Add `{endpoint}` under **ChatGPT -> Settings -> Apps & Connectors**, or point Codex at \
		 this plugin directory (`plugin.json` / `mcp.json`).\n\n\
		 ### Google Gemini & Gemini CLI\n\n\
		 Install this directory as a Gemini CLI extension (`gemini-extension.json` + `GEMINI.md`) \
		 or run `leptoskit mcp install gemini`.\n\n\
		 ### Grok, Grok Bot & xAI API\n\n\
		 Add `{endpoint}` via `.grok-plugin/plugin.json` or attach it as a remote `mcp` tool in \
		 the xAI Responses API.\n\n\
		 ### Meta Muse & Muse Code\n\n\
		 Run `leptoskit mcp install muse` (merges into `~/.config/muse/settings.json`). See \
		 [`TOOLS.md`](./TOOLS.md) for every tool's access level and review class.\n\n\
		 ### Cursor\n\n\
		 - One-click link: `{cursor_link}`\n\
		 - Or run `leptoskit mcp install cursor`\n\n\
		 ### VS Code\n\n\
		 - One-click link: `{vscode_link}`\n\
		 - Or copy `.vscode/mcp.json` into your workspace.\n",
		ctx.display_name(),
		ctx.description(),
		ctx.manifest.protocol_version,
		ctx.manifest.auth_mode,
		ctx.manifest.tools.len(),
	);

	if ctx.supports_pat() {
		let _ = write!(
			out,
			"\n## Personal Access Tokens (PATs)\n\n\
			 For headless scripts, CI jobs, or clients without OAuth 2.1, create a scoped token \
			 (`pat_...`) in {} and send:\n\n\
			 ```http\n\
			 Authorization: Bearer pat_...\n\
			 ```\n",
			ctx.display_name()
		);
	}

	out
}
