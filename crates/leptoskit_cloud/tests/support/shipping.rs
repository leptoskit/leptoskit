//! Uploads, deployments, and the worker protocol, written once and run on
//! SQLite (`deployments.rs`) and Postgres (`postgres.rs`). A scripted fake
//! worker claims, renews, logs, and finishes jobs over HTTP, as the real
//! build and cluster workers do.

use leptoskit_cloud::server::DEFAULT_REGION;
use leptoskit_cloud::tables::DataKey;
use leptoskit_cloud::tables::Environment;
use leptoskit_cloud::tables::Job;
use leptoskit_cloud::tables::LogChunk;
use leptoskit_cloud::tables::SourceArchive;
use leptoskit_cloud::workers::JobKind;
use leptoskit_db::Id;
use serde_json::Value;
use serde_json::json;
use sha2::Digest as _;

use super::APPS_DOMAIN;
use super::Answer;
use super::App;
use super::As;

/// `sha256:<hex>` of `bytes`, as an archive's digest is written.
pub fn digest_of(bytes: &[u8]) -> String {
	format!("sha256:{}", hex::encode(sha2::Sha256::digest(bytes)))
}

/// A worker, calling with its key.
pub struct Worker<'a> {
	pub app: &'a App,
	pub key: String,
	pub id: String,
}

impl Worker<'_> {
	pub fn as_worker(&self) -> As<'_> {
		As::Bearer(&self.key)
	}

	pub async fn call(&self, operation: &str, args: Value) -> Answer {
		self.app.call(operation, args, self.as_worker()).await
	}

	/// The job it is given now, if any, without waiting.
	pub async fn claim(&self) -> Option<Value> {
		let answer = self.call("claim", json!({ "wait_seconds": 0 })).await;
		let assignment = answer.expect(200).json();
		(!assignment.is_null()).then_some(assignment)
	}

	/// The job it is given now, failing the test without one.
	pub async fn take(&self) -> Value {
		self.claim().await.expect("a job to claim")
	}

	/// `finish` for `assignment`'s attempt.
	pub async fn finish(&self, assignment: &Value, outcome: Value) -> Answer {
		self.call(
			"finish",
			json!({
				"job": assignment["job"],
				"attempt": assignment["attempt"],
				"outcome": outcome,
			}),
		)
		.await
	}

	/// `append_log` for `assignment`'s attempt.
	pub async fn log(&self, assignment: &Value, seq: u32, lines: &[&str]) -> Answer {
		self.call(
			"append_log",
			json!({
				"job": assignment["job"],
				"attempt": assignment["attempt"],
				"seq": seq,
				"lines": lines,
			}),
		)
		.await
	}

	pub async fn renew(&self, assignment: &Value) -> Answer {
		self.call("renew", json!({ "job": assignment["job"] }))
			.await
	}
}

/// A build worker's successful outcome for the build `assignment`: one
/// image in the repository it was given, the app's process, and
/// `migrations` by name.
pub fn built(assignment: &Value, image: &[u8], migrations: &[&str]) -> Value {
	let input = &assignment["input"];
	assert_eq!(input["kind"], "build_server", "{assignment}");
	json!({
		"kind": "build_server",
		"result": "succeeded",
		"image": {
			"repository": input["image_repository"],
			"digest": digest_of(image),
		},
		"processes": [{
			"name": "app",
			"command": ["/app/server"],
			"port": 8080,
			"ready_path": "/readyz",
			"live_path": "/healthz",
		}],
		"migrations": migrations
			.iter()
			.map(|name| json!({ "name": name, "checksum": digest_of(name.as_bytes()) }))
			.collect::<Vec<_>>(),
		"steps": [{ "name": "cargo build", "millis": 1200, "cached_percent": 80 }],
	})
}

/// A cluster worker's outcome: the release applied.
pub fn applied() -> Value {
	json!({ "kind": "release", "result": "applied" })
}

/// An organisation that ships: its owner Ana, her personal organisation,
/// the project `notes`, an operator, a cluster in the default region, and
/// a shared build worker and that cluster's worker.
pub struct Shop<'a> {
	pub app: &'a App,
	pub ana: String,
	pub org: String,
	pub ops: String,
	pub build: Worker<'a>,
	pub cluster: Worker<'a>,
}

impl<'a> Shop<'a> {
	pub async fn open(app: &'a App) -> Self {
		let ana = app.sign_in("ana@example.com").await;
		let org = app.personal(As::Session(&ana)).await;
		app.project(As::Session(&ana), &org, "notes").await;
		let ops = operator(app).await;
		register_cluster(app, &ops, "eu-one").await;
		let build = pair(app, &ops, json!({ "role": "build" }), "builder-1").await;
		let cluster = pair(
			app,
			&ops,
			json!({ "role": "cluster", "cluster": "eu-one" }),
			"eu-one-worker",
		)
		.await;

		Self {
			app,
			ana,
			org,
			ops,
			build,
			cluster,
		}
	}

	pub fn as_ana(&self) -> As<'_> {
		As::Session(&self.ana)
	}

	pub fn as_ops(&self) -> As<'_> {
		As::Session(&self.ops)
	}

	/// Uploads `bytes` as Ana and returns their digest.
	pub async fn upload(&self, bytes: &[u8]) -> String {
		upload(self.app, self.as_ana(), &self.org, "notes", bytes).await
	}

	/// Deploys `digest` to `environment` as Ana.
	pub async fn deploy(&self, environment: &str, digest: &str, app: Value) -> Answer {
		self.app
			.call(
				"deploy",
				json!({
					"organization": self.org,
					"project": "notes",
					"environment": environment,
					"source": { "kind": "upload", "archive": digest },
					"config": { "app": app },
					"host": "ana-laptop",
				}),
				self.as_ana(),
			)
			.await
	}

	/// `operation` on deployment `number` of `environment`, as Ana.
	pub async fn on(&self, operation: &str, environment: &str, number: u64) -> Answer {
		self.app
			.call(
				operation,
				json!({
					"organization": self.org,
					"project": "notes",
					"environment": environment,
					"number": number,
				}),
				self.as_ana(),
			)
			.await
	}

	/// Deployment `number`'s sheet.
	pub async fn sheet(&self, environment: &str, number: u64) -> Value {
		self.on("deployment", environment, number)
			.await
			.expect(200)
			.json()
	}

	/// Deployment `number`'s state, as its `state` tag.
	pub async fn state(&self, environment: &str, number: u64) -> Value {
		self.sheet(environment, number).await["deployment"]["state"].clone()
	}

	/// Deploys `bytes` to `environment` and takes it live through both
	/// workers. Returns its number.
	pub async fn ship(&self, environment: &str, bytes: &[u8], migrations: &[&str]) -> u64 {
		let digest = self.upload(bytes).await;
		let deployed = self
			.deploy(environment, &digest, json!({ "database": "sqlite" }))
			.await;
		let number = deployed.expect(200).json()["number"]
			.as_u64()
			.expect("a number");
		let build = self.build.take().await;
		self.build
			.finish(&build, built(&build, bytes, migrations))
			.await
			.expect(200);
		let release = self.cluster.take().await;
		self.cluster.finish(&release, applied()).await.expect(200);
		assert_eq!(
			self.state(environment, number).await,
			json!({ "state": "live" })
		);

		number
	}

	/// Runs the sweeper now.
	pub async fn sweep(&self) -> leptoskit_cloud::server::Swept {
		self.app.control.sweep().await.expect("the sweep runs")
	}

	/// Makes every lease that's held lapse now.
	pub async fn lapse_leases(&self) {
		Job::update()
			.filter(|job| job.lease_expires_at.is_not_null())
			.set(
				|job| job.lease_expires_at,
				Some(leptoskit_db::now() - chrono::TimeDelta::seconds(1)),
			)
			.run(&self.app.system())
			.await
			.expect("lapse the leases");
	}
}

/// Signs in `ops@example.com`, makes them an operator, and returns their
/// session.
pub async fn operator(app: &App) -> String {
	let ops = app.sign_in("ops@example.com").await;
	leptoskit_cloud::server::grant_operator(&app.db, "ops@example.com")
		.await
		.expect("an operator");
	ops
}

/// Registers the cluster `name` in the default region.
pub async fn register_cluster(app: &App, ops: &str, name: &str) -> Value {
	app.call(
		"register_cluster",
		json!({
			"name": name,
			"region": DEFAULT_REGION,
			"facts": { "runtime_class": "gvisor", "wakes_sleeping": true },
			"capacity_notes": "three nodes",
		}),
		As::Session(ops),
	)
	.await
	.expect(200)
	.json()
}

/// Issues a pairing with `pairing` as the operator, and pairs a worker
/// called `name` with it.
pub async fn pair<'a>(app: &'a App, ops: &str, pairing: Value, name: &str) -> Worker<'a> {
	pair_with(app, ops, pairing, name, &["linux", "x86_64"]).await
}

/// [`pair`], declaring `capabilities`.
pub async fn pair_with<'a>(
	app: &'a App,
	ops: &str,
	pairing: Value,
	name: &str,
	capabilities: &[&str],
) -> Worker<'a> {
	let issued = app
		.call("issue_pairing", pairing, As::Session(ops))
		.await
		.expect(200)
		.json();
	let code = issued["code"].as_str().expect("a code");
	let paired = app
		.call(
			"pair",
			json!({ "code": code, "name": name, "capabilities": capabilities }),
			As::Nobody,
		)
		.await
		.expect(200)
		.json();

	Worker {
		app,
		key: paired["key"].as_str().expect("a key").to_owned(),
		id: paired["worker"]["id"].as_str().expect("an id").to_owned(),
	}
}

/// `begin_upload` for `bytes`.
pub async fn begin(app: &App, caller: As<'_>, org: &str, project: &str, bytes: &[u8]) -> Answer {
	app.call(
		"begin_upload",
		json!({
			"organization": org,
			"project": project,
			"digest": digest_of(bytes),
			"size": bytes.len(),
		}),
		caller,
	)
	.await
}

/// `complete_upload` for `digest`.
pub async fn complete(app: &App, caller: As<'_>, org: &str, project: &str, digest: &str) -> Answer {
	app.call(
		"complete_upload",
		json!({ "organization": org, "project": project, "digest": digest }),
		caller,
	)
	.await
}

/// PUTs `body` to `ticket`'s address, and returns the store's status.
pub async fn put(app: &App, ticket: &Value, body: &[u8]) -> u16 {
	let (status, _) = app
		.presigned(
			ticket["method"].as_str().expect("a method"),
			ticket["url"].as_str().expect("an address"),
			&ticket["headers"],
			body.to_vec(),
		)
		.await;
	status
}

/// Uploads `bytes` through a ticket, unless they're stored already, and
/// returns their digest.
pub async fn upload(app: &App, caller: As<'_>, org: &str, project: &str, bytes: &[u8]) -> String {
	let began = begin(app, caller, org, project, bytes).await;
	let began = began.expect(200).json();
	let digest = digest_of(bytes);

	if began["status"] == "upload" {
		assert_eq!(put(app, &began["ticket"], bytes).await, 200);
		let completed = complete(app, caller, org, project, &digest).await;
		assert_eq!(completed.expect(200).json()["digest"], digest.as_str());
	} else {
		assert_eq!(began["status"], "stored", "{began}");
	}

	digest
}

/// The `event` tags of a deployment's events, in order.
fn event_kinds(events: &Value) -> Vec<String> {
	events
		.as_array()
		.expect("events")
		.iter()
		.map(|event| event["event"]["event"].as_str().expect("a kind").to_owned())
		.collect()
}

/// The `to` states of a deployment's transitions, in order.
fn transitions(events: &Value) -> Vec<String> {
	events
		.as_array()
		.expect("events")
		.iter()
		.filter(|event| event["event"]["event"] == "transition")
		.map(|event| {
			event["event"]["to"]["state"]
				.as_str()
				.expect("a state")
				.to_owned()
		})
		.collect()
}

/// A line of a deployment's sheet, by its kind.
fn line<'v>(sheet: &'v Value, kind: &str) -> &'v Value {
	sheet["lines"]
		.as_array()
		.expect("lines")
		.iter()
		.find(|line| line["kind"]["kind"] == kind)
		.unwrap_or_else(|| panic!("a `{kind}` line in {sheet}"))
}

/// A release that fails is still what its cluster was last told to run, so
/// the live one is applied again: once, before anything that follows it, and
/// only where there is one to go back to.
pub async fn a_failed_release_puts_the_live_one_back(app: &App) {
	let shop = Shop::open(app).await;
	let failed = json!({
		"kind": "release", "result": "not_ready", "process": "app", "reason": "it crashed",
	});
	let fail = async |environment: &str, bytes: &[u8]| {
		let digest = shop.upload(bytes).await;
		let number = shop
			.deploy(environment, &digest, json!({ "database": "sqlite" }))
			.await
			.expect(200)
			.json()["number"]
			.as_u64()
			.expect("a number");
		let build = shop.build.take().await;
		shop.build
			.finish(&build, built(&build, bytes, &[]))
			.await
			.expect(200);
		let release = shop.cluster.take().await;
		assert_eq!(release["input"]["deployment"]["number"], number);
		shop.cluster
			.finish(&release, failed.clone())
			.await
			.expect(200);
		assert_eq!(shop.state(environment, number).await["state"], "failed");
	};

	// The first deployment of an environment has nothing before it.
	app.call(
		"create_environment",
		json!({
			"organization": shop.org,
			"project": "notes",
			"name": "staging",
			"kind": "staging",
		}),
		shop.as_ana(),
	)
	.await
	.expect(200);
	fail("staging", b"never worked").await;
	assert!(
		shop.cluster.claim().await.is_none(),
		"nothing to go back to"
	);

	shop.ship("production", b"v1", &[]).await;
	shop.ship("production", b"v2", &[]).await;
	fail("production", b"v3 crashes").await;

	// What the person does next waits its turn.
	app.call(
		"rollback",
		json!({
			"organization": shop.org,
			"project": "notes",
			"environment": "production",
			"to": 1,
		}),
		shop.as_ana(),
	)
	.await
	.expect(200);
	let restore = shop.cluster.take().await;
	assert_eq!(restore["input"]["kind"], "release");
	assert_eq!(restore["input"]["deployment"]["number"], 2);
	assert_eq!(restore["input"]["spec"]["deployment"], 2);
	assert_eq!(restore["input"]["migration"]["kind"], "none");

	// Its own failure changes nothing, and isn't tried again.
	shop.cluster
		.finish(&restore, failed.clone())
		.await
		.expect(200);
	assert_eq!(shop.state("production", 2).await["state"], "live");
	let rollback = shop.cluster.take().await;
	assert_eq!(rollback["input"]["deployment"]["number"], 4);
	shop.cluster.finish(&rollback, applied()).await.expect(200);
	assert_eq!(shop.state("production", 4).await["state"], "live");
	assert!(shop.cluster.claim().await.is_none(), "only the one attempt");
}

