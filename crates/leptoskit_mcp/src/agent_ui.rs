//! Interfaces an agent writes with [`leptoskit_agent_ui`], shown inside MCP
//! Apps hosts such as Claude, `ChatGPT`, Gemini, and Grok.
//!
//! A tool returns a document (Markdown with components, variables, formulas,
//! and charts) and the data it reads. The server renders it to HTML with
//! `leptoskit_web`, so the widget runs no WebAssembly, which MCP Apps hosts
//! do not allow. When the user moves a slider or presses a button, the
//! widget calls a render tool that only widgets see, which renders the
//! document again with the user's inputs. Action buttons named `ask` send
//! their value to the conversation as the user's next message.
//!
//! ```ignore
//! let views = AgentUiViews::new(AgentUi::new);
//! let server = Server::builder()
//! 	.agent_ui(&views)
//! 	.tool(
//! 		DynamicTool::new("show_view", "Shows a view.", schema, {
//! 			let views = views.clone();
//! 			move |_cx, args| {
//! 				let views = views.clone();
//! 				async move { Ok(views.result(source(&args), &data(&args), "Here is the view.")) }
//! 			}
//! 		})
//! 		.ui(views.uri()),
//! 	)
//! 	.build()?;
//! ```

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use leptoskit_agent_ui::AgentUi;
use serde_json::Map;
use serde_json::Value;
use serde_json::json;

use crate::apps::McpApp;
use crate::error::McpError;
use crate::protocol::CallToolResult;
use crate::protocol::Content;
use crate::registry::DynamicTool;
use crate::registry::ToolVisibility;

/// `_meta` key of a tool result that carries a rendered view to the widget.
/// Hosts give `_meta` to the widget and keep it out of the model's context,
/// so the HTML costs the model nothing.
pub const VIEW_META_KEY: &str = "leptoskit/agentUi";

/// The default `ui://` resource of the widget.
pub const DEFAULT_URI: &str = "ui://leptoskit/agent-ui";

/// The default name of the render tool the widget calls.
pub const DEFAULT_RENDER_TOOL: &str = "agent_ui_render";

/// The MCP Apps protocol version the widget speaks.
pub const MCP_APPS_PROTOCOL_VERSION: &str = "2026-01-26";

/// A document rendered to HTML for the widget.
#[derive(Debug, Clone, PartialEq)]
pub struct RenderedView {
	/// The document's HTML with its scoped `<style>`.
	pub html: String,
	/// The input variables after the user's changes.
	pub inputs: Map<String, Value>,
	/// Problems in the document, for the agent to fix.
	pub diagnostics: Vec<String>,
}

type Factory = dyn Fn() -> AgentUi + Send + Sync;

/// The widget that shows agent documents, and the render tool it calls.
///
/// Register it with [`ServerBuilder::agent_ui`](crate::ServerBuilder::agent_ui),
/// link the tools that return documents to [`uri`](Self::uri), and build
/// their results with [`result`](Self::result).
#[derive(Clone)]
pub struct AgentUiViews {
	uri: String,
	title: String,
	render_tool: String,
	scopes: Vec<String>,
	factory: Arc<Factory>,
}

impl fmt::Debug for AgentUiViews {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter
			.debug_struct("AgentUiViews")
			.field("uri", &self.uri)
			.field("title", &self.title)
			.field("render_tool", &self.render_tool)
			.finish_non_exhaustive()
	}
}

impl AgentUiViews {
	/// Views rendered by the [`AgentUi`] that `factory` makes, with the
	/// components, theme, and limits it configures. It is called for every
	/// render.
	pub fn new(factory: impl Fn() -> AgentUi + Send + Sync + 'static) -> Self {
		Self {
			uri: DEFAULT_URI.to_owned(),
			title: "View".to_owned(),
			render_tool: DEFAULT_RENDER_TOOL.to_owned(),
			scopes: Vec::new(),
			factory: Arc::new(factory),
		}
	}

	/// Serves the widget at another `ui://` URI.
	#[must_use]
	pub fn with_uri(mut self, uri: impl Into<String>) -> Self {
		self.uri = uri.into();
		self
	}

