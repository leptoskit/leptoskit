//! Only safe, unambiguous opt-ins become app commands.
use leptoskit_rpc_codegen::ApiFunction;
use leptoskit_rpc_codegen::ApiSpec;
use serde_json::Value;
use serde_json::json;

fn operation(name: &str) -> Value {
	json!({
		"name": name, "kind": "query", "module_path": "app", "struct_name": "List",
		"path": format!("/rpc/{name}"), "method": "POST", "input": "Json", "output": "Json",
		"error_content_type": "text/plain", "output_schema": {}, "docs": "List notes.",
		"scopes": ["notes:read"], "params": [], "internal": false,
		"agent": { "cli": true, "mcp": true, "group": "notes", "verb": "list", "effect": "read", "confirm": null }
	})
}

fn spec(functions: Vec<Value>) -> ApiSpec {
	let mut spec = ApiSpec::empty("Notes", "1");
	spec.functions = functions
		.into_iter()
		.map(|f| serde_json::from_value::<ApiFunction>(f).unwrap())
		.collect();
	ApiSpec::from_json(&spec.to_json().unwrap()).unwrap()
}

#[test]
fn legacy_specs_never_infer_commands_from_tags_or_scopes() {
	let mut legacy = operation("list");
	legacy.as_object_mut().unwrap().remove("agent");
	legacy["tags"] = json!(["notes"]);

	for version in 1..=4 {
		let original = json!({"leptoskit_rpc_spec": version, "title": "Notes", "version": "1", "functions": [legacy]});
		let spec = ApiSpec::from_json(&original.to_string()).unwrap();
		assert!(spec.app_cli_operations().unwrap().is_empty());
		assert!(!spec.to_json().unwrap().contains("\"agent\""));
	}
}

#[test]
fn selects_only_opted_in_commands_and_keeps_the_wire_name() {
	let mut hidden = operation("hidden");
	hidden["agent"]["cli"] = json!(false);
	let mut write = operation("post");
	write["kind"] = json!("mutation");
	write["agent"] = json!({"cli":true,"mcp":false,"verb":"post","effect":"write"});
	let spec = spec(vec![hidden, operation("list_notes"), write]);
	let selected = spec.app_cli_operations().unwrap();
	assert_eq!(selected.len(), 2);
	assert_eq!(selected[0].function.name, "list_notes");
	assert_eq!(selected[0].agent.verb, "list");
	assert!(!selected[1].agent.mcp);
}

#[test]
fn unsafe_commands_are_errors_even_in_hand_written_specs() {
	for (pointer, value) in [
		("/agent/confirm", json!("Really?")),
		("/agent/effect", json!("destructive")),
		("/agent/verb", json!("--help")),
		("/agent/group", json!("help")),
		("/agent/effect", json!("write")),
		("/kind", json!("call")),
		("/kind", json!("stream")),
		("/internal", json!(true)),
		(
			"/params",
			json!([{"name":"id","schema":{}},{"name":"id","schema":{}}]),
		),
		("/docs", json!(" ")),
		("/method", json!("GET")),
		("/path", json!("//evil.example/list")),
		("/input", json!("Query")),
		("/scopes", json!([])),
		("/scopes", json!(["read write"])),
	] {
		let mut op = operation("list");
		*op.pointer_mut(pointer).unwrap() = value;
		assert!(spec(vec![op]).app_cli_operations().is_err(), "{pointer}");
	}
}

#[test]
fn rejects_duplicate_commands_routes_and_root_group_collisions_in_either_order() {
	let mut root = operation("root");
	root["agent"]["group"] = Value::Null;
	root["agent"]["verb"] = json!("notes");
	let mut shadow = operation("list");
	shadow["agent"] = Value::Null;

	for other in [root, shadow, operation("other")] {
		for pair in [
			vec![other.clone(), operation("list")],
			vec![operation("list"), other],
		] {
			assert!(spec(pair).app_cli_operations().is_err());
		}
	}
}

#[test]
fn confirmed_commands_require_explicit_cli_and_a_json_write() {
	for kind in ["action", "mutation"] {
		let mut op = operation("remove");
		op["kind"] = json!(kind);
		op["agent"]["effect"] = json!("destructive");

		for prompt in [Value::Null, json!(" ")] {
			op["agent"]["confirm"] = prompt;
			assert!(spec(vec![op.clone()]).app_cli_operations().is_err());
		}

		op["agent"]["confirm"] = json!("Remove this note?");

		for effect in ["write", "destructive"] {
			op["agent"]["effect"] = json!(effect);
			let selected = spec(vec![op.clone()]);
			let commands = selected.app_cli_operations().unwrap();
			assert_eq!(
				commands[0].agent.confirm.as_deref(),
				Some("Remove this note?")
			);
		}

		op["agent"]["cli"] = json!(false);
		assert!(spec(vec![op]).app_cli_operations().unwrap().is_empty());
	}
}