/// Upload, deploy, build, migrate, release, and go live: the whole path,
/// with the deployment's events, sheet, and status as a client sees them,
/// then a second release superseding the first and a rollback to it.
#[expect(
	clippy::cognitive_complexity,
	clippy::too_many_lines,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn a_deployment_goes_live(app: &App) {
	let shop = Shop::open(app).await;
	let archive = b"the notes app, packed";
	let digest = shop.upload(archive).await;

	// Bytes the organisation already has aren't uploaded again.
	let again = begin(app, shop.as_ana(), &shop.org, "notes", archive).await;
	assert_eq!(again.expect(200).json()["status"], "stored");

	let deployed = shop
		.deploy("production", &digest, json!({ "database": "sqlite" }))
		.await;
	let deployed = deployed.expect(200).json();
	assert_eq!(deployed["number"], 1);
	assert_eq!(deployed["state"], json!({ "state": "queued" }));
	assert_eq!(deployed["signer"]["by"]["kind"], "person");
	// A browser names no host: only the CLI and tokens report one.
	assert_eq!(deployed["signer"]["via"], "web");
	assert_eq!(deployed["signer"]["host"], Value::Null);

	// One deployment in flight per environment.
	shop.deploy("production", &digest, json!({}))
		.await
		.refused(409, "deployment_in_flight");
	let in_flight = app
		.call(
			"in_flight",
			json!({ "organization": shop.org }),
			shop.as_ana(),
		)
		.await;
	let in_flight = in_flight.expect(200).json();
	assert_eq!(in_flight.as_array().map(Vec::len), Some(1));
	assert_eq!(in_flight[0]["environment"], "production");

	// The cluster has nothing yet; the build worker gets the build with an
	// address that downloads the archive.
	assert!(shop.cluster.claim().await.is_none());
	let build = shop.build.take().await;
	assert_eq!(build["attempt"], 1);
	let input = &build["input"];
	assert_eq!(input["deployment"]["number"], 1);
	assert_eq!(input["digest"], digest.as_str());
	assert!(
		input["image_repository"]
			.as_str()
			.is_some_and(|repository| repository.starts_with(super::REGISTRY)),
		"{input}"
	);
	let (status, downloaded) = app
		.presigned(
			"GET",
			input["archive"]["url"].as_str().expect("an address"),
			&json!({}),
			Vec::new(),
		)
		.await;

	assert_eq!((status, downloaded.as_slice()), (200, &archive[..]));
	assert_eq!(
		shop.state("production", 1).await,
		json!({ "state": "building" })
	);
	let renewed = shop.build.renew(&build).await.expect(200).json();
	assert_eq!(renewed["cancelled"], false);

	// Its logs, redacted.
	shop.build
		.log(
			&build,
			0,
			&[
				"Compiling notes v0.1.0",
				"curl -H 'Authorization: Bearer hunter2-token' https://example.com", // gitleaks:allow (fake token)
			],
		)
		.await
		.expect(200);
	let logs = shop.on("build_logs", "production", 1).await;
	let logs = logs.expect(200).json();
	let text: Vec<&str> = logs["lines"]
		.as_array()
		.expect("lines")
		.iter()
		.map(|line| line["text"].as_str().expect("text"))
		.collect();
	assert_eq!(text[0], "Compiling notes v0.1.0");
	assert!(!text[1].contains("hunter2"), "{}", text[1]);

	// The build finishes: the schema check passes, and the release waits
	// for the cluster.
	let outcome = built(&build, b"image one", &["0001_notes"]);
	let finished = shop.build.finish(&build, outcome.clone()).await;
	assert_eq!(finished.expect(200).json()["repeated"], false);
	let repeated = shop.build.finish(&build, outcome).await;
	assert_eq!(repeated.expect(200).json()["repeated"], true);
	shop.build
		.finish(
			&build,
			json!({ "kind": "build_server", "result": "failed", "reason": "changed my mind" }),
		)
		.await
		.refused(409, "outcome_conflict");
	assert_eq!(
		shop.state("production", 1).await,
		json!({ "state": "rolling_out" })
	);
	let sheet = shop.sheet("production", 1).await;

	assert_eq!(line(&sheet, "server")["stamp"], "built");
	assert_eq!(line(&sheet, "server")["steps"][0]["name"], "cargo build");
	let migrations = line(&sheet, "migrations");
	assert_eq!(migrations["stamp"], "working");
	assert!(
		migrations["detail"]
			.as_str()
			.is_some_and(|detail| detail.contains("as it starts")),
		"{migrations}"
	);
	let hostname = format!("notes-{}.{APPS_DOMAIN}", shop.org);
	assert_eq!(sheet["hostname"], hostname.as_str());

	// The cluster worker applies the spec and the deployment is live.
	let release = shop.cluster.take().await;
	let input = &release["input"];
	assert_eq!(input["kind"], "release");
	assert_eq!(input["migration"]["kind"], "at_startup");
	assert_eq!(input["migration"]["pending"], json!(["0001_notes"]));
	let spec = &input["spec"];
	assert_eq!(spec["deployment"], 1);
	assert_eq!(spec["processes"][0]["name"], "app");

	assert_eq!(spec["policy"]["runtime_class"], "gvisor");
	assert!(spec.to_string().contains(&hostname), "{spec}");
	shop.cluster.finish(&release, applied()).await.expect(200);
	let sheet = shop.sheet("production", 1).await;
	assert_eq!(sheet["deployment"]["state"], json!({ "state": "live" }));
	assert_eq!(line(&sheet, "server")["stamp"], "live");
	assert_eq!(line(&sheet, "migrations")["stamp"], "migrated");
	assert_eq!(sheet["spec"]["deployment"], 1);

	let events = shop.on("deployment_events", "production", 1).await;
	let events = events.expect(200).json();
	assert_eq!(
		transitions(&events),
		["building", "migrating", "rolling_out", "live"]
	);
	let kinds = event_kinds(&events);
	assert_eq!(kinds.first().map(String::as_str), Some("created"));
	assert!(kinds.iter().any(|kind| kind == "claimed"));
	let seqs: Vec<u64> = events
		.as_array()
		.expect("events")
		.iter()
		.map(|event| event["seq"].as_u64().expect("a seq"))
		.collect();
	assert!(seqs.windows(2).all(|pair| pair[0] < pair[1]), "{seqs:?}");

	assert!(
		app.call(
			"in_flight",
			json!({ "organization": shop.org }),
			shop.as_ana()
		)
		.await
		.json()
		.as_array()
		.is_some_and(Vec::is_empty)
	);

	// A second release supersedes the first; its migrations start from
	// where the database is.
	let second = shop
		.ship(
			"production",
			b"the notes app, again",
			&["0001_notes", "0002_tags"],
		)
		.await;
	assert_eq!(second, 2);
	assert_eq!(
		shop.state("production", 1).await,
		json!({ "state": "superseded" })
	);
	assert_eq!(shop.sheet("production", 1).await["superseded_by"], 2);

	// A preview says what the next release would do, with no prices.
	let preview = app
		.call(
			"preview_release",
			json!({
				"organization": shop.org,
				"project": "notes",
				"environment": "production",
			}),
			shop.as_ana(),
		)
		.await;
	let preview = preview.expect(200).json();
	assert_eq!(preview["number"], 3);
	assert_eq!(preview["hostname"], hostname.as_str());
	assert_eq!(preview["cost"]["kind"], "unpriced");
	assert!(
		preview["cost"]["reason"]
			.as_str()
			.is_some_and(|reason| reason.contains("price catalogue")),
		"{preview}"
	);

	// Rolling back to #1 releases its image again with no build, once the
	// database's migrations are checked: #1 doesn't know `0002_tags`.
	let rollback = |to: u64| {
		app.call(
			"rollback",
			json!({
				"organization": shop.org,
				"project": "notes",
				"environment": "production",
				"to": to,
			}),
			shop.as_ana(),
		)
	};
	rollback(1).await.refused(409, "rollback_unavailable");
	rollback(2).await.refused(409, "rollback_unavailable");
	let third = shop
		.ship(
			"production",
			b"the notes app, thrice",
			&["0001_notes", "0002_tags"],
		)
		.await;
	let rolled = rollback(2).await;
	let rolled = rolled.expect(200).json();
	assert_eq!(rolled["number"], third + 1);
	assert_eq!(rolled["rollback_of"], 2);

	assert_eq!(rolled["state"], json!({ "state": "rolling_out" }));
	assert!(
		shop.build.claim().await.is_none(),
		"a rollback builds nothing"
	);
	let release = shop.cluster.take().await;
	assert_eq!(release["input"]["migration"]["kind"], "none");
	assert_eq!(release["input"]["previous"], third);
	shop.cluster.finish(&release, applied()).await.expect(200);
	assert_eq!(
		shop.state("production", third + 1).await,
		json!({ "state": "live" })
	);

	// The list, newest first, with its pages.
	let listed = app
		.call(
			"deployments",
			json!({ "organization": shop.org, "project": "notes", "limit": 2 }),
			shop.as_ana(),
		)
		.await;
	let listed = listed.expect(200).json();
	let numbers: Vec<u64> = listed
		.as_array()
		.expect("a list")
		.iter()
		.map(|deployment| deployment["number"].as_u64().expect("a number"))
		.collect();
	assert_eq!(numbers, [third + 1, third]);
	let older = app
		.call(
			"deployments",
			json!({
				"organization": shop.org,
				"project": "notes",
				"before": listed[1]["id"],
			}),
			shop.as_ana(),
		)
		.await;
	assert_eq!(older.expect(200).json().as_array().map(Vec::len), Some(2));
}

/// Deploys a managed Postgres app and takes it live through both workers.
/// Returns its number.
async fn ship_postgres(shop: &Shop<'_>, bytes: &[u8]) -> u64 {
	let digest = shop.upload(bytes).await;
	let deployed = shop
		.deploy("production", &digest, json!({ "database": "postgres" }))
		.await;
	let number = deployed.expect(200).json()["number"]
		.as_u64()
		.expect("a number");
	let build = shop.build.take().await;
	shop.build
		.finish(&build, built(&build, bytes, &[]))
		.await
		.expect(200);
	let release = shop.cluster.take().await;
	assert!(
		release["input"]["database"].is_object(),
		"the release carries its database: {release}"
	);
	shop.cluster.finish(&release, applied()).await.expect(200);

	assert_eq!(
		shop.state("production", number).await,
		json!({ "state": "live" })
	);
	number
}

/// A rollback across a database the live release changed — its engine, or
/// managed Postgres between `shared` and a dedicated size — is refused and
/// queues nothing, while a rollback within the same shape still goes out.
pub async fn a_rollback_refuses_a_database_the_live_release_changed(app: &App) {
	let shop = Shop::open(app).await;
	super::databases::with_postgres(&shop, 5432).await;
	let rollback = |to: u64| {
		app.call(
			"rollback",
			json!({
				"organization": shop.org,
				"project": "notes",
				"environment": "production",
				"to": to,
			}),
			shop.as_ana(),
		)
	};

	// #1 runs SQLite, and #2 moves the app to managed Postgres with the
	// same (empty) migration list.
	let first = shop.ship("production", b"first", &[]).await;
	let second = ship_postgres(&shop, b"second").await;

	let refused = rollback(first).await;
	refused.refused(409, "rollback_unavailable");
	assert!(
		refused.message().contains("a different database"),
		"{}",
		refused.text
	);
	assert!(shop.cluster.claim().await.is_none(), "nothing was queued");
	assert_eq!(
		shop.state("production", second).await,
		json!({ "state": "live" })
	);

	// Back to a deployment of the shape the environment already runs, and
	// the rollback goes out with its database.
	let third = ship_postgres(&shop, b"third").await;
	let rolled = rollback(second).await;
	let rolled = rolled.expect(200).json();
	assert_eq!(rolled["number"], third + 1);
	assert_eq!(rolled["rollback_of"], second);
	let release = shop.cluster.take().await;
	assert!(release["input"]["database"].is_object(), "{release}");
	assert_eq!(release["input"]["migration"]["kind"], "none");

	shop.cluster.finish(&release, applied()).await.expect(200);
	assert_eq!(
		shop.state("production", third + 1).await,
		json!({ "state": "live" })
	);
}

