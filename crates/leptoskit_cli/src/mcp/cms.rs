//! MCP developer tools for inspecting, auditing, drafting, publishing, and
//! rolling back LeptosKit CMS content without a code redeploy.
//!
//! Exposed through `lk mcp serve` and `lk mcp http`. Agent writes honor
//! `[cms.workflow]` gates (`allow_agent_publish = false` preserves content as
//! an `InReview` draft and refuses unapproved live mutation).

use std::path::PathBuf;

use serde_json::Value;
use serde_json::json;

use crate::cms::CmsActor;
use crate::cms::CmsSlotValue;
use crate::cms::SetSlotRequest;
use crate::cms::SlotValueKind;
use crate::cms::audit_project_cms;
use crate::cms::get_entry;
use crate::cms::list_entries;
use crate::cms::publish_draft;
use crate::cms::rollback_slot;
use crate::cms::set_slot;

/// Tool names routed to this module by the MCP dispatcher.
pub(super) const NAMES: &[&str] = &[
	"cms_audit",
	"cms_list",
	"cms_get",
	"cms_set_draft",
	"cms_publish",
	"cms_rollback",
];

/// Tool schemas advertised in `tools/list`.
pub(super) fn tools() -> Vec<Value> {
	vec![
		cms_audit_schema(),
		cms_list_schema(),
		cms_get_schema(),
		cms_set_draft_schema(),
		cms_publish_schema(),
		cms_rollback_schema(),
	]
}

/// Dispatches one CMS MCP tool call.
pub(super) fn call(name: &str, arguments: &Value) -> Value {
	match name {
		"cms_audit" => call_cms_audit(arguments),
		"cms_list" => call_cms_list(arguments),
		"cms_get" => call_cms_get(arguments),
		"cms_set_draft" => call_cms_set_draft(arguments),
		"cms_publish" => call_cms_publish(arguments),
		"cms_rollback" => call_cms_rollback(arguments),
		other => super::failure(&format!("unknown CMS tool `{other}`")),
	}
}

fn cms_audit_schema() -> Value {
	json!({
		"name": "cms_audit",
		"description": "Audits a LeptosKit project's [cms] configuration, typed #[derive(cms::Slots)] \
			declarations (live-only, fallback, deprecated, unused), static CMS lint rules \
			(cms_no_raw_key, cms_unused_slot, cms_deprecated_slot, cms_missing_fallback), \
			and orphaned keys in the local CMS store.",
		"inputSchema": {
			"type": "object",
			"properties": {
				"path": { "type": "string", "description": "Project root path (defaults to current working directory)" },
				"store": { "type": "string", "description": "Optional path to the CMS store JSON file" }
			},
			"additionalProperties": false
		}
	})
}

fn cms_list_schema() -> Value {
	json!({
		"name": "cms_list",
		"description": "Lists all published entries and pending drafts in the project's CMS store.",
		"inputSchema": {
			"type": "object",
			"properties": {
				"path": { "type": "string", "description": "Project root path (defaults to current working directory)" },
				"store": { "type": "string", "description": "Optional path to the CMS store JSON file" },
				"locale": { "type": "string", "description": "Optional locale filter (e.g. \"en\")" }
			},
			"additionalProperties": false
		}
	})
}

fn cms_get_schema() -> Value {
	json!({
		"name": "cms_get",
		"description": "Reads one CMS slot or entry (with default-locale fallback, active ETag, \
			published revision, and any pending draft).",
		"inputSchema": {
			"type": "object",
			"properties": {
				"key": { "type": "string", "description": "Stable CMS slot or entry key (e.g. \"about.office-photo\")" },
				"locale": { "type": "string", "description": "Locale to read (defaults to [cms].default_locale)" },
				"path": { "type": "string", "description": "Project root path (defaults to current working directory)" },
				"store": { "type": "string", "description": "Optional path to the CMS store JSON file" }
			},
			"required": ["key"],
			"additionalProperties": false
		}
	})
}

fn cms_set_draft_schema() -> Value {
	json!({
		"name": "cms_set_draft",
		"description": "Safely writes a CMS slot draft (never mutates live published content). \
			Supports text, rich-text (Markdown), image (URL + alt), and json payloads.",
		"inputSchema": {
			"type": "object",
			"properties": {
				"key": { "type": "string", "description": "Stable CMS slot or entry key" },
				"value": { "type": "string", "description": "Slot payload text, Markdown, image URL, or JSON string" },
				"kind": {
					"type": "string",
					"enum": ["text", "rich-text", "image", "json"],
					"description": "Payload kind (defaults to \"text\")"
				},
				"alt": { "type": "string", "description": "Accessible alt text when kind is \"image\"" },
				"locale": { "type": "string", "description": "Locale to write (defaults to [cms].default_locale)" },
				"agent_token_id": { "type": "string", "description": "Agent identity label recorded in revision audit history" },
				"note": { "type": "string", "description": "Optional editorial revision note" },
				"path": { "type": "string", "description": "Project root path (defaults to current working directory)" },
				"store": { "type": "string", "description": "Optional path to the CMS store JSON file" }
			},
			"required": ["key", "value"],
			"additionalProperties": false
		}
	})
}

