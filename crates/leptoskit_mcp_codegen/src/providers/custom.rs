//! Extensible adapter turning `[mcp.plugins.custom.<id>]` entries from
//! `leptoskit.toml` into first-class [`ProviderPlugin`] instances.
//!
//! Supports three customization modes:
//! 1. **External generator command** (`command = [...]`): receives the spec
//!    payload JSON on stdin and prints a JSON map of `{ "rel/path": "..." }`
//!    (or `{ "files": [{ "path", "content", "scope" }] }`) on stdout.
//! 2. **Template file** (`template = "..."`): interpolates `{{...}}`
//!    placeholders and writes to `manifest_path`.
//! 3. **Declarative JSON manifest**: writes a clean JSON manifest merging
//!    server metadata with `[mcp.plugins.custom.<id>.options]`.

use std::io::Write as _;
use std::path::PathBuf;
use std::process::Command;
use std::process::Stdio;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use leptoskit_config::CustomMcpPluginConfig;
use serde_json::Map;
use serde_json::Value;
use serde_json::json;

use crate::providers::insert_common_metadata;
use crate::providers::one_line;
use crate::types::CodegenError;
use crate::types::FileScope;
use crate::types::GenerateContext;
use crate::types::GeneratedFile;
use crate::types::ProviderPlugin;
use crate::types::is_safe_relative_path;

/// A [`ProviderPlugin`] backed by a `[mcp.plugins.custom.<id>]` table in
/// `leptoskit.toml`.
#[derive(Debug, Clone)]
pub struct CustomConfigProvider {
	id: String,
	display_name: String,
	description: String,
	config: CustomMcpPluginConfig,
}

impl CustomConfigProvider {
	/// Builds a custom provider from its configured ID and TOML settings.
	#[must_use]
	pub fn new(id: impl Into<String>, config: CustomMcpPluginConfig) -> Self {
		let id = id.into();
		let display_name = config.name.clone().unwrap_or_else(|| id.clone());
		let mode = if config.command.is_some() {
			"external command generator"
		} else if config.template.is_some() {
			"template generator"
		} else {
			"declarative manifest generator"
		};

		let description = format!("Custom provider `{id}` ({mode})");
		Self {
			id,
			display_name,
			description,
			config,
		}
	}

	fn default_manifest_path(&self) -> PathBuf {
		self.config
			.manifest_path
			.clone()
			.unwrap_or_else(|| PathBuf::from(format!(".{}-plugin/plugin.json", self.id)))
	}

	fn run_external_command(
		&self,
		ctx: &GenerateContext<'_>,
		cmd: &[String],
	) -> Result<Vec<GeneratedFile>, CodegenError> {
		let Some((program, args)) = cmd.split_first() else {
			return Err(CodegenError::CustomProvider {
				provider: self.id.clone(),
				message: "command list cannot be empty".to_owned(),
			});
		};

		let payload = json!({
			"id": self.id,
			"name": self.display_name,
			"endpointUrl": ctx.endpoint_url,
			"originUrl": ctx.origin_url,
			"bundleRelDir": ctx.bundle_rel_dir,
			"includeMarketplace": ctx.include_marketplace,
			"manifest": ctx.manifest,
			"options": toml_table_to_json(&self.config.options),
		});
		let stdin_bytes = serde_json::to_vec(&payload)?;

		let mut command = Command::new(program);
		command
			.args(args)
			.stdin(Stdio::piped())
			.stdout(Stdio::piped())
			.stderr(Stdio::piped());

		if let Some(root) = ctx.project_root {
			command.current_dir(root);
		}

		let mut child = command
			.spawn()
			.map_err(|err| CodegenError::CustomProvider {
				provider: self.id.clone(),
				message: format!("failed to launch `{program}`: {err}"),
			})?;

		if let Some(mut stdin) = child.stdin.take() {
			stdin
				.write_all(&stdin_bytes)
				.map_err(|err| CodegenError::CustomProvider {
					provider: self.id.clone(),
					message: format!("failed writing manifest JSON to `{program}` stdin: {err}"),
				})?;
		}

		let output = child
			.wait_with_output()
			.map_err(|err| CodegenError::CustomProvider {
				provider: self.id.clone(),
				message: format!("waiting on `{program}` failed: {err}"),
			})?;

		if !output.status.success() {
			let stderr = String::from_utf8_lossy(&output.stderr);
			return Err(CodegenError::CustomProvider {
				provider: self.id.clone(),
				message: format!(
					"`{program}` exited with {}: {}",
					output.status,
					stderr.trim()
				),
			});
		}

		parse_command_output(&self.id, &output.stdout)
	}