/// What a cluster says it runs reaches `environment_status` and the
/// runtime logs, redacted and filtered; a cluster worker can't report on an
/// environment that isn't on its cluster.
pub async fn the_cluster_reports_what_it_runs(app: &App) {
	let shop = Shop::open(app).await;
	shop.ship("production", b"status app", &[]).await;
	let status = app
		.call(
			"environment_status",
			json!({ "organization": shop.org, "project": "notes", "environment": "production" }),
			shop.as_ana(),
		)
		.await;
	let status = status.expect(200).json();
	assert_eq!(status["cluster"], "eu-one");
	assert!(status["reported_at"].is_null());
	let environment = app
		.call(
			"environments",
			json!({ "organization": shop.org, "project": "notes" }),
			shop.as_ana(),
		)
		.await
		.json()[0]
		.clone();
	let environment_id = environment["id"].as_str().expect("an id");

	let observed = json!({
		"environment": {
			"organization": { "slug": shop.org, "id": uuid::Uuid::now_v7() },
			"project": { "slug": "notes", "id": uuid::Uuid::now_v7() },
			"environment": { "slug": "production", "id": environment_id },
		},
		"processes": [{
			"name": "app",
			"ready_replicas": 1,
			"desired_replicas": 1,
			"image": "registry.example.test/app@sha256:aa",
			"observed_restarts": 2,
			"state": "Ready",
		}],
	});
	let now = chrono::Utc::now().timestamp_millis();
	let reported = shop
		.cluster
		.call(
			"report_status",
			json!({
				"environment": environment_id,
				"observed": observed,
				"logs": [
					{ "process": "app", "pod": "app-1", "at_millis": now, "message": "listening on :8080" },
					{ "process": "app", "pod": "app-1", "at_millis": now, "message": "token lkc_0123456789ab_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef" },
				],
			}),
		)
		.await;
	assert_eq!(reported.expect(200).json()["log_lines"], 2);
	let status = app
		.call(
			"environment_status",
			json!({ "organization": shop.org, "project": "notes", "environment": "production" }),
			shop.as_ana(),
		)
		.await;
	let status = status.expect(200).json();
	assert_eq!(status["processes"][0]["state"], json!({ "state": "ready" }));
	assert_eq!(status["processes"][0]["restarts"], 2);

	let runtime = |contains: Option<&str>| {
		app.call(
			"runtime_logs",
			json!({
				"organization": shop.org,
				"project": "notes",
				"environment": "production",
				"contains": contains,
			}),
			shop.as_ana(),
		)
	};
	let all = runtime(None).await;
	let all = all.expect(200).json();
	assert_eq!(all["lines"].as_array().map(Vec::len), Some(2));
	assert_eq!(all["retention_days"], 7);
	let leaked = all["lines"][1]["text"].as_str().expect("text");
	assert!(!leaked.contains("0123456789abcdef0123"), "{leaked}");
	let filtered = runtime(Some("listening")).await;

	let filtered = filtered.expect(200).json();
	assert_eq!(filtered["lines"].as_array().map(Vec::len), Some(1));
	assert_eq!(filtered["lines"][0]["pod"], "app-1");

	// The build worker isn't a cluster's, and another cluster's worker
	// doesn't run this environment.
	shop.build
		.call(
			"report_status",
			json!({ "environment": environment_id, "observed": observed }),
		)
		.await
		.refused(403, "cluster_worker_required");
	register_cluster(app, &shop.ops, "eu-two").await;
	let other = pair(
		app,
		&shop.ops,
		json!({ "role": "cluster", "cluster": "eu-two" }),
		"eu-two-worker",
	)
	.await;
	other
		.call(
			"report_status",
			json!({ "environment": environment_id, "observed": observed }),
		)
		.await
		.refused(404, "environment_not_found");
}

/// A secret an environment's process printed, in no shape the redactor
/// looks for.
const PRINTED: &str = "q7Zz44statusLeakValue";

/// A secret too short to hide anything by: under eight bytes.
const SHORT: &str = "pw-42";

/// The owner stores `value` as production's secret `name`.
async fn store_secret(shop: &Shop<'_>, name: &str, value: &str) -> Answer {
	shop.app
		.call(
			"set_secret",
			json!({
				"organization": shop.org,
				"project": "notes",
				"environment": "production",
				"name": name,
				"value": value,
			}),
			shop.as_ana(),
		)
		.await
}

/// Production as its cluster's worker is told it is placed: its reference,
/// and its ID.
async fn placed(shop: &Shop<'_>) -> (Value, String) {
	let listed = shop
		.cluster
		.call("cluster_environments", json!({}))
		.await
		.expect(200)
		.json();
	let reference = &listed[0]["environment"];
	(
		reference.clone(),
		reference["environment"]["id"]
			.as_str()
			.expect("an ID")
			.to_owned(),
	)
}

/// A report of production from its cluster: its process `app` failed by
/// `reason`, and its pod wrote `lines`.
fn report(environment: &Value, id: &str, reason: &str, lines: [String; 2]) -> Value {
	let now = chrono::Utc::now().timestamp_millis();
	let [first, second] = lines;

	json!({
		"environment": id,
		"observed": {
			"environment": environment,
			"processes": [{
				"name": "app",
				"ready_replicas": 0,
				"desired_replicas": 1,
				"image": "registry.example.test/app@sha256:aa",
				"state": { "Failed": { "reason": reason } },
			}],
		},
		"logs": [
			{ "process": "app", "pod": "app-1", "at_millis": now, "message": first },
			{ "process": "app", "pod": "app-1", "at_millis": now + 1, "message": second },
		],
	})
}

/// `runtime_logs` of production for `caller`.
async fn runtime_logs(shop: &Shop<'_>, caller: As<'_>) -> Answer {
	shop.app
		.call(
			"runtime_logs",
			json!({
				"organization": shop.org,
				"project": "notes",
				"environment": "production",
			}),
			caller,
		)
		.await
}

/// A secret an environment's process prints is hidden from what its
/// cluster's worker reports, as the control plane's own secrets are: the
/// line and a failed process's reason are read back without the value, by
/// anyone who may view the project. A value too short to hide anything by
/// is read as printed.
pub async fn a_printed_secret_is_hidden_from_the_runtime_logs(app: &App) {
	let shop = Shop::open(app).await;
	shop.ship("production", b"a talkative app", &[]).await;

	// The owner stores two secrets; no answer carries either value.
	for (name, value) in [("PAYMENT_KEY", PRINTED), ("MODE", SHORT)] {
		let stored = store_secret(&shop, name, value).await;
		let stored = stored.expect(200);
		assert!(!stored.text.contains(value), "{}", stored.text);
	}

	// A process printed both, and failed saying one. The report is kept.
	let (environment, id) = placed(&shop).await;
	let reported = shop
		.cluster
		.call(
			"report_status",
			report(
				&environment,
				&id,
				&format!("it exited after reading {PRINTED}"),
				[format!("key {PRINTED} ok"), format!("mode {SHORT} ok")],
			),
		)
		.await;
	let reported = reported.expect(200);
	assert_eq!(reported.json()["log_lines"], 2, "{}", reported.text);

	// A viewer, a read-scoped token, and the owner all read the same lines:
	// the value hidden, the short one as printed, and each line otherwise
	// whole.
	let viewer = app
		.join(shop.as_ana(), &shop.org, "viewer@example.com", "viewer")
		.await;
	let (read, _) = app.token(shop.as_ana(), &shop.org, &["read"], None).await;

	for caller in [As::Session(&viewer), As::Bearer(&read), shop.as_ana()] {
		let logs = runtime_logs(&shop, caller).await;
		let logs = logs.expect(200);
		let lines = &logs.json()["lines"];
		assert_eq!(lines.as_array().map(Vec::len), Some(2), "{}", logs.text);
		assert_eq!(
			lines[0]["text"], "key [redacted] ok",
			"the value is read: {}",
			logs.text
		);
		assert_eq!(lines[0]["pod"], "app-1", "{}", logs.text);
		assert_eq!(
			lines[1]["text"],
			format!("mode {SHORT} ok"),
			"{}",
			logs.text
		);

		let status = shop
			.app
			.call(
				"environment_status",
				json!({
					"organization": shop.org,
					"project": "notes",
					"environment": "production",
				}),
				caller,
			)
			.await;
		let status = status.expect(200);
		assert_eq!(
			status.json()["processes"][0]["state"]["reason"],
			"it exited after reading [redacted]",
			"the value is read: {}",
			status.text
		);
	}
}

/// A cluster the environment isn't placed on is refused its report as
/// before, and no secret is opened for it. The organisation's data key is
/// spoiled first, so that opening one would fail the report another way:
/// the environment's own cluster's report then is, and nothing of it is
/// kept, rather than kept with the value as printed.
pub async fn a_report_from_another_cluster_opens_no_secret(app: &App) {
	let shop = Shop::open(app).await;
	shop.ship("production", b"a quiet app", &[]).await;
	store_secret(&shop, "PAYMENT_KEY", PRINTED)
		.await
		.expect(200);
	let (environment, id) = placed(&shop).await;

	// The organisation's key no longer opens, as after its master key is
	// lost: a secret of its environments can't be opened.
	let system = app.system();
	let key = DataKey::query()
		.one(&system)
		.await
		.expect("the organisation's data key");
	let mut wrapped = key.wrapped.clone();
	*wrapped.last_mut().expect("a wrapped key") ^= 0xff;
	DataKey::update()
		.filter(|row| row.id.eq(key.id))
		.set(|row| row.wrapped, wrapped)
		.run(&system)
		.await
		.expect("spoil the data key");

	// Another cluster's worker is refused as before, and would have been
	// refused another way had a secret been opened for its report.
	let lines = || [format!("key {PRINTED} ok"), "nothing else".to_owned()];
	register_cluster(app, &shop.ops, "eu-two").await;
	let other = pair(
		app,
		&shop.ops,
		json!({ "role": "cluster", "cluster": "eu-two" }),
		"eu-two-worker",
	)
	.await;
	other
		.call(
			"report_status",
			report(&environment, &id, "it crashed", lines()),
		)
		.await
		.refused(404, "environment_not_found");

	// The environment's own cluster's report is where the secrets are
	// opened: it is refused rather than kept as printed.
	shop.cluster
		.call(
			"report_status",
			report(&environment, &id, "it crashed", lines()),
		)
		.await
		.refused(500, "vault_unavailable");

	// Nothing of either report was kept.
	let status = app
		.call(
			"environment_status",
			json!({
				"organization": shop.org,
				"project": "notes",
				"environment": "production",
			}),
			shop.as_ana(),
		)
		.await;
	let status = status.expect(200);
	assert!(status.json()["reported_at"].is_null(), "{}", status.text);
	let logs = runtime_logs(&shop, shop.as_ana()).await;
	let logs = logs.expect(200);
	assert_eq!(
		logs.json()["lines"].as_array().map(Vec::len),
		Some(0),
		"{}",
		logs.text
	);
}

/// A build whose worker stops renewing is offered again, and after its
/// last attempt fails with `builder_unavailable`; the stale worker's late
/// finish is refused, and the environment takes a new deployment.
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn a_lapsed_build_is_retried_then_abandoned(app: &App) {
	let shop = Shop::open(app).await;
	let digest = shop.upload(b"a build that crashes").await;
	shop.deploy("production", &digest, json!({}))
		.await
		.expect(200);
	let first = shop.build.take().await;
	shop.lapse_leases().await;
	let swept = shop.sweep().await;
	assert_eq!(swept.retried, 1, "{swept:?}");
	assert_eq!(
		shop.state("production", 1).await,
		json!({ "state": "building" })
	);

	// The first attempt's worker lost its lease: its finish is refused.
	let second = shop.build.take().await;
	assert_eq!(second["attempt"], 2);
	shop.build
		.finish(&first, built(&first, b"img", &[]))
		.await
		.refused(404, "job_not_held");

	shop.lapse_leases().await;
	shop.sweep().await;
	let third = shop.build.take().await;
	assert_eq!(third["attempt"], 3);
	shop.lapse_leases().await;
	let swept = shop.sweep().await;
	assert_eq!(swept.abandoned, 1, "{swept:?}");
	assert_eq!(
		shop.state("production", 1).await,
		json!({ "state": "failed", "stage": "building", "blocker": "builder_unavailable" })
	);

	let events = shop.on("deployment_events", "production", 1).await;
	let kinds = event_kinds(&events.expect(200).json());
	assert_eq!(kinds.iter().filter(|kind| *kind == "retrying").count(), 2);
	assert!(shop.build.claim().await.is_none());

	// The environment is free again.
	shop.deploy("production", &digest, json!({}))
		.await
		.expect(200);

	// A build nobody claims fails the same way once it waited too long.
	Job::update()
		.filter(|job| job.state.eq(leptoskit_cloud::operator::JobState::Queued))
		.set(
			|job| job.queued_at,
			leptoskit_db::now() - chrono::TimeDelta::hours(2),
		)
		.run(&app.system())
		.await
		.expect("age the job");
	let swept = shop.sweep().await;
	assert_eq!(swept.abandoned, 1, "{swept:?}");
	assert_eq!(
		shop.state("production", 2).await,
		json!({ "state": "failed", "stage": "queued", "blocker": "builder_unavailable" })
	);
}

