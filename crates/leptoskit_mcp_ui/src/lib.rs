//! <!-- {=mcpUiSummary|trim|linePrefix:"//! ":true} -->
//!
//! Drop-in cross-platform builder UI components for app MCP integrations: `ConnectAi`
//! (endpoint URL, copy action, extensible `ProviderCardRegistry`), `ConnectedAiApps`
//! (unified OAuth 2.1 + PAT grant management), `PersonalAccessTokens` (scoped PAT creation
//! and revocation), and `consent_access_levels` for downgradeable OAuth consent screens.
//!
//! <!-- {/mcpUiSummary} -->
//!
//! - [`ConnectAi`]: shows the MCP endpoint URL with one-click copy and an
//!   extensible [`ProviderCardRegistry`] for Claude, `ChatGPT`, Gemini, Grok,
//!   Meta Muse, Cursor, VS Code, and custom future providers.
//! - [`ConnectedAiApps`]: unified OAuth 2.1 + Personal Access Token management
//!   screen with access-level badges and instant Disconnect / Revoke.
//! - [`PersonalAccessTokens`]: creation form with access-level picker
//!   (preselected at `default_cap`), expiry presets, one-time secret reveal,
//!   and instant revocation.
//! - [`consent_access_levels`]: converts any `mcp::levels!` enum into
//!   [`leptoskit_auth_ui::ConsentAccessLevel`] items for downgradeable OAuth
//!   consent screens.

pub mod client;
mod connect;
mod connected;
pub mod providers;
mod tokens;

#[cfg(test)]
mod tests;

use leptoskit_auth_ui::ConsentAccessLevel;
use leptoskit_mcp::AccessLevels;
use leptoskit_mcp::LevelDescriptor;
use leptoskit_mcp::LevelSet;

pub use connect::ConnectAi;
pub use connected::ConnectedAiApps;
pub use providers::ProviderCard;
pub use providers::ProviderCardRegistry;
pub use providers::cursor_deeplink;
pub use providers::vscode_deeplink;
pub use tokens::PersonalAccessTokens;

/// Converts an [`AccessLevels`] enum (declared with `mcp::levels!`) into
/// [`ConsentAccessLevel`] rows for `leptoskit_auth_ui::Consent::access_levels`.
#[must_use]
pub fn consent_access_levels<L: AccessLevels>() -> Vec<ConsentAccessLevel> {
	consent_access_levels_from_descriptors(LevelSet::from_enum::<L>().levels())
}

/// Converts serialized [`LevelDescriptor`] items (for example from
/// `/.well-known/mcp-connect.json`) into [`ConsentAccessLevel`] rows.
#[must_use]
pub fn consent_access_levels_from_descriptors(
	descriptors: &[LevelDescriptor],
) -> Vec<ConsentAccessLevel> {
	descriptors
		.iter()
		.map(|level| ConsentAccessLevel {
			scope: level.scope.clone(),
			title: level.title.clone(),
			description: level.description.clone(),
			cumulative_scopes: level.cumulative_scopes.clone(),
			default_cap: level.default_cap,
		})
		.collect()
}