	/// Sets the widget's title.
	#[must_use]
	pub fn title(mut self, title: impl Into<String>) -> Self {
		self.title = title.into();
		self
	}

	/// Names the render tool, for a server that already has one called
	/// `agent_ui_render`.
	#[must_use]
	pub fn render_tool(mut self, name: impl Into<String>) -> Self {
		self.render_tool = name.into();
		self
	}

	/// Requires `scope` to read the widget and call the render tool.
	#[must_use]
	pub fn scope(mut self, scope: impl Into<String>) -> Self {
		self.scopes.push(scope.into());
		self
	}

	/// The widget's `ui://` URI, for [`DynamicTool::ui`].
	#[must_use]
	pub fn uri(&self) -> &str {
		&self.uri
	}

	/// Renders `source` with `data` shared as read-only variables and the
	/// user's `inputs` applied.
	#[must_use]
	pub fn render(
		&self,
		source: &str,
		data: &Map<String, Value>,
		inputs: &Map<String, Value>,
	) -> RenderedView {
		leptoskit_reactive::Owner::new().with(|| {
			// A handler makes action buttons pressable; the widget sends the
			// press on to the host.
			let ui = (self.factory)().on_action(|_| {}).pickers(true);
			for (name, value) in data {
				ui.set_data(name, from_json(value));
			}

			// The first render declares the inputs, so they can be set.
			let first = ui.render(source);
			if inputs.is_empty() {
				return finish(&ui, first);
			}
			for (name, value) in inputs {
				// An input the document no longer declares is dropped.
				let _ = ui.set_input(name, from_json(value));
			}

			finish(&ui, ui.render(source))
		})
	}

	/// A tool result that shows `source` in the widget, with `fallback` as
	/// the text for hosts without MCP Apps and for the model. Problems in
	/// the document are added to the text, so the agent can fix them.
	#[must_use]
	pub fn result(
		&self,
		source: &str,
		data: &Map<String, Value>,
		fallback: &str,
	) -> CallToolResult {
		let rendered = self.render(source, data, &Map::new());
		let mut text = fallback.to_owned();

		if !rendered.diagnostics.is_empty() {
			text.push_str("\n\nThe view has problems to fix:\n");

			for diagnostic in &rendered.diagnostics {
				text.push_str("- ");
				text.push_str(diagnostic);
				text.push('\n');
			}
		}

		let mut result = CallToolResult {
			content: vec![Content::text(text)],
			structured_content: (!rendered.diagnostics.is_empty())
				.then(|| json!({ "diagnostics": rendered.diagnostics })),
			..CallToolResult::default()
		};
		result.meta = Some(view_meta(source, data, &rendered));
		result
	}

	/// The widget, as an [`McpApp`] resource.
	#[must_use]
	pub fn app(&self) -> McpApp {
		let mut app = McpApp::new(
			"agent-ui",
			self.uri.clone(),
			render_widget_html(&self.title, &self.render_tool),
		)
		.title(self.title.clone())
		.description(
			"Shows interfaces the agent writes: figures, charts, and what-ifs to explore.",
		);

		for scope in &self.scopes {
			app = app.scope(scope.clone());
		}

		app
	}

	/// The render tool the widget calls, hidden from the model in MCP Apps
	/// hosts. It reads no data of its own: it renders what it is given.
	#[must_use]
	pub fn tool(&self) -> DynamicTool {
		let views = self.clone();
		let mut tool = DynamicTool::new(
			self.render_tool.clone(),
			"Draws a view again after the user changes it. Only the view calls this tool.",
			json!({
				"type": "object",
				"properties": {
					"source": { "type": "string", "description": "The view's document." },
					"data": { "type": "object", "description": "The data the document reads." },
					"inputs": { "type": "object", "description": "The values the user set." }
				},
				"required": ["source"],
				"additionalProperties": false
			}),
			move |_cx, arguments| {
				let views = views.clone();
				async move {
					let source = arguments
						.get("source")
						.and_then(Value::as_str)
						.ok_or_else(|| McpError::invalid_params("`source` must be text"))?;
					let data = object(&arguments, "data")?;
					let inputs = object(&arguments, "inputs")?;
					let rendered = views.render(source, &data, &inputs);
					let mut result = CallToolResult::text("Drawn.");
					result.meta = Some(view_meta(source, &data, &rendered));
					Ok(result)
				}
			},
		)
		.title("Draw a view again")
		.read_only()
		.visibility(ToolVisibility::App);

		for scope in &self.scopes {
			tool = tool.scope(scope.clone());
		}

		tool
	}
}

