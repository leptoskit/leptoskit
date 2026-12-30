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
use crate::cms::diff_slot;
use crate::cms::get_entry;
use crate::cms::list_entries;
use crate::cms::mint_preview_url;
use crate::cms::publish_draft;
use crate::cms::redirect_add;
use crate::cms::release_publish;
use crate::cms::rollback_slot;
use crate::cms::search_entries;
use crate::cms::set_slot;
use crate::cms::slot_history;

/// Tool names routed to this module by the MCP dispatcher.
pub(super) const NAMES: &[&str] = &[
	"cms_audit",
	"cms_list",
	"cms_get",
	"cms_set_draft",
	"cms_publish",
	"cms_rollback",
	"cms_search",
	"cms_diff",
	"cms_history",
	"cms_create_preview_url",
	"cms_release_publish",
	"cms_redirect_add",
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
		cms_search_schema(),
		cms_diff_schema(),
		cms_history_schema(),
		cms_create_preview_url_schema(),
		cms_release_publish_schema(),
		cms_redirect_add_schema(),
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
		"cms_search" => call_cms_search(arguments),
		"cms_diff" => call_cms_diff(arguments),
		"cms_history" => call_cms_history(arguments),
		"cms_create_preview_url" => call_cms_create_preview_url(arguments),
		"cms_release_publish" => call_cms_release_publish(arguments),
		"cms_redirect_add" => call_cms_redirect_add(arguments),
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

fn cms_search_schema() -> Value {
	json!({
		"name": "cms_search",
		"description": "Searches published CMS entries and drafts by keyword.",
		"inputSchema": {
			"type": "object",
			"properties": {
				"query": { "type": "string", "description": "Search terms" },
				"locale": { "type": "string", "description": "Optional locale filter" },
				"limit": { "type": "integer", "minimum": 1, "description": "Maximum results (default 20)" },
				"path": { "type": "string" },
				"store": { "type": "string" }
			},
			"required": ["query"],
			"additionalProperties": false
		}
	})
}

fn cms_diff_schema() -> Value {
	json!({
		"name": "cms_diff",
		"description": "Diffs a CMS slot's live revision against its pending draft (or two explicit revisions).",
		"inputSchema": {
			"type": "object",
			"properties": {
				"key": { "type": "string" },
				"locale": { "type": "string" },
				"from_revision": { "type": "integer", "minimum": 1 },
				"to_revision": { "type": "integer", "minimum": 1 },
				"path": { "type": "string" },
				"store": { "type": "string" }
			},
			"required": ["key"],
			"additionalProperties": false
		}
	})
}

fn cms_history_schema() -> Value {
	json!({
		"name": "cms_history",
		"description": "Lists immutable revision history for a CMS slot.",
		"inputSchema": {
			"type": "object",
			"properties": {
				"key": { "type": "string" },
				"locale": { "type": "string" },
				"path": { "type": "string" },
				"store": { "type": "string" }
			},
			"required": ["key"],
			"additionalProperties": false
		}
	})
}

fn cms_create_preview_url_schema() -> Value {
	json!({
		"name": "cms_create_preview_url",
		"description": "Mints a time-limited HMAC-SHA256 signed preview URL (private no-store, noindex) for a CMS draft or Content Release.",
		"inputSchema": {
			"type": "object",
			"properties": {
				"key": { "type": "string" },
				"locale": { "type": "string" },
				"release": { "type": "string" },
				"origin": { "type": "string", "description": "App origin URL (default http://127.0.0.1:3000)" },
				"ttl_seconds": { "type": "integer", "minimum": 60, "maximum": 86400 },
				"path": { "type": "string" },
				"store": { "type": "string" }
			},
			"required": ["key"],
			"additionalProperties": false
		}
	})
}

fn cms_release_publish_schema() -> Value {
	json!({
		"name": "cms_release_publish",
		"description": "Atomically publishes a Content Release after checking workflow review and agent-publish gates across every staged slot.",
		"inputSchema": {
			"type": "object",
			"properties": {
				"release": { "type": "string", "description": "Release ID or name" },
				"actor_kind": { "type": "string", "enum": ["agent", "human"] },
				"actor_id": { "type": "string" },
				"review_approved": { "type": "boolean" },
				"path": { "type": "string" },
				"store": { "type": "string" }
			},
			"required": ["release"],
			"additionalProperties": false
		}
	})
}

fn cms_redirect_add_schema() -> Value {
	json!({
		"name": "cms_redirect_add",
		"description": "Adds a cycle-checked 301 redirect for a renamed CMS route or slug.",
		"inputSchema": {
			"type": "object",
			"properties": {
				"from": { "type": "string", "description": "Source path starting with /" },
				"to": { "type": "string", "description": "Target path starting with /" },
				"path": { "type": "string" },
				"store": { "type": "string" }
			},
			"required": ["from", "to"],
			"additionalProperties": false
		}
	})
}

fn call_cms_search(arguments: &Value) -> Value {
	let dir = match resolve_dir(arguments) {
		Ok(dir) => dir,
		Err(err) => return err,
	};
	let Some(query) = arguments.get("query").and_then(Value::as_str) else {
		return super::failure("`query` is required");
	};
	let locale = arguments.get("locale").and_then(Value::as_str);
	let limit = arguments
		.get("limit")
		.and_then(Value::as_u64)
		.map_or(20, |v| usize::try_from(v).unwrap_or(20));
	let store = optional_store(arguments);
	match search_entries(&dir, store.as_deref(), query, locale, limit) {
		Ok(hits) => json_ok(&hits),
		Err(err) => super::failure(&err.to_string()),
	}
}

fn call_cms_diff(arguments: &Value) -> Value {
	let dir = match resolve_dir(arguments) {
		Ok(dir) => dir,
		Err(err) => return err,
	};
	let Some(key) = arguments.get("key").and_then(Value::as_str) else {
		return super::failure("`key` is required");
	};
	let store = optional_store(arguments);
	let locale = arguments.get("locale").and_then(Value::as_str);
	let from_rev = arguments.get("from_revision").and_then(Value::as_u64);
	let to_rev = arguments.get("to_revision").and_then(Value::as_u64);
	match diff_slot(&dir, store.as_deref(), key, locale, from_rev, to_rev) {
		Ok(diff) => json_ok(&diff),
		Err(err) => super::failure(&err.to_string()),
	}
}

fn call_cms_history(arguments: &Value) -> Value {
	let dir = match resolve_dir(arguments) {
		Ok(dir) => dir,
		Err(err) => return err,
	};
	let Some(key) = arguments.get("key").and_then(Value::as_str) else {
		return super::failure("`key` is required");
	};
	let store = optional_store(arguments);
	let locale = arguments.get("locale").and_then(Value::as_str);
	match slot_history(&dir, store.as_deref(), key, locale) {
		Ok(history) => json_ok(&history),
		Err(err) => super::failure(&err.to_string()),
	}
}

fn call_cms_create_preview_url(arguments: &Value) -> Value {
	let dir = match resolve_dir(arguments) {
		Ok(dir) => dir,
		Err(err) => return err,
	};
	let Some(key) = arguments.get("key").and_then(Value::as_str) else {
		return super::failure("`key` is required");
	};
	let store = optional_store(arguments);
	let locale = arguments.get("locale").and_then(Value::as_str);
	let release = arguments.get("release").and_then(Value::as_str);
	let origin = arguments
		.get("origin")
		.and_then(Value::as_str)
		.unwrap_or("http://127.0.0.1:3000");
	let ttl = arguments
		.get("ttl_seconds")
		.and_then(Value::as_u64)
		.unwrap_or(3600);
	match mint_preview_url(
		&dir,
		store.as_deref(),
		key,
		locale,
		release,
		origin,
		ttl,
		None,
	) {
		Ok(link) => json_ok(&link),
		Err(err) => super::failure(&err.to_string()),
	}
}

fn call_cms_release_publish(arguments: &Value) -> Value {
	let dir = match resolve_dir(arguments) {
		Ok(dir) => dir,
		Err(err) => return err,
	};
	let Some(release) = arguments.get("release").and_then(Value::as_str) else {
		return super::failure("`release` is required");
	};
	let store = optional_store(arguments);
	let review_approved = arguments
		.get("review_approved")
		.and_then(Value::as_bool)
		.unwrap_or(false);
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
	match release_publish(&dir, store.as_deref(), release, &actor, review_approved) {
		Ok(rel) => json_ok(&rel),
		Err(err) => super::failure(&err.to_string()),
	}
}

fn call_cms_redirect_add(arguments: &Value) -> Value {
	let dir = match resolve_dir(arguments) {
		Ok(dir) => dir,
		Err(err) => return err,
	};
	let Some(from) = arguments.get("from").and_then(Value::as_str) else {
		return super::failure("`from` is required");
	};
	let Some(to) = arguments.get("to").and_then(Value::as_str) else {
		return super::failure("`to` is required");
	};
	let store = optional_store(arguments);
	match redirect_add(&dir, store.as_deref(), from, to) {
		Ok(table) => json_ok(&table),
		Err(err) => super::failure(&err.to_string()),
	}
}
