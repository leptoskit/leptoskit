//! End-to-end staging smoke harness over a real PostgreSQL 16 instance.
//!
//! Exercises the full `LeptosKit` Cloud control plane over HTTP backed by a
//! throwaway local PostgreSQL 16 server:
//! 1. Boots the control plane in invite-only mode with the default USD price
//!    catalogue (`hobby`/`pro`/`team` + all 15 meters), Stripe metered billing
//!    enabled, and Solana Subscriptions (`allow_overages = true`) enabled.
//! 2. Verifies invite-only gating (`invite_required`), operator invite issuance
//!    (`issue_cloud_invite`), redemption (`redeem_cloud_invite`), and
//!    organization/project/environment setup.
//! 3. Runs a complete deployment + managed Postgres lifecycle: source upload,
//!    build, release, batched telemetry (`report_status_batch` with
//!    `database_bytes` + `egress_bytes`), and usage metering across compute,
//!    database storage, egress, build minutes, and object storage.
//! 4. Triggers idle hibernation via `sweep()` and wakes the environment via
//!    `wake_environment`, verifying a fresh `Release` job preserves the
//!    database and placement.
//! 5. Subscribes the organization via Solana Subscriptions
//!    (`solana_subscription_prepare` -> `solana_subscription_verify`), raises
//!    the spend cap above the plan default (metered overages enabled), verifies
//!    `solana_collectible_subscriptions` computes base + overage minor units,
//!    and records collection idempotently via `record_solana_collection`.
//! 6. Includes an opt-in live staging smoke test
//!    (`#[ignore = "requires live Solana devnet RPC"]`) wiring real PostgreSQL
//!    16 alongside live `https://api.devnet.solana.com` to verify
//!    `De1egAFMkMWZSN5rYXRj9CAdheBamobVNubTsi9avR44` end-to-end.

#![cfg(not(target_arch = "wasm32"))]

mod support;

#[path = "support/postgres.rs"]
mod postgres;

use std::collections::BTreeMap;
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use ed25519_dalek::Signer as _;
use ed25519_dalek::SigningKey;
use ed25519_dalek::Verifier as _;
use leptoskit_auth::Organization;
use leptoskit_cloud::pricing::Catalogue;
use leptoskit_cloud::server::HttpSolanaRpc;
use leptoskit_cloud::server::PaymentsConfig;
use leptoskit_cloud::server::SolanaPaymentsConfig;
use leptoskit_cloud::server::SolanaPlanSpec;
use leptoskit_cloud::server::SolanaRpc as _;
use leptoskit_cloud::solana::IX_TRANSFER_SUBSCRIPTION;
use leptoskit_cloud::solana::SUBSCRIPTIONS_PROGRAM_ID;
use leptoskit_cloud::solana::SolanaAddress;
use leptoskit_cloud::solana::TransferData;
use leptoskit_cloud::solana::assemble_legacy_transaction_base64;
use leptoskit_cloud::solana::compile_legacy_message;
use leptoskit_cloud::solana::decode_short_u16;
use leptoskit_cloud::solana::find_associated_token_address;
use leptoskit_cloud::solana::find_plan;
use leptoskit_cloud::solana::find_subscription_authority;
use leptoskit_cloud::solana::find_subscription_delegation;
use leptoskit_cloud::solana::spl_token_program_id;
use leptoskit_cloud::solana::subscriptions_program_id;
use leptoskit_cloud::solana::transfer_subscription_ix;
use leptoskit_cloud::solana::usdc_devnet_mint;
use leptoskit_cloud::tables::Deployment;
use leptoskit_cloud::tables::Environment;
use leptoskit_cloud::tables::Job;
use leptoskit_cloud::tables::MeterExport;
use leptoskit_cloud::tables::OrgMeteringState;
use leptoskit_cloud::tables::Placement;
use leptoskit_cloud::tables::SourceArchive;
use leptoskit_cloud::tables::StatusReport;
use serde_json::Value;
use serde_json::json;
use support::App;
use support::As;
use support::shipping;
use support::shipping::Worker;
use support::subscriptions::PRO_PRICE;
use support::subscriptions::SolanaTestCluster;
use support::subscriptions::TEAM_PRICE;
use support::subscriptions::Till;
use support::subscriptions::WEBHOOK_SECRET;

const DEVNET_RPC_URL: &str = "https://api.devnet.solana.com";
const BPF_LOADER_UPGRADEABLE_ID: &str = "BPFLoaderUpgradeab1e11111111111111111111111";
const SECONDS_PER_MONTH: i64 = 730 * 3_600;

