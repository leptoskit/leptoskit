//! <!-- {=mcpCodegenSummary|trim|linePrefix:"//! ":true} -->
//!
//! Extensible AI provider plugin, marketplace, `.mcpb` desktop bundle, and local config
//! installer code generator driven from `leptoskit_mcp::McpManifest`. Ships 10 built-in
//! providers (Claude, Claude Desktop, `ChatGPT`, Gemini, Grok, Meta Muse, Cursor, VS Code,
//! Official MCP Registry, and generic README) plus custom TOML/Rust providers and CI drift
//! checking (`check_generated`).
//!
//! <!-- {/mcpCodegenSummary} -->
//!
//! Extensible AI provider plugin, marketplace, `.mcpb` desktop bundle, and
//! local installer code generation for LeptosKit MCP servers.
//!
//! Drive generation from a compiled [`leptoskit_mcp::McpManifest`] and
//! [`leptoskit_config::McpPluginsConfig`], extend with custom providers in
//! `leptoskit.toml` (`[mcp.plugins.custom.<id>]`) or Rust
//! ([`ProviderPlugin`]), and verify zero drift in CI with [`check_generated`].

pub mod fs;
pub mod install;
pub mod providers;
pub mod registry;
pub mod types;
pub mod zip;

pub use fs::DriftReport;
pub use fs::WriteReport;
pub use fs::check_generated;
pub use fs::resolve_output_path;
pub use fs::write_generated;
pub use install::MergeOutcome;
pub use install::merge_json_mcp_config;
pub use providers::ChatGptProvider;
pub use providers::ClaudeDesktopProvider;
pub use providers::ClaudeProvider;
pub use providers::CursorProvider;
pub use providers::CustomConfigProvider;
pub use providers::GeminiProvider;
pub use providers::GenericProvider;
pub use providers::GrokProvider;
pub use providers::MuseProvider;
pub use providers::RegistryProvider;
pub use providers::VsCodeProvider;
pub use providers::cursor_deeplink;
pub use providers::vscode_deeplink;
pub use registry::BUILTIN_PROVIDER_IDS;
pub use registry::ProviderRegistry;
pub use types::CodegenError;
pub use types::FileScope;
pub use types::GenerateContext;
pub use types::GeneratedFile;
pub use types::InstallTarget;
pub use types::ProviderPlugin;
pub use types::origin_from_endpoint;
pub use types::slugify;
