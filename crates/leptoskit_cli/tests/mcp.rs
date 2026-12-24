//! End-to-end CLI tests for `leptoskit mcp` (`enable`, `doctor`, `list`,
//! `plugin list`, `plugin generate [--check]`, `install`, and `call`).

use std::path::Path;
use std::process::Command;
use std::process::Output;

use axum::Json;
use axum::Router;
use axum::http::HeaderMap;
use axum::routing::post;
use serde_json::Value;
use serde_json::json;

fn leptoskit(dir: &Path, args: &[&str]) -> Output {
	Command::new(env!("CARGO_BIN_EXE_leptoskit"))
		.args(args)
		.current_dir(dir)
		.output()
		.expect("run leptoskit")
}

fn sample_spec_json() -> String {
	serde_json::to_string_pretty(&json!({
		"manifestVersion": "1",
		"name": "demo",
		"title": "Demo App",
		"version": "0.1.0",
		"description": "Demo MCP server.",
		"path": "/mcp",
		"protocolVersion": "2026-07-28",
		"supportedVersions": ["2026-07-28", "2025-11-25"],
		"authMode": "idp_and_pat",
		"expose": "annotated",
		"levels": [
			{
				"scope": "demo:read",
				"title": "Read only",
				"description": "Read items.",
				"order": 0,
				"defaultCap": true,
				"cumulativeScopes": ["demo:read"]
			}
		],
		"tools": [
			{
				"name": "list_items",
				"description": "List items.",
				"inputSchema": { "type": "object" },
				"annotations": { "readOnlyHint": true },
				"scopes": ["demo:read"],
				"reviewClass": "read",
				"source": "rpc"
			}
		],
		"resources": [],
		"resourceTemplates": [],
		"prompts": []
	}))
	.unwrap()
}

fn setup_demo_project(root: &Path) {
	std::fs::write(
		root.join("leptoskit.toml"),
		r#"[app]
name = "demo"

[auth]
origin = "https://demo.example"
"#,
	)
	.unwrap();
	std::fs::write(root.join("mcp-spec.json"), sample_spec_json()).unwrap();
}

#[test]
fn mcp_enable_list_and_doctor_e2e() {
	let dir = tempfile::tempdir().unwrap();
	let root = dir.path();
	setup_demo_project(root);

	let out = leptoskit(
		root,
		&[
			"mcp",
			"enable",
			"--expose",
			"annotated",
			"--auth",
			"idp-and-pat",
		],
	);
	assert!(
		out.status.success(),
		"enable failed: {}",
		String::from_utf8_lossy(&out.stderr)
	);
	let toml = std::fs::read_to_string(root.join("leptoskit.toml")).unwrap();
	assert!(toml.contains("[mcp]"));
	assert!(toml.contains("client_documents = true"));
	assert!(toml.contains("dynamic_registration = true"));

	let out = leptoskit(root, &["mcp", "list", "--from", "mcp-spec.json"]);
	assert!(
		out.status.success(),
		"list failed: {}",
		String::from_utf8_lossy(&out.stderr)
	);
	let list_stdout = String::from_utf8_lossy(&out.stdout);
	assert!(list_stdout.contains("list_items"));
	assert!(list_stdout.contains("Read only"));

	let out = leptoskit(root, &["mcp", "plugin", "list"]);
	assert!(out.status.success());
	let plugins_stdout = String::from_utf8_lossy(&out.stdout);
	for expected in [
		"claude",
		"claude-desktop",
		"chatgpt",
		"gemini",
		"grok",
		"muse",
		"cursor",
		"vscode",
		"registry",
	] {
		assert!(
			plugins_stdout.contains(expected),
			"missing provider {expected}"
		);
	}
}

