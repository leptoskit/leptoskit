//! Core types and the extensible [`ProviderPlugin`] contract.

use std::path::Path;
use std::path::PathBuf;

use leptoskit_config::McpPluginsConfig;
use leptoskit_mcp::McpManifest;
use serde_json::Value;
use thiserror::Error;

/// Errors returned by plugin code generation, drift checking, or local
/// configuration installation.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum CodegenError {
	/// A requested provider ID is not registered in the [`crate::ProviderRegistry`].
	#[error("unknown MCP provider `{id}`; available providers: {available}")]
	UnknownProvider {
		/// Provider ID requested by the caller or config.
		id: String,
		/// Comma-separated list of registered provider IDs.
		available: String,
	},
	/// A provider emitted an absolute path or a path containing `..`.
	#[error("unsafe generated path `{path}` from provider `{provider}`")]
	UnsafePath {
		/// Provider ID that emitted the path.
		provider: String,
		/// The rejected path string.
		path: String,
	},
	/// A JSON serialization or deserialization step failed.
	#[error("JSON error: {0}")]
	Json(#[from] serde_json::Error),
	/// A filesystem I/O error occurred.
	#[error("I/O error at `{path}`: {source}")]
	Io {
		/// Path involved in the I/O failure.
		path: PathBuf,
		/// Underlying OS error.
		#[source]
		source: std::io::Error,
	},
	/// A ZIP compression error while building a `.mcpb` archive.
	#[error("ZIP packaging error: {0}")]
	Zip(String),
	/// A custom provider template or external generator command failed.
	#[error("custom provider `{provider}` failed: {message}")]
	CustomProvider {
		/// Custom provider ID.
		provider: String,
		/// Human-readable diagnostic message.
		message: String,
	},
	/// Merging into a local AI client's JSON config failed because the existing
	/// file is invalid or has an unexpected shape.
	#[error("cannot merge MCP config into `{path}`: {message}")]
	InstallConfig {
		/// Target client config file path.
		path: PathBuf,
		/// Reason the merge could not proceed safely.
		message: String,
	},
}

/// Where a [`GeneratedFile`] is written relative to the project root.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FileScope {
	/// Inside the unified plugin bundle directory (e.g. `integrations/<app>/...`).
	Bundle,
	/// Directly at the repository root (e.g. `.claude-plugin/marketplace.json`).
	RepoRoot,
}

/// One deterministic file produced by a [`ProviderPlugin`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct GeneratedFile {
	/// Relative output path within `scope` (never absolute, never contains `..`).
	pub path: PathBuf,
	/// Whether `path` sits inside the bundle directory or at the repository root.
	pub scope: FileScope,
	/// Exact file bytes.
	pub contents: Vec<u8>,
}

impl GeneratedFile {
	/// Creates a UTF-8 text file inside the plugin bundle directory.
	#[must_use]
	pub fn bundle_text(path: impl Into<PathBuf>, text: impl Into<String>) -> Self {
		Self {
			path: path.into(),
			scope: FileScope::Bundle,
			contents: text.into().into_bytes(),
		}
	}

	/// Creates a binary file inside the plugin bundle directory (e.g. `.mcpb`).
	#[must_use]
	pub fn bundle_bytes(path: impl Into<PathBuf>, contents: Vec<u8>) -> Self {
		Self {
			path: path.into(),
			scope: FileScope::Bundle,
			contents,
		}
	}

	/// Creates a pretty-printed JSON file (with trailing newline) inside the
	/// plugin bundle directory.
	///
	/// # Errors
	///
	/// Returns [`CodegenError::Json`] if serialization fails.
	pub fn bundle_json(path: impl Into<PathBuf>, value: &Value) -> Result<Self, CodegenError> {
		let mut text = serde_json::to_string_pretty(value)?;
		text.push('\n');
		Ok(Self::bundle_text(path, text))
	}

	/// Creates a pretty-printed JSON file (with trailing newline) at the
	/// repository root (typically a marketplace index).
	///
	/// # Errors
	///
	/// Returns [`CodegenError::Json`] if serialization fails.
	pub fn repo_root_json(path: impl Into<PathBuf>, value: &Value) -> Result<Self, CodegenError> {
		let mut text = serde_json::to_string_pretty(value)?;
		text.push('\n');
		Ok(Self {
			path: path.into(),
			scope: FileScope::RepoRoot,
			contents: text.into_bytes(),
		})
	}

