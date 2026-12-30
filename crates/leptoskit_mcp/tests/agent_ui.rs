//! Agent documents rendered on the server and shown in MCP Apps hosts.

#![cfg(feature = "agent-ui")]

use leptoskit_agent_ui::AgentUi;
use leptoskit_mcp::AgentUiViews;
use leptoskit_mcp::DynamicTool;
use leptoskit_mcp::Server;
use leptoskit_mcp::agent_ui::VIEW_META_KEY;
use leptoskit_mcp::testing::TestClient;
use serde_json::Map;
use serde_json::Value;
use serde_json::json;

const DOCUMENT: &str = r#"# What if

<Var name="rate" value={0.04} />
<Var name="count" value={3} />
<Let name="pot" value={growth(start, rate, 3)} />

<Stat label="In two years" value={money(pot[2], "£")} />
<Slider bind="rate" min={0} max={0.1} step={0.01} label="Growth" format="percent" />
<Stepper bind="count" step={1} min={0} label="Count" />
<Button action="ask" value={"Explain this"}>Explain</Button>
"#;

fn views() -> AgentUiViews {
	AgentUiViews::new(AgentUi::new).title("Budget view")
}

fn server(views: &AgentUiViews) -> Server {
	let shown = views.clone();
	Server::builder()
		.name("views")
		.agent_ui(views)
		.tool(
			DynamicTool::new(
				"show_view",
				"Shows a view.",
				json!({ "type": "object", "properties": { "source": { "type": "string" } } }),
				move |_cx, arguments| {
					let views = shown.clone();
					async move {
						let source = arguments["source"].as_str().unwrap_or_default().to_owned();
						let mut data = Map::new();
						data.insert("start".to_owned(), json!(1000));
						Ok(views.result(&source, &data, "Here is the view."))
					}
				},
			)
			.read_only()
			.ui(views.uri()),
		)
		.build()
		.expect("server builds")
}

fn result(response: leptoskit_mcp::JsonRpcResponse) -> Value {
	assert!(response.error.is_none(), "{response:?}");
	response.result.expect("result")
}

#[tokio::test]
async fn tools_link_the_widget_and_hide_the_render_tool_from_the_model() {
	let views = views();
	let client = TestClient::new(server(&views));
	let tools = result(client.list_tools().await);
	let tools = tools["tools"].as_array().unwrap();

	let render = tools
		.iter()
		.find(|tool| tool["name"] == "agent_ui_render")
		.unwrap();
	assert_eq!(render["_meta"]["ui"]["visibility"], json!(["app"]));
	assert_eq!(render["annotations"]["readOnlyHint"], true);

	let show = tools
		.iter()
		.find(|tool| tool["name"] == "show_view")
		.unwrap();
	assert_eq!(
		show["_meta"]["ui"]["resourceUri"],
		"ui://leptoskit/agent-ui"
	);
	assert!(show["_meta"]["ui"].get("visibility").is_none());
}

#[tokio::test]
async fn the_widget_speaks_mcp_apps_and_names_the_render_tool() {
	let client = TestClient::new(server(&views()));
	let read = result(client.read_resource("ui://leptoskit/agent-ui").await);
	let content = &read["contents"][0];
	assert_eq!(content["mimeType"], "text/html;profile=mcp-app");
	let html = content["text"].as_str().unwrap();
	assert!(html.contains("\"renderTool\":\"agent_ui_render\""));
	assert!(html.contains("\"protocolVersion\":\"2026-01-26\""));
	assert!(html.contains("ui/notifications/initialized"));

	assert!(!html.contains("__CONFIG__"));
}