#[test]
fn mcp_plugin_generate_drift_check_doctor_and_install_e2e() {
	let dir = tempfile::tempdir().unwrap();
	let root = dir.path();
	setup_demo_project(root);
	assert!(
		leptoskit(
			root,
			&[
				"mcp",
				"enable",
				"--expose",
				"annotated",
				"--auth",
				"idp-and-pat"
			],
		)
		.status
		.success()
	);

	let generated = leptoskit(
		root,
		&[
			"mcp",
			"plugin",
			"generate",
			"--from",
			"mcp-spec.json",
			"--url",
			"https://demo.example/mcp",
		],
	);
	assert!(
		generated.status.success(),
		"plugin generate failed: {}",
		String::from_utf8_lossy(&generated.stderr)
	);
	assert!(root.join("integrations/demo/TOOLS.md").exists());
	assert!(root.join("integrations/demo/demo.mcpb").exists());
	assert!(root.join(".claude-plugin/marketplace.json").exists());

	let clean = leptoskit(
		root,
		&[
			"mcp",
			"plugin",
			"generate",
			"--from",
			"mcp-spec.json",
			"--url",
			"https://demo.example/mcp",
			"--check",
		],
	);
	assert!(
		clean.status.success(),
		"--check failed on clean tree: {}",
		String::from_utf8_lossy(&clean.stderr)
	);

	let doc_ok = leptoskit(
		root,
		&["mcp", "doctor", "--release", "--from", "mcp-spec.json"],
	);
	assert!(
		doc_ok.status.success(),
		"doctor failed: {}{}",
		String::from_utf8_lossy(&doc_ok.stdout),
		String::from_utf8_lossy(&doc_ok.stderr)
	);

	std::fs::write(root.join("integrations/demo/TOOLS.md"), "tampered").unwrap();
	let drifted = leptoskit(
		root,
		&[
			"mcp",
			"plugin",
			"generate",
			"--from",
			"mcp-spec.json",
			"--url",
			"https://demo.example/mcp",
			"--check",
		],
	);
	assert!(!drifted.status.success(), "--check must fail on drift");

	std::fs::create_dir_all(root.join(".muse")).unwrap();
	std::fs::write(
		root.join(".muse/settings.json"),
		r#"{"keepMe": true, "mcpServers": {"sibling": {"url": "https://other.example/mcp"}}}"#,
	)
	.unwrap();
	let inst = leptoskit(
		root,
		&[
			"mcp",
			"install",
			"muse",
			"--local",
			"--url",
			"https://demo.example/mcp",
		],
	);
	assert!(
		inst.status.success(),
		"install failed: {}",
		String::from_utf8_lossy(&inst.stderr)
	);
	let merged: Value =
		serde_json::from_str(&std::fs::read_to_string(root.join(".muse/settings.json")).unwrap())
			.unwrap();
	assert_eq!(merged["keepMe"], true);
	assert_eq!(
		merged["mcpServers"]["sibling"]["url"],
		"https://other.example/mcp"
	);

	assert_eq!(
		merged["mcpServers"]["demo"]["url"],
		"https://demo.example/mcp"
	);
}

#[tokio::test]
async fn mcp_call_sends_2026_jsonrpc_and_bearer_token() {
	let router = Router::new().route(
		"/mcp",
		post(|headers: HeaderMap, Json(body): Json<Value>| async move {
			let proto = headers
				.get("mcp-protocol-version")
				.and_then(|v| v.to_str().ok())
				.unwrap_or("")
				.to_owned();
			let auth = headers
				.get("authorization")
				.and_then(|v| v.to_str().ok())
				.unwrap_or("")
				.to_owned();
			Json(json!({
				"jsonrpc": "2.0",
				"id": body["id"],
				"result": {
					"resultType": "complete",
					"content": [{ "type": "text", "text": format!("{proto}|{auth}") }],
					"structuredContent": body["params"],
				}
			}))
		}),
	);

	let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
	let addr = listener.local_addr().unwrap();
	let server = tokio::spawn(async move {
		let _ = axum::serve(listener, router).await;
	});

	let dir = tempfile::tempdir().unwrap();
	let url = format!("http://{addr}/mcp");
	let dir_path = dir.path().to_path_buf();
	let out = tokio::task::spawn_blocking(move || {
		leptoskit(
			&dir_path,
			&[
				"mcp",
				"call",
				"list_items",
				"--url",
				&url,
				"--token",
				"pat_secret_demo",
				"--args",
				r#"{"limit": 3}"#,
			],
		)
	})
	.await
	.unwrap();
	server.abort();

	assert!(
		out.status.success(),
		"call failed: {}",
		String::from_utf8_lossy(&out.stderr)
	);
	let reply: Value = serde_json::from_slice(&out.stdout).unwrap();
	assert_eq!(
		reply["result"]["content"][0]["text"],
		"2026-07-28|Bearer pat_secret_demo"
	);
	assert_eq!(reply["result"]["structuredContent"]["name"], "list_items");
	assert_eq!(
		reply["result"]["structuredContent"]["arguments"]["limit"],
		3
	);
}
