//! `leptoskit mcp enable`: adds `[mcp]` and recommended `[auth.idp]` OAuth 2.1
//! settings to `leptoskit.toml` while preserving existing comments and layout.

use std::path::Path;

use anyhow::Context;
use anyhow::Result;
use leptoskit_config::CONFIG_FILE;
use leptoskit_config::McpAuthMode;
use leptoskit_config::McpExpose;
use toml_edit::DocumentMut;
use toml_edit::Item;
use toml_edit::Table;
use toml_edit::value;

use crate::ui;

/// Summary of edits applied to `leptoskit.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct EnableResult {
	pub mcp_added: bool,
	pub idp_updated: bool,
	pub rendered: String,
}

/// Applies `[mcp]` enablement to `leptoskit.toml` in `project_root`.
pub(super) fn run_enable(
	project_root: &Path,
	expose: McpExpose,
	auth: McpAuthMode,
	dry_run: bool,
) -> Result<()> {
	let path = project_root.join(CONFIG_FILE);
	let raw = std::fs::read_to_string(&path)
		.with_context(|| format!("could not read {}", path.display()))?;
	let result = apply_enable_toml(&raw, expose, auth)?;

	if dry_run {
		print!("{}", result.rendered);

		return Ok(());
	}

	if result.mcp_added || result.idp_updated {
		std::fs::write(&path, &result.rendered)
			.with_context(|| format!("could not write {}", path.display()))?;
		ui::success(format!("updated {}", path.display()));
	} else {
		ui::skipped(format!("{} already has [mcp] configured", path.display()));
	}

	ui::hint(
		"Cargo.toml",
		"enable the `mcp` feature on `leptoskit` (plus `server` / `db-sqlite` or `db-postgres`)",
	);
	ui::hint(
		"server",
		"annotate tools with `#[leptoskit::mcp::tool]` and mount `mcp::Server::from_rpc(&rpc)`",
	);
	ui::hint("verify", "leptoskit mcp doctor");
	Ok(())
}

/// Pure TOML transformation used by [`run_enable`] and unit tests.
pub(super) fn apply_enable_toml(
	raw: &str,
	expose: McpExpose,
	auth: McpAuthMode,
) -> Result<EnableResult> {
	let mut doc: DocumentMut = raw.parse().context("parsing leptoskit.toml")?;
	let mut mcp_added = false;
	let mut idp_updated = false;

	if !doc.contains_key("mcp") {
		let mut mcp = Table::new();
		mcp.insert("path", value("/mcp"));
		mcp.insert("expose", value(expose.as_str()));
		mcp.insert("auth", value(auth_mode_str(auth)));
		doc.insert("mcp", Item::Table(mcp));
		mcp_added = true;
	}

	if auth.uses_idp()
		&& let Some(auth_table) = doc.get_mut("auth").and_then(Item::as_table_mut)
	{
		if !auth_table.contains_key("idp") {
			let mut idp = Table::new();
			idp.insert("client_documents", value(true));
			idp.insert("dynamic_registration", value(true));
			auth_table.insert("idp", Item::Table(idp));
			idp_updated = true;
		} else if let Some(idp_table) = auth_table.get_mut("idp").and_then(Item::as_table_mut) {
			if !idp_table.contains_key("client_documents") {
				idp_table.insert("client_documents", value(true));
				idp_updated = true;
			}

			if !idp_table.contains_key("dynamic_registration") {
				idp_table.insert("dynamic_registration", value(true));
				idp_updated = true;
			}
		}
	}

	let rendered = doc.to_string();
	// Sanity-check that the result parses back cleanly as LeptoskitConfig.
	let _: leptoskit_config::LeptoskitConfig =
		toml::from_str(&rendered).context("validating updated leptoskit.toml")?;

	Ok(EnableResult {
		mcp_added,
		idp_updated,
		rendered,
	})
}

const fn auth_mode_str(auth: McpAuthMode) -> &'static str {
	match auth {
		McpAuthMode::Auto => "auto",
		McpAuthMode::Idp => "idp",
		McpAuthMode::Pat => "pat",
		McpAuthMode::IdpAndPat => "idp_and_pat",
		McpAuthMode::Bearer => "bearer",
		McpAuthMode::None => "none",
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn enable_adds_mcp_and_enables_idp_cimd_and_dcr() {
		let input = r#"# App config
[app]
name = "demo"

[auth]
origin = "https://demo.example"
"#;
		let result =
			apply_enable_toml(input, McpExpose::Annotated, McpAuthMode::IdpAndPat).unwrap();
		assert!(result.mcp_added);
		assert!(result.idp_updated);
		assert!(result.rendered.contains("# App config"));
		assert!(result.rendered.contains("[mcp]"));
		assert!(result.rendered.contains("expose = \"annotated\""));
		assert!(result.rendered.contains("auth = \"idp_and_pat\""));

		assert!(result.rendered.contains("client_documents = true"));
		assert!(result.rendered.contains("dynamic_registration = true"));

		// Second invocation is idempotent.
		let second = apply_enable_toml(
			&result.rendered,
			McpExpose::Annotated,
			McpAuthMode::IdpAndPat,
		)
		.unwrap();
		assert!(!second.mcp_added);
		assert!(!second.idp_updated);
	}
}
