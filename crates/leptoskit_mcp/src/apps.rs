//! MCP Apps (`io.modelcontextprotocol/ui`, SEP-1865) interactive sandboxed
//! widgets served as `ui://` resources (`text/html;profile=mcp-app`) with
//! automatic `structuredContent` + text fallback for non-UI clients.

use serde::Deserialize;
use serde::Serialize;
use serde_json::Map;
use serde_json::Value;
use serde_json::json;

use crate::protocol::Resource;
use crate::protocol::ResourceContents;

/// Official MCP Apps MIME type (SEP-1865).
pub const MCP_APP_MIME_TYPE: &str = "text/html;profile=mcp-app";

/// Strict Content Security Policy declarations for an [`McpApp`] iframe.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct McpAppCsp {
	/// Allowed `connect-src` origins for outbound fetches from the widget.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub connect_domains: Vec<String>,
	/// Allowed `img-src` / `font-src` / `style-src` resource origins.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub resource_domains: Vec<String>,
	/// Allowed `frame-src` origins (empty by default for maximum isolation).
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub frame_domains: Vec<String>,
}

impl McpAppCsp {
	/// Creates an empty strict CSP policy.
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	/// Allows outbound `connect-src` requests to `domain`.
	#[must_use]
	pub fn connect_domain(mut self, domain: impl Into<String>) -> Self {
		self.connect_domains.push(domain.into());
		self
	}

	/// Allows static asset loads (`img-src`/`font-src`/`style-src`) from `domain`.
	#[must_use]
	pub fn resource_domain(mut self, domain: impl Into<String>) -> Self {
		self.resource_domains.push(domain.into());
		self
	}

	/// Allows embedded `frame-src` subframes from `domain`.
	#[must_use]
	pub fn frame_domain(mut self, domain: impl Into<String>) -> Self {
		self.frame_domains.push(domain.into());
		self
	}
}

/// One interactive MCP App widget published as a `ui://` resource.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct McpApp {
	/// Unique machine name (e.g. `"budget-overview"`).
	pub name: String,
	/// `ui://` resource URI linked from `#[mcp::tool(ui = "ui://...")]`.
	pub uri: String,
	/// Human-readable title displayed in host frames.
	pub title: String,
	/// Short description for `resources/list`.
	pub description: String,
	/// Complete sandboxed HTML document served with [`MCP_APP_MIME_TYPE`].
	pub html: String,
	/// Optional Content Security Policy declarations advertised in `_meta.ui.csp`.
	pub csp: McpAppCsp,
	/// Whether the host may render a border around the embedded app frame.
	pub prefers_border: bool,
	/// Required OAuth/PAT scopes to read this `ui://` resource.
	pub scopes: Vec<String>,
}

impl McpApp {
	/// Creates a new [`McpApp`] backed by an inline HTML document.
	#[must_use]
	pub fn new(name: impl Into<String>, uri: impl Into<String>, html: impl Into<String>) -> Self {
		let name = name.into();
		Self {
			title: name.clone(),
			name,
			uri: uri.into(),
			description: String::new(),
			html: html.into(),
			csp: McpAppCsp::default(),
			prefers_border: true,
			scopes: Vec::new(),
		}
	}

	/// Creates a sandboxed MCP App shell that receives `hostContext` theme CSS
	/// variables (`--color-background-primary`, `--color-text-primary`, etc.)
	/// and tool results over the MCP Apps `postMessage` JSON-RPC bridge,
	/// optionally rendering an initial `leptoskit_agent_ui` Markdown document.
	#[must_use]
	pub fn sandboxed_widget(
		name: impl Into<String>,
		uri: impl Into<String>,
		title: impl Into<String>,
		initial_markdown: impl Into<String>,
	) -> Self {
		let name = name.into();
		let title = title.into();
		let html = render_sandboxed_app_html(&title, &initial_markdown.into());
		Self {
			name,
			uri: uri.into(),
			title,
			description: String::new(),
			html,
			csp: McpAppCsp::default(),
			prefers_border: true,
			scopes: Vec::new(),
		}
	}

	/// Sets the human-readable display title.
	#[must_use]
	pub fn title(mut self, title: impl Into<String>) -> Self {
		self.title = title.into();
		self
	}

	/// Sets the description shown in `resources/list`.
	#[must_use]
	pub fn description(mut self, description: impl Into<String>) -> Self {
		self.description = description.into();
		self
	}

	/// Attaches Content Security Policy domain allowlists.
	#[must_use]
	pub fn csp(mut self, csp: McpAppCsp) -> Self {
		self.csp = csp;
		self
	}

	/// Sets required scopes to read this `ui://` resource.
	#[must_use]
	pub fn scope(mut self, scope: impl Into<String>) -> Self {
		self.scopes.push(scope.into());
		self
	}

	/// Converts this app into a `resources/list` entry.
	#[must_use]
	pub fn to_wire_resource(&self) -> Resource {
		Resource {
			uri: self.uri.clone(),
			name: self.name.clone(),
			title: Some(self.title.clone()),
			description: (!self.description.is_empty()).then(|| self.description.clone()),
			mime_type: Some(MCP_APP_MIME_TYPE.to_owned()),
			size: Some(self.html.len() as u64),
		}
	}

