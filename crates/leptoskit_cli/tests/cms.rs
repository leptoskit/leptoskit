//! End-to-end integration tests for `lk cms` CLI commands, local file store,
//! editorial workflow gates, static slot audit, and MCP `cms_*` developer tools.

use std::fs;

use clap::Parser;
use leptoskit_cli::cli::Cli;
use leptoskit_cli::cli::Command;
use leptoskit_cli::cms::CmsActor;
use leptoskit_cli::cms::CmsEntryStatus;
use leptoskit_cli::cms::CmsSlotValue;
use leptoskit_cli::cms::CmsStoreSnapshot;
use leptoskit_cli::cms::SetSlotRequest;
use leptoskit_cli::cms::SlotValueKind;
use leptoskit_cli::cms::audit_project_cms;
use leptoskit_cli::cms::get_entry;
use leptoskit_cli::cms::init_store;
use leptoskit_cli::cms::list_entries;
use leptoskit_cli::cms::load_store;
use leptoskit_cli::cms::publish_draft;
use leptoskit_cli::cms::rollback_slot;
use leptoskit_cli::cms::set_slot;
use leptoskit_cli::mcp::dispatch_message;
use serde_json::Value;
use serde_json::json;

fn write_cms_project(root: &std::path::Path) {
	fs::write(
		root.join("leptoskit.toml"),
		r#"
[app]
name = "cms_cli_demo"

[cms]
enabled = true
space = "demo-space"
default_locale = "en"
locales = ["en", "fr"]
strict_keys = true

[cms.workflow]
require_review_for = ["legal"]
allow_agent_publish = false

[cms.cache]
default_freshness = "stale-while-revalidate"
loading_delay_ms = 200
live_only_slots = ["pricing.*"]
"#,
	)
	.unwrap();

	fs::create_dir_all(root.join("src")).unwrap();
	fs::write(
		root.join("src/slots.rs"),
		r#"
#[derive(Clone, Copy, cms::Slots)]
pub enum SiteSlots {
	#[cms(key = "home.hero-title", fallback = "Welcome")]
	HomeHeroTitle,
	#[cms(key = "about.office-photo", fallback = "/assets/office.webp")]
	AboutOfficePhoto,
	#[cms(key = "pricing.pro-monthly", freshness = "live-only")]
	LivePrice,
	#[cms(key = "legal.privacy", fallback = "Privacy policy")]
	LegalPrivacy,
	#[cms(key = "legacy.banner", deprecated = "Use SiteSlots::HomeHeroTitle")]
	LegacyBanner,
}

#[component]
pub fn HomePage() -> Element {
	View()
		.child(cms::Slot(SiteSlots::HomeHeroTitle))
		.child(cms::ImageSlot(SiteSlots::AboutOfficePhoto).accessibility_label("Office"))
		.child(
			cms::Slot(SiteSlots::LivePrice)
				.pending_after_ms(200, || SkeletonText(1))
				.unavailable(|| Text("Unavailable")),
		)
		.child(cms::Slot(SiteSlots::LegalPrivacy))
		.child(cms::Slot(SiteSlots::LegacyBanner).empty_if_unpublished())
}
"#,
	)
	.unwrap();
}

fn call_mcp_tool(name: &str, arguments: &Value) -> (bool, Value) {
	let response = dispatch_message(&json!({
		"jsonrpc": "2.0",
		"id": 1,
		"method": "tools/call",
		"params": {
			"name": name,
			"arguments": arguments,
		}
	}))
	.expect("MCP response");
	let result = &response["result"];
	let is_error = result["isError"].as_bool().unwrap_or(false);
	let text = result["content"][0]["text"].as_str().expect("text content");
	let parsed = serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.to_owned()));
	(is_error, parsed)
}

#[test]
fn cli_parses_all_cms_subcommands() {
	let parsed = Cli::try_parse_from(["leptoskit", "cms", "audit", "--json", "--deny-warnings"])
		.expect("parse cms audit");
	assert!(matches!(parsed.command, Command::Cms { .. }));

	let parsed = Cli::try_parse_from([
		"leptoskit",
		"cms",
		"set",
		"home.hero-title",
		"Hello CMS",
		"--kind",
		"rich-text",
		"--draft",
		"--agent",
		"agent-1",
	])
	.expect("parse cms set");
	assert!(matches!(parsed.command, Command::Cms { .. }));

	let parsed = Cli::try_parse_from([
		"leptoskit",
		"cms",
		"rollback",
		"home.hero-title",
		"--revision",
		"1",
	])
	.expect("parse cms rollback");
	assert!(matches!(parsed.command, Command::Cms { .. }));
}