/// Default production USD price catalogue (`hobby`/`pro`/`team` + all 15
/// meters), matching `leptoskit_cloud_platform::pricing::default_catalogue()`.
fn default_usd_catalogue() -> Catalogue {
	leptoskit_cloud::server::catalogue_from_json(
		r#"{
			"currency": "usd",
			"plans": [
				{
					"id": "hobby",
					"name": "Hobby",
					"monthly": 0,
					"included_usage": 0,
					"allowances": {
						"build_minutes_linux": 60,
						"compute_seconds_xs": 72000,
						"database_storage_mb_months": 512,
						"egress_mb": 5120,
						"notification_pushes": 5000,
						"object_storage_mb_months": 1024
					},
					"limits": {
						"organizations": 1,
						"projects": 2,
						"custom_domains": 0,
						"max_size": "xs",
						"max_replicas": 1,
						"require_sleep": true
					},
					"spend_cap": 0
				},
				{
					"id": "pro",
					"name": "Pro",
					"monthly": 2900,
					"included_usage": 1000,
					"allowances": {
						"build_minutes_linux": 500,
						"database_storage_mb_months": 10240,
						"egress_mb": 102400,
						"notification_pushes": 100000,
						"object_storage_mb_months": 25600
					},
					"limits": {
						"organizations": 5,
						"projects": 20,
						"custom_domains": 20,
						"max_size": "l",
						"max_replicas": 10,
						"require_sleep": false
					},
					"spend_cap": 5000
				},
				{
					"id": "team",
					"name": "Team",
					"monthly": 9900,
					"included_usage": 3500,
					"allowances": {
						"build_minutes_linux": 2000,
						"database_storage_mb_months": 51200,
						"egress_mb": 512000,
						"notification_pushes": 500000,
						"object_storage_mb_months": 102400
					},
					"limits": {
						"organizations": 20,
						"projects": null,
						"custom_domains": null,
						"max_size": null,
						"max_replicas": null,
						"require_sleep": false
					},
					"spend_cap": 25000
				}
			],
			"meters": {
				"build_minutes_linux": { "minor": 1, "per": 1 },
				"build_minutes_macos": { "minor": 8, "per": 1 },
				"compute_seconds_xs": { "minor": 1, "per": 5000 },
				"compute_seconds_s": { "minor": 1, "per": 2500 },
				"compute_seconds_m": { "minor": 1, "per": 1250 },
				"compute_seconds_l": { "minor": 1, "per": 625 },
				"compute_seconds_xl": { "minor": 2, "per": 625 },
				"custom_hostname_months": { "minor": 100, "per": 1 },
				"database_hours_s": { "minor": 3, "per": 1 },
				"database_hours_m": { "minor": 6, "per": 1 },
				"database_hours_l": { "minor": 12, "per": 1 },
				"database_storage_mb_months": { "minor": 1, "per": 40 },
				"egress_mb": { "minor": 1, "per": 500 },
				"notification_pushes": { "minor": 1, "per": 2000 },
				"object_storage_mb_months": { "minor": 1, "per": 200 }
			}
		}"#,
	)
	.expect("default USD catalogue parses")
}

fn stripe_payments_config(till: &Till) -> PaymentsConfig {
	PaymentsConfig {
		provider: Arc::new(till.clone()),
		webhook_secret: WEBHOOK_SECRET.to_owned(),
		livemode: false,
		prices: BTreeMap::from([
			("pro".to_owned(), PRO_PRICE.to_owned()),
			("team".to_owned(), TEAM_PRICE.to_owned()),
		]),
		meter_events: BTreeMap::from([
			(
				"build_minutes_linux".to_owned(),
				"lk_build_linux".to_owned(),
			),
			("compute_seconds_xs".to_owned(), "lk_compute_xs".to_owned()),
			(
				"database_storage_mb_months".to_owned(),
				"lk_db_storage".to_owned(),
			),
			("egress_mb".to_owned(), "lk_egress".to_owned()),
			(
				"object_storage_mb_months".to_owned(),
				"lk_obj_storage".to_owned(),
			),
		]),
		automatic_tax: false,
	}
}

async fn start_postgres_control(
	configure: impl FnOnce(&mut leptoskit_cloud::server::ControlConfig),
) -> Option<(postgres::Postgres, App)> {
	let server = postgres::Postgres::start()?;
	let url = server.database();
	let db = leptoskit_db::Db::connect(&url).await.expect("connect");
	db.migrate(leptoskit_cloud::POSTGRES_MIGRATIONS)
		.await
		.expect("Postgres migrations apply");
	let app = support::app_with(db, configure).await;
	Some((server, app))
}

fn meter_quantity(usage: &Value, meter: &str) -> u64 {
	usage["quantities"]
		.as_array()
		.expect("quantities")
		.iter()
		.find(|entry| entry["meter"] == meter)
		.and_then(|entry| entry["quantity"].as_u64())
		.unwrap_or(0)
}