/// A release whose worker stops renewing isn't retried: its effect is
/// unknown, so the environment stays in flight until the worker's saved
/// finish arrives or an operator reconciles it from what the cluster runs.
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn a_lapsed_release_waits_for_reconciliation(app: &App) {
	let shop = Shop::open(app).await;

	// The worker comes back and finishes from its saved result.
	let digest = shop.upload(b"release one").await;
	shop.deploy("production", &digest, json!({}))
		.await
		.expect(200);
	let build = shop.build.take().await;
	shop.build
		.finish(&build, built(&build, b"one", &[]))
		.await
		.expect(200);
	let release = shop.cluster.take().await;
	shop.lapse_leases().await;
	let swept = shop.sweep().await;
	assert_eq!(swept.unknown, 1, "{swept:?}");

	let sheet = shop.sheet("production", 1).await;
	assert_eq!(sheet["deployment"]["unknown"], true);
	assert_eq!(
		sheet["deployment"]["state"],
		json!({ "state": "rolling_out" })
	);
	assert!(shop.cluster.claim().await.is_none(), "never replayed");
	shop.deploy("production", &digest, json!({}))
		.await
		.refused(409, "deployment_in_flight");
	shop.cluster.finish(&release, applied()).await.expect(200);
	let sheet = shop.sheet("production", 1).await;
	assert_eq!(sheet["deployment"]["state"], json!({ "state": "live" }));

	assert_eq!(sheet["deployment"]["unknown"], false);

	// An operator finds the release didn't apply.
	let digest = shop.upload(b"release two").await;
	shop.deploy("production", &digest, json!({}))
		.await
		.expect(200);
	let build = shop.build.take().await;
	shop.build
		.finish(&build, built(&build, b"two", &[]))
		.await
		.expect(200);
	let release = shop.cluster.take().await;
	shop.lapse_leases().await;
	shop.sweep().await;
	let unknown = app
		.call("jobs", json!({ "state": "unknown" }), shop.as_ops())
		.await;

	let unknown = unknown.expect(200).json();
	assert_eq!(unknown.as_array().map(Vec::len), Some(1));
	assert_eq!(unknown[0]["id"], release["job"]);
	app.call(
		"reconcile",
		json!({ "job": build["job"], "found": { "found": "applied" } }),
		shop.as_ops(),
	)
	.await
	.refused(409, "not_unknown");
	let reconciled = app
		.call(
			"reconcile",
			json!({
				"job": release["job"],
				"found": { "found": "not_applied", "detail": "the namespace still runs #1" },
			}),
			shop.as_ops(),
		)
		.await;
	assert_eq!(reconciled.expect(200).json()["state"], "done");
	assert_eq!(
		shop.state("production", 2).await,
		json!({ "state": "failed", "stage": "rolling_out", "blocker": "interrupted" })
	);
	assert_eq!(
		shop.state("production", 1).await,
		json!({ "state": "live" })
	);

	// The worker's late finish can't contradict the operator.
	shop.cluster
		.finish(&release, applied())
		.await
		.refused(409, "already_reconciled");
	shop.deploy("production", &digest, json!({}))
		.await
		.expect(200);
}

/// Cancelling a queued deployment stops it before any worker sees it; a
/// building one stops at the worker's next renewal.
pub async fn cancelling_stops_a_deployment(app: &App) {
	let shop = Shop::open(app).await;
	let digest = shop.upload(b"cancel me").await;
	shop.deploy("production", &digest, json!({}))
		.await
		.expect(200);
	let cancelled = shop.on("cancel_deployment", "production", 1).await;
	assert_eq!(
		cancelled.expect(200).json()["state"],
		json!({ "state": "cancelled" })
	);
	assert!(shop.build.claim().await.is_none());
	shop.on("cancel_deployment", "production", 1)
		.await
		.refused(409, "not_cancellable");

	shop.deploy("production", &digest, json!({}))
		.await
		.expect(200);
	let build = shop.build.take().await;
	shop.on("cancel_deployment", "production", 2)
		.await
		.expect(200);
	let renewed = shop.build.renew(&build).await.expect(200).json();
	assert_eq!(renewed["cancelled"], true);
	shop.build
		.finish(
			&build,
			json!({ "kind": "build_server", "result": "stopped" }),
		)
		.await
		.expect(200);
	assert_eq!(
		shop.state("production", 2).await,
		json!({ "state": "cancelled" })
	);

	// Nothing cancels a deployment that's live.
	let live = shop.ship("production", b"keep me", &[]).await;
	shop.on("cancel_deployment", "production", live)
		.await
		.refused(409, "not_cancellable");
}

/// The store holds what was promised before anything deploys it: the
/// size and digest are checked, a ticket can't be reused for other bytes,
/// and one organisation's upload tells another nothing.
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn uploads_are_verified_per_organization(app: &App) {
	let shop = Shop::open(app).await;
	let bytes = b"what was promised";

	// Completing before uploading finds nothing.
	let began = begin(app, shop.as_ana(), &shop.org, "notes", bytes).await;
	let ticket = began.expect(200).json()["ticket"].clone();
	complete(app, shop.as_ana(), &shop.org, "notes", &digest_of(bytes))
		.await
		.refused(404, "upload_missing");

	// The store refuses other bytes at the ticket's address.
	assert_ne!(put(app, &ticket, b"something else entirely").await, 200);
	assert_eq!(put(app, &ticket, bytes).await, 200);
	let completed = complete(app, shop.as_ana(), &shop.org, "notes", &digest_of(bytes)).await;
	assert_eq!(completed.expect(200).json()["size"], bytes.len());

	// Nothing can deploy what wasn't uploaded and verified.
	shop.deploy("production", &digest_of(b"never uploaded"), json!({}))
		.await
		.refused(404, "archive_not_found");
	shop.app
		.call(
			"deploy",
			json!({
				"organization": shop.org,
				"project": "notes",
				"environment": "production",
				"source": { "kind": "template", "name": "blog" },
			}),
			shop.as_ana(),
		)
		.await
		.refused(400, "source_unavailable");

	// Bob's organisation uploads the same bytes for itself, and can't
	// complete or deploy Ana's.
	let bob = app.sign_in("bob@example.com").await;
	let bob_org = app.personal(As::Session(&bob)).await;
	app.project(As::Session(&bob), &bob_org, "notes").await;
	let bobs = begin(app, As::Session(&bob), &bob_org, "notes", bytes).await;
	assert_eq!(bobs.expect(200).json()["status"], "upload");
	complete(app, As::Session(&bob), &bob_org, "notes", &digest_of(bytes))
		.await
		.refused(404, "upload_missing");
	app.call(
		"deploy",
		json!({
			"organization": bob_org,
			"project": "notes",
			"environment": "production",
			"source": { "kind": "upload", "archive": digest_of(bytes) },
		}),
		As::Session(&bob),
	)
	.await
	.refused(404, "archive_not_found");
	begin(app, As::Session(&bob), &shop.org, "notes", bytes)
		.await
		.refused(404, "organization_not_found");

	// Bounds.
	app.call(
		"begin_upload",
		json!({
			"organization": shop.org,
			"project": "notes",
			"digest": digest_of(b""),
			"size": 0,
		}),
		shop.as_ana(),
	)
	.await
	.refused(400, "archive_empty");
	app.call(
		"begin_upload",
		json!({
			"organization": shop.org,
			"project": "notes",
			"digest": digest_of(b"huge"),
			"size": leptoskit_cloud::deployments::MAX_ARCHIVE_BYTES + 1,
		}),
		shop.as_ana(),
	)
	.await
	.refused(400, "archive_too_large");

	// An upload nobody finishes expires, and its row and bytes go.
	let abandoned = b"begun and forgotten";
	let began = begin(app, shop.as_ana(), &shop.org, "notes", abandoned).await;
	let ticket = began.expect(200).json()["ticket"].clone();
	assert_eq!(put(app, &ticket, abandoned).await, 200);
	let abandoned_digest = digest_of(abandoned);
	SourceArchive::update()
		.filter(|archive| archive.digest.eq(abandoned_digest.as_str()))
		.set(
			|archive| archive.expires_at,
			leptoskit_db::now() - chrono::TimeDelta::seconds(1),
		)
		.run(&app.system())
		.await
		.expect("expire it");
	let swept = shop.sweep().await;
	assert_eq!(swept.archives, 1, "{swept:?}");

	complete(app, shop.as_ana(), &shop.org, "notes", &abandoned_digest)
		.await
		.refused(404, "upload_not_found");

	// The address a ticket gave is no good once it expires: the store's
	// signature covers the expiry.
	let url = ticket["url"].as_str().expect("an address");
	let tampered = url.replace("expires=", "expires=9");
	let (status, _) = app
		.presigned("PUT", &tampered, &ticket["headers"], abandoned.to_vec())
		.await;
	assert_eq!(status, 403);
}

/// With no cluster in the project's region, nothing is created: the
/// deploy says why, and can be tried again.
pub async fn deploying_needs_a_cluster(app: &App) {
	let ana = app.sign_in("ana@example.com").await;
	let org = app.personal(As::Session(&ana)).await;
	app.project(As::Session(&ana), &org, "notes").await;
	let digest = upload(app, As::Session(&ana), &org, "notes", b"homeless").await;
	let deploy = || {
		app.call(
			"deploy",
			json!({
				"organization": org,
				"project": "notes",
				"environment": "production",
				"source": { "kind": "upload", "archive": digest },
			}),
			As::Session(&ana),
		)
	};
	deploy().await.refused(503, "cluster_unavailable");
	let listed = app
		.call(
			"deployments",
			json!({ "organization": org, "project": "notes" }),
			As::Session(&ana),
		)
		.await;
	assert_eq!(listed.expect(200).json(), json!([]));

	let ops = operator(app).await;
	register_cluster(app, &ops, "eu-one").await;
	assert_eq!(deploy().await.expect(200).json()["number"], 1);
	let clusters = app.call("clusters", json!({}), As::Session(&ops)).await;
	assert_eq!(clusters.expect(200).json()[0]["environments"], 1);

	// A token reports the host it deployed from, shown as it said it.
	app.call(
		"create_environment",
		json!({ "organization": org, "project": "notes", "name": "staging", "kind": "staging" }),
		As::Session(&ana),
	)
	.await
	.expect(200);
	let (token, _) = app.token(As::Session(&ana), &org, &["deploy"], None).await;
	let by_token = app
		.call(
			"deploy",
			json!({
				"organization": org,
				"project": "notes",
				"environment": "staging",
				"source": { "kind": "upload", "archive": digest },
				"host": "ci-runner-7",
			}),
			As::Bearer(&token),
		)
		.await;
	let by_token = by_token.expect(200).json();
	assert_eq!(by_token["signer"]["by"]["kind"], "token");
	assert_eq!(by_token["signer"]["via"], "token");
	assert_eq!(by_token["signer"]["host"], "ci-runner-7");
}

/// A pairing code pairs one worker, once; a worker's key is shown once and
/// kept hashed; a revoked worker is nobody, and its job is settled.
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn workers_pair_once_and_can_be_revoked(app: &App) {
	let shop = Shop::open(app).await;
	let issued = app
		.call("issue_pairing", json!({ "role": "build" }), shop.as_ops())
		.await;
	let code = issued.expect(200).json()["code"]
		.as_str()
		.expect("a code")
		.to_owned();
	let pairing = json!({ "code": code, "name": "builder-2" });
	let paired = app.call("pair", pairing.clone(), As::Nobody).await;
	let paired = paired.expect(200).json();
	let key = paired["key"].as_str().expect("a key").to_owned();
	assert!(key.starts_with("lkw_"));

	app.call("pair", pairing, As::Nobody)
		.await
		.refused(404, "pairing_invalid");

	// Neither the key's secret nor the code is kept anywhere.
	let secret = key.rsplit('_').next().expect("a secret");
	assert_eq!(app.find_in_every_table(secret).await, Vec::<String>::new());
	assert_eq!(app.find_in_every_table(&code).await, Vec::<String>::new());

	// Workers do workers' things, people do people's.
	let worker = As::Bearer(&key);
	app.call("whoami", json!({}), worker)
		.await
		.refused(403, "not_for_workers");
	app.call("claim", json!({}), shop.as_ana())
		.await
		.refused(403, "worker_required");
	app.call("claim", json!({}), As::Nobody)
		.await
		.refused(401, "worker_key_required");
	app.call("clusters", json!({}), shop.as_ana())
		.await
		.refused(403, "operator_required");

	// A pairing must say what it pairs.
	app.call("issue_pairing", json!({ "role": "cluster" }), shop.as_ops())
		.await
		.refused(400, "invalid_pairing");

	// Revoking a worker that holds a build hands it to another.
	let digest = shop.upload(b"revoked mid-build").await;
	shop.deploy("production", &digest, json!({}))
		.await
		.expect(200);
	let build = shop.build.take().await;
	let revoked = app
		.call(
			"revoke_worker",
			json!({ "worker": shop.build.id }),
			shop.as_ops(),
		)
		.await;
	assert!(!revoked.expect(200).json()["revoked_at"].is_null());
	shop.build
		.renew(&build)
		.await
		.refused(401, "worker_key_required");
	let other = Worker {
		app,
		key,
		id: paired["worker"]["id"].as_str().expect("an id").to_owned(),
	};
	let retried = other.take().await;

	assert_eq!(retried["job"], build["job"]);
	assert_eq!(retried["attempt"], 2);

	let workers = app.call("workers", json!({}), shop.as_ops()).await;
	let workers = workers.expect(200).json();
	assert_eq!(workers.as_array().map(Vec::len), Some(3));
	assert!(!workers.to_string().contains("lkw_"), "{workers}");
}

/// Deleting an environment that ran queues its teardown for its cluster.
pub async fn deleting_an_environment_tears_it_down(app: &App) {
	let shop = Shop::open(app).await;
	app.call(
		"create_environment",
		json!({ "organization": shop.org, "project": "notes", "name": "staging", "kind": "staging" }),
		shop.as_ana(),
	)
	.await
	.expect(200);
	shop.ship("staging", b"short-lived", &[]).await;
	app.call(
		"delete_environment",
		json!({
			"organization": shop.org,
			"project": "notes",
			"environment": "staging",
			"confirm": "staging",
		}),
		shop.as_ana(),
	)
	.await
	.expect(200);
	let destroy = shop.cluster.take().await;
	assert_eq!(destroy["input"]["kind"], "destroy_environment");
	assert_eq!(
		destroy["input"]["environment"]["environment"]["slug"],
		"staging"
	);
	shop.cluster
		.finish(
			&destroy,
			json!({ "kind": "destroy_environment", "result": "destroyed" }),
		)
		.await
		.expect(200);

	let clusters = app.call("clusters", json!({}), shop.as_ops()).await;
	assert_eq!(clusters.expect(200).json()[0]["environments"], 0);
}

