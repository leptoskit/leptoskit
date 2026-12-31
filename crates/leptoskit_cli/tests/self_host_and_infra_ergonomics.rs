//! End-to-end integration tests for Phase 3 expanded `lk cms` CLI + MCP tools
//! and Phase 6 deployment ergonomics (`lk cloud self-host init|up`,
//! `lk cloud launch --template`, `lk cloud eject`, `lk infra init|up`, and
//! `lk new --template`).

use std::fs;
use std::path::Path;

use clap::Parser as _;
use leptoskit_cli::cli::Cli;
use leptoskit_cli::cli::Command;
use leptoskit_cli::cloud::self_host::SelfHostPreset;
use leptoskit_cli::cloud::self_host::init_self_host_config;
use leptoskit_cli::cloud::self_host::plan_or_run_self_host_up;
use leptoskit_cli::cloud::self_host::resolve_template_launch_plan;
use leptoskit_cli::cloud::self_host::scaffold_cms_template_project;
use leptoskit_cli::cms::CmsActor;
use leptoskit_cli::cms::CmsReleaseStatus;
use leptoskit_cli::cms::CmsSlotValue;
use leptoskit_cli::cms::CmsStarterKind;
use leptoskit_cli::cms::SetSlotRequest;
use leptoskit_cli::cms::add_cms_starter;
use leptoskit_cli::cms::diff_slot;
use leptoskit_cli::cms::get_entry;
use leptoskit_cli::cms::media_register;
use leptoskit_cli::cms::media_remove;
use leptoskit_cli::cms::mint_preview_url;
use leptoskit_cli::cms::promote_stores;
use leptoskit_cli::cms::redirect_add;
use leptoskit_cli::cms::release_add;
use leptoskit_cli::cms::release_create;
use leptoskit_cli::cms::release_publish;
use leptoskit_cli::cms::release_rollback;
use leptoskit_cli::cms::release_schedule;
use leptoskit_cli::cms::search_entries;
use leptoskit_cli::cms::set_slot;
use leptoskit_cli::cms::slot_history;
use leptoskit_cli::cms::studio_url;
use leptoskit_cli::cms::unpublish_slot;
use leptoskit_cli::infra::ergonomics::InfraInitProvider;
use leptoskit_cli::infra::ergonomics::init_infra_config;
use leptoskit_cli::infra::ergonomics::plan_or_run_infra_up;
use leptoskit_cli::mcp::dispatch_message;
use leptoskit_config::LeptoskitConfig;
use serde_json::Value;
use serde_json::json;

fn call_mcp(name: &str, arguments: &Value) -> (bool, Value) {
	let response = dispatch_message(&json!({
		"jsonrpc": "2.0",
		"id": 1,
		"method": "tools/call",
		"params": { "name": name, "arguments": arguments }
	}))
	.expect("MCP response");
	let result = &response["result"];
	let is_error = result["isError"].as_bool().unwrap_or(false);
	let text = result["content"][0]["text"].as_str().expect("text");
	let parsed = serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.to_owned()));
	(is_error, parsed)
}

fn write_cms_config(dir: &Path) {
	fs::write(
		dir.join("leptoskit.toml"),
		r#"
[app]
name = "cms_advanced_demo"

[cms]
enabled = true
space = "acme-cms"
locales = ["en", "fr"]
default_locale = "en"
strict_keys = true

[cms.workflow]
require_review_for = ["legal"]
allow_agent_publish = false
"#,
	)
	.unwrap();
}