async fn setup_workers<'a>(app: &'a App, ops: &str) -> (Worker<'a>, Worker<'a>) {
	shipping::register_cluster(app, ops, "eu-one").await;
	app.call(
		"set_cluster_facts",
		json!({
			"name": "eu-one",
			"facts": {
				"runtime_class": "gvisor",
				"wakes_sleeping": true,
				"postgres": {
					"namespace": "leptoskit-postgres",
					"host": "postgres-rw.leptoskit-postgres.svc",
					"port": 5432,
					"tls": true,
					"dedicated_supported": true,
				},
			},
		}),
		As::Session(ops),
	)
	.await
	.expect(200);
	let build = shipping::pair(app, ops, json!({ "role": "build" }), "staging-builder").await;
	let cluster = shipping::pair(
		app,
		ops,
		json!({ "role": "cluster", "cluster": "eu-one" }),
		"staging-cluster-worker",
	)
	.await;
	(build, cluster)
}

/// Phase 1: Invite-only gating -> operator invite -> user redemption ->
/// org/project/environment setup.
async fn verify_invite_and_onboarding(app: &App, ops: &str) -> (String, String) {
	let ada = app.sign_in("ada@example.com").await;
	let before = app
		.call("whoami", json!({}), As::Session(&ada))
		.await
		.expect(200)
		.json();
	assert_eq!(before["admitted"], false, "{before}");
	app.call("organizations", json!({}), As::Session(&ada))
		.await
		.refused(403, "invite_required");

	let issued = app
		.call(
			"issue_cloud_invite",
			json!({ "email": "ada@example.com", "note": "staging smoke" }),
			As::Session(ops),
		)
		.await
		.expect(200)
		.json();
	let code = issued["code"].as_str().expect("invite code").to_owned();
	assert!(code.starts_with("lki_"), "{code}");
	assert!(
		app.find_in_every_table(&code).await.is_empty(),
		"invite code must never be stored in cleartext"
	);

	let admitted = app
		.call(
			"redeem_cloud_invite",
			json!({ "code": code }),
			As::Session(&ada),
		)
		.await
		.expect(200)
		.json();
	assert_eq!(admitted["personal"], true, "{admitted}");
	let org = admitted["slug"].as_str().expect("org slug").to_owned();

	// Hobby allows 1 hobby org (the personal org just created).
	app.call(
		"create_organization",
		json!({ "slug": "second-hobby", "name": "Second Hobby" }),
		As::Session(&ada),
	)
	.await
	.refused(403, "quota_exceeded");

	// Create project and staging environment in the personal org.
	app.project(As::Session(&ada), &org, "notes").await;
	app.call(
		"create_environment",
		json!({
			"organization": org,
			"project": "notes",
			"name": "staging",
			"kind": "staging",
		}),
		As::Session(&ada),
	)
	.await
	.expect(200);

	(ada, org)
}

/// Phase 2a: Upload archive -> build -> release with managed Postgres.
async fn verify_deploy_and_postgres(
	app: &App,
	ada: &str,
	org: &str,
	build: &Worker<'_>,
	cluster: &Worker<'_>,
) {
	let digest = shipping::upload(app, As::Session(ada), org, "notes", b"staging v1").await;
	app.call(
		"deploy",
		json!({
			"organization": org,
			"project": "notes",
			"environment": "production",
			"source": { "kind": "upload", "archive": digest },
			"config": {
				"cloud": {
					"database": { "size": "shared", "backups": "daily" },
					"environments": {
						"production": {
							"size": "xs",
							"min": 0,
							"max": 1,
							"sleep": "when-idle",
						},
					},
				},
				"app": { "database": "postgres" },
			},
			"host": "staging-smoke",
		}),
		As::Session(ada),
	)
	.await
	.expect(200);

	let build_job = build.take().await;
	build
		.log(&build_job, 0, &["compiling notes_server"])
		.await
		.expect(200);
	build
		.finish(
			&build_job,
			shipping::built(&build_job, b"staging-img-v1", &["0001_init"]),
		)
		.await
		.expect(200);

	let release_job = cluster.take().await;
	assert_eq!(release_job["input"]["kind"], "release");
	assert_eq!(
		release_job["input"]["database"]["size"], "shared",
		"release job must include managed Postgres: {release_job}"
	);
	assert!(
		release_job["secrets"]["DATABASE_URL"]
			.as_str()
			.is_some_and(|url| url.starts_with("postgres://")),
		"release claim must carry DATABASE_URL secret: {release_job}"
	);
	cluster
		.finish(&release_job, shipping::applied())
		.await
		.expect(200);

	let db_summary = app
		.call(
			"database",
			json!({ "organization": org, "project": "notes", "environment": "production" }),
			As::Session(ada),
		)
		.await
		.expect(200)
		.json();
	assert_eq!(db_summary["ready"], true, "{db_summary}");
	assert_eq!(db_summary["size"], "shared", "{db_summary}");
}