fn object(arguments: &Value, name: &str) -> Result<Map<String, Value>, McpError> {
	match arguments.get(name) {
		None | Some(Value::Null) => Ok(Map::new()),
		Some(Value::Object(map)) => Ok(map.clone()),
		Some(_) => Err(McpError::invalid_params(format!(
			"`{name}` must be an object"
		))),
	}
}

fn finish(ui: &AgentUi, rendered: leptoskit_agent_ui::Rendered) -> RenderedView {
	let diagnostics = rendered
		.diagnostics
		.iter()
		.map(ToString::to_string)
		.collect();
	let html = leptoskit_web::ssr::render_element_to_string(rendered.element);
	let inputs = ui
		.inputs()
		.into_iter()
		.map(|(name, value)| (name, to_json(&value)))
		.collect();
	RenderedView {
		html,
		inputs,
		diagnostics,
	}
}

fn view_meta(
	source: &str,
	data: &Map<String, Value>,
	rendered: &RenderedView,
) -> Map<String, Value> {
	let mut meta = Map::new();
	meta.insert(
		VIEW_META_KEY.to_owned(),
		json!({
			"source": source,
			"data": data,
			"inputs": rendered.inputs,
			"html": rendered.html,
		}),
	);
	meta
}

/// A JSON value as a document value. Numbers become `f64`, as in JSON.
#[must_use]
pub fn from_json(value: &Value) -> leptoskit_agent_ui::Value {
	use leptoskit_agent_ui::Value as Ui;

	match value {
		Value::Null => Ui::Null,
		Value::Bool(flag) => Ui::Bool(*flag),
		Value::Number(number) => number.as_f64().map_or(Ui::Null, Ui::Number),
		Value::String(text) => Ui::Text(text.clone()),
		Value::Array(items) => Ui::List(items.iter().map(from_json).collect()),
		Value::Object(fields) => Ui::Record(
			fields
				.iter()
				.map(|(key, value)| (key.clone(), from_json(value)))
				.collect::<BTreeMap<_, _>>(),
		),
	}
}

/// A document value as JSON. Numbers that are not finite become `null`.
#[must_use]
pub fn to_json(value: &leptoskit_agent_ui::Value) -> Value {
	use leptoskit_agent_ui::Value as Ui;

	match value {
		Ui::Null => Value::Null,
		Ui::Bool(flag) => Value::Bool(*flag),
		Ui::Number(number) => {
			serde_json::Number::from_f64(*number).map_or(Value::Null, Value::Number)
		}
		Ui::Text(text) => Value::String(text.clone()),
		Ui::List(items) => Value::Array(items.iter().map(to_json).collect()),
		Ui::Record(fields) => Value::Object(
			fields
				.iter()
				.map(|(key, value)| (key.clone(), to_json(value)))
				.collect(),
		),
	}
}

/// The widget's HTML: an MCP Apps view with no dependencies that shows the
/// rendered HTML from a tool result and asks `render_tool` to draw it again
/// when the user changes an input.
#[must_use]
pub fn render_widget_html(title: &str, render_tool: &str) -> String {
	let config = json!({
		"title": title,
		"renderTool": render_tool,
		"metaKey": VIEW_META_KEY,
		"protocolVersion": MCP_APPS_PROTOCOL_VERSION,
	});
	let config = config.to_string().replace("</", "<\\/");
	WIDGET_HTML.replace("__CONFIG__", &config)
}

const WIDGET_HTML: &str = include_str!("agent_ui_widget.html");
