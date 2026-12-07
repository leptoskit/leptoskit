---
"leptoskit_mcp": minor
"leptoskit_agent_ui": minor
"leptoskit_native": minor
"leptoskit_web": minor
"leptoskit": minor
---

# Show agent interfaces inside Claude, ChatGPT, Gemini, and Grok

An agent connected over MCP can now show the person the same interfaces it writes in your app: figures, charts, and sliders that explore a what-if, drawn inside the conversation by any MCP Apps host.

- `leptoskit_mcp`'s new `agent-ui` feature (`mcp-agent-ui` in `leptoskit`) adds `AgentUiViews`. `ServerBuilder::agent_ui` registers its widget and render tool, `.ui(views.uri())` links a tool to it, and `AgentUiViews::result` builds the tool's result. The server renders the document to HTML, because these hosts do not run WebAssembly, and the widget asks it to render again when the person changes an input. Buttons with `action="ask"` send their value to the conversation. The HTML travels in the result's `_meta`, which hosts keep out of the model's context, and problems in the document go back to the agent in the result's text.
- The widget completes the MCP Apps handshake (`ui/initialize`, then `ui/notifications/initialized`), follows the host's light or dark theme and its colour variables, and reports its height with `ui/notifications/size-changed`.
- `DynamicTool::visibility(ToolVisibility::App)` sends `_meta.ui.visibility: ["app"]`, so hosts keep a tool that only a widget calls out of the model's list.
- `format="money"` no longer assumes dollars: `<Stat>`, `<Chart>`, `<Slider>`, `<Stepper>`, `<Progress>` and `<DataTable>` take a `symbol` prop, such as `symbol="£"`, so a chart of pounds says so on its axis.
- `AgentUi::set_input` sets an input variable as a control would, and `Value::to_json` writes a value as JSON.
- Controls in agent documents name what they change in `data-agent-bind`, `data-agent-set`, `data-agent-to`, `data-agent-action`, and `data-agent-value`, which `Element::data` renders on the web. Native backends ignore these attributes.