/// Waking a hibernated environment queues a resume release pointing at rows
/// only the environment has: deleting it while that release still waits
/// abandons the release, and the cluster's worker goes on to the removal and
/// everything queued behind it, instead of failing every claim for good.
#[expect(
	clippy::cognitive_complexity,
	clippy::too_many_lines,
	reason = "hibernation, wake, delete, and the queue that outlives them"
)]
pub async fn deleting_while_a_resume_release_is_queued_keeps_the_queue_moving(app: &App) {
	use leptoskit_cloud::operator::JobState;

	let shop = Shop::open(app).await;
	// Sleeping environments keep sleeping in their plan, so the idle
	// hibernation sweeper can take them.
	app.call(
		"set_cluster_facts",
		json!({
			"name": "eu-one",
			"facts": { "runtime_class": "gvisor", "wakes_sleeping": true },
		}),
		shop.as_ops(),
	)
	.await
	.expect(200);
	super::billing::put_on(&shop, "pro").await;
	app.call(
		"create_environment",
		json!({ "organization": shop.org, "project": "notes", "name": "staging", "kind": "staging" }),
		shop.as_ana(),
	)
	.await
	.expect(200);

	// A secret set before the deploy is named by the saved release spec, so
	// claiming the resume release reads its secrets, and its deployment.
	app.call(
		"set_secret",
		json!({
			"organization": shop.org,
			"project": "notes",
			"environment": "staging",
			"name": "API_KEY",
			"value": "wake-up-value",
		}),
		shop.as_ana(),
	)
	.await
	.expect(200);

	// Ship `staging` asleep at zero replicas.
	let digest = shop.upload(b"a sleeper").await;
	app.call(
		"deploy",
		json!({
			"organization": shop.org,
			"project": "notes",
			"environment": "staging",
			"source": { "kind": "upload", "archive": digest },
			"config": {
				"cloud": { "environments": { "staging": {
					"size": "xs", "min": 0, "max": 1, "sleep": "when-idle",
				} } },
				"app": {},
			},
			"host": "ana-laptop",
		}),
		shop.as_ana(),
	)
	.await
	.expect(200);
	let build = shop.build.take().await;
	shop.build
		.finish(&build, built(&build, b"img", &[]))
		.await
		.expect(200);
	let release = shop.cluster.take().await;
	shop.cluster.finish(&release, applied()).await.expect(200);

	// Idle for twenty days and asleep at zero replicas, the sweep hibernates
	// it.
	let old = (leptoskit_db::now() - chrono::TimeDelta::days(20)).to_rfc3339();
	app.system()
		.run_script(&format!(
			"UPDATE \"environment_placements\" SET \"updated_at\" = '{old}';UPDATE \
			 \"deployments\" SET \"updated_at\" = '{old}';"
		))
		.await
		.expect("backdate placements and deployments");
	let listed = shop
		.cluster
		.call("cluster_environments", json!({}))
		.await
		.expect(200)
		.json();
	let staging = listed.as_array().expect("array")[0]["environment"].clone();
	shop.cluster
		.call(
			"report_status_batch",
			json!({ "items": [{
				"environment": staging["environment"]["id"],
				"observed": {
					"environment": staging,
					"processes": [{
						"name": "app",
						"ready_replicas": 0,
						"desired_replicas": 0,
						"image": "registry.example.test/app@sha256:aa",
						"state": "Sleeping",
					}],
				},
			}] }),
		)
		.await
		.expect(200);
	let swept = shop.sweep().await;
	assert_eq!(swept.hibernated, 1, "{swept:?}");
	let suspend = shop.cluster.take().await;

	shop.cluster
		.finish(
			&suspend,
			json!({ "kind": "suspend_environment", "result": "suspended" }),
		)
		.await
		.expect(200);
	assert!(shop.cluster.claim().await.is_none());

	// Waking queues a resume release, and nobody takes it.
	let woken = app
		.call(
			"wake_environment",
			json!({
				"organization": shop.org,
				"project": "notes",
				"environment": "staging",
			}),
			shop.as_ana(),
		)
		.await
		.expect(200)
		.json();
	assert_eq!(woken, json!({ "queued": true, "environment": "staging" }));
	let environment = Environment::query()
		.filter(|row| row.name.eq("staging"))
		.one(&app.system())
		.await
		.expect("the environment");
	assert_eq!(
		resume_release_state(app, environment.id).await,
		Some(JobState::Queued),
	);

	// Deleting while the resume release waits abandons it, and the removal
	// is what the cluster's worker is given next.
	app.call(
		"delete_environment",
		json!({
			"organization": shop.org,
			"project": "notes",
			"environment": "staging",
			"confirm": "staging",
		}),
		shop.as_ana(),
	)
	.await
	.expect(200);
	assert_eq!(
		resume_release_state(app, environment.id).await,
		Some(JobState::Abandoned),
		"the resume release of a removed environment is abandoned, not left \
		 queued",
	);
	let destroy = shop.cluster.take().await;
	assert_eq!(destroy["input"]["kind"], "destroy_environment", "{destroy}");
	shop.cluster
		.finish(
			&destroy,
			json!({ "kind": "destroy_environment", "result": "destroyed" }),
		)
		.await
		.expect(200);

	// Nothing waits behind it, and the removal took the environment with it.
	assert!(shop.cluster.claim().await.is_none());
	let clusters = app.call("clusters", json!({}), shop.as_ops()).await;
	assert_eq!(clusters.expect(200).json()[0]["environments"], 0);
}

/// The state of the one resume `Release` job of `environment`, if it has one.
async fn resume_release_state(
	app: &App,
	environment: Id<Environment>,
) -> Option<leptoskit_cloud::operator::JobState> {
	Job::query()
		.filter(|job| job.environment_id.eq(Some(environment)) & job.kind.eq(JobKind::Release))
		.order_by(|job| job.created_at.desc())
		.first(&app.system())
		.await
		.expect("the resume release")
		.map(|job| job.state)
}

/// Build logs come in order, a page at a time, from attempt to attempt;
/// a chunk can't be skipped or rewritten; and they expire.
pub async fn build_logs_are_ordered_paged_and_expire(app: &App) {
	let shop = Shop::open(app).await;
	let digest = shop.upload(b"chatty build").await;
	shop.deploy("production", &digest, json!({}))
		.await
		.expect(200);
	let build = shop.build.take().await;
	let lines: Vec<String> = (0..30).map(|n| format!("line {n}")).collect();
	let first: Vec<&str> = lines[..20].iter().map(String::as_str).collect();
	let second: Vec<&str> = lines[20..].iter().map(String::as_str).collect();
	shop.build.log(&build, 0, &first).await.expect(200);

	shop.build
		.log(&build, 2, &second)
		.await
		.refused(409, "log_out_of_order");
	// The same chunk again is fine; other lines under its number aren't.
	shop.build.log(&build, 0, &first).await.expect(200);
	shop.build
		.log(&build, 0, &second)
		.await
		.refused(409, "log_chunk_conflict");
	shop.build.log(&build, 1, &second).await.expect(200);
	let too_long = vec!["x"; leptoskit_cloud::workers::MAX_LOG_LINES + 1];
	shop.build
		.log(&build, 2, &too_long)
		.await
		.refused(400, "log_too_large");

	let page = |after: Option<u64>| {
		app.call(
			"build_logs",
			json!({
				"organization": shop.org,
				"project": "notes",
				"environment": "production",
				"number": 1,
				"after": after,
				"limit": 12,
			}),
			shop.as_ana(),
		)
	};
	let mut seen = Vec::new();
	let mut after = None;

	loop {
		let answer = page(after).await;
		let answer = answer.expect(200).json();

		for line in answer["lines"].as_array().expect("lines") {
			seen.push(line["text"].as_str().expect("text").to_owned());
			assert_eq!(line["attempt"], 1);
		}

		match answer["next"].as_u64() {
			Some(next) => after = Some(next),
			None => break,
		}
	}

	assert_eq!(seen, lines);

	// Old logs go.
	LogChunk::update()
		.filter(|chunk| chunk.id.is_not_null())
		.set(
			|chunk| chunk.expires_at,
			leptoskit_db::now() - chrono::TimeDelta::seconds(1),
		)
		.run(&app.system())
		.await
		.expect("expire them");
	let swept = shop.sweep().await;
	assert_eq!(swept.log_chunks, 2, "{swept:?}");
	let empty = page(None).await;
	assert_eq!(empty.expect(200).json()["lines"], json!([]));
}

/// A build whose migrations don't start where the database is fails at
/// `migrating`, and the live release keeps serving.
pub async fn a_build_that_forgets_migrations_fails(app: &App) {
	let shop = Shop::open(app).await;
	shop.ship("production", b"v1", &["0001_notes", "0002_tags"])
		.await;
	let digest = shop.upload(b"v2 from an old branch").await;
	shop.deploy("production", &digest, json!({ "database": "sqlite" }))
		.await
		.expect(200);
	let build = shop.build.take().await;
	shop.build
		.finish(&build, built(&build, b"v2", &["0001_notes"]))
		.await
		.expect(200);
	assert_eq!(
		shop.state("production", 2).await,
		json!({ "state": "failed", "stage": "migrating", "blocker": "schema_incompatible" })
	);
	let sheet = shop.sheet("production", 2).await;

	let migrations = line(&sheet, "migrations");
	assert_eq!(migrations["stamp"], "failed");
	assert!(
		migrations["detail"]
			.as_str()
			.is_some_and(|detail| detail.contains("0002_tags")),
		"{migrations}"
	);
	assert!(shop.cluster.claim().await.is_none());
	assert_eq!(
		shop.state("production", 1).await,
		json!({ "state": "live" })
	);
}

/// A deployment line keeps at most this many bytes of detail, an ellipsis
/// and all: `server/deployments.rs`'s `MAX_DETAIL_LEN`, written out so a
/// change to either has to meet the other.
const MAX_LINE_DETAIL: usize = 503;

/// The most migrations a build report keeps, and the most bytes any one
/// text of it keeps: `workers::MAX_BUILD_MIGRATIONS` and
/// `workers::MAX_BUILD_TEXT`, written out so a change to either has to
/// change what [`an_oversized_build_report_is_held_to_its_bounds`] expects.
const BUILD_MIGRATIONS: usize = 1_000;
const BUILD_TEXT: usize = 500;

/// A build report past its bounds is held to them when its worker finishes:
/// the release carries the migrations and processes the bounds allow, the
/// migrations line says the rest within a line's length, and a build that
/// doesn't know where the database is fails with a missing list that fits a
/// line too.
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn an_oversized_build_report_is_held_to_its_bounds(app: &App) {
	let shop = Shop::open(app).await;
	shop.ship("production", b"v1", &["0001_notes", "0002_tags"])
		.await;

	// Deployment 2 reports 12,000 migrations, the first two where the
	// database is, and a process whose name no line keeps whole.
	let digest = shop.upload(b"v2, reported in bulk").await;
	shop.deploy("production", &digest, json!({ "database": "sqlite" }))
		.await
		.expect(200);
	let build = shop.build.take().await;
	let mut migrations: Vec<Value> = (0..12_000)
		.map(|n| {
			json!({
				"name": format!("{n:06}_bulk"),
				"checksum": digest_of(format!("{n:06}_bulk").as_bytes()),
			})
		})
		.collect();
	migrations[0] = json!({ "name": "0001_notes", "checksum": digest_of(b"0001_notes") });
	migrations[1] = json!({ "name": "0002_tags", "checksum": digest_of(b"0002_tags") });
	shop.build
		.finish(
			&build,
			json!({
				"kind": "build_server",
				"result": "succeeded",
				"image": {
					"repository": build["input"]["image_repository"],
					"digest": digest_of(b"v2"),
				},
				"processes": [
					{
						"name": "app",
						"command": ["/app/server"],
						"port": 8080,
						"ready_path": "/readyz",
						"live_path": "/healthz",
					},
					{
						"name": format!("service_{}", "x".repeat(BUILD_TEXT * 2)),
						"command": ["/app/worker"],
						"port": 8081,
						"ready_path": "/readyz",
						"live_path": "/healthz",
					},
				],
				"migrations": migrations,
				"steps": [{ "name": "cargo build", "millis": 1200, "cached_percent": 80 }],
			}),
		)
		.await
		.expect(200);

	// The release carries the bounded history: the first migrations the
	// bounds allow, minus the two the database already has.
	let release = shop.cluster.take().await;
	let pending = release["input"]["migration"]["pending"]
		.as_array()
		.expect("pending migrations");
	assert_eq!(pending.len(), BUILD_MIGRATIONS - 2, "{}", pending.len());
	// The first two the database already has are gone; the first kept is
	// the third the worker reported.
	assert_eq!(pending[0], json!("000002_bulk"));
	assert!(
		pending
			.iter()
			.all(|name| name.as_str().is_some_and(|name| name.len() <= BUILD_TEXT)),
		"{}",
		pending.len()
	);

	// The migrations line names the count and keeps a line's worth of the
	// names, whatever the join asked to keep — while the release waits.
	let sheet = shop.sheet("production", 2).await;
	let migrations = line(&sheet, "migrations");
	assert_eq!(migrations["stamp"], "working");
	let detail = migrations["detail"].as_str().expect("a detail");
	assert!(detail.contains("as it starts"), "{detail}");
	assert!(detail.ends_with('…'), "{detail}");
	assert!(detail.len() <= MAX_LINE_DETAIL, "{}", detail.len());

	shop.cluster.finish(&release, applied()).await.expect(200);
	assert_eq!(
		shop.state("production", 2).await,
		json!({ "state": "live" })
	);

	// Deployment 3 doesn't know where the database is: it fails, and its
	// missing list keeps a line's worth too.
	let digest = shop.upload(b"v3, from an old branch").await;
	shop.deploy("production", &digest, json!({ "database": "sqlite" }))
		.await
		.expect(200);
	let build = shop.build.take().await;
	shop.build
		.finish(&build, built(&build, b"v3", &["0001_notes"]))
		.await
		.expect(200);
	assert_eq!(
		shop.state("production", 3).await,
		json!({
			"state": "failed",
			"stage": "migrating",
			"blocker": "schema_incompatible"
		})
	);
	let sheet = shop.sheet("production", 3).await;
	let migrations = line(&sheet, "migrations");
	assert_eq!(migrations["stamp"], "failed");

	let detail = migrations["detail"].as_str().expect("a detail");
	assert!(detail.contains("0002_tags"), "{detail}");
	assert!(detail.ends_with('…'), "{detail}");
	assert!(detail.len() <= MAX_LINE_DETAIL, "{}", detail.len());
}

