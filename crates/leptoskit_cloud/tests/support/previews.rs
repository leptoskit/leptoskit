//! Preview deployments, written once and run on SQLite (`deployments.rs`) and
//! Postgres (`postgres.rs`), as `shipping.rs`'s scenarios are.

use leptoskit_cloud::tables::AuditEvent;
use serde_json::Value;
use serde_json::json;

use super::App;
use super::As;
use super::shipping::Shop;
use super::shipping::applied;
use super::shipping::built;

const SECRET: &str = "sk-live-0b7e2c-preview-vault";

fn place(shop: &Shop<'_>, environment: &str) -> Value {
	json!({ "organization": shop.org, "project": "notes", "environment": environment })
}

fn preview(shop: &Shop<'_>, name: &str, from: Option<&str>) -> Value {
	json!({ "organization": shop.org, "project": "notes", "name": name, "from": from })
}

async fn staging(shop: &Shop<'_>) {
	let mut args = place(shop, "staging");
	args["name"] = json!("staging");
	args["kind"] = json!("staging");
	shop.app
		.call("create_environment", args, shop.as_ana())
		.await
		.expect(200);
}

async fn set(shop: &Shop<'_>, operation: &str, environment: &str, name: &str, value: &str) {
	let mut args = place(shop, environment);
	args["name"] = json!(name);
	args["value"] = json!(value);
	shop.app
		.call(operation, args, shop.as_ana())
		.await
		.expect(200);
}

/// Deploys `pr-42`, whose release carries staging's variables and secrets, and
/// the value that was set on the preview itself.
async fn ships_what_it_was_given(shop: &Shop<'_>) {
	let bytes = b"the change";
	let digest = shop.upload(bytes).await;
	shop.deploy("pr-42", &digest, json!({ "database": "sqlite" }))
		.await
		.expect(200);
	let job = shop.build.take().await;
	shop.build
		.finish(&job, built(&job, bytes, &[]))
		.await
		.expect(200);
	let release = shop.cluster.take().await;
	let env = &release["input"]["spec"]["processes"][0]["env"];
	assert_eq!(env["GREETING"], "hello", "{release}");
	assert_eq!(env["COLOUR"], "mint", "{release}");
	assert_eq!(release["secrets"]["API_KEY"], SECRET);
	shop.cluster.finish(&release, applied()).await.expect(200);
}

/// The log of who copied what has the names, once, and no value.
async fn says_what_was_copied(app: &App) {
	let copies = AuditEvent::query()
		.filter(|event| event.action.eq("config.copy"))
		.all(&app.db)
		.await
		.expect("the audit log");
	assert_eq!(copies.len(), 1);
	assert_eq!(
		copies[0].target.as_deref(),
		Some("pr-42 from staging: API_KEY, GREETING")
	);
}

/// A pipeline's token makes a preview with staging's variables and secrets,
/// deploys to it, and removes it again. What was set on the preview itself is
/// kept, and nothing says a secret's value but the release.
pub async fn a_pipeline_makes_and_removes_a_preview(app: &App) {
	let shop = Shop::open(app).await;
	staging(&shop).await;
	set(&shop, "set_variable", "staging", "GREETING", "hello").await;
	set(&shop, "set_variable", "staging", "COLOUR", "coral").await;
	set(&shop, "set_secret", "staging", "API_KEY", SECRET).await;
	// What signs in to a store is no preview's.
	set(
		&shop,
		"set_secret",
		"staging",
		"LEPTOSKIT_PUBLISH_SOLANA_API_KEY",
		"store-key-1234",
	)
	.await;

	let (token, _) = app.token(shop.as_ana(), &shop.org, &["deploy"], None).await;
	let pipeline = As::Bearer(&token);
	let made = app
		.call("prepare_preview", preview(&shop, "pr-42", None), pipeline)
		.await;
	let made = made.expect(200).json();
	assert_eq!(made["created"], true, "{made}");
	assert_eq!(made["environment"]["kind"], "preview", "{made}");
	assert_eq!(made["copied"], json!([]), "{made}");

	set(&shop, "set_variable", "pr-42", "COLOUR", "mint").await;
	let again = app
		.call(
			"prepare_preview",
			preview(&shop, "pr-42", Some("staging")),
			pipeline,
		)
		.await;
	let again = again.expect(200);
	assert!(!again.text.contains(SECRET), "{}", again.text);
	let again = again.json();
	assert_eq!(again["created"], false, "{again}");
	assert_eq!(again["copied"], json!(["API_KEY", "GREETING"]), "{again}");

	ships_what_it_was_given(&shop).await;

	let gone = json!({ "organization": shop.org, "project": "notes", "name": "pr-42" });
	app.call("remove_preview", gone.clone(), pipeline)
		.await
		.expect(200);
	let destroy = shop.cluster.take().await;
	assert_eq!(destroy["input"]["kind"], "destroy_environment");
	let missing = app.call("remove_preview", gone, pipeline).await;
	assert!(
		missing.expect(404).text.contains("environment_not_found"),
		"{}",
		missing.text
	);
	says_what_was_copied(app).await;
}

/// A preview never gets what production has, and the operations for previews
/// touch no other environment.
pub async fn previews_keep_away_from_other_environments(app: &App) {
	let shop = Shop::open(app).await;
	staging(&shop).await;
	set(&shop, "set_secret", "production", "API_KEY", SECRET).await;

	let refused = app
		.call(
			"prepare_preview",
			preview(&shop, "pr-7", Some("production")),
			shop.as_ana(),
		)
		.await;
	assert!(
		refused.expect(403).text.contains("production"),
		"{}",
		refused.text
	);
	// The refusal left no preview behind.
	let listed = app
		.call(
			"environments",
			json!({ "organization": shop.org, "project": "notes" }),
			shop.as_ana(),
		)
		.await;
	assert!(!listed.expect(200).text.contains("pr-7"), "{}", listed.text);

	for environment in ["staging", "production"] {
		for operation in ["prepare_preview", "remove_preview"] {
			let mut args = preview(&shop, environment, None);

			if operation == "remove_preview" {
				args.as_object_mut().expect("arguments").remove("from");
			}

			let refused = app.call(operation, args, shop.as_ana()).await;
			assert!(
				refused.expect(409).text.contains("not_a_preview"),
				"{operation} {environment}: {}",
				refused.text
			);
		}
	}

	// A token that can't deploy can't make one either.
	let (reads, _) = app.token(shop.as_ana(), &shop.org, &["read"], None).await;
	app.call(
		"prepare_preview",
		preview(&shop, "pr-7", None),
		As::Bearer(&reads),
	)
	.await
	.expect(403);
}