#[test]
fn cli_parses_all_new_cms_cloud_self_host_infra_and_template_commands() {
	for argv in [
		vec!["leptoskit", "cms", "add", "blog", "--subdomain", "blog"],
		vec![
			"leptoskit",
			"cms",
			"create",
			"posts",
			"hello",
			"--title",
			"Hello",
			"--draft",
		],
		vec!["leptoskit", "cms", "unpublish", "home.hero"],
		vec!["leptoskit", "cms", "history", "home.hero", "--json"],
		vec!["leptoskit", "cms", "diff", "home.hero", "--json"],
		vec![
			"leptoskit",
			"cms",
			"preview",
			"home.hero",
			"--ttl-seconds",
			"600",
		],
		vec!["leptoskit", "cms", "release", "create", "spring-launch"],
		vec!["leptoskit", "cms", "redirect", "add", "/old", "/new"],
		vec![
			"leptoskit",
			"cms",
			"media",
			"register",
			"hero",
			"https://cdn.example.com/hero.webp",
		],
		vec![
			"leptoskit",
			"cms",
			"promote",
			"--from",
			"staging.json",
			"--dry-run",
		],
		vec!["leptoskit", "cms", "schema", "export"],
		vec!["leptoskit", "cms", "studio", "--print"],
		vec![
			"leptoskit",
			"cloud",
			"self-host",
			"init",
			"--preset",
			"single-box",
		],
		vec!["leptoskit", "cloud", "self-host", "up", "--dry-run"],
		vec![
			"leptoskit",
			"cloud",
			"launch",
			"--template",
			"docs",
			"--domain",
			"docs.example.com",
		],
		vec!["leptoskit", "cloud", "eject", "blog", "--name", "my_blog"],
		vec![
			"leptoskit",
			"cloud",
			"token",
			"create",
			"cms-bot",
			"--scope",
			"cms_read,cms_draft,cms_publish",
		],
		vec![
			"leptoskit",
			"infra",
			"init",
			"--provider",
			"hetzner",
			"--domain",
			"app.example.com",
			"--plugins",
			"cms,apm,cache",
		],
		vec!["leptoskit", "infra", "up", "--dry-run"],
		vec!["leptoskit", "new", "my_blog", "--template", "blog"],
	] {
		let parsed = Cli::try_parse_from(&argv).unwrap_or_else(|e| panic!("failed {argv:?}: {e}"));
		assert!(!matches!(parsed.command, Command::Targets));
	}
}

#[test]
fn cms_releases_scheduling_history_diff_and_preview() {
	let temp = tempfile::tempdir().unwrap();
	write_cms_config(temp.path());

	let human = CmsActor::Human {
		id: "editor".to_owned(),
	};
	let agent = CmsActor::Agent {
		token_id: "bot-1".to_owned(),
	};

	set_slot(
		temp.path(),
		None,
		&SetSlotRequest {
			key: "home.hero".to_owned(),
			locale: Some("en".to_owned()),
			value: CmsSlotValue::Text("Hero v1".to_owned()),
			draft_only: false,
			actor: human.clone(),
			review_approved: false,
			note: Some("v1".to_owned()),
		},
	)
	.unwrap();
	set_slot(
		temp.path(),
		None,
		&SetSlotRequest {
			key: "home.hero".to_owned(),
			locale: Some("en".to_owned()),
			value: CmsSlotValue::Text("Hero v2 draft".to_owned()),
			draft_only: true,
			actor: agent.clone(),
			review_approved: false,
			note: Some("v2 draft".to_owned()),
		},
	)
	.unwrap();

	let diff = diff_slot(temp.path(), None, "home.hero", Some("en"), None, None).unwrap();
	assert!(diff.changed);
	assert_eq!(diff.from_label, "live:r1");
	assert_eq!(diff.to_label, "draft:r2");
	assert_eq!(
		slot_history(temp.path(), None, "home.hero", Some("en"))
			.unwrap()
			.len(),
		1
	);
	assert_eq!(
		studio_url(temp.path(), Some("https://acme.com")),
		"https://acme.com/_leptoskit/cms"
	);

	let preview = mint_preview_url(
		temp.path(),
		None,
		"home.hero",
		Some("en"),
		Some("spring-launch"),
		"https://acme.com",
		900,
		Some("test-secret"),
	)
	.unwrap();
	assert!(
		preview
			.url
			.starts_with("https://acme.com/_leptoskit/cms/preview/")
	);
	assert_eq!(preview.cache_control, "private, no-store");
	assert_eq!(preview.x_robots_tag, "noindex, nofollow");

	let rel = release_create(temp.path(), None, "spring-launch", None).unwrap();
	assert_eq!(rel.status, CmsReleaseStatus::Draft);
	release_add(
		temp.path(),
		None,
		"spring-launch",
		"home.hero",
		Some("en"),
		CmsSlotValue::Text("Spring Hero".to_owned()),
	)
	.unwrap();
	release_add(
		temp.path(),
		None,
		"spring-launch",
		"legal.privacy",
		Some("en"),
		CmsSlotValue::Text("Updated Spring Privacy".to_owned()),
	)
	.unwrap();
	let scheduled =
		release_schedule(temp.path(), None, "spring-launch", "2027-03-20T09:00:00Z").unwrap();
	assert_eq!(scheduled.status, CmsReleaseStatus::Scheduled);

	assert!(release_publish(temp.path(), None, "spring-launch", &agent, true).is_err());
	assert!(release_publish(temp.path(), None, "spring-launch", &human, false).is_err());
	assert_eq!(
		get_entry(temp.path(), None, "home.hero", Some("en"))
			.unwrap()
			.published
			.unwrap()
			.value,
		CmsSlotValue::Text("Hero v1".to_owned())
	);

	let published = release_publish(temp.path(), None, "spring-launch", &human, true).unwrap();
	assert_eq!(published.status, CmsReleaseStatus::Published);
	assert_eq!(
		get_entry(temp.path(), None, "home.hero", Some("en"))
			.unwrap()
			.published
			.unwrap()
			.value,
		CmsSlotValue::Text("Spring Hero".to_owned())
	);
	let rolled = release_rollback(temp.path(), None, "spring-launch", &human).unwrap();
	assert_eq!(rolled.status, CmsReleaseStatus::RolledBack);
	assert_eq!(
		get_entry(temp.path(), None, "home.hero", Some("en"))
			.unwrap()
			.published
			.unwrap()
			.value,
		CmsSlotValue::Text("Hero v1".to_owned())
	);
	assert!(
		get_entry(temp.path(), None, "legal.privacy", Some("en"))
			.unwrap()
			.published
			.is_none()
	);
}

