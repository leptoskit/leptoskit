//! Extensible [`ProviderCard`] and [`ProviderCardRegistry`] powering
//! [`crate::ConnectAi`].
//!
//! Apps start from [`ProviderCardRegistry::with_builtins`] and can add custom
//! or future AI platforms, hide cards, override built-ins, or customize card
//! ordering without waiting on a framework release.

use std::collections::BTreeSet;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::json;

/// One AI provider card rendered inside [`crate::ConnectAi`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ProviderCard {
	/// Unique lowercase provider ID (e.g. `"claude"`, `"muse"`, `"acme"`).
	pub id: String,
	/// Human-readable display name (e.g. `"Claude Code"`, `"Meta Muse"`).
	pub name: String,
	/// Concise one-line subtitle.
	pub tagline: String,
	/// Optional short capability badge (e.g. `"OAuth 2.1"`, `"One-click"`, `"PAT / OAuth"`).
	pub badge: Option<String>,
	/// Optional one-click install deeplink (`cursor://...`, `vscode:mcp/install?...`).
	pub deeplink: Option<String>,
	/// Optional label for the deeplink button (defaults to `"Open in <name>"`).
	pub deeplink_label: Option<String>,
	/// Optional copyable CLI command (e.g. `claude mcp add ...`).
	pub command: Option<String>,
	/// Ordered human-readable setup steps shown when the card is expanded.
	pub steps: Vec<String>,
}

impl ProviderCard {
	/// Starts a new provider card with its ID, display name, and tagline.
	#[must_use]
	pub fn new(id: impl Into<String>, name: impl Into<String>, tagline: impl Into<String>) -> Self {
		Self {
			id: id.into(),
			name: name.into(),
			tagline: tagline.into(),
			badge: None,
			deeplink: None,
			deeplink_label: None,
			command: None,
			steps: Vec::new(),
		}
	}

	/// Adds a short badge label (e.g. `"OAuth 2.1"`).
	#[must_use]
	pub fn badge(mut self, badge: impl Into<String>) -> Self {
		self.badge = Some(badge.into());
		self
	}

	/// Sets an interactive one-click install deeplink URL.
	#[must_use]
	pub fn deeplink(mut self, url: impl Into<String>, label: impl Into<String>) -> Self {
		self.deeplink = Some(url.into());
		self.deeplink_label = Some(label.into());
		self
	}

	/// Sets a copyable CLI setup command.
	#[must_use]
	pub fn command(mut self, command: impl Into<String>) -> Self {
		self.command = Some(command.into());
		self
	}

	/// Appends one setup instruction step.
	#[must_use]
	pub fn step(mut self, step: impl Into<String>) -> Self {
		self.steps.push(step.into());
		self
	}

	/// Sets all setup instruction steps at once.
	#[must_use]
	pub fn steps(mut self, steps: impl IntoIterator<Item = impl Into<String>>) -> Self {
		self.steps = steps.into_iter().map(Into::into).collect();
		self
	}
}

/// Extensible, ordered registry of [`ProviderCard`] items displayed by
/// [`crate::ConnectAi`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProviderCardRegistry {
	cards: Vec<ProviderCard>,
	hidden: BTreeSet<String>,
}