fn cms_publish_schema() -> Value {
	json!({
		"name": "cms_publish",
		"description": "Publishes an existing CMS draft (or direct value) to live traffic. Enforces \
			[cms.workflow].allow_agent_publish and require_review_for gates; blocked writes are \
			preserved safely as InReview drafts.",
		"inputSchema": {
			"type": "object",
			"properties": {
				"key": { "type": "string", "description": "Stable CMS slot or entry key" },
				"locale": { "type": "string", "description": "Locale to publish (defaults to [cms].default_locale)" },
				"value": { "type": "string", "description": "Optional direct payload value; omit to promote the pending draft" },
				"kind": {
					"type": "string",
					"enum": ["text", "rich-text", "image", "json"],
					"description": "Payload kind when value is supplied (defaults to \"text\")"
				},
				"alt": { "type": "string", "description": "Accessible alt text when kind is \"image\"" },
				"actor_kind": {
					"type": "string",
					"enum": ["agent", "human"],
					"description": "Principal kind (defaults to \"agent\" so allow_agent_publish is enforced fail-closed)"
				},
				"actor_id": { "type": "string", "description": "Agent token ID or human reviewer ID" },
				"review_approved": { "type": "boolean", "description": "Whether human editorial approval has been recorded" },
				"note": { "type": "string", "description": "Optional publish note" },
				"path": { "type": "string", "description": "Project root path (defaults to current working directory)" },
				"store": { "type": "string", "description": "Optional path to the CMS store JSON file" }
			},
			"required": ["key"],
			"additionalProperties": false
		}
	})
}

fn cms_rollback_schema() -> Value {
	json!({
		"name": "cms_rollback",
		"description": "Atomically rolls a CMS slot back to a previous immutable revision number.",
		"inputSchema": {
			"type": "object",
			"properties": {
				"key": { "type": "string", "description": "Stable CMS slot or entry key" },
				"revision": { "type": "integer", "minimum": 1, "description": "Target historical revision number" },
				"locale": { "type": "string", "description": "Locale to roll back (defaults to [cms].default_locale)" },
				"path": { "type": "string", "description": "Project root path (defaults to current working directory)" },
				"store": { "type": "string", "description": "Optional path to the CMS store JSON file" }
			},
			"required": ["key", "revision"],
			"additionalProperties": false
		}
	})
}

fn resolve_dir(arguments: &Value) -> Result<PathBuf, Value> {
	match arguments.get("path").and_then(Value::as_str) {
		Some(raw) => Ok(PathBuf::from(raw)),
		None => std::env::current_dir().map_err(|e| super::failure(&e.to_string())),
	}
}

fn optional_store(arguments: &Value) -> Option<PathBuf> {
	arguments
		.get("store")
		.and_then(Value::as_str)
		.map(PathBuf::from)
}

fn parse_kind(arguments: &Value) -> Result<SlotValueKind, Value> {
	match arguments.get("kind").and_then(Value::as_str) {
		None | Some("text") => Ok(SlotValueKind::Text),
		Some("rich-text") => Ok(SlotValueKind::RichText),
		Some("image") => Ok(SlotValueKind::Image),
		Some("json") => Ok(SlotValueKind::Json),
		Some(other) => Err(super::failure(&format!(
			"invalid CMS slot kind `{other}`; expected text, rich-text, image, or json"
		))),
	}
}

fn json_ok(value: &impl serde::Serialize) -> Value {
	match serde_json::to_string_pretty(value) {
		Ok(text) => super::text_result(&text),
		Err(err) => super::failure(&err.to_string()),
	}
}

fn call_cms_audit(arguments: &Value) -> Value {
	let dir = match resolve_dir(arguments) {
		Ok(dir) => dir,
		Err(err) => return err,
	};
	let store = optional_store(arguments);
	match audit_project_cms(&dir, store.as_deref()) {
		Ok(report) => json_ok(&report),
		Err(err) => super::failure(&err.to_string()),
	}
}

fn call_cms_list(arguments: &Value) -> Value {
	let dir = match resolve_dir(arguments) {
		Ok(dir) => dir,
		Err(err) => return err,
	};
	let store = optional_store(arguments);
	let locale = arguments.get("locale").and_then(Value::as_str);
	match list_entries(&dir, store.as_deref(), locale) {
		Ok(entries) => json_ok(&entries),
		Err(err) => super::failure(&err.to_string()),
	}
}

fn call_cms_get(arguments: &Value) -> Value {
	let dir = match resolve_dir(arguments) {
		Ok(dir) => dir,
		Err(err) => return err,
	};
	let Some(key) = arguments.get("key").and_then(Value::as_str) else {
		return super::failure("`key` is required");
	};
	let store = optional_store(arguments);
	let locale = arguments.get("locale").and_then(Value::as_str);
	match get_entry(&dir, store.as_deref(), key, locale) {
		Ok(view) => json_ok(&view),
		Err(err) => super::failure(&err.to_string()),
	}
}