/// Workers racing for one job: exactly one gets it. Deploys racing for one
/// environment: exactly one is accepted.
pub async fn races_have_one_winner(app: &App) {
	let shop = Shop::open(app).await;
	let mut builders = vec![
		pair(app, &shop.ops, json!({ "role": "build" }), "racer-1").await,
		pair(app, &shop.ops, json!({ "role": "build" }), "racer-2").await,
		pair(app, &shop.ops, json!({ "role": "build" }), "racer-3").await,
	];
	builders.push(shop.build);
	let digest = upload(app, As::Session(&shop.ana), &shop.org, "notes", b"race").await;
	let deploys = (0..4).map(|_| {
		app.call(
			"deploy",
			json!({
				"organization": shop.org,
				"project": "notes",
				"environment": "production",
				"source": { "kind": "upload", "archive": digest },
			}),
			As::Session(&shop.ana),
		)
	});
	let answers = futures::future::join_all(deploys).await;
	let accepted = answers.iter().filter(|answer| answer.status == 200).count();
	assert_eq!(accepted, 1, "{answers:?}");

	assert!(
		answers
			.iter()
			.filter(|answer| answer.status != 200)
			.all(|answer| answer.status == 409),
		"{answers:?}"
	);

	let claims = builders.iter().map(Worker::claim);
	let claimed: Vec<Option<Value>> = futures::future::join_all(claims).await;
	assert_eq!(claimed.iter().flatten().count(), 1, "{claimed:?}");
}

/// Clean heartbeats with no logs and no failure strings bypass vault
/// decryption while still enforcing cluster placement authorization, and
/// any report carrying logs or a non-empty failure reason still opens the
/// vault and redacts secrets.
#[expect(
	clippy::too_many_lines,
	reason = "end-to-end fast-path and redaction test"
)]
pub async fn a_clean_heartbeat_skips_the_vault_while_diagnostics_redact(app: &App) {
	let shop = Shop::open(app).await;
	shop.ship("production", b"fast-path app", &[]).await;
	store_secret(&shop, "PAYMENT_KEY", PRINTED)
		.await
		.expect(200);
	let (environment, id) = placed(&shop).await;

	// Spoil the organisation's data key so any vault open returns 500
	// vault_unavailable.
	let system = app.system();
	let key = DataKey::query()
		.one(&system)
		.await
		.expect("the organisation's data key");
	let original_wrapped = key.wrapped.clone();
	let mut spoiled = original_wrapped.clone();
	*spoiled.last_mut().expect("wrapped key bytes") ^= 0xff;
	DataKey::update()
		.filter(|row| row.id.eq(key.id))
		.set(|row| row.wrapped, spoiled)
		.run(&system)
		.await
		.expect("spoil data key");

	let clean_heartbeat = || {
		json!({
			"environment": id,
			"observed": {
				"environment": environment,
				"processes": [{
					"name": "app",
					"ready_replicas": 1,
					"desired_replicas": 1,
					"image": "registry.example.test/app@sha256:aa",
					"state": "Ready",
				}],
			},
			"logs": [],
		})
	};

	// Clean heartbeat from the owning cluster succeeds without opening the
	// vault.
	let ok = shop
		.cluster
		.call("report_status", clean_heartbeat())
		.await
		.expect(200)
		.json();
	assert_eq!(ok["log_lines"], 0, "{ok}");
	let status = app
		.call(
			"environment_status",
			json!({
				"organization": shop.org,
				"project": "notes",
				"environment": "production",
			}),
			shop.as_ana(),
		)
		.await
		.expect(200)
		.json();
	assert!(status["reported_at"].is_string(), "{status}");
	assert_eq!(status["processes"][0]["state"], json!({ "state": "ready" }));

	// Clean heartbeat from another cluster is still refused with 404.
	register_cluster(app, &shop.ops, "eu-two").await;
	let other = pair(
		app,
		&shop.ops,
		json!({ "role": "cluster", "cluster": "eu-two" }),
		"eu-two-worker",
	)
	.await;
	other
		.call("report_status", clean_heartbeat())
		.await
		.refused(404, "environment_not_found");

	// A report carrying logs MUST open the vault (failing with
	// vault_unavailable while spoiled).
	let now = chrono::Utc::now().timestamp_millis();
	shop.cluster
		.call(
			"report_status",
			json!({
				"environment": id,
				"observed": {
					"environment": environment,
					"processes": [{
						"name": "app",
						"ready_replicas": 1,
						"desired_replicas": 1,
						"image": "registry.example.test/app@sha256:aa",
						"state": "Ready",
					}],
				},
				"logs": [{
					"process": "app",
					"pod": "app-1",
					"at_millis": now,
					"message": format!("leaked {PRINTED}"),
				}],
			}),
		)
		.await
		.refused(500, "vault_unavailable");

	// A report with no logs but a non-empty Failed reason MUST also open the
	// vault.
	shop.cluster
		.call(
			"report_status",
			json!({
				"environment": id,
				"observed": {
					"environment": environment,
					"processes": [{
						"name": "app",
						"ready_replicas": 0,
						"desired_replicas": 1,
						"image": "registry.example.test/app@sha256:aa",
						"state": { "Failed": { "reason": format!("boom {PRINTED}") } },
					}],
				},
				"logs": [],
			}),
		)
		.await
		.refused(500, "vault_unavailable");

	// Restoring the data key allows diagnostic reports to succeed and redact
	// secrets.
	DataKey::update()
		.filter(|row| row.id.eq(key.id))
		.set(|row| row.wrapped, original_wrapped)
		.run(&system)
		.await
		.expect("restore data key");

	shop.cluster
		.call(
			"report_status",
			report(
				&environment,
				&id,
				&format!("crashed with {PRINTED}"),
				[format!("printed {PRINTED}"), "clean line".to_owned()],
			),
		)
		.await
		.expect(200);
	let status = app
		.call(
			"environment_status",
			json!({
				"organization": shop.org,
				"project": "notes",
				"environment": "production",
			}),
			shop.as_ana(),
		)
		.await
		.expect(200)
		.json();
	assert_eq!(
		status["processes"][0]["state"]["reason"],
		"crashed with [redacted]"
	);
	let logs = runtime_logs(&shop, shop.as_ana()).await.expect(200).json();
	assert_eq!(logs["lines"][0]["text"], "printed [redacted]");
}

/// `cluster_environments` resolves placements in batches, skips placements
/// marked `removing`, returns environments sorted by ID, and supports
/// keyset pagination via `after` and `limit`.
pub async fn cluster_environments_batches_and_paginates_without_removing(app: &App) {
	use leptoskit_cloud::projects::EnvironmentKind;
	use leptoskit_cloud::projects::EnvironmentScale;
	use leptoskit_cloud::tables::Cluster;
	use leptoskit_cloud::tables::NewEnvironment;
	use leptoskit_cloud::tables::NewPlacement;
	use leptoskit_cloud::tables::Project;
	use leptoskit_db::Json;

	let shop = Shop::open(app).await;
	let system = app.system();
	let cluster = Cluster::query()
		.filter(|row| row.name.eq("eu-one"))
		.one(&system)
		.await
		.expect("eu-one cluster");
	let project = Project::query()
		.filter(|row| row.slug.eq("notes"))
		.one(&system)
		.await
		.expect("notes project");

	// Seed 120 active placements plus 1 placement marked removing=true.
	let total_active = 120_usize;
	let mut expected_ids = Vec::with_capacity(total_active);

	for idx in 0..=total_active {
		let removing = idx == total_active;
		let env = NewEnvironment {
			project_id: project.id,
			name: format!("batch-{idx:03}"),
			kind: EnvironmentKind::Preview,
			scale: Json(EnvironmentScale::sleeping()),
			scale_differs: false,
		}
		.insert(&system)
		.await
		.expect("insert environment");
		NewPlacement {
			environment_id: env.id,
			cluster_id: cluster.id,
			hostname: format!("batch-{idx:03}.{APPS_DOMAIN}"),
			removing,
			migrations: Json(Vec::new()),
			schema_uncertain: false,
			suspended_reason: None,
		}
		.insert(&system)
		.await
		.expect("insert placement");

		if !removing {
			expected_ids.push(env.id.uuid().to_string());
		}
	}

	expected_ids.sort();

	// Unpaginated call returns all 120 active placements in ascending ID order
	// and omits the `removing == true` placement.
	let all = shop
		.cluster
		.call("cluster_environments", json!({}))
		.await
		.expect(200)
		.json();
	let all_ids: Vec<String> = all
		.as_array()
		.expect("environment list")
		.iter()
		.map(|item| {
			item["environment"]["environment"]["id"]
				.as_str()
				.expect("env id")
				.to_owned()
		})
		.collect();
	assert_eq!(all_ids, expected_ids);

	// Keyset pagination with `limit: 50` walks 50 + 50 + 20 + 0 with no
	// duplicates.
	let mut paged_ids = Vec::new();
	let mut page_sizes = Vec::new();
	let mut after: Option<String> = None;

	loop {
		let args = match &after {
			Some(cursor) => json!({ "after": cursor, "limit": 50 }),
			None => json!({ "limit": 50 }),
		};

		let page = shop
			.cluster
			.call("cluster_environments", args)
			.await
			.expect(200)
			.json();
		let items = page.as_array().expect("page array");

		if items.is_empty() {
			break;
		}

		page_sizes.push(items.len());

		for item in items {
			paged_ids.push(
				item["environment"]["environment"]["id"]
					.as_str()
					.expect("env id")
					.to_owned(),
			);
		}

		after = paged_ids.last().cloned();
	}

	assert_eq!(page_sizes, vec![50, 50, 20]);
	assert_eq!(paged_ids, expected_ids);

	// `limit: 0` clamps to 1.
	let clamped = shop
		.cluster
		.call("cluster_environments", json!({ "limit": 0 }))
		.await
		.expect(200)
		.json();
	assert_eq!(clamped.as_array().map(Vec::len), Some(1));
}

/// Cluster workers may hold multiple leases concurrently across distinct
/// environments when passing `max_in_flight`, while keeping per-environment
/// serialization and forcing build workers strictly to one job at a time.
#[expect(
	clippy::cognitive_complexity,
	reason = "end-to-end concurrency scenario covering build vs cluster workers"
)]
pub async fn cluster_worker_claims_concurrent_jobs_and_serializes_same_environment(app: &App) {
	let shop = Shop::open(app).await;
	super::databases::with_postgres(&shop, 5432).await;

	for name in ["staging", "preview"] {
		app.call(
			"create_environment",
			json!({
				"organization": shop.org,
				"project": "notes",
				"name": name,
				"kind": "staging",
			}),
			shop.as_ana(),
		)
		.await
		.expect(200);
	}

	// Bring `preview` live with a Postgres database so we can later queue a
	// `BackupDatabase` job for `preview` while its second Release is leased.
	let initial = shop.upload(b"preview initial").await;
	shop.deploy("preview", &initial, json!({ "database": "postgres" }))
		.await
		.expect(200);
	let init_build = shop.build.take().await;
	shop.build
		.finish(&init_build, built(&init_build, b"preview initial", &[]))
		.await
		.expect(200);
	let init_release = shop.cluster.take().await;
	shop.cluster
		.finish(&init_release, applied())
		.await
		.expect(200);

	// Queue builds for all three environments.
	let digest = shop.upload(b"concurrent release").await;
	shop.deploy("production", &digest, json!({}))
		.await
		.expect(200);
	shop.deploy("staging", &digest, json!({})).await.expect(200);
	shop.deploy("preview", &digest, json!({ "database": "postgres" }))
		.await
		.expect(200);

	// Build workers ALWAYS stay strictly at concurrency 1 even if they ask for
	// `max_in_flight: 16`.
	let first_build = shop
		.build
		.call("claim", json!({ "wait_seconds": 0, "max_in_flight": 16 }))
		.await
		.expect(200)
		.json();
	assert!(first_build.is_object(), "{first_build}");
	shop.build
		.call("claim", json!({ "wait_seconds": 0, "max_in_flight": 16 }))
		.await
		.refused(409, "job_held");
	shop.build
		.finish(&first_build, built(&first_build, b"v1", &[]))
		.await
		.expect(200);

	// Finish the remaining two builds so three cluster Release jobs sit queued.
	for _ in 0..2 {
		let build = shop.build.take().await;
		shop.build
			.finish(&build, built(&build, b"v1", &[]))
			.await
			.expect(200);
	}

	// Default `claim` (omitting `max_in_flight`) keeps single-job behavior.
	let r1 = shop.cluster.take().await;
	shop.cluster
		.call("claim", json!({ "wait_seconds": 0 }))
		.await
		.refused(409, "job_held");

	// With `max_in_flight: 3`, the SAME cluster worker claims the other two
	// distinct environments while holding `r1`.
	let r2 = shop
		.cluster
		.call("claim", json!({ "wait_seconds": 0, "max_in_flight": 3 }))
		.await
		.expect(200)
		.json();
	assert!(r2.is_object(), "{r2}");
	let r3 = shop
		.cluster
		.call("claim", json!({ "wait_seconds": 0, "max_in_flight": 3 }))
		.await
		.expect(200)
		.json();
	assert!(r3.is_object(), "{r3}");
	assert_ne!(r1["job"], r2["job"]);
	assert_ne!(r2["job"], r3["job"]);
	assert_ne!(r1["job"], r3["job"]);

	// At capacity 3, asking again with `max_in_flight: 3` returns `job_held`.
	shop.cluster
		.call("claim", json!({ "wait_seconds": 0, "max_in_flight": 3 }))
		.await
		.refused(409, "job_held");

	// Per-environment serialization: queue a `BackupDatabase` job for `preview`
	// while `preview`'s Release job is still leased; asking with a higher
	// `max_in_flight` returns `null` rather than handing out a second job for
	// `preview` concurrently.
	app.call(
		"create_backup",
		json!({
			"organization": shop.org,
			"project": "notes",
			"environment": "preview",
		}),
		shop.as_ana(),
	)
	.await
	.expect(200);
	let blocked = shop
		.cluster
		.call("claim", json!({ "wait_seconds": 0, "max_in_flight": 10 }))
		.await
		.expect(200)
		.json();
	assert!(
		blocked.is_null(),
		"same environment must not have two jobs leased concurrently: {blocked}"
	);

	// Finishing all three releases (out of order) unlocks the queued backup
	// job for `preview` and brings all three environments live.
	for release in [&r3, &r1, &r2] {
		shop.cluster.finish(release, applied()).await.expect(200);
	}

	let backup = shop
		.cluster
		.call("claim", json!({ "wait_seconds": 0, "max_in_flight": 4 }))
		.await
		.expect(200)
		.json();
	assert_eq!(backup["input"]["kind"], "backup_database", "{backup}");
	shop.cluster
		.finish(
			&backup,
			json!({
				"kind": "backup_database",
				"result": "taken",
				"location": "s3://lk-dumps-eu-one/concurrent.dump",
				"bytes": 4096,
			}),
		)
		.await
		.expect(200);
	assert_eq!(
		shop.state("production", 1).await,
		json!({ "state": "live" })
	);
	assert_eq!(shop.state("staging", 1).await, json!({ "state": "live" }));
	assert_eq!(shop.state("preview", 2).await, json!({ "state": "live" }));
}