#[tokio::test]
async fn a_tool_result_carries_the_rendered_view_outside_the_models_context() {
	let client = TestClient::new(server(&views()));
	let shown = result(
		client
			.call_tool("show_view", json!({ "source": DOCUMENT }))
			.await,
	);
	assert_eq!(shown["content"][0]["text"], "Here is the view.");
	assert!(shown.get("structuredContent").is_none());

	let view = &shown["_meta"][VIEW_META_KEY];
	assert_eq!(view["source"], DOCUMENT);
	assert_eq!(view["data"]["start"], 1000);
	assert_eq!(view["inputs"]["rate"], 0.04);
	let html = view["html"].as_str().unwrap();
	assert!(html.contains("£1,081.60"), "{html}");
	assert!(html.contains(r#"data-agent-bind="rate""#));
	assert!(html.contains(r#"data-agent-kind="number""#));

	assert!(html.contains(r#"data-agent-set="count""#));
	assert!(html.contains(r#"data-agent-to="4""#));
	assert!(html.contains(r#"data-agent-to="2""#));
	assert!(html.contains(r#"data-agent-action="ask""#));
	assert!(
		html.contains(r#"data-agent-value="&quot;Explain this&quot;""#),
		"{html}"
	);
}

#[tokio::test]
async fn the_render_tool_applies_the_users_inputs() {
	let client = TestClient::new(server(&views()));
	let drawn = result(
		client
			.call_tool(
				"agent_ui_render",
				json!({
					"source": DOCUMENT,
					"data": { "start": 1000 },
					"inputs": { "rate": 0.1, "count": 7, "gone": 1 }
				}),
			)
			.await,
	);
	let view = &drawn["_meta"][VIEW_META_KEY];
	assert_eq!(view["inputs"]["rate"], 0.1);
	assert_eq!(view["inputs"]["count"], 7.0);
	assert!(view["inputs"].get("gone").is_none());
	let html = view["html"].as_str().unwrap();
	assert!(html.contains("£1,210"), "{html}");

	assert!(html.contains(r#"data-agent-to="8""#));
}

#[tokio::test]
async fn problems_in_a_document_go_back_to_the_agent() {
	let client = TestClient::new(server(&views()));
	let shown = result(
		client
			.call_tool(
				"show_view",
				json!({ "source": "<Slider bind=\"missing\" min={0} max={1} />" }),
			)
			.await,
	);
	let text = shown["content"][0]["text"].as_str().unwrap();
	assert!(text.contains("The view has problems to fix"), "{text}");
	assert!(text.contains("missing"), "{text}");
	assert!(
		!shown["structuredContent"]["diagnostics"]
			.as_array()
			.unwrap()
			.is_empty()
	);
}

#[test]
fn json_round_trips_through_document_values() {
	let value = json!({ "list": [1.5, "a", true, null], "nested": { "x": -2 } });
	let back = leptoskit_mcp::agent_ui::to_json(&leptoskit_mcp::agent_ui::from_json(&value));
	assert_eq!(
		back,
		json!({ "list": [1.5, "a", true, null], "nested": { "x": -2.0 } })
	);
}

#[test]
fn the_widget_can_drive_every_input() {
	let views = views();
	let source = r#"<Var name="from" value={null} />
<Var name="picked" value={["food"]} />
<Var name="changes" value={{}} />
<Var name="day" value="2027-03-09" />

<Select bind="from" options={[1, 2]} labels={["Rent", "Food"]} label="From" />

<Checklist bind="picked" options={["rent", "food"]} />

<EditList items={budgets} value="planned" bind="changes" min={0} />

<DateField bind="day" label="Day" />

<Details title="More">

Hidden words

</Details>
"#;
	let data = json!({ "budgets": [{ "id": "b1", "name": "Rent", "planned": 800 }] });
	let data = data.as_object().unwrap();
	let drawn = views.render(source, data, &Map::new());
	assert_eq!(drawn.diagnostics, Vec::<String>::new());

	for expected in [
		"<select",
		"data-agent-kind=\"json\"",
		"data-agent-kind=\"date\"",
		"data-agent-key=\"b1\"",
		"data-agent-starts=\"800\"",
		"data-agent-min=\"0\"",
	] {
		assert!(drawn.html.contains(expected), "{expected}: {}", drawn.html);
	}
	assert!(!drawn.html.contains("Hidden words"));

	// What the script sends back after the user changes each one.
	let opened = drawn
		.inputs
		.keys()
		.find(|name| name.starts_with("details_"))
		.expect("the disclosure keeps its own variable")
		.clone();
	let mut inputs = json!({
		"from": 2,
		"picked": ["food", "rent"],
		"changes": { "b1": 900 },
		"day": null,
	});
	inputs[&opened] = json!(true);
	let drawn = views.render(source, data, inputs.as_object().unwrap());
	assert_eq!(drawn.inputs["from"], json!(2.0));
	assert_eq!(drawn.inputs["changes"], json!({ "b1": 900.0 }));
	assert!(drawn.html.contains("value=\"900\""), "{}", drawn.html);
	assert!(drawn.html.contains("Hidden words"));
}
