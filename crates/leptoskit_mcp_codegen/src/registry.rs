//! Extensible [`ProviderRegistry`] coordinating built-in, TOML-configured,
//! and programmatic Rust [`ProviderPlugin`] implementations.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::path::PathBuf;

use leptoskit_config::CustomMcpPluginConfig;
use leptoskit_config::McpPluginsConfig;

use crate::providers::ChatGptProvider;
use crate::providers::ClaudeDesktopProvider;
use crate::providers::ClaudeProvider;
use crate::providers::CursorProvider;
use crate::providers::CustomConfigProvider;
use crate::providers::GeminiProvider;
use crate::providers::GenericProvider;
use crate::providers::GrokProvider;
use crate::providers::MuseProvider;
use crate::providers::RegistryProvider;
use crate::providers::VsCodeProvider;
use crate::types::CodegenError;
use crate::types::FileScope;
use crate::types::GenerateContext;
use crate::types::GeneratedFile;
use crate::types::ProviderPlugin;
use crate::types::is_safe_relative_path;

/// Built-in provider IDs registered by [`ProviderRegistry::with_builtins`].
pub const BUILTIN_PROVIDER_IDS: &[&str] = &[
	"claude",
	"claude-desktop",
	"chatgpt",
	"gemini",
	"grok",
	"muse",
	"cursor",
	"vscode",
	"registry",
	"generic",
];

/// Registry of MCP provider plugins.
///
/// Ships with every built-in provider via [`Self::with_builtins`], loads
/// user-defined `[mcp.plugins.custom.<id>]` providers via
/// [`Self::register_from_config`], and accepts arbitrary Rust
/// [`ProviderPlugin`] implementations via [`Self::register`].
#[derive(Default)]
pub struct ProviderRegistry {
	providers: BTreeMap<String, Box<dyn ProviderPlugin>>,
}

impl std::fmt::Debug for ProviderRegistry {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		let ids: Vec<&str> = self.providers.keys().map(String::as_str).collect();
		f.debug_struct("ProviderRegistry")
			.field("providers", &ids)
			.finish()
	}
}

impl ProviderRegistry {
	/// Creates an empty registry with no built-in providers.
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	/// Creates a registry populated with every built-in AI provider plugin.
	#[must_use]
	pub fn with_builtins() -> Self {
		let mut registry = Self::new();
		registry.register(Box::new(ClaudeProvider));
		registry.register(Box::new(ClaudeDesktopProvider));
		registry.register(Box::new(ChatGptProvider));
		registry.register(Box::new(GeminiProvider));
		registry.register(Box::new(GrokProvider));
		registry.register(Box::new(MuseProvider));
		registry.register(Box::new(CursorProvider));

		registry.register(Box::new(VsCodeProvider));
		registry.register(Box::new(RegistryProvider));
		registry.register(Box::new(GenericProvider));
		registry
	}

	/// Registers a [`ProviderPlugin`]. If another plugin with the same `id()`
	/// already exists, it is replaced — allowing apps to override built-in
	/// templates cleanly.
	pub fn register(&mut self, plugin: Box<dyn ProviderPlugin>) -> &mut Self {
		let id = plugin.id().to_owned();
		self.providers.insert(id, plugin);
		self
	}

	/// Registers one `[mcp.plugins.custom.<id>]` entry when `config.enabled` is
	/// `true`.
	pub fn register_custom_config(
		&mut self,
		id: impl Into<String>,
		config: CustomMcpPluginConfig,
	) -> &mut Self {
		if config.enabled {
			self.register(Box::new(CustomConfigProvider::new(id, config)));
		}

		self
	}

	/// Registers every enabled custom provider declared under
	/// `[mcp.plugins.custom.*]`.
	pub fn register_from_config(&mut self, plugins: &McpPluginsConfig) -> &mut Self {
		for (id, config) in &plugins.custom {
			if config.enabled {
				self.register(Box::new(CustomConfigProvider::new(
					id.clone(),
					config.clone(),
				)));
			}
		}

		self
	}

	/// Looks up a registered provider by ID.
	#[must_use]
	pub fn provider(&self, id: &str) -> Option<&dyn ProviderPlugin> {
		self.providers.get(id).map(Box::as_ref)
	}

	/// Iterates over every registered provider in deterministic ID order.
	pub fn providers(&self) -> impl Iterator<Item = &dyn ProviderPlugin> {
		self.providers.values().map(Box::as_ref)
	}

	/// Lists every registered provider ID in deterministic order.
	#[must_use]
	pub fn provider_ids(&self) -> Vec<&str> {
		self.providers.keys().map(String::as_str).collect()
	}

	/// Resolves which providers should run given explicit CLI `requested` IDs
	/// and `leptoskit.toml` `configured` IDs.
	///
	/// Passing `"all"` or leaving both lists empty selects every registered
	/// provider.
	///
	/// # Errors
	///
	/// Returns [`CodegenError::UnknownProvider`] if an unknown ID is requested.
	pub fn resolve_selected(
		&self,
		requested: &[String],
		configured: &[String],
	) -> Result<Vec<&dyn ProviderPlugin>, CodegenError> {
		let source = if requested.is_empty() {
			configured
		} else {
			requested
		};

		if source.is_empty() || source.iter().any(|id| id == "all") {
			return Ok(self.providers().collect());
		}

		let mut seen = BTreeSet::new();
		let mut selected = Vec::with_capacity(source.len());
		let available = self.provider_ids().join(", ");

		for id in source {
			let normalized = id.trim().to_ascii_lowercase();

			if !seen.insert(normalized.clone()) {
				continue;
			}

			let Some(plugin) = self.provider(&normalized) else {
				return Err(CodegenError::UnknownProvider {
					id: normalized,
					available,
				});
			};
			selected.push(plugin);
		}

		Ok(selected)
	}

	/// Runs all selected providers and returns the deduplicated, path-sorted
	/// list of [`GeneratedFile`] entries.
	///
	/// # Errors
	///
	/// Returns [`CodegenError`] if any provider ID is unknown, a provider
	/// emits an unsafe path, or generation fails.
	pub fn generate(
		&self,
		ctx: &GenerateContext<'_>,
		requested_providers: &[String],
	) -> Result<Vec<GeneratedFile>, CodegenError> {
		let selected = self.resolve_selected(requested_providers, &ctx.plugins.providers)?;
		let mut by_key: BTreeMap<(FileScope, PathBuf), GeneratedFile> = BTreeMap::new();

		for provider in selected {
			let emitted = provider.generate(ctx)?;

			for file in emitted {
				if !is_safe_relative_path(&file.path) {
					return Err(CodegenError::UnsafePath {
						provider: provider.id().to_owned(),
						path: file.path.display().to_string(),
					});
				}

				by_key.insert((file.scope, file.path.clone()), file);
			}
		}

		Ok(by_key.into_values().collect())
	}
}
