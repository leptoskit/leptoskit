//! Editor schema generated from the deserialized configuration types.

use schemars::Schema;
use serde_json::Value;

use crate::LeptoskitConfig;
use crate::RPC_SCAFFOLDS;
use crate::RPC_TARGETS;
use crate::SCHEMA_VERSION;

/// Generate the current JSON Schema (draft 2020-12) with a public asset ID.
pub fn configuration(id: &str) -> Schema {
	let mut schema = schemars::generate::SchemaSettings::draft2020_12()
		.for_deserialize()
		.into_generator()
		.into_root_schema_for::<LeptoskitConfig>();
	schema.insert("$id".into(), Value::String(id.into()));
	schema.insert("title".into(), Value::String("leptoskit.toml".into()));
	// `validate` also requires a registry and trusted key when code push is
	// enabled. Mirror that conditional in the editor contract.
	let definitions = schema
		.ensure_object()
		.get_mut("$defs")
		.expect("configuration references nested definitions");
	definitions["CodePushConfig"]["allOf"] = serde_json::json!([{
		"if": { "properties": { "enabled": { "const": true } }, "required": ["enabled"] },
		"then": {
			"required": ["server", "public_keys"],
			"properties": {
				"server": { "pattern": "\\S" },
				"public_keys": { "minItems": 1 }
			}
		}
	}]);
	definitions["UpdaterConfig"]["allOf"] = serde_json::json!([{
		"if": {
			"required": ["enabled", "provider"],
			"properties": {
				"enabled": { "const": true },
				"provider": { "const": "custom" }
			}
		},
		"then": {
			"required": ["server"],
			"properties": {
				"server": { "pattern": "\\S" }
			}
		}
	}]);
	// Only target overrides require a native track. Root policies retain
	// their existing opt-in and legacy channel semantics.
	definitions["TargetConfig"]["allOf"] = serde_json::json!([{
		"if": {
			"required": ["codepush"],
			"properties": { "codepush": {
				"type": "object",
				"anyOf": [
					{ "required": ["enabled"], "properties": { "enabled": { "const": true } } },
					{ "required": ["native_track"], "properties": { "native_track": { "type": "object" } } }
				]
			} }
		},
		"then": {
			"required": ["platform"],
			"properties": { "codepush": {
				"required": ["native_track"],
				"properties": { "native_track": { "type": "object" } }
			} },
			"anyOf": [
				{ "properties": {
					"platform": { "enum": ["ios", "android", "macos", "linux", "windows"] },
					"codepush": { "properties": { "native_track": { "properties": { "distribution": { "const": "internal" } } } } }
				} },
				{ "properties": {
					"platform": { "enum": ["android", "macos", "linux", "windows"] },
					"codepush": { "properties": { "native_track": { "properties": { "distribution": { "const": "direct" } } } } }
				} }
			]
		}
	}]);
	let target = &mut definitions["RpcTarget"];

	target["required"] = serde_json::json!(["language"]);
	target["properties"]["language"]["enum"] = serde_json::json!(RPC_TARGETS);

	target["properties"]["language"]
		.as_object_mut()
		.expect("client language is a string schema")
		.remove("default");
	let scaffolds: Vec<Option<&str>> = RPC_SCAFFOLDS
		.iter()
		.copied()
		.map(Some)
		.chain(std::iter::once(None))
		.collect();
	target["properties"]["scaffold"]["enum"] = serde_json::json!(scaffolds);
	schema
}

/// Editor schema for the separate workspace composition manifest.
pub fn workspace(id: &str) -> Schema {
	let mut schema = schemars::generate::SchemaSettings::draft2020_12()
		.for_deserialize()
		.into_generator()
		.into_root_schema_for::<crate::workspace::Workspace>();
	schema.insert("$id".into(), Value::String(id.into()));
	schema.insert(
		"title".into(),
		Value::String(crate::workspace::WORKSPACE_FILE.into()),
	);
	let object = schema.ensure_object();
	let properties = object.get_mut("properties").expect("workspace properties");
	properties["format_version"]["const"] = serde_json::json!(crate::workspace::WORKSPACE_VERSION);
	properties["applications"]["minProperties"] = serde_json::json!(1);
	properties["applications"]["maxProperties"] = serde_json::json!(256);

	properties["applications"]["propertyNames"] =
		serde_json::json!({"pattern": "^[a-z][a-z0-9-]{0,62}$"});
	let definitions = object.get_mut("$defs").expect("workspace definitions");
	definitions["Application"]["properties"]["depends-on"]["uniqueItems"] = serde_json::json!(true);

	for name in ["url-env", "token-env"] {
		definitions["Binding"]["properties"][name]["pattern"] =
			serde_json::json!("^[A-Z_][A-Z0-9_]*$");
	}

	schema
}

pub(crate) fn public_keys(_: &mut schemars::SchemaGenerator) -> Schema {
	schemars::json_schema!({
		"type": "array",
		"items": { "type": "string", "pattern": "^[0-9a-fA-F]{64}$" }
	})
}

pub(crate) fn approvers(_: &mut schemars::SchemaGenerator) -> Schema {
	schemars::json_schema!({
		"type": "array",
		"minItems": 1,
		"uniqueItems": true,
		"items": { "type": "string", "pattern": "^[0-9a-fA-F]{64}$" }
	})
}

/// Each selected plugin defines and validates its own options table.
pub(crate) fn plugin_options(_: &mut schemars::SchemaGenerator) -> Schema {
	schemars::json_schema!({
		"type": "object",
		"additionalProperties": { "type": "object" }
	})
}

pub(crate) fn version(_: &mut schemars::SchemaGenerator) -> Schema {
	schemars::json_schema!({ "type": "integer", "const": SCHEMA_VERSION })
}

pub(crate) fn flavors(_: &mut schemars::SchemaGenerator) -> Schema {
	schemars::json_schema!({
		"type": "object",
		"propertyNames": { "pattern": "^[a-z][a-z0-9-]*$" },
		"additionalProperties": { "$ref": "#" }
	})
}