#[test]
fn cms_store_publishes_falls_back_locales_and_rolls_back() {
	let temp = tempfile::tempdir().unwrap();
	write_cms_project(temp.path());

	let store_path = init_store(temp.path(), None, None, false).expect("init store");
	assert!(store_path.is_file());
	assert!(
		init_store(temp.path(), None, None, false).is_err(),
		"second init without --force must fail"
	);

	let r1 = set_slot(
		temp.path(),
		None,
		&SetSlotRequest {
			key: "home.hero-title".to_owned(),
			locale: Some("en".to_owned()),
			value: CmsSlotValue::Text("Hero v1".to_owned()),
			draft_only: false,
			actor: CmsActor::Human {
				id: "alice".to_owned(),
			},
			review_approved: false,
			note: Some("initial".to_owned()),
		},
	)
	.expect("publish r1");
	assert!(r1.published);
	assert_eq!(r1.revision, 1);

	let r2 = set_slot(
		temp.path(),
		None,
		&SetSlotRequest {
			key: "home.hero-title".to_owned(),
			locale: Some("en".to_owned()),
			value: CmsSlotValue::Text("Hero v2".to_owned()),
			draft_only: false,
			actor: CmsActor::Human {
				id: "alice".to_owned(),
			},
			review_approved: false,
			note: Some("second".to_owned()),
		},
	)
	.expect("publish r2");
	assert!(r2.published);
	assert_eq!(r2.revision, 2);

	let fr_view = get_entry(temp.path(), None, "home.hero-title", Some("fr")).expect("fr fallback");
	assert_eq!(fr_view.requested_locale, "fr");
	assert_eq!(fr_view.resolved_locale, "en");
	assert_eq!(
		fr_view.published.as_ref().map(|r| &r.value),
		Some(&CmsSlotValue::Text("Hero v2".to_owned()))
	);

	let rolled = rollback_slot(
		temp.path(),
		None,
		"home.hero-title",
		Some("en"),
		1,
		CmsActor::Human {
			id: "alice".to_owned(),
		},
	)
	.unwrap();
	assert!(rolled.published);
	assert_eq!(rolled.revision, 3);
	let after_rb = get_entry(temp.path(), None, "home.hero-title", Some("en")).unwrap();
	assert_eq!(
		after_rb.published.as_ref().map(|r| &r.value),
		Some(&CmsSlotValue::Text("Hero v1".to_owned()))
	);
	assert_eq!(after_rb.revision_count, 3);

	let snap: CmsStoreSnapshot = load_store(&store_path, None).unwrap();
	assert_eq!(snap.space, "demo-space");
	assert_eq!(snap.default_locale, "en");
	assert!(!snap.allow_agent_publish);
	assert_eq!(snap.require_review_for, vec!["legal".to_owned()]);
	assert_eq!(list_entries(temp.path(), None, None).unwrap().len(), 1);
}

#[test]
fn cms_store_enforces_agent_and_review_gates() {
	let temp = tempfile::tempdir().unwrap();
	write_cms_project(temp.path());

	set_slot(
		temp.path(),
		None,
		&SetSlotRequest {
			key: "home.hero-title".to_owned(),
			locale: Some("en".to_owned()),
			value: CmsSlotValue::Text("Live Hero".to_owned()),
			draft_only: false,
			actor: CmsActor::Human {
				id: "alice".to_owned(),
			},
			review_approved: false,
			note: None,
		},
	)
	.unwrap();

	let agent_blocked = set_slot(
		temp.path(),
		None,
		&SetSlotRequest {
			key: "home.hero-title".to_owned(),
			locale: Some("en".to_owned()),
			value: CmsSlotValue::Text("Agent Draft Proposal".to_owned()),
			draft_only: false,
			actor: CmsActor::Agent {
				token_id: "bot-42".to_owned(),
			},
			review_approved: false,
			note: Some("agent update".to_owned()),
		},
	)
	.expect("blocked agent write persists draft");
	assert!(!agent_blocked.published);
	assert_eq!(agent_blocked.status, CmsEntryStatus::InReview);
	assert!(agent_blocked.review_required_reason.is_some());

	let view = get_entry(temp.path(), None, "home.hero-title", Some("en")).unwrap();
	assert_eq!(
		view.published.as_ref().map(|r| &r.value),
		Some(&CmsSlotValue::Text("Live Hero".to_owned()))
	);
	assert_eq!(
		view.draft.as_ref().map(|r| &r.value),
		Some(&CmsSlotValue::Text("Agent Draft Proposal".to_owned()))
	);

	let legal_blocked = set_slot(
		temp.path(),
		None,
		&SetSlotRequest {
			key: "legal.privacy".to_owned(),
			locale: Some("en".to_owned()),
			value: CmsSlotValue::from_input(SlotValueKind::RichText, "# Privacy\nUpdated.", None)
				.unwrap(),
			draft_only: false,
			actor: CmsActor::Human {
				id: "alice".to_owned(),
			},
			review_approved: false,
			note: Some("legal update".to_owned()),
		},
	)
	.unwrap();
	assert!(!legal_blocked.published);
	assert_eq!(legal_blocked.status, CmsEntryStatus::InReview);

	let legal_live = publish_draft(
		temp.path(),
		None,
		"legal.privacy",
		Some("en"),
		CmsActor::Human {
			id: "counsel".to_owned(),
		},
		true,
		Some("approved".to_owned()),
	)
	.unwrap();
	assert!(legal_live.published);
	assert_eq!(legal_live.revision, 1);
}