/// Phase 2b: Object storage sweep + `report_status_batch` telemetry metering
/// across compute, database storage, egress, build minutes, and object storage.
async fn verify_metering_telemetry(app: &App, ada: &str, org: &str, cluster: &Worker<'_>) -> Value {
	app.control.sweep().await.expect("baseline sweep");
	SourceArchive::update()
		.filter(|row| row.id.is_not_null())
		.set(|row| row.size, 10_000_000_i64)
		.run(&app.system())
		.await
		.expect("set archive size for storage metering");
	OrgMeteringState::update()
		.filter(|row| row.id.is_not_null())
		.set(
			|row| row.object_storage_metered_at,
			Some(leptoskit_db::now() - chrono::TimeDelta::seconds(SECONDS_PER_MONTH)),
		)
		.run(&app.system())
		.await
		.expect("age object storage meter state");
	app.control.sweep().await.expect("storage metering sweep");

	let listed = cluster
		.call("cluster_environments", json!({}))
		.await
		.expect(200)
		.json();
	let prod_ref = listed
		.as_array()
		.expect("cluster environments")
		.iter()
		.find(|entry| entry["environment"]["environment"]["slug"] == "production")
		.expect("production listed")["environment"]
		.clone();
	let prod_id = prod_ref["environment"]["id"]
		.as_str()
		.expect("env id")
		.to_owned();

	let batch_item = |db_bytes: u64, egress_bytes: u64| {
		json!({
			"environment": prod_id,
			"observed": {
				"environment": prod_ref,
				"processes": [{
					"name": "app",
					"ready_replicas": 1,
					"desired_replicas": 1,
					"image": "registry.example.test/app@sha256:aa",
					"state": "Ready",
				}],
				"database_bytes": db_bytes,
				"egress_bytes": egress_bytes,
			},
		})
	};

	let r1 = cluster
		.call(
			"report_status_batch",
			json!({ "items": [batch_item(100_000_000_000, 2_500_000)] }),
		)
		.await
		.expect(200)
		.json();
	assert_eq!(r1["reported"], 1, "{r1}");

	StatusReport::update()
		.filter(|row| row.id.is_not_null())
		.set(
			|row| row.metered_at,
			Some(leptoskit_db::now() - chrono::TimeDelta::seconds(300)),
		)
		.run(&app.system())
		.await
		.expect("age status report for second telemetry sample");

	let r2 = cluster
		.call(
			"report_status_batch",
			json!({ "items": [batch_item(100_000_000_000, 1_500_000)] }),
		)
		.await
		.expect(200)
		.json();
	assert_eq!(r2["reported"], 1, "{r2}");

	let usage = app
		.call("usage", json!({ "organization": org }), As::Session(ada))
		.await
		.expect(200)
		.json();
	assert_eq!(meter_quantity(&usage, "build_minutes_linux"), 1, "{usage}");
	assert_eq!(meter_quantity(&usage, "compute_seconds_xs"), 300, "{usage}");
	assert_eq!(
		meter_quantity(&usage, "database_storage_mb_months"),
		11,
		"{usage}"
	);
	assert_eq!(meter_quantity(&usage, "egress_mb"), 4, "{usage}");
	assert!(
		meter_quantity(&usage, "object_storage_mb_months") >= 10,
		"{usage}"
	);

	prod_ref
}

/// Phase 3a: Idle hibernation via `sweep()` preserves live deployment and
/// placement metadata.
async fn verify_idle_hibernation(
	app: &App,
	cluster: &Worker<'_>,
	prod_ref: &Value,
) -> (
	leptoskit_db::Id<Environment>,
	leptoskit_db::Id<leptoskit_cloud::tables::Cluster>,
) {
	let prod_id = prod_ref["environment"]["id"].as_str().expect("env id");
	let old = (leptoskit_db::now() - chrono::TimeDelta::days(20)).to_rfc3339();
	app.system()
		.run_script(&format!(
			"UPDATE \"environment_placements\" SET \"updated_at\" = '{old}';UPDATE \
			 \"deployments\" SET \"updated_at\" = '{old}';"
		))
		.await
		.expect("backdate placement and deployment past hibernation threshold");

	cluster
		.call(
			"report_status_batch",
			json!({
				"items": [{
					"environment": prod_id,
					"observed": {
						"environment": prod_ref,
						"processes": [{
							"name": "app",
							"ready_replicas": 0,
							"desired_replicas": 0,
							"image": "registry.example.test/app@sha256:aa",
							"state": "Sleeping",
						}],
					},
				}],
			}),
		)
		.await
		.expect(200);

	let swept = app.control.sweep().await.expect("hibernation sweep");
	assert_eq!(swept.hibernated, 1, "{swept:?}");

	let suspend_job = cluster.take().await;
	assert_eq!(suspend_job["input"]["kind"], "suspend_environment");
	assert_eq!(suspend_job["input"]["reason"], "idle_hibernation");
	assert_eq!(suspend_job["input"]["mode"], "hibernate");
	cluster
		.finish(
			&suspend_job,
			json!({ "kind": "suspend_environment", "result": "suspended" }),
		)
		.await
		.expect(200);

	let prod_env = Environment::query()
		.filter(|row| row.name.eq("production"))
		.one(&app.system())
		.await
		.expect("production env");
	let placement = Placement::query()
		.filter(|row| row.environment_id.eq(prod_env.id))
		.one(&app.system())
		.await
		.expect("placement kept during hibernation");
	assert_eq!(
		placement.suspended_reason.as_deref(),
		Some("idle_hibernation")
	);
	assert!(
		Deployment::query()
			.filter(|row| row.live_environment.eq(Some(prod_env.id)))
			.first(&app.system())
			.await
			.expect("live deployment query")
			.is_some(),
		"live deployment must stay intact while hibernated"
	);

	(prod_env.id, placement.cluster_id)
}