#[test]
fn cms_redirects_media_gc_promote_and_new_mcp_tools() {
	let temp = tempfile::tempdir().unwrap();
	write_cms_config(temp.path());
	let human = CmsActor::Human {
		id: "editor".to_owned(),
	};

	set_slot(
		temp.path(),
		None,
		&SetSlotRequest {
			key: "home.hero".to_owned(),
			locale: Some("en".to_owned()),
			value: CmsSlotValue::Text("Hero v1".to_owned()),
			draft_only: false,
			actor: human.clone(),
			review_approved: false,
			note: Some("v1".to_owned()),
		},
	)
	.unwrap();

	redirect_add(temp.path(), None, "/posts/old", "/posts/new").unwrap();
	assert!(redirect_add(temp.path(), None, "/posts/new", "/posts/old").is_err());

	assert!(
		media_register(
			temp.path(),
			None,
			"xss",
			"https://cdn.acme.com/bad.svg",
			"bad",
			"image/svg+xml",
			100
		)
		.is_err()
	);
	media_register(
		temp.path(),
		None,
		"office",
		"https://cdn.acme.com/office.webp",
		"Office",
		"image/webp",
		4096,
	)
	.unwrap();
	media_register(
		temp.path(),
		None,
		"unused",
		"https://cdn.acme.com/unused.avif",
		"Unused",
		"image/avif",
		2048,
	)
	.unwrap();
	set_slot(
		temp.path(),
		None,
		&SetSlotRequest {
			key: "about.photo".to_owned(),
			locale: Some("en".to_owned()),
			value: CmsSlotValue::from_input(
				leptoskit_cli::cms::SlotValueKind::Image,
				"https://cdn.acme.com/office.webp",
				Some("Office"),
			)
			.unwrap(),
			draft_only: false,
			actor: human.clone(),
			review_approved: false,
			note: None,
		},
	)
	.unwrap();
	assert!(media_remove(temp.path(), None, "office").is_err());
	assert_eq!(
		media_remove(temp.path(), None, "unused").unwrap().id,
		"unused"
	);

	let hits = search_entries(temp.path(), None, "Hero", Some("en"), 10).unwrap();
	assert!(!hits.is_empty());
	let target_store = temp.path().join("prod-store.json");
	let src_store = temp.path().join(".leptoskit/cms-store.json");
	let dry = promote_stores(
		&src_store,
		&target_store,
		&["home.hero".to_owned()],
		&human,
		true,
	)
	.unwrap();
	assert!(!dry[0].applied);
	assert!(!target_store.exists());
	let applied = promote_stores(
		&src_store,
		&target_store,
		&["home.hero".to_owned()],
		&human,
		false,
	)
	.unwrap();
	assert!(applied[0].applied);
	assert!(target_store.is_file());
	assert!(
		!unpublish_slot(temp.path(), None, "home.hero", Some("en"))
			.unwrap()
			.published
	);

	let root = temp.path().to_str().unwrap();
	let (is_err, res) = call_mcp("cms_search", &json!({ "path": root, "query": "Office" }));
	assert!(!is_err, "cms_search failed: {res}");
	assert!(!res.as_array().unwrap().is_empty());

	let (is_err, res) = call_mcp("cms_history", &json!({ "path": root, "key": "home.hero" }));
	assert!(!is_err, "cms_history failed: {res}");
	assert!(!res.as_array().unwrap().is_empty());

	let (is_err, res) = call_mcp(
		"cms_create_preview_url",
		&json!({ "path": root, "key": "home.hero", "origin": "https://acme.com" }),
	);
	assert!(!is_err, "cms_create_preview_url failed: {res}");
	assert_eq!(res["x_robots_tag"], "noindex, nofollow");

	let (is_err, res) = call_mcp(
		"cms_redirect_add",
		&json!({ "path": root, "from": "/legacy", "to": "/modern" }),
	);
	assert!(!is_err, "cms_redirect_add failed: {res}");
	assert_eq!(res["/legacy"], "/modern");
}