#[test]
fn cms_audit_discovers_typed_slots_flags_deprecated_and_detects_orphaned_store_keys() {
	let temp = tempfile::tempdir().unwrap();
	write_cms_project(temp.path());

	set_slot(
		temp.path(),
		None,
		&SetSlotRequest {
			key: "deleted.old-promo".to_owned(),
			locale: Some("en".to_owned()),
			value: CmsSlotValue::Text("Stale promo".to_owned()),
			draft_only: false,
			actor: CmsActor::Human {
				id: "alice".to_owned(),
			},
			review_approved: false,
			note: None,
		},
	)
	.unwrap();

	let report = audit_project_cms(temp.path(), None).expect("audit project");
	assert!(report.config_present);
	assert!(report.config_errors.is_empty());
	assert!(report.strict_keys);
	assert!(!report.allow_agent_publish);
	assert_eq!(report.slots.len(), 5);
	assert!(
		report
			.slots
			.iter()
			.any(|s| s.variant_name == "LivePrice" && s.is_live_only)
	);
	assert!(
		report
			.diagnostics
			.iter()
			.any(|d| d.rule == "cms_deprecated_slot"),
		"expected deprecated slot warning: {:?}",
		report.diagnostics
	);
	assert_eq!(
		report.orphaned_store_keys,
		vec!["deleted.old-promo".to_owned()]
	);

	fs::write(
		temp.path().join("src/bad.rs"),
		r#"
#[component]
pub fn BadView() -> Element {
	cms::ImageSlot("raw.magic.string").fallback("/a.webp")
}
"#,
	)
	.unwrap();

	let bad_report = audit_project_cms(temp.path(), None).expect("audit with raw key");
	assert!(
		bad_report
			.diagnostics
			.iter()
			.any(|d| d.rule == "cms_no_raw_key" && d.level == "deny"),
		"strict_keys = true must elevate cms_no_raw_key to deny: {:?}",
		bad_report.diagnostics
	);
	assert!(bad_report.error_count >= 1);
}

#[test]
fn mcp_cms_tools_end_to_end_draft_gate_publish_audit_and_rollback() {
	let temp = tempfile::tempdir().unwrap();
	write_cms_project(temp.path());
	let root = temp.path().to_str().unwrap();

	let (is_err, audit) = call_mcp_tool("cms_audit", &json!({ "path": root }));
	assert!(!is_err, "audit failed: {audit}");
	assert_eq!(audit["slots"].as_array().unwrap().len(), 5);
	assert_eq!(audit["allow_agent_publish"], json!(false));

	let (is_err, draft) = call_mcp_tool(
		"cms_set_draft",
		&json!({
			"path": root,
			"key": "home.hero-title",
			"value": "Agent drafted hero",
			"agent_token_id": "mcp-claude"
		}),
	);
	assert!(!is_err, "draft failed: {draft}");
	assert_eq!(draft["published"], json!(false));
	assert_eq!(draft["status"], json!("Draft"));

	let (is_err, refused) = call_mcp_tool(
		"cms_publish",
		&json!({
			"path": root,
			"key": "home.hero-title"
		}),
	);
	assert!(
		is_err,
		"agent publish must be refused when allow_agent_publish=false"
	);
	assert_eq!(refused["published"], json!(false));
	assert_eq!(refused["status"], json!("InReview"));

	let (is_err, pub1) = call_mcp_tool(
		"cms_publish",
		&json!({
			"path": root,
			"key": "home.hero-title",
			"actor_kind": "human",
			"actor_id": "editor-1"
		}),
	);
	assert!(!is_err, "human publish failed: {pub1}");
	assert_eq!(pub1["published"], json!(true));
	assert_eq!(pub1["revision"], json!(1));

	let (is_err, pub2) = call_mcp_tool(
		"cms_publish",
		&json!({
			"path": root,
			"key": "home.hero-title",
			"value": "Human updated hero v2",
			"actor_kind": "human",
			"actor_id": "editor-1"
		}),
	);
	assert!(!is_err, "human direct publish failed: {pub2}");
	assert_eq!(pub2["revision"], json!(2));

	let (is_err, listed) = call_mcp_tool("cms_list", &json!({ "path": root }));
	assert!(!is_err);
	assert_eq!(listed.as_array().unwrap().len(), 1);

	let (is_err, got) = call_mcp_tool(
		"cms_get",
		&json!({ "path": root, "key": "home.hero-title" }),
	);
	assert!(!is_err);
	assert_eq!(
		got["published"]["value"],
		json!({"Text": "Human updated hero v2"})
	);

	let (is_err, rb) = call_mcp_tool(
		"cms_rollback",
		&json!({
			"path": root,
			"key": "home.hero-title",
			"revision": 1
		}),
	);
	assert!(!is_err, "rollback failed: {rb}");
	assert_eq!(rb["revision"], json!(3));

	let (is_err, after_rb) = call_mcp_tool(
		"cms_get",
		&json!({ "path": root, "key": "home.hero-title" }),
	);
	assert!(!is_err);
	assert_eq!(
		after_rb["published"]["value"],
		json!({"Text": "Agent drafted hero"})
	);
}