/// Phase 3b: `wake_environment` queues a fresh `Release` job preserving
/// managed Postgres & placement, and succeeds idempotently once awake.
async fn verify_wake_environment(
	app: &App,
	ada: &str,
	org: &str,
	cluster: &Worker<'_>,
	prod_env_id: leptoskit_db::Id<Environment>,
	expected_cluster_id: leptoskit_db::Id<leptoskit_cloud::tables::Cluster>,
) {
	let woken = app
		.call(
			"wake_environment",
			json!({ "organization": org, "project": "notes", "environment": "production" }),
			As::Session(ada),
		)
		.await
		.expect(200)
		.json();
	assert_eq!(
		woken,
		json!({ "queued": true, "environment": "production" })
	);

	let wake_release = cluster.take().await;
	assert_eq!(wake_release["input"]["kind"], "release");
	assert_eq!(
		wake_release["input"]["database"]["size"], "shared",
		"wake release must preserve managed Postgres config: {wake_release}"
	);
	assert!(
		wake_release["secrets"]["DATABASE_URL"]
			.as_str()
			.is_some_and(|url| url.starts_with("postgres://")),
		"wake release must preserve DATABASE_URL secret: {wake_release}"
	);
	cluster
		.finish(&wake_release, shipping::applied())
		.await
		.expect(200);

	let awake_placement = Placement::query()
		.filter(|row| row.environment_id.eq(prod_env_id))
		.one(&app.system())
		.await
		.expect("placement after wake");
	assert_eq!(awake_placement.suspended_reason, None);
	assert_eq!(awake_placement.cluster_id, expected_cluster_id);

	let idempotent = app
		.call(
			"wake_environment",
			json!({ "organization": org, "project": "notes", "environment": "production" }),
			As::Session(ada),
		)
		.await
		.expect(200)
		.json();
	assert_eq!(
		idempotent,
		json!({ "queued": false, "environment": "production" })
	);
}

/// Phase 4a: Autonomous agent prepares & verifies a Solana Subscription,
/// unlocks multi-org creation, and raises the spend cap above the plan default.
async fn verify_solana_subscribe_and_raise_cap(
	app: &App,
	ada: &str,
	org: &str,
	solana: &SolanaTestCluster,
) -> SolanaAddress {
	let (agent_token, _) = app
		.token(As::Session(ada), org, &["billing", "deploy"], None)
		.await;
	let agent = As::Bearer(&agent_token);

	let subscriber = SolanaAddress::from_bytes([0x61; 32]);
	let subscriber_str = subscriber.to_string();

	let prepared = app
		.call(
			"solana_subscription_prepare",
			json!({
				"organization": org,
				"plan": "pro",
				"subscriber": subscriber_str,
			}),
			agent,
		)
		.await
		.expect(200)
		.json();
	assert_eq!(prepared["plan_slug"], "pro", "{prepared}");
	assert_eq!(prepared["needs_ata_create"], true, "{prepared}");
	assert_eq!(prepared["needs_authority_init"], true, "{prepared}");
	assert_eq!(
		prepared["instructions"].as_array().unwrap().len(),
		3,
		"{prepared}"
	);

	let (_, delegation_pda) =
		solana.seed_subscription_with_pulled(subscriber, solana.amount * 3, 0, 0);
	let sub_sig = leptoskit_db::base58::encode(&[0x15u8; 64]);
	let verified = app
		.call(
			"solana_subscription_verify",
			json!({
				"organization": org,
				"plan": "pro",
				"subscriber": subscriber_str,
				"tx_signature": sub_sig,
			}),
			agent,
		)
		.await
		.expect(200)
		.json();
	assert_eq!(verified["plan"], "pro", "{verified}");
	assert_eq!(verified["provider"], "solana", "{verified}");
	assert_eq!(verified["status"], "active", "{verified}");
	assert_eq!(
		verified["solana"]["delegation_pda"],
		delegation_pda.to_string()
	);

	app.call(
		"create_organization",
		json!({ "slug": "acme-staging", "name": "Acme Staging" }),
		As::Session(ada),
	)
	.await
	.expect(200);

	let cap = app
		.call(
			"set_spend_cap",
			json!({ "organization": org, "cap": 20_000 }),
			As::Session(ada),
		)
		.await
		.expect(200)
		.json();
	assert_eq!(cap, json!({ "cap": 20_000, "own": true }));

	subscriber
}