	/// Creates a UTF-8 text file at the repository root.
	#[must_use]
	pub fn repo_root_text(path: impl Into<PathBuf>, text: impl Into<String>) -> Self {
		Self {
			path: path.into(),
			scope: FileScope::RepoRoot,
			contents: text.into().into_bytes(),
		}
	}

	/// Returns the file contents as UTF-8 text if valid UTF-8.
	#[must_use]
	pub fn as_str(&self) -> Option<&str> {
		std::str::from_utf8(&self.contents).ok()
	}
}

/// Validates that `path` is a safe relative path without parent traversal.
#[must_use]
pub fn is_safe_relative_path(path: &Path) -> bool {
	if path.as_os_str().is_empty() || path.is_absolute() {
		return false;
	}

	path.components().all(|component| {
		matches!(
			component,
			std::path::Component::Normal(_) | std::path::Component::CurDir
		)
	})
}

/// Input context shared across all [`ProviderPlugin`] generators.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct GenerateContext<'a> {
	/// Compiled pure-data manifest exported from the app's MCP server.
	pub manifest: &'a McpManifest,
	/// `[mcp.plugins]` metadata from `leptoskit.toml`.
	pub plugins: &'a McpPluginsConfig,
	/// Full Streamable HTTP MCP endpoint URL (e.g. `https://myapp.com/mcp`).
	pub endpoint_url: String,
	/// Site origin derived from `endpoint_url` (e.g. `https://myapp.com`).
	pub origin_url: String,
	/// Optional project root directory for resolving custom template files and
	/// external generator commands.
	pub project_root: Option<&'a Path>,
	/// Relative path from the repository root to the unified bundle directory
	/// (e.g. `./integrations/openbudget`).
	pub bundle_rel_dir: String,
	/// Whether to also emit repository-root marketplace index files.
	pub include_marketplace: bool,
}

impl<'a> GenerateContext<'a> {
	/// Builds a [`GenerateContext`] from a manifest, plugin config, and
	/// endpoint URL.
	#[must_use]
	pub fn new(
		manifest: &'a McpManifest,
		plugins: &'a McpPluginsConfig,
		endpoint_url: impl Into<String>,
	) -> Self {
		let endpoint_url = endpoint_url.into();
		let origin_url = origin_from_endpoint(&endpoint_url);
		let slug = slugify(&manifest.name);
		let out_str = plugins.out.to_string_lossy().replace('\\', "/");
		let out_trimmed = out_str.trim_start_matches("./").trim_end_matches('/');
		let bundle_rel_dir = if out_trimmed.is_empty() {
			format!("./{slug}")
		} else {
			format!("./{out_trimmed}/{slug}")
		};

		Self {
			manifest,
			plugins,
			endpoint_url,
			origin_url,
			project_root: None,
			bundle_rel_dir,
			include_marketplace: plugins.marketplace,
		}
	}

	/// Sets the project root directory (used by custom templates and commands).
	#[must_use]
	pub const fn with_project_root(mut self, root: &'a Path) -> Self {
		self.project_root = Some(root);
		self
	}

	/// Overrides whether repository-root marketplace files are emitted.
	#[must_use]
	pub const fn with_marketplace(mut self, include: bool) -> Self {
		self.include_marketplace = include;
		self
	}

	/// Overrides the relative bundle directory path (e.g. `./integrations/app`).
	#[must_use]
	pub fn with_bundle_rel_dir(mut self, rel: impl Into<String>) -> Self {
		self.bundle_rel_dir = rel.into();
		self
	}

	/// Lowercase URL/filesystem-safe slug for the application.
	#[must_use]
	pub fn slug(&self) -> String {
		slugify(&self.manifest.name)
	}

	/// Human-readable server title.
	#[must_use]
	pub fn display_name(&self) -> &str {
		if self.manifest.title.trim().is_empty() {
			&self.manifest.name
		} else {
			&self.manifest.title
		}
	}

	/// Short description for manifests and marketplace listings.
	#[must_use]
	pub fn description(&self) -> String {
		self.manifest
			.description
			.as_deref()
			.filter(|text| !text.trim().is_empty())
			.map_or_else(
				|| {
					format!(
						"{} Model Context Protocol integration.",
						self.display_name()
					)
				},
				str::to_owned,
			)
	}