impl ProviderCardRegistry {
	/// Creates an empty registry with no built-in cards.
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	/// Creates a registry populated with built-in cards for Claude Code,
	/// Claude Desktop, `ChatGPT` & Codex, Google Gemini, Grok & xAI API, Meta
	/// Muse, Cursor, and VS Code, wired to `endpoint_url` and `app_slug`.
	#[must_use]
	pub fn with_builtins(endpoint_url: &str, app_slug: &str) -> Self {
		let mut registry = Self::new();
		registry.add(
			ProviderCard::new(
				"claude",
				"Claude & Claude Code",
				"Connect with OAuth 2.1 in Claude.ai or Claude Code CLI.",
			)
			.badge("OAuth 2.1")
			.command(format!(
				"claude mcp add --transport http {app_slug} {endpoint_url}"
			))
			.steps([
				format!("In Claude.ai -> Settings -> Connectors, paste `{endpoint_url}`."),
				"Approve the access level you want to grant on the consent screen.".to_owned(),
			]),
		);

		registry.add(
			ProviderCard::new(
				"claude-desktop",
				"Claude Desktop",
				"Install via custom connector or one-click .mcpb extension bundle.",
			)
			.badge(".mcpb")
			.steps([
				format!("Open Claude Desktop -> Settings -> Connectors and add `{endpoint_url}`."),
				format!("Or double-click `{app_slug}.mcpb` to install as a Desktop Extension."),
			]),
		);

		registry.add(
			ProviderCard::new(
				"chatgpt",
				"ChatGPT & OpenAI Codex",
				"Use as a remote MCP Connector in ChatGPT or portable Codex plugin.",
			)
			.badge("OAuth 2.1")
			.steps([
				format!(
					"In ChatGPT -> Settings -> Apps & Connectors -> Create, enter `{endpoint_url}`."
				),
				"Sign in and pick your preferred access level on the consent screen.".to_owned(),
			]),
		);

		registry.add(
			ProviderCard::new(
				"gemini",
				"Google Gemini & Gemini CLI",
				"Connect in Gemini CLI, Antigravity, or Gemini Connected Apps.",
			)
			.badge("OAuth 2.1")
			.command("leptoskit mcp install gemini")
			.steps([
				format!(
					"Add `{endpoint_url}` as an `httpUrl` server in `~/.gemini/settings.json`."
				),
				"Or install the generated `gemini-extension.json` + `GEMINI.md` bundle.".to_owned(),
			]),
		);

		registry.add(
			ProviderCard::new(
				"grok",
				"Grok, Grok Bot & xAI API",
				"Attach via Grok plugin marketplace or xAI Responses API remote MCP tool.",
			)
			.badge("OAuth / PAT")
			.steps([
				format!("Add `{endpoint_url}` in Grok / Grok Bot connectors."),
				"For xAI Responses API, create a scoped Personal Access Token (`pat_...`) below."
					.to_owned(),
			]),
		);

		registry.add(
			ProviderCard::new(
				"muse",
				"Meta Muse & Muse Code",
				"Connect in Muse Code with explicit read / write / sensitive write tool reviews.",
			)
			.badge("OAuth 2.1")
			.command("leptoskit mcp install muse")
			.steps([
				format!(
					"Merges `{endpoint_url}` into `~/.config/muse/settings.json` automatically."
				),
				"Review tool safety classes in the generated `TOOLS.md`.".to_owned(),
			]),
		);

		registry.add(
			ProviderCard::new(
				"cursor",
				"Cursor",
				"One-click MCP server install into Cursor.",
			)
			.badge("One-click")
			.deeplink(cursor_deeplink(app_slug, endpoint_url), "Install in Cursor")
			.command("leptoskit mcp install cursor")
			.steps([format!(
				"Click Install in Cursor, or add `{endpoint_url}` to `~/.cursor/mcp.json`."
			)]),
		);

		registry.add(
			ProviderCard::new(
				"vscode",
				"VS Code",
				"One-click MCP server install into VS Code.",
			)
			.badge("One-click")
			.deeplink(
				vscode_deeplink(app_slug, endpoint_url),
				"Install in VS Code",
			)
			.command("leptoskit mcp install vscode")
			.steps([format!(
				"Click Install in VS Code, or add `{endpoint_url}` under `servers` in `.vscode/mcp.json`."
			)]),
		);

		registry
	}

	/// Appends a custom provider card (or replaces an existing card with the
	/// same `id`).
	pub fn add(&mut self, card: ProviderCard) -> &mut Self {
		self.hidden.remove(&card.id);

		if let Some(existing) = self.cards.iter_mut().find(|item| item.id == card.id) {
			*existing = card;
		} else {
			self.cards.push(card);
		}

		self
	}

	/// Hides a provider card by ID (useful when an app wants a curated subset).
	pub fn hide(&mut self, id: &str) -> &mut Self {
		self.hidden.insert(id.to_owned());
		self
	}

	/// Moves the named provider IDs to the front in the given order; remaining
	/// visible cards preserve their relative order afterward.
	pub fn order(&mut self, preferred_ids: &[&str]) -> &mut Self {
		let mut ordered = Vec::with_capacity(self.cards.len());
		let mut remaining = std::mem::take(&mut self.cards);

		for wanted in preferred_ids {
			if let Some(pos) = remaining.iter().position(|card| card.id == *wanted) {
				ordered.push(remaining.remove(pos));
			}
		}

		ordered.extend(remaining);
		self.cards = ordered;
		self
	}

	/// Returns all visible provider cards in display order.
	#[must_use]
	pub fn visible_cards(&self) -> Vec<&ProviderCard> {
		self.cards
			.iter()
			.filter(|card| !self.hidden.contains(&card.id))
			.collect()
	}
}

/// Builds a one-click Cursor MCP install deeplink.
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

/// Builds a one-click VS Code MCP install deeplink.
#[must_use]
pub fn vscode_deeplink(server_name: &str, endpoint_url: &str) -> String {
	let payload = json!({
		"name": server_name,
		"type": "http",
		"url": endpoint_url,
	})
	.to_string();
	let mut encoded = String::with_capacity(payload.len() * 2);

	for byte in payload.bytes() {
		if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
			encoded.push(char::from(byte));
		} else {
			use std::fmt::Write as _;
			let _ = write!(encoded, "%{byte:02X}");
		}
	}

	format!("vscode:mcp/install?{encoded}")
}