/// Phase 4b: Incur 1,649 additional Linux build minutes (+1 already recorded =
/// 1,650), pushing Pro past its 500-minute allowance and $10 included usage by
/// 150 cents.
async fn incur_staging_build_overage(
	app: &App,
	ada: &str,
	org: &str,
	build: &Worker<'_>,
	cluster: &Worker<'_>,
) {
	let digest = shipping::upload(app, As::Session(ada), org, "notes", b"staging v2").await;
	app.call(
		"deploy",
		json!({
			"organization": org,
			"project": "notes",
			"environment": "staging",
			"source": { "kind": "upload", "archive": digest },
			"config": { "app": {} },
			"host": "staging-smoke",
		}),
		As::Session(ada),
	)
	.await
	.expect(200);
	let long_build = build.take().await;
	let long_build_id =
		uuid::Uuid::parse_str(long_build["job"].as_str().expect("job id")).expect("uuid");
	Job::update()
		.filter(|row| row.id.eq(leptoskit_db::Id::<Job>::from_uuid(long_build_id)))
		.set(
			|row| row.claimed_at,
			Some(leptoskit_db::now() - chrono::TimeDelta::seconds(1_649 * 60)),
		)
		.run(&app.system())
		.await
		.expect("age build job claimed_at");
	build
		.finish(
			&long_build,
			shipping::built(&long_build, b"staging-img-v2", &[]),
		)
		.await
		.expect(200);
	let staging_release = cluster.take().await;

	cluster
		.finish(&staging_release, shipping::applied())
		.await
		.expect(200);
}

/// Phase 4c: Verify `solana_collectible_subscriptions` computes base + overage
/// minor units, and record collection idempotently via
/// `record_solana_collection`.
async fn verify_solana_overage_collection(
	app: &App,
	ops: &str,
	org: &str,
	solana: &SolanaTestCluster,
	subscriber: SolanaAddress,
) {
	let period = chrono::Utc::now().format("%Y-%m").to_string();
	let collectibles = app
		.call(
			"solana_collectible_subscriptions",
			json!({ "organization": org }),
			As::Session(ops),
		)
		.await
		.expect(200)
		.json();
	let items = collectibles.as_array().expect("collectibles array");
	assert_eq!(items.len(), 1, "{collectibles}");
	let due = &items[0];
	assert_eq!(due["organization_slug"], org);
	assert_eq!(due["plan_slug"], "pro");
	assert_eq!(due["base_amount_atomic"], 29_000);

	assert_eq!(due["overage_amount_minor"], 150);
	assert_eq!(due["total_due_atomic"], 30_500);
	assert_eq!(due["spend_cap_minor"], 20_000);
	assert_eq!(due["billing_period"], period);

	let pull_sig = leptoskit_db::base58::encode(&[0x22u8; 64]);
	let blockhash = SolanaAddress::from_bytes([7; 32]).to_string();
	let amount_atomic = 30_500;
	app.call("reserve_solana_collection", json!({"organization_id":due["organization_id"],"quote_fingerprint":serde_json::from_value::<leptoskit_cloud::operator::CollectibleSolanaSubscription>(due.clone()).unwrap().fingerprint().unwrap(),"attempt":{"billing_period":period,"tx_signature":pull_sig,"blockhash":blockhash,"amount_atomic":amount_atomic,"overage_minor":150}}),As::Session(ops)).await.expect(200);
	solana.seed_subscription_with_pulled(subscriber, solana.amount * 3, 0, amount_atomic);
	solana.seed_collection(&blockhash, subscriber, &pull_sig, amount_atomic);
	let record_args = json!({
		"organization_id": due["organization_id"],
		"billing_period": period,
		"tx_signature": pull_sig,
		"amount_atomic": amount_atomic,
		"overage_amount_minor": 150,
	});
	let first = app
		.call(
			"record_solana_collection",
			record_args.clone(),
			As::Session(ops),
		)
		.await
		.expect(200)
		.json();

	assert_eq!(first["recorded"], true, "{first}");
	assert_eq!(first["synced"], true, "{first}");
	assert_eq!(first["amount_atomic"], amount_atomic);
	assert_eq!(first["overage_amount_minor"], 150);

	let replay = app
		.call("record_solana_collection", record_args, As::Session(ops))
		.await
		.expect(200)
		.json();
	assert_eq!(replay["recorded"], false, "{replay}");
	assert_eq!(replay["collected_at"], first["collected_at"]);

	let org_row = Organization::query()
		.filter(|row| row.slug.eq(org))
		.one(&app.system())
		.await
		.expect("org row");
	let exported = MeterExport::query()
		.filter(|row| {
			row.organization_id.eq(org_row.id)
				& row.period.eq(period.as_str())
				& row.meter.eq("solana_overage_minor")
		})
		.one(&app.system())
		.await
		.expect("solana meter_export row");
	assert_eq!(exported.exported_quantity, 150);

	let remaining = app
		.call(
			"solana_collectible_subscriptions",
			json!({ "organization": org }),
			As::Session(ops),
		)
		.await
		.expect(200)
		.json();
	assert_eq!(remaining.as_array().unwrap().len(), 0, "{remaining}");
}