	/// Builds the `resources/read` contents payload including `_meta.ui.csp`.
	#[must_use]
	pub fn to_read_response(&self) -> Value {
		let mut content = serde_json::to_value(ResourceContents {
			uri: self.uri.clone(),
			mime_type: Some(MCP_APP_MIME_TYPE.to_owned()),
			text: Some(self.html.clone()),
			blob: None,
		})
		.unwrap_or_else(|_| json!({}));

		let mut ui_meta = Map::new();
		ui_meta.insert("prefersBorder".to_owned(), Value::Bool(self.prefers_border));

		if !self.csp.connect_domains.is_empty()
			|| !self.csp.resource_domains.is_empty()
			|| !self.csp.frame_domains.is_empty()
		{
			ui_meta.insert(
				"csp".to_owned(),
				serde_json::to_value(&self.csp).unwrap_or_else(|_| json!({})),
			);
		}

		if let Some(obj) = content.as_object_mut() {
			obj.insert("_meta".to_owned(), json!({ "ui": ui_meta }));
		}

		content
	}
}

/// Compile-time descriptor emitted by `#[mcp::app]` and collected via
/// `inventory`.
#[derive(Debug, Clone, Copy)]
pub struct AppDescriptor {
	/// Machine app name.
	pub name: &'static str,
	/// `ui://` resource URI.
	pub uri: &'static str,
	/// Display title.
	pub title: &'static str,
	/// Description from doc comments.
	pub description: &'static str,
	/// Optional required scope.
	pub scope: Option<&'static str>,
	/// Factory producing the [`McpApp`] definition.
	pub build: fn() -> McpApp,
}

inventory::collect!(AppDescriptor);

/// Advertised capability payload for `io.modelcontextprotocol/ui` (SEP-1865).
#[must_use]
pub fn ui_capability_json() -> Value {
	json!({
		"mimeTypes": [MCP_APP_MIME_TYPE],
	})
}

/// Renders a self-contained zero-external-dependency HTML document implementing
/// the MCP Apps `postMessage` JSON-RPC bridge (`ui/initialize`,
/// `ui/notifications/tool-result`, `ui/notifications/host-context-changed`)
/// and host theme CSS variables.
#[must_use]
pub fn render_sandboxed_app_html(title: &str, initial_markdown: &str) -> String {
	let safe_title = escape_html(title);
	let safe_body = escape_html(initial_markdown);
	format!(
		r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width,initial-scale=1" />
<title>{safe_title}</title>
<style>
:root {{
  --lk-bg: var(--color-background-primary, #ffffff);
  --lk-fg: var(--color-text-primary, #0f172a);
  --lk-muted: var(--color-text-secondary, #475569);
  --lk-border: var(--color-border-primary, #e2e8f0);
  --lk-radius: var(--border-radius-md, 10px);
}}
body {{
  margin: 0;
  padding: 16px;
  background: var(--lk-bg);
  color: var(--lk-fg);
  font-family: var(--font-sans, system-ui, -apple-system, sans-serif);
}}
.lk-card {{
  border: 1px solid var(--lk-border);
  border-radius: var(--lk-radius);
  padding: 16px;
}}
pre {{
  white-space: pre-wrap;
  word-break: break-word;
  font-size: 13px;
  color: var(--lk-muted);
}}
</style>
</head>
<body>
<main class="lk-card">
  <h1>{safe_title}</h1>
  <pre id="lk-agent-ui-doc">{safe_body}</pre>
  <pre id="lk-tool-result"></pre>
</main>
<script>
(function () {{
  const out = document.getElementById("lk-tool-result");
  window.addEventListener("message", function (event) {{
    const msg = event.data;
    if (!msg || typeof msg !== "object") return;
    if (msg.method === "ui/notifications/host-context-changed" && msg.params && msg.params.styles) {{
      const vars = msg.params.styles.variables || {{}};
      for (const [k, v] of Object.entries(vars)) {{
        if (typeof v === "string") document.documentElement.style.setProperty(k, v);
      }}
    }}
    if (msg.method === "ui/notifications/tool-result" && msg.params) {{
      out.textContent = JSON.stringify(msg.params.structuredContent ?? msg.params, null, 2);
    }}
  }});
  if (window.parent && window.parent !== window) {{
    window.parent.postMessage({{
      jsonrpc: "2.0",
      id: 1,
      method: "ui/initialize",
      params: {{ appInfo: {{ name: {title_json} }} }}
    }}, "*");
  }}
}})();
</script>
</body>
</html>
"#,
		title_json = serde_json::to_string(title).unwrap_or_else(|_| "\"app\"".to_owned()),
	)
}

fn escape_html(input: &str) -> String {
	input
		.replace('&', "&amp;")
		.replace('<', "&lt;")
		.replace('>', "&gt;")
		.replace('"', "&quot;")
}