/// `report_status_batch` persists multiple environments' statuses, metering
/// deltas, and runtime logs in a single transaction, redacts environment
/// secrets in both logs and failed process reasons, skips unknown environments,
/// and validates batch bounds and caller role.
#[expect(
	clippy::cognitive_complexity,
	clippy::too_many_lines,
	reason = "end-to-end batch status, redaction, and validation test"
)]
pub async fn report_status_batch_persists_multiple_environments_redacts_secrets_and_skips_unknown(
	app: &App,
) {
	let shop = Shop::open(app).await;
	app.call(
		"create_environment",
		json!({
			"organization": shop.org,
			"project": "notes",
			"name": "staging",
			"kind": "staging",
		}),
		shop.as_ana(),
	)
	.await
	.expect(200);
	shop.ship("production", b"prod v1", &[]).await;
	shop.ship("staging", b"staging v1", &[]).await;

	let secret = "batch-super-secret-value-99999";
	store_secret(&shop, "BATCH_API_KEY", secret)
		.await
		.expect(200);

	let listed = shop
		.cluster
		.call("cluster_environments", json!({}))
		.await
		.expect(200)
		.json();
	let items = listed.as_array().expect("array");
	assert_eq!(items.len(), 2);
	let prod_ref = items
		.iter()
		.find(|entry| entry["environment"]["environment"]["slug"] == "production")
		.expect("production")["environment"]
		.clone();
	let staging_ref = items
		.iter()
		.find(|entry| entry["environment"]["environment"]["slug"] == "staging")
		.expect("staging")["environment"]
		.clone();
	let prod_id = prod_ref["environment"]["id"]
		.as_str()
		.expect("id")
		.to_owned();
	let staging_id = staging_ref["environment"]["id"]
		.as_str()
		.expect("id")
		.to_owned();
	let unknown_id = uuid::Uuid::now_v7().to_string();

	let unknown_ref = json!({
		"organization": prod_ref["organization"],
		"project": prod_ref["project"],
		"environment": { "slug": "ghost", "id": unknown_id },
	});

	// Build workers are refused.
	shop.build
		.call("report_status_batch", json!({ "items": [] }))
		.await
		.refused(403, "cluster_worker_required");

	// Empty batch succeeds cleanly.
	let empty = shop
		.cluster
		.call("report_status_batch", json!({ "items": [] }))
		.await
		.expect(200)
		.json();
	assert_eq!(empty["reported"], 0);
	assert_eq!(empty["skipped"], 0);

	// Exceeding MAX_STATUS_BATCH (100) is rejected before writing.
	let too_many: Vec<Value> = (0..=leptoskit_cloud::workers::MAX_STATUS_BATCH)
		.map(|_| {
			json!({
				"environment": staging_id,
				"observed": { "environment": staging_ref, "processes": [] },
			})
		})
		.collect();
	shop.cluster
		.call("report_status_batch", json!({ "items": too_many }))
		.await
		.refused(400, "batch_too_large");

	// Mismatched observed environment ID is rejected.
	shop.cluster
		.call(
			"report_status_batch",
			json!({
				"items": [{
					"environment": prod_id,
					"observed": { "environment": staging_ref, "processes": [] },
				}]
			}),
		)
		.await
		.refused(400, "environment_mismatch");

	// Batch carrying production (logs + failure reason containing secret),
	// staging (clean heartbeat), and an unknown environment.
	let report = shop
		.cluster
		.call(
			"report_status_batch",
			json!({
				"items": [
					{
						"environment": prod_id,
						"observed": {
							"environment": prod_ref,
							"processes": [{
								"name": "app",
								"ready_replicas": 0,
								"desired_replicas": 1,
								"image": "registry.example.test/app@sha256:aa",
								"state": { "Failed": { "reason": format!("boom {secret}") } },
							}],
							"database_bytes": 4_096,
							"egress_bytes": 2_000_000,
						},
						"logs": [{
							"process": "app",
							"pod": "app-0",
							"at_millis": 1_700_000_000_000_i64,
							"message": format!("leaked {secret}"),
						}],
					},
					{
						"environment": staging_id,
						"observed": {
							"environment": staging_ref,
							"processes": [{
								"name": "app",
								"ready_replicas": 1,
								"desired_replicas": 1,
								"image": "registry.example.test/app@sha256:bb",
								"state": "Ready",
							}],
						},
					},
					{
						"environment": unknown_id,
						"observed": { "environment": unknown_ref, "processes": [] },
					},
				]
			}),
		)
		.await
		.expect(200)
		.json();
	assert_eq!(report["reported"], 2, "{report}");
	assert_eq!(report["skipped"], 1, "{report}");
	assert_eq!(report["items"].as_array().map(Vec::len), Some(2));
	assert_eq!(report["items"][0]["log_lines"], 1);
	assert_eq!(report["items"][1]["log_lines"], 0);
	assert_eq!(report["unknown"], json!([unknown_id]));

	// Production status and runtime logs exist and both redact the secret.
	let prod_status = app
		.call(
			"environment_status",
			json!({
				"organization": shop.org,
				"project": "notes",
				"environment": "production",
			}),
			shop.as_ana(),
		)
		.await
		.expect(200)
		.json();
	let reason = prod_status["processes"][0]["state"]["reason"]
		.as_str()
		.expect("reason");
	assert!(!reason.contains(secret), "{reason}");
	assert!(reason.contains("[redacted]"), "{reason}");

	let logs = app
		.call(
			"runtime_logs",
			json!({
				"organization": shop.org,
				"project": "notes",
				"environment": "production",
			}),
			shop.as_ana(),
		)
		.await
		.expect(200)
		.json();
	let line_text = logs["lines"][0]["text"].as_str().expect("log text");
	assert!(!line_text.contains(secret), "{line_text}");
	assert!(line_text.contains("[redacted]"), "{line_text}");

	// Staging status was persisted in the same batch.
	let staging_status = app
		.call(
			"environment_status",
			json!({
				"organization": shop.org,
				"project": "notes",
				"environment": "staging",
			}),
			shop.as_ana(),
		)
		.await
		.expect(200)
		.json();
	assert_eq!(staging_status["processes"][0]["ready"], 1);
}

/// A cluster declaring `ingress_domain` gives new placements hostnames under
/// that domain, predicts it in `preview_release`, returns it as the custom
/// domain CNAME target, and blocks tenants from attaching hostnames under it.
pub async fn multi_cluster_ingress_domain_routes_hostnames_and_custom_domain_targets(app: &App) {
	let ana = app.sign_in("ana@example.com").await;
	let org = app.personal(As::Session(&ana)).await;
	app.project(As::Session(&ana), &org, "notes").await;
	let ops = operator(app).await;

	app.call(
		"register_cluster",
		json!({
			"name": "eu-two",
			"region": DEFAULT_REGION,
			"facts": {
				"runtime_class": "gvisor",
				"wakes_sleeping": true,
				"ingress_domain": "eu-eu-2.apps.example.com",
			},
			"capacity_notes": "secondary EU cluster",
		}),
		As::Session(&ops),
	)
	.await
	.expect(200);

	// Preview predicts the cluster's ingress_domain suffix before placement.
	let preview = app
		.call(
			"preview_release",
			json!({
				"organization": org,
				"project": "notes",
				"environment": "production",
				"config": {
					"cloud": {
						"organization": org,
						"project": "notes",
					},
					"app": {},
				},
			}),
			As::Session(&ana),
		)
		.await
		.expect(200)
		.json();
	let preview_host = preview["hostname"].as_str().expect("preview hostname");
	assert!(
		preview_host.ends_with(".eu-eu-2.apps.example.com"),
		"{preview_host}"
	);

	// Deploying places the environment under `eu-eu-2.apps.example.com`.
	let digest = upload(app, As::Session(&ana), &org, "notes", b"edge-v1").await;
	let deployed = app
		.call(
			"deploy",
			json!({
				"organization": org,
				"project": "notes",
				"environment": "production",
				"source": { "kind": "upload", "archive": digest },
			}),
			As::Session(&ana),
		)
		.await
		.expect(200)
		.json();
	let sheet = app
		.call(
			"deployment",
			json!({
				"organization": org,
				"project": "notes",
				"environment": "production",
				"number": deployed["number"],
			}),
			As::Session(&ana),
		)
		.await
		.expect(200)
		.json();
	let placed_host = sheet["hostname"].as_str().expect("deployed hostname");
	assert_eq!(placed_host, preview_host);

	// Attaching a customer domain returns the cluster's ingress_domain as the
	// CNAME target.
	let attached = app
		.call(
			"attach_domain",
			json!({
				"organization": org,
				"project": "notes",
				"environment": "production",
				"hostname": "shop.customer.test",
			}),
			As::Session(&ana),
		)
		.await
		.expect(200)
		.json();
	let cname = attached["records"]
		.as_array()
		.unwrap()
		.iter()
		.find(|r| r["kind"] == "CNAME")
		.expect("cname record");
	assert_eq!(cname["value"], "eu-eu-2.apps.example.com", "{attached}");

	// Tenants cannot claim hostnames equal to or beneath a cluster's
	// ingress_domain.
	for reserved in ["eu-eu-2.apps.example.com", "evil.eu-eu-2.apps.example.com"] {
		app.call(
			"attach_domain",
			json!({
				"organization": org,
				"project": "notes",
				"environment": "production",
				"hostname": reserved,
			}),
			As::Session(&ana),
		)
		.await
		.refused(400, "invalid_domain");
	}
}

async fn assert_invalid_shards_rejected(app: &App, ops: &str) {
	for bad_shards in [
		json!([{ "name": "shared", "host": "shared-rw.database.svc.cluster.local", "port": 5432 }]),
		json!([{ "name": "BAD_SHARD", "host": "shared-2-rw.database.svc.cluster.local", "port": 5432 }]),
		json!([
			{ "name": "shared-2", "host": "shared-2-rw.database.svc.cluster.local", "port": 5432 },
			{ "name": "shared-2", "host": "shared-2-rw.database.svc.cluster.local", "port": 5432 },
		]),
	] {
		app.call(
			"register_cluster",
			json!({
				"name": "eu-bad-shards",
				"region": DEFAULT_REGION,
				"facts": {
					"runtime_class": "gvisor",
					"postgres": {
						"namespace": "database",
						"host": "shared-rw.database.svc.cluster.local",
						"port": 5432,
						"tls": true,
						"shards": bad_shards,
					}
				},
				"capacity_notes": "invalid",
			}),
			As::Session(ops),
		)
		.await
		.refused(400, "invalid_facts");
	}
}

struct ShardedShop<'a> {
	app: &'a App,
	ana: String,
	org: String,
	ops: String,
	digest: String,
	builder: Worker<'a>,
	cluster_worker: Worker<'a>,
}

impl<'a> ShardedShop<'a> {
	async fn open(app: &'a App) -> Self {
		let ana = app.sign_in("ana@example.com").await;
		let org = app.personal(As::Session(&ana)).await;
		app.project(As::Session(&ana), &org, "notes").await;
		let ops = operator(app).await;
		assert_invalid_shards_rejected(app, &ops).await;

		app.call(
			"register_cluster",
			json!({
				"name": "eu-sharded",
				"region": DEFAULT_REGION,
				"facts": {
					"runtime_class": "gvisor",
					"wakes_sleeping": true,
					"postgres": {
						"namespace": "database",
						"host": "shared-rw.database.svc.cluster.local",
						"port": 5432,
						"tls": true,
						"pooler_host": "shared-pooler-rw.database.svc.cluster.local",
						"pooler_port": 5432,
						"shards": [
							{
								"name": "shared-2",
								"host": "shared-2-rw.database.svc.cluster.local",
								"port": 5432,
								"pooler_host": "shared-2-pooler-rw.database.svc.cluster.local",
								"pooler_port": 5432,
							},
							{
								"name": "shared-3",
								"host": "shared-3-rw.database.svc.cluster.local",
								"port": 5432,
								"pooler_host": "shared-3-pooler-rw.database.svc.cluster.local",
								"pooler_port": 5432,
							}
						]
					}
				},
				"capacity_notes": "3 shared shards",
			}),
			As::Session(&ops),
		)
		.await
		.expect(200);
		let builder = pair(app, &ops, json!({ "role": "build" }), "builder-shard").await;
		let cluster_worker = pair(
			app,
			&ops,
			json!({ "role": "cluster", "cluster": "eu-sharded" }),
			"cluster-shard",
		)
		.await;
		let digest = upload(app, As::Session(&ana), &org, "notes", b"shard-v1").await;
		Self {
			app,
			ana,
			org,
			ops,
			digest,
			builder,
			cluster_worker,
		}
	}