#[tokio::test]
async fn staging_smoke_invite_deploy_meter_hibernate_wake_and_solana_overages() {
	let till = Till::default();
	let solana = SolanaTestCluster::new();
	let stripe_cfg = stripe_payments_config(&till);
	let solana_cfg = solana.config_with_overages(true);

	let Some((_postgres, app)) = start_postgres_control(move |config| {
		config.invite_only = true;
		config.catalogue = Some(default_usd_catalogue());
		config.payments = Some(stripe_cfg);
		config.solana_payments = Some(solana_cfg);
		config.shipping.hibernation_after_days = Some(14);
	})
	.await
	else {
		return;
	};

	let ops = shipping::operator(&app).await;
	let (build, cluster) = setup_workers(&app, &ops).await;
	let (ada, org) = verify_invite_and_onboarding(&app, &ops).await;
	verify_deploy_and_postgres(&app, &ada, &org, &build, &cluster).await;
	let prod_ref = verify_metering_telemetry(&app, &ada, &org, &cluster).await;
	let (prod_env_id, cluster_id) = verify_idle_hibernation(&app, &cluster, &prod_ref).await;
	verify_wake_environment(&app, &ada, &org, &cluster, prod_env_id, cluster_id).await;
	let subscriber = verify_solana_subscribe_and_raise_cap(&app, &ada, &org, &solana).await;

	incur_staging_build_overage(&app, &ada, &org, &build, &cluster).await;
	verify_solana_overage_collection(&app, &ops, &org, &solana, subscriber).await;
}

/// Live staging smoke test pairing a real PostgreSQL 16 control plane with
/// live Solana devnet JSON-RPC (`https://api.devnet.solana.com`), verifying
/// the deployed Subscriptions program
/// (`De1egAFMkMWZSN5rYXRj9CAdheBamobVNubTsi9avR44`) and end-to-end
/// control-plane RPC integration without requiring funded devnet SOL.
#[tokio::test]
#[ignore = "requires live Solana devnet RPC"]
async fn staging_smoke_live_postgres_and_solana_devnet() {
	let rpc = Arc::new(HttpSolanaRpc::new(DEVNET_RPC_URL).expect("valid devnet RPC URL"));
	let program_id = subscriptions_program_id();
	assert_eq!(program_id.to_string(), SUBSCRIPTIONS_PROGRAM_ID);
	let bpf_loader =
		SolanaAddress::parse(BPF_LOADER_UPGRADEABLE_ID).expect("valid BPFLoaderUpgradeable");

	// 1. Live devnet verification of the deployed Subscriptions program +
	//    blockhash.
	let program_account = rpc
		.get_account(&program_id)
		.await
		.expect("devnet getAccountInfo succeeds")
		.expect("Subscriptions program exists on Solana devnet");
	assert!(program_account.executable);
	assert_eq!(program_account.owner, bpf_loader);
	assert!(program_account.lamports > 0);

	let blockhash = rpc
		.get_latest_blockhash()
		.await
		.expect("devnet getLatestBlockhash succeeds");
	let blockhash_bytes = leptoskit_db::base58::decode_exact::<32>(&blockhash)
		.expect("live devnet blockhash decodes to 32 bytes");
	assert_ne!(blockhash_bytes, [0u8; 32]);

	// 2. Boot real PostgreSQL 16 control plane in invite-only mode wired
	//    directly
	// to live Solana devnet RPC
	// (`De1egAFMkMWZSN5rYXRj9CAdheBamobVNubTsi9avR44`).
	let puller_key = SigningKey::from_bytes(&[0x5Au8; 32]);
	let merchant = SolanaAddress::from_bytes(puller_key.verifying_key().to_bytes());
	let mint = usdc_devnet_mint();
	let token_program = spl_token_program_id();
	let plan_id = 42_424_242_u64;
	let plan_pda = find_plan(&program_id, &merchant, plan_id)
		.expect("canonical Plan PDA")
		.address;
	let devnet_solana_cfg = SolanaPaymentsConfig {
		cluster: "devnet".to_owned(),
		rpc: Arc::clone(&rpc) as Arc<dyn leptoskit_cloud::server::SolanaRpc>,
		rpc_url_public: DEVNET_RPC_URL.to_owned(),
		program_id,
		merchant,
		mint,
		token_program,
		plans: BTreeMap::from([(
			"pro".to_owned(),
			SolanaPlanSpec {
				plan_pda,
				plan_id,
				amount: 29_000_000,
				period_hours: 720,
				created_at: 1_700_000_000,
			},
		)]),
		allow_overages: true,
		collection_rate: None,
	};

	let Some((_postgres, app)) = start_postgres_control(move |config| {
		config.invite_only = true;
		config.catalogue = Some(default_usd_catalogue());
		config.solana_payments = Some(devnet_solana_cfg);
	})
	.await
	else {
		return;
	};

	let ops = shipping::operator(&app).await;
	let (ada, org) = verify_invite_and_onboarding(&app, &ops).await;

	// 3. Control-plane `subscription` advertises live devnet Solana config.
	let sub = app
		.call(
			"subscription",
			json!({ "organization": org }),
			As::Session(&ada),
		)
		.await
		.expect(200)
		.json();
	assert_eq!(sub["plan"], "hobby", "{sub}");
	assert_eq!(sub["solana_payments"], true, "{sub}");
	assert_eq!(sub["solana_sold"][0]["plan"], "pro", "{sub}");
	assert_eq!(sub["solana_sold"][0]["plan_pda"], plan_pda.to_string());

	// 4. Calling `solana_subscription_prepare` and `solana_subscription_verify`
	// through the Postgres 16 control plane hits live devnet
	// `getMultipleAccounts` and cleanly rejects the uncreated synthetic
	// devnet Plan / Delegation PDA.
	let subscriber_key = SigningKey::from_bytes(&[0x3Cu8; 32]);
	let subscriber = SolanaAddress::from_bytes(subscriber_key.verifying_key().to_bytes());
	let subscriber_str = subscriber.to_string();

	app.call(
		"solana_subscription_prepare",
		json!({
			"organization": org,
			"plan": "pro",
			"subscriber": subscriber_str,
		}),
		As::Session(&ada),
	)
	.await
	.refused(409, "solana_subscription_invalid");

	let verify_reply = app
		.call(
			"solana_subscription_verify",
			json!({
				"organization": org,
				"plan": "pro",
				"subscriber": subscriber_str,
			}),
			As::Session(&ada),
		)
		.await;
	verify_reply.refused(409, "solana_subscription_invalid");
	assert!(
		verify_reply.message().contains(&plan_pda.to_string()),
		"live devnet verify should name the queried Plan PDA: {}",
		verify_reply.text
	);

	let tx_bytes = verify_transfer_tx_against_blockhash(
		&program_id,
		&plan_pda,
		&puller_key,
		&merchant,
		&subscriber,
		&mint,
		&token_program,
		&blockhash,
	);

	eprintln!(
		"Live Postgres 16 + Solana devnet staging smoke passed: program={program_id} \
		 blockhash={blockhash} org={org} tx_bytes={tx_bytes}"
	);
}

