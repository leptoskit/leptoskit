//! Safe local JSON configuration merger for `leptoskit mcp install`.
//!
//! Creates missing parent directories and files, preserves every existing
//! unrelated key and sibling MCP server entry, and refuses to overwrite files
//! that do not parse as a JSON object.

use std::path::Path;
use std::path::PathBuf;

use serde_json::Map;
use serde_json::Value;

use crate::types::CodegenError;

/// Result of merging an MCP server entry into a local AI client's JSON file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeOutcome {
	/// Target config path on disk.
	pub path: PathBuf,
	/// True when the target file did not exist beforehand.
	pub created: bool,
	/// True when the merged JSON differs from what was already on disk.
	pub changed: bool,
	/// Pretty-printed JSON that was (or would be, in `--dry-run`) written.
	pub rendered: String,
}

/// Safely merges `entry` into `path` at `root_key[server_key]`.
///
/// When `dry_run` is `true`, computes and returns the merged JSON without
/// touching the filesystem.
///
/// # Errors
///
/// Returns [`CodegenError::InstallConfig`] if an existing file is invalid JSON
/// or `root_key` is not a JSON object, or [`CodegenError::Io`] on filesystem
/// errors.
pub fn merge_json_mcp_config(
	path: &Path,
	root_key: &str,
	server_key: &str,
	entry: &Value,
	dry_run: bool,
) -> Result<MergeOutcome, CodegenError> {
	let ExistingConfig {
		raw: existing_raw,
		mut root_obj,
		created,
	} = read_existing_object(path)?;

	let servers_value = root_obj
		.entry(root_key.to_owned())
		.or_insert_with(|| Value::Object(Map::new()));
	let Some(servers_map) = servers_value.as_object_mut() else {
		return Err(CodegenError::InstallConfig {
			path: path.to_path_buf(),
			message: format!("expected `{root_key}` to be a JSON object"),
		});
	};
	servers_map.insert(server_key.to_owned(), entry.clone());

	let mut rendered = serde_json::to_string_pretty(&Value::Object(root_obj))?;
	rendered.push('\n');
	let changed = existing_raw.as_deref() != Some(rendered.as_str());

	if !dry_run && changed {
		if let Some(parent) = path.parent()
			&& !parent.as_os_str().is_empty()
		{
			std::fs::create_dir_all(parent).map_err(|source| CodegenError::Io {
				path: parent.to_path_buf(),
				source,
			})?;
		}
		std::fs::write(path, rendered.as_bytes()).map_err(|source| CodegenError::Io {
			path: path.to_path_buf(),
			source,
		})?;
	}

	Ok(MergeOutcome {
		path: path.to_path_buf(),
		created,
		changed,
		rendered,
	})
}

struct ExistingConfig {
	raw: Option<String>,
	root_obj: Map<String, Value>,
	created: bool,
}

fn read_existing_object(path: &Path) -> Result<ExistingConfig, CodegenError> {
	match std::fs::read_to_string(path) {
		Ok(raw) => {
			if raw.trim().is_empty() {
				return Ok(ExistingConfig {
					raw: Some(raw),
					root_obj: Map::new(),
					created: false,
				});
			}

			let parsed: Value =
				serde_json::from_str(&raw).map_err(|err| CodegenError::InstallConfig {
					path: path.to_path_buf(),
					message: format!("existing file is not valid JSON: {err}"),
				})?;
			let Value::Object(root_obj) = parsed else {
				return Err(CodegenError::InstallConfig {
					path: path.to_path_buf(),
					message: "top-level JSON value must be an object".to_owned(),
				});
			};
			Ok(ExistingConfig {
				raw: Some(raw),
				root_obj,
				created: false,
			})
		}
		Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(ExistingConfig {
			raw: None,
			root_obj: Map::new(),
			created: true,
		}),

		Err(source) => Err(CodegenError::Io {
			path: path.to_path_buf(),
			source,
		}),
	}
}

#[cfg(test)]
mod tests {
	use serde_json::json;

	use super::*;

	#[test]
	fn merge_preserves_existing_keys_and_siblings() {
		let dir = tempfile::tempdir().unwrap();
		let config = dir.path().join("nested").join("settings.json");
		std::fs::create_dir_all(config.parent().unwrap()).unwrap();
		std::fs::write(
			&config,
			r#"{
  "theme": "dark",
  "mcpServers": {
    "other": { "url": "https://other.example/mcp" }
  }
}"#,
		)
		.unwrap();

		let entry = json!({ "type": "http", "url": "https://budget.example/mcp" });
		let outcome =
			merge_json_mcp_config(&config, "mcpServers", "openbudget", &entry, false).unwrap();
		assert!(!outcome.created);
		assert!(outcome.changed);

		let saved: Value =
			serde_json::from_str(&std::fs::read_to_string(&config).unwrap()).unwrap();
		assert_eq!(saved["theme"], "dark");
		assert_eq!(
			saved["mcpServers"]["other"]["url"],
			"https://other.example/mcp"
		);
		assert_eq!(
			saved["mcpServers"]["openbudget"]["url"],
			"https://budget.example/mcp"
		);

		// Second merge with identical entry reports unchanged.
		let second =
			merge_json_mcp_config(&config, "mcpServers", "openbudget", &entry, false).unwrap();
		assert!(!second.changed);
	}

	#[test]
	fn merge_refuses_corrupted_json_without_overwriting() {
		let dir = tempfile::tempdir().unwrap();
		let config = dir.path().join("settings.json");
		std::fs::write(&config, "{ invalid json").unwrap();

		let err = merge_json_mcp_config(
			&config,
			"mcpServers",
			"openbudget",
			&json!({ "url": "https://budget.example/mcp" }),
			false,
		)
		.unwrap_err();
		assert!(matches!(err, CodegenError::InstallConfig { .. }));
		assert_eq!(std::fs::read_to_string(&config).unwrap(), "{ invalid json");
	}
}