	async fn deploy(&self, env_name: &str, image_bytes: &[u8]) -> Option<String> {
		self.app
			.call(
				"deploy",
				json!({
					"organization": self.org,
					"project": "notes",
					"environment": env_name,
					"source": { "kind": "upload", "archive": self.digest },
					"config": {
						"cloud": {
							"organization": self.org,
							"project": "notes",
						},
						"app": { "database": "postgres" },
					},
				}),
				As::Session(&self.ana),
			)
			.await
			.expect(200);

		let build_job = self.builder.take().await;
		self.builder
			.finish(&build_job, built(&build_job, image_bytes, &[]))
			.await
			.expect(200);
		let release_job = self.cluster_worker.take().await;
		let assigned = release_job["input"]["database"]["shard"]
			.as_str()
			.map(str::to_owned);
		let db_url = release_job["secrets"]["DATABASE_URL"]
			.as_str()
			.expect("leased DATABASE_URL");

		let expected_host = match &assigned {
			None => "@shared-pooler-rw.database.svc.cluster.local:5432/".to_owned(),
			Some(name) => format!("@{name}-pooler-rw.database.svc.cluster.local:5432/"),
		};

		assert!(db_url.contains(&expected_host), "{db_url}");
		self.cluster_worker
			.finish(&release_job, applied())
			.await
			.expect(200);
		assigned
	}
}

/// Multi-shard shared Postgres deterministically distributes environments,
/// keeps each environment pinned across redeploys, leases the shard's pooler
/// URL, propagates `shard` to release/backup/destroy jobs, and refuses removing
/// an in-use shard from cluster facts.
pub async fn sharded_postgres_assigns_persists_propagates_and_guards_shard_removal(app: &App) {
	let shop = ShardedShop::open(app).await;

	let mut env_names = vec!["production".to_owned()];

	for idx in 1..=10 {
		let name = format!("shard-env-{idx}");
		app.call(
			"create_environment",
			json!({
				"organization": shop.org,
				"project": "notes",
				"name": name,
				"kind": "staging",
			}),
			As::Session(&shop.ana),
		)
		.await
		.expect(200);
		env_names.push(name);
	}

	let mut sharded_env: Option<(String, String)> = None;
	let mut observed_shards = std::collections::BTreeSet::new();

	for env_name in &env_names {
		let assigned = shop.deploy(env_name, b"img").await;

		if let Some(shard_name) = &assigned
			&& sharded_env.is_none()
			&& env_name != "production"
		{
			sharded_env = Some((env_name.clone(), shard_name.clone()));
		}
		observed_shards.insert(assigned.unwrap_or_else(|| "shared".to_owned()));
	}

	let (target_env, target_shard) =
		sharded_env.expect("at least one non-production environment placed on a secondary shard");
	assert!(
		observed_shards.len() >= 2,
		"expected environments to spread across shards, got {observed_shards:?}"
	);

	// Redeploying target_env preserves the exact same shard.
	let redeployed = shop.deploy(&target_env, b"img-v2").await;
	assert_eq!(redeployed.as_deref(), Some(target_shard.as_str()));

	// Operator cannot remove an in-use shard from cluster facts.
	app.call(
		"set_cluster_facts",
		json!({
			"name": "eu-sharded",
			"facts": {
				"runtime_class": "gvisor",
				"wakes_sleeping": true,
				"postgres": {
					"namespace": "database",
					"host": "shared-rw.database.svc.cluster.local",
					"port": 5432,
					"tls": true,
					"pooler_host": "shared-pooler-rw.database.svc.cluster.local",
					"pooler_port": 5432,
					"shards": []
				}
			}
		}),
		As::Session(&shop.ops),
	)
	.await
	.refused(409, "cluster_has_databases");

	// Backup job propagates the environment's shard.
	app.call(
		"create_backup",
		json!({
			"organization": shop.org,
			"project": "notes",
			"environment": target_env,
		}),
		As::Session(&shop.ana),
	)
	.await
	.expect(200);
	let backup_job = shop.cluster_worker.take().await;
	assert_eq!(backup_job["input"]["kind"], "backup_database");
	assert_eq!(
		backup_job["input"]["shard"].as_str(),
		Some(target_shard.as_str())
	);
	shop.cluster_worker
		.finish(
			&backup_job,
			json!({
				"kind": "backup_database",
				"result": "taken",
				"location": "s3://backups/shard-test.dump",
				"bytes": 4096,
			}),
		)
		.await
		.expect(200);

	// Destroying the environment propagates `database_shard`.
	app.call(
		"delete_environment",
		json!({
			"organization": shop.org,
			"project": "notes",
			"environment": target_env,
			"confirm": target_env,
		}),
		As::Session(&shop.ana),
	)
	.await
	.expect(200);
	let destroy_job = shop.cluster_worker.take().await;
	assert_eq!(destroy_job["input"]["kind"], "destroy_environment");
	assert_eq!(
		destroy_job["input"]["database_shard"].as_str(),
		Some(target_shard.as_str())
	);
}

/// A build worker keys its caches by whose build it is. The control plane
/// names that by ID, read from the job's row when it is claimed: a build
/// queued before Ana's organisation changed its slug, and retried after,
/// is named as it was, and Bob's organisation, which takes the slug she
/// gave up, has a project `notes` named apart from hers.
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn a_build_is_named_by_ids_whatever_its_slug_becomes(app: &App) {
	use leptoskit_auth::Organization;
	use leptoskit_cloud::tables::Project;

	async fn by_slug(app: &App, slug: &str) -> Organization {
		Organization::query()
			.filter(|row| row.slug.eq(slug))
			.one(&app.system())
			.await
			.expect("an organisation")
	}

	async fn notes_of(app: &App, organization: &Organization) -> Project {
		let organization = organization.id;
		Project::query()
			.filter(|row| row.organization_id.eq(organization) & row.slug.eq("notes"))
			.one(&app.system())
			.await
			.expect("a project")
	}

	let shop = Shop::open(app).await;
	let slug = shop.org.clone();
	let ana = by_slug(app, &slug).await;
	let ana_tenant = json!({
		"organization": ana.id.uuid(),
		"project": notes_of(app, &ana).await.id.uuid(),
	});
	let digest = shop.upload(b"a build queued before a rename").await;
	shop.deploy("production", &digest, json!({}))
		.await
		.expect(200);

	// Ana's organisation takes another slug while its build is queued.
	leptoskit_auth::organization_rows(&app.system())
		.rename(ana.id, "ana-moved", &ana.name)
		.await
		.expect("a new slug");

	let first = shop.build.take().await;
	assert_eq!(first["input"]["kind"], "build_server");
	assert_eq!(first["input"]["tenant"], ana_tenant, "{first}");
	assert_eq!(first["input"]["deployment"]["organization"], slug.as_str());

	// Retried after the rename, it is named the same.
	shop.lapse_leases().await;
	shop.sweep().await;
	let second = shop.build.take().await;
	assert_eq!(second["attempt"], 2);
	assert_eq!(second["input"]["tenant"], ana_tenant);
	shop.build
		.finish(&second, built(&second, b"img", &[]))
		.await
		.expect(200);

	// Bob's organisation takes the slug Ana's gave up, with a project of
	// the same name. Its build names the same slugs, and other IDs.
	let bob = app.sign_in("bob@example.com").await;
	let bob_slug = app.personal(As::Session(&bob)).await;
	let taker = by_slug(app, &bob_slug).await;
	leptoskit_auth::organization_rows(&app.system())
		.rename(taker.id, &slug, &taker.name)
		.await
		.expect("the freed slug");
	app.project(As::Session(&bob), &slug, "notes").await;
	let digest = upload(app, As::Session(&bob), &slug, "notes", b"bob's build").await;
	app.call(
		"deploy",
		json!({
			"organization": slug,
			"project": "notes",
			"environment": "production",
			"source": { "kind": "upload", "archive": digest },
			"config": { "app": {} },
			"host": "bob-laptop",
		}),
		As::Session(&bob),
	)
	.await
	.expect(200);
	let theirs = shop.build.take().await;

	assert_eq!(theirs["input"]["deployment"]["organization"], slug.as_str());
	assert_eq!(
		theirs["input"]["tenant"],
		json!({
			"organization": taker.id.uuid(),
			"project": notes_of(app, &taker).await.id.uuid(),
		})
	);
	assert_ne!(theirs["input"]["tenant"], ana_tenant);
}

/// A slug stays while one of the organisation's deployments is in flight,
/// and its name doesn't. Once the slug moves, its environments keep the
/// hostnames they were placed at, and an organisation that takes the old
/// slug is placed at the fallback for the label it spells.
pub async fn a_rename_waits_for_deployments_and_keeps_hostnames(app: &App) {
	let shop = Shop::open(app).await;
	let old = shop.org.clone();
	let first = shop.ship("production", b"v1", &[]).await;
	let hostname = shop.sheet("production", first).await["hostname"]
		.as_str()
		.expect("a hostname")
		.to_owned();
	let rename = |args: Value| app.call("rename_organization", args, shop.as_ana());

	let digest = shop.upload(b"v2").await;
	let second = shop
		.deploy("production", &digest, json!({ "database": "sqlite" }))
		.await;
	let second = second.expect(200).json()["number"]
		.as_u64()
		.expect("a number");
	rename(json!({ "organization": old, "slug": "ana-lima" }))
		.await
		.refused(409, "deployment_in_flight");
	rename(json!({ "organization": old, "name": "Ana Lima" }))
		.await
		.expect(200);

	let build = shop.build.take().await;
	shop.build
		.finish(&build, built(&build, b"v2", &[]))
		.await
		.expect(200);
	rename(json!({ "organization": old, "slug": "ana-lima" }))
		.await
		.refused(409, "deployment_in_flight");
	let release = shop.cluster.take().await;
	shop.cluster.finish(&release, applied()).await.expect(200);
	rename(json!({ "organization": old, "slug": "ana-lima" }))
		.await
		.expect(200);

	let sheet = |organization: &str, number: u64| {
		app.call(
			"deployment",
			json!({
				"organization": organization,
				"project": "notes",
				"environment": "production",
				"number": number,
			}),
			shop.as_ana(),
		)
	};
	let moved = sheet("ana-lima", second).await;
	assert_eq!(
		moved.expect(200).json()["hostname"],
		hostname.as_str(),
		"the environment kept its hostname"
	);
	sheet(&old, second).await.expect(404);

	// Carl takes the slug Ana's organisation gave up, with a project of the
	// same name: the label they spell is Ana's still, so Carl's is the
	// fallback.
	let carl = app.sign_in("carl@example.com").await;
	app.call(
		"create_organization",
		json!({ "slug": old, "name": "Carl's" }),
		As::Session(&carl),
	)
	.await
	.expect(200);
	app.project(As::Session(&carl), &old, "notes").await;
	let digest = upload(app, As::Session(&carl), &old, "notes", b"carl's").await;
	let theirs = app
		.call(
			"deploy",
			json!({
				"organization": old,
				"project": "notes",
				"environment": "production",
				"source": { "kind": "upload", "archive": digest },
				"config": { "app": { "database": "sqlite" } },
				"host": "carl-laptop",
			}),
			As::Session(&carl),
		)
		.await;
	let number = theirs.expect(200).json()["number"]
		.as_u64()
		.expect("a number");
	let theirs = app
		.call(
			"deployment",
			json!({
				"organization": old,
				"project": "notes",
				"environment": "production",
				"number": number,
			}),
			As::Session(&carl),
		)
		.await;
	let theirs = theirs.expect(200).json()["hostname"]
		.as_str()
		.expect("a hostname")
		.to_owned();

	assert_ne!(theirs, hostname);
	let label = theirs
		.strip_suffix(&format!(".{APPS_DOMAIN}"))
		.expect("under the apps domain");
	let suffix = label
		.strip_prefix(&format!("notes-{old}-"))
		.expect("the fallback for the label it spells");
	assert_eq!(suffix.len(), 12, "{theirs}");
}

/// A sharded notifications hub's one code pairs one worker per shard: every
/// shard pairs itself exactly once, the code is spent when they all have,
/// and only a notifications code pairs more than one worker.
pub async fn a_notifications_code_pairs_one_worker_per_shard(app: &App) {
	let shop = Shop::open(app).await;
	let issued = app
		.call(
			"issue_pairing",
			json!({ "role": "notifications", "cluster": "eu-one", "uses": 4 }),
			shop.as_ops(),
		)
		.await;
	let code = issued.expect(200).json()["code"]
		.as_str()
		.expect("a code")
		.to_owned();

	let mut keys = Vec::new();

	for shard in 0..4 {
		let paired = app
			.call(
				"pair",
				json!({ "code": code, "name": format!("hub-shard-{shard}") }),
				As::Nobody,
			)
			.await;
		let paired = paired.expect(200).json();
		assert_eq!(paired["worker"]["role"], "notifications");
		keys.push(paired["key"].as_str().expect("a key").to_owned());
	}

	// Every shard got its own key.
	assert!(keys.windows(2).all(|pair| pair[0] != pair[1]));

	// Four shards, four pairings: the fifth is refused.
	app.call(
		"pair",
		json!({ "code": code, "name": "hub-shard-4" }),
		As::Nobody,
	)
	.await
	.refused(404, "pairing_invalid");

	// Only a notifications code pairs more than one worker, and only up to
	// the most shards a cluster runs.
	app.call(
		"issue_pairing",
		json!({ "role": "build", "uses": 4 }),
		shop.as_ops(),
	)
	.await
	.refused(400, "invalid_pairing");
	app.call(
		"issue_pairing",
		json!({ "role": "notifications", "cluster": "eu-one", "uses": 65 }),
		shop.as_ops(),
	)
	.await
	.refused(400, "invalid_pairing");

	// The code is never kept anywhere.
	assert_eq!(app.find_in_every_table(&code).await, Vec::<String>::new());
}