#[expect(
	clippy::too_many_arguments,
	reason = "Solana TransferSubscription instruction takes canonical program, PDA, mint, and \
	          signer accounts"
)]
fn verify_transfer_tx_against_blockhash(
	program_id: &SolanaAddress,
	plan_pda: &SolanaAddress,
	puller_key: &SigningKey,
	merchant: &SolanaAddress,
	subscriber: &SolanaAddress,
	mint: &SolanaAddress,
	token_program: &SolanaAddress,
	blockhash: &str,
) -> usize {
	let authority = find_subscription_authority(program_id, subscriber, mint)
		.expect("authority PDA")
		.address;
	let delegation = find_subscription_delegation(program_id, plan_pda, subscriber)
		.expect("delegation PDA")
		.address;
	let subscriber_ata = find_associated_token_address(subscriber, mint, token_program)
		.expect("subscriber ATA")
		.address;
	let treasury_ata = find_associated_token_address(merchant, mint, token_program)
		.expect("treasury ATA")
		.address;
	let ix = transfer_subscription_ix(
		program_id,
		&delegation,
		plan_pda,
		&authority,
		&subscriber_ata,
		&treasury_ata,
		merchant,
		mint,
		token_program,
		&TransferData {
			amount: 29_000_000,
			delegator: *subscriber,
			mint: *mint,
		},
	)
	.expect("valid TransferSubscription ix");
	let ix_bytes = ix.data_bytes().expect("instruction bytes");
	assert_eq!(ix_bytes.len(), 73);
	assert_eq!(ix_bytes[0], IX_TRANSFER_SUBSCRIPTION);

	let compiled = compile_legacy_message(merchant, blockhash, &[ix])
		.expect("compile TransferSubscription message");
	let sig_bytes = puller_key.sign(&compiled.message_bytes).to_bytes();
	let tx_b64 = assemble_legacy_transaction_base64(&[sig_bytes], &compiled.message_bytes)
		.expect("assemble legacy tx");
	let tx_raw = BASE64.decode(&tx_b64).expect("decode tx base64");
	let (sig_count, prefix_len) = decode_short_u16(&tx_raw).expect("compact-u16");
	assert_eq!(sig_count, 1);
	let wire_sig = ed25519_dalek::Signature::from_slice(&tx_raw[prefix_len..prefix_len + 64])
		.expect("64-byte signature");
	puller_key
		.verifying_key()
		.verify(&tx_raw[prefix_len + 64..], &wire_sig)
		.expect("Ed25519 signature verifies over live devnet tx message");
	tx_raw.len()
}