	fn render_template(
		&self,
		ctx: &GenerateContext<'_>,
		template_rel: &PathBuf,
	) -> Result<Vec<GeneratedFile>, CodegenError> {
		let template_path = ctx
			.project_root
			.map_or_else(|| template_rel.clone(), |root| root.join(template_rel));
		let raw = std::fs::read_to_string(&template_path).map_err(|source| CodegenError::Io {
			path: template_path,
			source,
		})?;
		let rendered = interpolate_template(&self.id, &self.config, ctx, &raw)?;
		Ok(vec![GeneratedFile::bundle_text(
			self.default_manifest_path(),
			rendered,
		)])
	}

	fn render_declarative(
		&self,
		ctx: &GenerateContext<'_>,
	) -> Result<Vec<GeneratedFile>, CodegenError> {
		let tools: Vec<Value> = ctx
			.manifest
			.tools
			.iter()
			.map(|tool| {
				json!({
					"name": tool.name,
					"description": one_line(&tool.description),
					"scopes": tool.scopes,
					"reviewClass": tool.review_class.display_label(),
				})
			})
			.collect();

		let mut doc = Map::new();
		doc.insert("provider".to_owned(), Value::String(self.id.clone()));
		doc.insert("name".to_owned(), Value::String(ctx.slug()));
		doc.insert(
			"title".to_owned(),
			Value::String(ctx.display_name().to_owned()),
		);
		doc.insert(
			"version".to_owned(),
			Value::String(ctx.manifest.version.clone()),
		);
		doc.insert("description".to_owned(), Value::String(ctx.description()));
		insert_common_metadata(&mut doc, ctx);
		doc.insert(
			"endpoint".to_owned(),
			Value::String(ctx.endpoint_url.clone()),
		);
		doc.insert(
			"protocolVersion".to_owned(),
			Value::String(ctx.manifest.protocol_version.clone()),
		);
		doc.insert(
			"authMode".to_owned(),
			Value::String(ctx.manifest.auth_mode.clone()),
		);
		doc.insert("tools".to_owned(), Value::Array(tools));

		if !self.config.options.is_empty() {
			doc.insert(
				"options".to_owned(),
				toml_table_to_json(&self.config.options),
			);
		}

		Ok(vec![GeneratedFile::bundle_json(
			self.default_manifest_path(),
			&Value::Object(doc),
		)?])
	}
}

impl ProviderPlugin for CustomConfigProvider {
	fn id(&self) -> &str {
		&self.id
	}

	fn display_name(&self) -> &str {
		&self.display_name
	}

	fn description(&self) -> &str {
		&self.description
	}

	fn generate(&self, ctx: &GenerateContext<'_>) -> Result<Vec<GeneratedFile>, CodegenError> {
		if let Some(cmd) = &self.config.command {
			return self.run_external_command(ctx, cmd);
		}

		if let Some(template) = &self.config.template {
			return self.render_template(ctx, template);
		}

		self.render_declarative(ctx)
	}
}

fn parse_command_output(
	provider_id: &str,
	stdout: &[u8],
) -> Result<Vec<GeneratedFile>, CodegenError> {
	let parsed: Value =
		serde_json::from_slice(stdout).map_err(|err| CodegenError::CustomProvider {
			provider: provider_id.to_owned(),
			message: format!("external command stdout is not valid JSON: {err}"),
		})?;
	let Some(obj) = parsed.as_object() else {
		return Err(CodegenError::CustomProvider {
			provider: provider_id.to_owned(),
			message: "external command stdout must be a JSON object".to_owned(),
		});
	};

	if let Some(files_val) = obj.get("files").and_then(Value::as_array) {
		return parse_files_array(provider_id, files_val);
	}

	let mut files = Vec::with_capacity(obj.len());

	for (path_str, content_val) in obj {
		let path = PathBuf::from(path_str);

		if !is_safe_relative_path(&path) {
			return Err(CodegenError::UnsafePath {
				provider: provider_id.to_owned(),
				path: path_str.clone(),
			});
		}

		let bytes = decode_file_payload(provider_id, path_str, content_val)?;
		files.push(GeneratedFile::bundle_bytes(path, bytes));
	}

	Ok(files)
}