	/// Homepage URL, falling back to `origin_url` when configured homepage is absent.
	#[must_use]
	pub fn homepage(&self) -> &str {
		self.plugins
			.homepage
			.as_deref()
			.unwrap_or(self.origin_url.as_str())
	}

	/// Skill directory slug derived from the configured [`leptoskit_mcp::Guide`]
	/// or `<slug>-guide`.
	#[must_use]
	pub fn skill_slug(&self) -> String {
		self.manifest
			.guide
			.as_ref()
			.map_or_else(|| format!("{}-guide", self.slug()), |g| slugify(&g.name))
	}

	/// True when the server accepts Personal Access Tokens (`pat` or `idp_and_pat`).
	#[must_use]
	pub fn supports_pat(&self) -> bool {
		matches!(self.manifest.auth_mode.as_str(), "pat" | "idp_and_pat")
	}

	/// True when the server uses OAuth 2.1 (`auto`, `idp`, or `idp_and_pat`).
	#[must_use]
	pub fn supports_oauth(&self) -> bool {
		matches!(
			self.manifest.auth_mode.as_str(),
			"auto" | "idp" | "idp_and_pat"
		)
	}
}

/// How `leptoskit mcp install <provider>` installs this server into a client.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum InstallTarget {
	/// Merge `entry` into a JSON file at `config_path` under `root_key[server_key]`,
	/// preserving every existing unrelated key.
	JsonConfigMerge {
		/// Destination JSON file path.
		config_path: PathBuf,
		/// Top-level JSON object key (e.g. `"mcpServers"` or `"servers"`).
		root_key: String,
		/// Server key inside `root_key` (typically the app slug).
		server_key: String,
		/// JSON object entry written for this server.
		entry: Value,
		/// Optional follow-up note displayed after merging.
		note: Option<String>,
	},
	/// Print a clickable deeplink (e.g. `cursor://...` or `vscode:mcp/install?...`)
	/// plus manual fallback instructions.
	Deeplink {
		/// One-click install URL.
		url: String,
		/// Manual setup instructions for headless environments.
		instructions: String,
	},
	/// Print manual setup steps (for hosted web connectors like `ChatGPT` / Grok).
	Instructions {
		/// Markdown / plain-text setup guide.
		steps: String,
	},
}

/// Extensible plugin contract implemented by built-in providers and custom
/// third-party AI platform integrations.
pub trait ProviderPlugin: Send + Sync {
	/// Unique lowercase provider identifier (e.g. `"claude"`, `"muse"`, `"acme"`).
	fn id(&self) -> &str;

	/// Human-readable provider display name (e.g. `"Claude Code"`, `"Meta Muse"`).
	fn display_name(&self) -> &str;

	/// Short one-line description shown by `leptoskit mcp plugin list`.
	fn description(&self) -> &str;

	/// Generates all bundle and optional repo-root files for this provider.
	///
	/// # Errors
	///
	/// Returns [`CodegenError`] if serialization, packaging, or a custom
	/// template/command fails.
	fn generate(&self, ctx: &GenerateContext<'_>) -> Result<Vec<GeneratedFile>, CodegenError>;

	/// Optional local installation strategy for `leptoskit mcp install <id>`.
	fn install_target(
		&self,
		_ctx: &GenerateContext<'_>,
		_home_dir: Option<&Path>,
		_project_root: Option<&Path>,
		_local: bool,
	) -> Option<InstallTarget> {
		None
	}
}

/// Extracts `scheme://host[:port]` from a full endpoint URL.
#[must_use]
pub fn origin_from_endpoint(endpoint: &str) -> String {
	url::Url::parse(endpoint).map_or_else(
		|_| endpoint.trim_end_matches('/').to_owned(),
		|parsed| parsed.origin().ascii_serialization(),
	)
}

/// Normalizes an identifier into a lowercase kebab-case slug.
#[must_use]
pub fn slugify(input: &str) -> String {
	let mut out = String::with_capacity(input.len());
	let mut prev_dash = true;

	for ch in input.chars() {
		if ch.is_ascii_alphanumeric() {
			out.push(ch.to_ascii_lowercase());
			prev_dash = false;
		} else if !prev_dash {
			out.push('-');

			prev_dash = true;
		}
	}

	let trimmed = out.trim_end_matches('-');

	if trimmed.is_empty() {
		"app".to_owned()
	} else {
		trimmed.to_owned()
	}
}