fn call_cms_set_draft(arguments: &Value) -> Value {
	let dir = match resolve_dir(arguments) {
		Ok(dir) => dir,
		Err(err) => return err,
	};
	let Some(key) = arguments.get("key").and_then(Value::as_str) else {
		return super::failure("`key` is required");
	};
	let Some(raw_value) = arguments.get("value").and_then(Value::as_str) else {
		return super::failure("`value` is required");
	};
	let kind = match parse_kind(arguments) {
		Ok(kind) => kind,
		Err(err) => return err,
	};
	let alt = arguments.get("alt").and_then(Value::as_str);
	let value = match CmsSlotValue::from_input(kind, raw_value, alt) {
		Ok(val) => val,
		Err(err) => return super::failure(&err.to_string()),
	};
	let store = optional_store(arguments);
	let token_id = arguments
		.get("agent_token_id")
		.and_then(Value::as_str)
		.unwrap_or("mcp-agent")
		.to_owned();
	let req = SetSlotRequest {
		key: key.to_owned(),
		locale: arguments
			.get("locale")
			.and_then(Value::as_str)
			.map(ToOwned::to_owned),
		value,
		draft_only: true,
		actor: CmsActor::Agent { token_id },
		review_approved: false,
		note: arguments
			.get("note")
			.and_then(Value::as_str)
			.map(ToOwned::to_owned),
	};
	match set_slot(&dir, store.as_deref(), &req) {
		Ok(outcome) => json_ok(&outcome),
		Err(err) => super::failure(&err.to_string()),
	}
}

fn call_cms_publish(arguments: &Value) -> Value {
	let dir = match resolve_dir(arguments) {
		Ok(dir) => dir,
		Err(err) => return err,
	};
	let Some(key) = arguments.get("key").and_then(Value::as_str) else {
		return super::failure("`key` is required");
	};
	let store = optional_store(arguments);
	let locale = arguments.get("locale").and_then(Value::as_str);
	let review_approved = arguments
		.get("review_approved")
		.and_then(Value::as_bool)
		.unwrap_or(false);
	let note = arguments
		.get("note")
		.and_then(Value::as_str)
		.map(ToOwned::to_owned);
	let actor_kind = arguments
		.get("actor_kind")
		.and_then(Value::as_str)
		.unwrap_or("agent");
	let actor_id = arguments
		.get("actor_id")
		.and_then(Value::as_str)
		.unwrap_or(if actor_kind == "human" {
			"reviewer"
		} else {
			"mcp-agent"
		})
		.to_owned();
	let actor = match actor_kind {
		"human" => CmsActor::Human { id: actor_id },
		"agent" => CmsActor::Agent { token_id: actor_id },
		other => {
			return super::failure(&format!(
				"invalid `actor_kind` `{other}`; expected \"agent\" or \"human\""
			));
		}
	};

	let result = if let Some(raw_value) = arguments.get("value").and_then(Value::as_str) {
		let kind = match parse_kind(arguments) {
			Ok(kind) => kind,
			Err(err) => return err,
		};
		let alt = arguments.get("alt").and_then(Value::as_str);
		let value = match CmsSlotValue::from_input(kind, raw_value, alt) {
			Ok(val) => val,
			Err(err) => return super::failure(&err.to_string()),
		};
		let req = SetSlotRequest {
			key: key.to_owned(),
			locale: locale.map(ToOwned::to_owned),
			value,
			draft_only: false,
			actor,
			review_approved,
			note,
		};
		set_slot(&dir, store.as_deref(), &req)
	} else {
		publish_draft(
			&dir,
			store.as_deref(),
			key,
			locale,
			actor,
			review_approved,
			note,
		)
	};

	match result {
		Ok(outcome) => {
			if let Some(reason) = &outcome.review_required_reason {
				let payload =
					serde_json::to_string_pretty(&outcome).unwrap_or_else(|_| reason.clone());
				json!({"content": [{"type": "text", "text": payload}], "isError": true})
			} else {
				json_ok(&outcome)
			}
		}
		Err(err) => super::failure(&err.to_string()),
	}
}

fn call_cms_rollback(arguments: &Value) -> Value {
	let dir = match resolve_dir(arguments) {
		Ok(dir) => dir,
		Err(err) => return err,
	};
	let Some(key) = arguments.get("key").and_then(Value::as_str) else {
		return super::failure("`key` is required");
	};
	let Some(revision) = arguments.get("revision").and_then(Value::as_u64) else {
		return super::failure("`revision` (positive integer) is required");
	};
	let store = optional_store(arguments);
	let locale = arguments.get("locale").and_then(Value::as_str);
	let actor = CmsActor::Human {
		id: "mcp-rollback".to_owned(),
	};
	match rollback_slot(&dir, store.as_deref(), key, locale, revision, actor) {
		Ok(outcome) => json_ok(&outcome),
		Err(err) => super::failure(&err.to_string()),
	}
}