fn parse_files_array(
	provider_id: &str,
	entries: &[Value],
) -> Result<Vec<GeneratedFile>, CodegenError> {
	let mut files = Vec::with_capacity(entries.len());

	for entry in entries {
		let Some(obj) = entry.as_object() else {
			return Err(CodegenError::CustomProvider {
				provider: provider_id.to_owned(),
				message: "each item in `files` must be an object".to_owned(),
			});
		};
		let Some(path_str) = obj.get("path").and_then(Value::as_str) else {
			return Err(CodegenError::CustomProvider {
				provider: provider_id.to_owned(),
				message: "each item in `files` must have a string `path`".to_owned(),
			});
		};
		let path = PathBuf::from(path_str);

		if !is_safe_relative_path(&path) {
			return Err(CodegenError::UnsafePath {
				provider: provider_id.to_owned(),
				path: path_str.to_owned(),
			});
		}

		let scope = match obj.get("scope").and_then(Value::as_str) {
			None | Some("bundle") => FileScope::Bundle,
			Some("repo_root" | "repoRoot") => FileScope::RepoRoot,
			Some(other) => {
				return Err(CodegenError::CustomProvider {
					provider: provider_id.to_owned(),
					message: format!(
						"unknown file scope `{other}`; expected `bundle` or `repo_root`"
					),
				});
			}
		};

		let payload = obj.get("content").unwrap_or(&Value::Null);
		let contents = decode_file_payload(provider_id, path_str, payload)?;
		files.push(GeneratedFile {
			path,
			scope,
			contents,
		});
	}

	Ok(files)
}

fn decode_file_payload(
	provider_id: &str,
	path: &str,
	value: &Value,
) -> Result<Vec<u8>, CodegenError> {
	if let Some(text) = value.as_str() {
		return Ok(text.as_bytes().to_vec());
	}

	if let Some(b64) = value.get("base64").and_then(Value::as_str) {
		return STANDARD
			.decode(b64)
			.map_err(|err| CodegenError::CustomProvider {
				provider: provider_id.to_owned(),
				message: format!("invalid base64 payload for `{path}`: {err}"),
			});
	}

	Err(CodegenError::CustomProvider {
		provider: provider_id.to_owned(),
		message: format!("content for `{path}` must be a string or `{{\"base64\": \"...\"}}`"),
	})
}

fn interpolate_template(
	provider_id: &str,
	config: &CustomMcpPluginConfig,
	ctx: &GenerateContext<'_>,
	template: &str,
) -> Result<String, CodegenError> {
	let tools_json = serde_json::to_string_pretty(&ctx.manifest.tools)?;
	let manifest_json = serde_json::to_string_pretty(ctx.manifest)?;
	let mut out = template
		.replace("{{id}}", provider_id)
		.replace("{{name}}", &ctx.manifest.name)
		.replace("{{slug}}", &ctx.slug())
		.replace("{{title}}", ctx.display_name())
		.replace("{{version}}", &ctx.manifest.version)
		.replace("{{description}}", &ctx.description())
		.replace("{{endpoint}}", &ctx.endpoint_url)
		.replace("{{origin}}", &ctx.origin_url)
		.replace("{{homepage}}", ctx.homepage())
		.replace(
			"{{repository}}",
			ctx.plugins.repository.as_deref().unwrap_or(""),
		)
		.replace("{{license}}", ctx.plugins.license.as_deref().unwrap_or(""))
		.replace("{{tools_json}}", &tools_json)
		.replace("{{manifest_json}}", &manifest_json);

	for (key, value) in &config.options {
		let placeholder = format!("{{{{option.{key}}}}}");

		let rendered = match value {
			toml::Value::String(text) => text.clone(),
			other => other.to_string(),
		};

		out = out.replace(&placeholder, &rendered);
	}

	Ok(out)
}

fn toml_table_to_json(table: &toml::Table) -> Value {
	serde_json::to_value(table).unwrap_or(Value::Object(Map::new()))
}
