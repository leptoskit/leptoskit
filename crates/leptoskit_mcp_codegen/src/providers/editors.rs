//! Editor integrations: Cursor (`cursor`) and VS Code (`vscode`), including
//! one-click install deeplink builders.

use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::Map;
use serde_json::Value;
use serde_json::json;

use crate::providers::insert_common_metadata;
use crate::types::CodegenError;
use crate::types::GenerateContext;
use crate::types::GeneratedFile;
use crate::types::InstallTarget;
use crate::types::ProviderPlugin;

/// Builds a one-click Cursor MCP install deeplink
/// (`cursor://anysphere.cursor-mcp/mcp/install?...`).
#[must_use]
pub fn cursor_deeplink(server_name: &str, endpoint_url: &str) -> String {
	let config_json = json!({ "url": endpoint_url }).to_string();
	let encoded_config = STANDARD.encode(config_json.as_bytes());
	let mut serializer = url::form_urlencoded::Serializer::new(String::new());
	serializer.append_pair("name", server_name);
	serializer.append_pair("config", &encoded_config);
	format!(
		"cursor://anysphere.cursor-mcp/mcp/install?{}",
		serializer.finish()
	)
}

/// Builds a one-click VS Code MCP install deeplink
/// (`vscode:mcp/install?<percent-encoded JSON>`).
#[must_use]
pub fn vscode_deeplink(server_name: &str, endpoint_url: &str) -> String {
	let payload = json!({
		"name": server_name,
		"type": "http",
		"url": endpoint_url,
	})
	.to_string();
	let encoded = percent_encode_uri_component(&payload);
	format!("vscode:mcp/install?{encoded}")
}

/// Generates `.cursor-plugin/plugin.json` and `.cursor/mcp.json`.
#[derive(Debug, Default, Clone, Copy)]
pub struct CursorProvider;

impl ProviderPlugin for CursorProvider {
	fn id(&self) -> &'static str {
		"cursor"
	}

	fn display_name(&self) -> &'static str {
		"Cursor"
	}

	fn description(&self) -> &'static str {
		"Cursor plugin (.cursor-plugin/plugin.json, .cursor/mcp.json) and cursor:// install deeplink"
	}

	fn generate(&self, ctx: &GenerateContext<'_>) -> Result<Vec<GeneratedFile>, CodegenError> {
		let slug = ctx.slug();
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
			Value::String("./.cursor/mcp.json".to_owned()),
		);

		plugin.insert("skills".to_owned(), Value::String("./skills/".to_owned()));

		let mcp_json = json!({
			"mcpServers": {
				slug: {
					"url": ctx.endpoint_url,
				}
			}
		});

		Ok(vec![
			GeneratedFile::bundle_json(".cursor-plugin/plugin.json", &Value::Object(plugin))?,
			GeneratedFile::bundle_json(".cursor/mcp.json", &mcp_json)?,
		])
	}

	fn install_target(
		&self,
		ctx: &GenerateContext<'_>,
		home_dir: Option<&Path>,
		project_root: Option<&Path>,
		local: bool,
	) -> Option<InstallTarget> {
		let deeplink = cursor_deeplink(&ctx.slug(), &ctx.endpoint_url);
		let config_path = if local {
			project_root
				.unwrap_or_else(|| Path::new("."))
				.join(".cursor/mcp.json")
		} else {
			home_dir?.join(".cursor/mcp.json")
		};

		Some(InstallTarget::JsonConfigMerge {
			config_path,
			root_key: "mcpServers".to_owned(),
			server_key: ctx.slug(),
			entry: json!({
				"url": ctx.endpoint_url,
			}),
			note: Some(format!("One-click Cursor deeplink: {deeplink}")),
		})
	}
}

/// Generates `.vscode/mcp.json` and `vscode:mcp/install` deeplinks.
#[derive(Debug, Default, Clone, Copy)]
pub struct VsCodeProvider;

impl ProviderPlugin for VsCodeProvider {
	fn id(&self) -> &'static str {
		"vscode"
	}

	fn display_name(&self) -> &'static str {
		"VS Code"
	}

	fn description(&self) -> &'static str {
		"VS Code MCP configuration (.vscode/mcp.json) and vscode:mcp/install deeplink"
	}

	fn generate(&self, ctx: &GenerateContext<'_>) -> Result<Vec<GeneratedFile>, CodegenError> {
		let mcp_json = json!({
			"servers": {
				ctx.slug(): {
					"type": "http",
					"url": ctx.endpoint_url,
				}
			}
		});
		Ok(vec![GeneratedFile::bundle_json(
			".vscode/mcp.json",
			&mcp_json,
		)?])
	}

	fn install_target(
		&self,
		ctx: &GenerateContext<'_>,
		home_dir: Option<&Path>,
		project_root: Option<&Path>,
		local: bool,
	) -> Option<InstallTarget> {
		let deeplink = vscode_deeplink(&ctx.slug(), &ctx.endpoint_url);
		let config_path = if local {
			project_root
				.unwrap_or_else(|| Path::new("."))
				.join(".vscode/mcp.json")
		} else {
			vscode_user_mcp_path(home_dir)?
		};

		Some(InstallTarget::JsonConfigMerge {
			config_path,
			root_key: "servers".to_owned(),
			server_key: ctx.slug(),
			entry: json!({
				"type": "http",
				"url": ctx.endpoint_url,
			}),
			note: Some(format!("One-click VS Code deeplink: {deeplink}")),
		})
	}
}

fn vscode_user_mcp_path(home_dir: Option<&Path>) -> Option<std::path::PathBuf> {
	let home = home_dir?;

	if cfg!(target_os = "macos") {
		Some(home.join("Library/Application Support/Code/User/mcp.json"))
	} else if cfg!(target_os = "windows") {
		Some(home.join("AppData/Roaming/Code/User/mcp.json"))
	} else {
		Some(home.join(".config/Code/User/mcp.json"))
	}
}

fn percent_encode_uri_component(input: &str) -> String {
	let mut out = String::with_capacity(input.len() * 2);

	for byte in input.bytes() {
		if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
			out.push(char::from(byte));
		} else {
			use std::fmt::Write as _;
			let _ = write!(out, "%{byte:02X}");
		}
	}

	out
}