#[test]
fn cms_add_starter_and_all_five_templates_validate_config_and_lint_cleanly() {
	let app_dir = tempfile::tempdir().unwrap();
	fs::write(
		app_dir.path().join("leptoskit.toml"),
		"[app]\nname = \"acme_app\"\n",
	)
	.unwrap();
	let outcome = add_cms_starter(
		app_dir.path(),
		CmsStarterKind::Blog,
		None,
		Some("blog"),
		None,
		false,
	)
	.unwrap();
	assert_eq!(outcome.kind, "blog");
	let parsed = LeptoskitConfig::load_from(app_dir.path()).expect("valid config after cms add");
	assert!(parsed.cms.as_ref().unwrap().sites.contains_key("blog"));

	for tpl in ["blog", "docs", "changelog", "landing", "portfolio"] {
		let plan = resolve_template_launch_plan(tpl, Some(&format!("acme-{tpl}")), None).unwrap();
		assert_eq!(plan["template"], tpl);
		assert!(plan["image"].as_str().unwrap().contains(tpl));

		let dir = tempfile::tempdir().unwrap();
		let report = scaffold_cms_template_project(
			tpl,
			dir.path(),
			Some(&format!("my_{tpl}")),
			Some(&format!("{tpl}.acme.com")),
			None,
			false,
		)
		.unwrap();
		assert_eq!(report.template, tpl);

		let cfg = LeptoskitConfig::load_from(dir.path())
			.unwrap_or_else(|e| panic!("template `{tpl}` config invalid: {e}"));
		assert!(cfg.cms.as_ref().unwrap().sites.contains_key(tpl));

		let lint = leptoskit_lint::lint_paths(&[dir.path().join("src")]).expect("lint template");
		assert!(
			lint.diagnostics.is_empty(),
			"template `{tpl}` had lint diagnostics: {:?}",
			lint.diagnostics
		);
	}
}

#[test]
fn self_host_cloud_and_one_off_infra_init_and_dry_run_up() {
	let cloud_dir = tempfile::tempdir().unwrap();
	for (preset, file) in [
		(SelfHostPreset::SingleBox, "single.toml"),
		(SelfHostPreset::Growth, "growth.toml"),
		(SelfHostPreset::ExistingSsh, "ssh.toml"),
	] {
		let cfg_path = cloud_dir.path().join(file);
		let report = init_self_host_config(
			preset,
			"acme-cloud",
			"cloud.acme.com",
			"apps.acme.com",
			"eu",
			"192.0.2.0/24",
			"ops@acme.com",
			"203.0.113.10",
			&cfg_path,
			false,
		)
		.unwrap();
		assert_eq!(report.control_origin, "https://cloud.acme.com");
		assert!(report.app_cloud_snippet.contains("https://cloud.acme.com"));

		let up = plan_or_run_self_host_up(
			&cfg_path,
			&cloud_dir.path().join("out"),
			true,
			false,
			false,
			false,
		)
		.unwrap();
		assert!(up.dry_run);
		assert!(!up.executed);
		assert!(up.steps.len() >= 4);
	}

	let infra_dir = tempfile::tempdir().unwrap();
	let report = init_infra_config(
		infra_dir.path(),
		InfraInitProvider::Hetzner,
		"app.acme.com",
		None,
		None,
		"192.0.2.0/24",
		&["cms".to_owned(), "apm".to_owned(), "cache".to_owned()],
		None,
		false,
	)
	.unwrap();
	assert_eq!(report.provider, "hetzner");
	let cfg = LeptoskitConfig::load_from(infra_dir.path()).expect("valid infra + cms config");
	assert!(cfg.infra.is_some());
	assert!(cfg.cms.as_ref().is_some_and(|c| c.enabled));

	let up_dry = plan_or_run_infra_up(&cfg, true, false, Some("v1.0.0")).unwrap();
	assert!(up_dry.cms_enabled);
	assert!(up_dry.steps.iter().any(|s| s.contains("lk cms audit")));
	assert!(plan_or_run_infra_up(&cfg, false, false, None).is_err());
}
