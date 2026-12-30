//! The worker against a real control plane on a real port: it pairs,
//! claims a deployment's build, fetches and unpacks the source, runs a
//! build command, sends the log, and reports the outcome. The control
//! plane and the people in it come from `leptoskit_cloud`'s own tests.

#![cfg(unix)]
#![allow(
	clippy::cognitive_complexity,
	clippy::too_many_lines,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]

#[path = "../../leptoskit_cloud/tests/support/mod.rs"]
mod support;

use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;
use std::time::Instant;

use leptoskit_cloud::archive;
use leptoskit_cloud::workers::BuildOutcome;
use leptoskit_cloud::workers::JobKind;
use leptoskit_cloud::workers::JobOutcome;
use leptoskit_cloud_worker::CommandBuilder;
use leptoskit_cloud_worker::Control;
use leptoskit_cloud_worker::Ended;
use leptoskit_cloud_worker::Identity;
use leptoskit_cloud_worker::Key;
use leptoskit_cloud_worker::Marker;
use leptoskit_cloud_worker::RunError;
use leptoskit_cloud_worker::Saved;
use leptoskit_cloud_worker::Settings;
use leptoskit_cloud_worker::State;
use leptoskit_cloud_worker::StateError;
use leptoskit_cloud_worker::Step;
use leptoskit_cloud_worker::Worker;
use serde_json::json;
use support::App;
use support::As;
use support::shipping;
use support::shipping::Shop;

/// A build command that succeeds: it shows it has the source, and answers
/// with an image in the repository it was told to push to.
const BUILDS: &str = r#"
echo "Compiling $(cat name.txt)"
repository=$(sed -n 's/.*"image_repository": "\(.*\)",*/\1/p' "$LEPTOSKIT_BUILD_INPUT")
cat > "$LEPTOSKIT_BUILD_OUTPUT" <<JSON
{
	"result": "succeeded",
	"image": {
		"repository": "$repository",
		"digest": "sha256:1111111111111111111111111111111111111111111111111111111111111111"
	},
	"processes": [{
		"name": "app",
		"command": ["/app/server"],
		"port": 8080,
		"ready_path": "/readyz",
		"live_path": "/healthz"
	}],
	"migrations": [],
	"steps": [{ "name": "cargo build", "millis": 1200 }]
}
JSON
"#;

/// A project's source, packed as the CLI packs one.
fn source(name: &str) -> archive::Packed {
	let directory = tempfile::tempdir().expect("a directory");
	std::fs::write(directory.path().join("name.txt"), name).expect("a file");
	std::fs::create_dir(directory.path().join("src")).expect("a directory");
	std::fs::write(directory.path().join("src/main.rs"), "fn main() {}\n").expect("a file");
	archive::pack(
		directory.path(),
		&archive::PackOptions {
			use_git: false,
			..archive::PackOptions::default()
		},
	)
	.expect("packs")
}

/// A real worker's directories: its state and where it builds.
struct Bench {
	directory: tempfile::TempDir,
	identity: Identity,
}

impl Bench {
	/// Pairs a build worker called `name` with `app`, as an operator's
	/// code allows, and keeps its key in a fresh state directory.
	async fn pair(app: &App, ops: &str, name: &str) -> Self {
		let issued = app
			.call(
				"issue_pairing",
				json!({ "role": "build" }),
				As::Session(ops),
			)
			.await
			.expect(200)
			.json();
		let control = Control::new(&app.origin, "/rpc", None).expect("a client");
		let paired = control
			.pair(
				issued["code"].as_str().expect("a code"),
				name,
				vec!["linux".to_owned(), "x86_64".to_owned()],
			)
			.await
			.expect("pairs");
		let directory = tempfile::tempdir().expect("a directory");
		let identity = Identity {
			origin: app.origin.clone(),
			rpc: "/rpc".to_owned(),
			key: paired.key.clone(),
			worker: paired.worker.id,
			name: paired.worker.name.clone(),
			role: paired.worker.role,
			capabilities: Vec::new(),
		};
		let bench = Self {
			directory,
			identity,
		};
		bench.state().pair(&bench.identity).expect("keeps its key");
		bench
	}

	fn state_directory(&self) -> PathBuf {
		self.directory.path().join("state")
	}

	fn workspace(&self) -> PathBuf {
		self.directory.path().join("workspace")
	}

	/// Opens the state again after the last one was dropped. Its lock can
	/// outlive it for a moment: a program that another test starts holds a copy
	/// of every open file until it runs.
	fn state(&self) -> State {
		let directory = self.state_directory();
		let end = Instant::now() + Duration::from_secs(10);
		loop {
			match State::open(&directory) {
				Err(StateError::Locked(_)) if Instant::now() < end => {
					std::thread::sleep(Duration::from_millis(10));
				}
				opened => return opened.expect("the state opens"),
			}
		}
	}

	fn control(&self) -> Control {
		Control::new(
			&self.identity.origin,
			&self.identity.rpc,
			Some(Key::new(self.identity.key.clone())),
		)
		.expect("a client")
	}

	/// The worker, building with the shell script `script`, asking once
	/// without waiting and renewing its lease five times a second.
	fn worker(&self, script: &str) -> Worker<CommandBuilder> {
		let builder = CommandBuilder::new("/bin/sh", vec!["-c".to_owned(), script.to_owned()]);
		let mut settings = Settings::new(self.workspace());
		settings.wait_seconds = 0;
		settings.renew_every = Some(Duration::from_millis(200));
		Worker::new(self.control(), self.state(), builder, settings).expect("a worker")
	}

	/// What is left where builds are made.
	fn left_in_workspace(&self) -> Vec<String> {
		entries(&self.workspace())
	}

	/// What the state directory holds beside the key and the lock.
	fn job_files(&self) -> Vec<String> {
		entries(&self.state_directory())
			.into_iter()
			.filter(|name| name != "worker.json" && name != "lock")
			.collect()
	}
}

fn entries(directory: &Path) -> Vec<String> {
	let Ok(entries) = std::fs::read_dir(directory) else {
		return Vec::new();
	};
	let mut names: Vec<String> = entries
		.map(|entry| {
			entry
				.expect("an entry")
				.file_name()
				.to_string_lossy()
				.into_owned()
		})
		.collect();
	names.sort();
	names
}

/// Deploys `packed` to production as Ana, and returns the deployment's
/// number.
async fn deploy(shop: &Shop<'_>, packed: &archive::Packed) -> u64 {
	let digest = shop.upload(&packed.bytes).await;
	assert_eq!(digest, packed.digest.as_str());
	shop.deploy("production", &digest, json!({}))
		.await
		.expect(200)
		.json()["number"]
		.as_u64()
		.expect("a number")
}

/// The build log of deployment `number`, as its lines' text.
async fn log_of(shop: &Shop<'_>, number: u64) -> Vec<String> {
	let logs = shop.on("build_logs", "production", number).await;
	logs.expect(200).json()["lines"]
		.as_array()
		.expect("lines")
		.iter()
		.map(|line| line["text"].as_str().expect("text").to_owned())
		.collect()
}

fn reported(step: &Step) -> &BuildOutcome {
	match step {
		Step::Ran {
			ended: Ended::Reported(JobOutcome::BuildServer(outcome)),
			..
		} => outcome,
		other => panic!("expected a reported build, got {other:?}"),
	}
}

/// A deployment's build is claimed, built from the source that was
/// uploaded, logged and reported; the deployment moves on to its release,
/// and nothing of the build is left on the worker.
#[tokio::test(flavor = "multi_thread")]
async fn a_worker_builds_what_was_deployed() {
	let app = support::app().await;
	let shop = Shop::open(&app).await;
	let bench = Bench::pair(&app, &shop.ops, "builder-real").await;
	let worker = bench.worker(BUILDS);

	// With nothing deployed there is nothing to do.
	assert_eq!(worker.step().await.expect("a step"), Step::Idle);

	let number = deploy(&shop, &source("notes v0.1.0")).await;
	let step = worker.step().await.expect("a step");
	let BuildOutcome::Succeeded(output) = reported(&step) else {
		panic!("{step:?}");
	};
	assert_eq!(output.processes[0].name, "app");
	assert!(
		output.image.repository.starts_with(support::REGISTRY),
		"{}",
		output.image.repository
	);

	// The control plane has the build: the release waits for the cluster.
	assert_eq!(
		shop.state("production", number).await,
		json!({ "state": "rolling_out" })
	);
	let log = log_of(&shop, number).await;
	assert_eq!(
		log,
		[
			"worker: fetching the source",
			"worker: unpacked 2 files, 25 bytes",
			"Compiling notes v0.1.0",
		]
	);
	let release = shop.cluster.take().await;
	shop.cluster
		.finish(&release, shipping::applied())
		.await
		.expect(200);
	assert_eq!(
		shop.state("production", number).await,
		json!({ "state": "live" })
	);

	// The source is gone, and so is every note of the job.
	assert_eq!(bench.left_in_workspace(), Vec::<String>::new());
	assert_eq!(bench.job_files(), Vec::<String>::new());
	assert_eq!(worker.step().await.expect("a step"), Step::Idle);
}

/// A build command that leaves the image its source holds, as an image
/// builder writes one, where it was told to.
const BUILDS_AN_IMAGE: &str = r#"
layout=$(sed -n 's/.*"image_layout": "\(.*\)",*/\1/p' "$LEPTOSKIT_BUILD_INPUT")
repository=$(sed -n 's/.*"image_repository": "\(.*\)",*/\1/p' "$LEPTOSKIT_BUILD_INPUT")
cp -R image "$layout"
test ! -f link || ln -sf /etc/hostname "$layout/blobs/sha256/$(cat link)"
cat > "$LEPTOSKIT_BUILD_OUTPUT" <<JSON
{
	"result": "succeeded",
	"image": { "repository": "$repository", "digest": "$(cat digest)" },
	"processes": [{
		"name": "app",
		"command": ["/app/server"],
		"port": 8080,
		"ready_path": "/readyz",
		"live_path": "/healthz"
	}],
	"migrations": []
}
JSON
"#;

/// A source holding the OCI layout of an image whose layer is `layer`,
/// after `spoil` had its way with the directory. Returns the image's digest
/// too.
fn image_source(layer: &[u8], spoil: impl FnOnce(&Path)) -> (archive::Packed, String) {
	let directory = tempfile::tempdir().expect("a directory");
	let blobs = directory.path().join("image/blobs/sha256");
	std::fs::create_dir_all(&blobs).expect("a directory");
	let keep = |bytes: &[u8]| {
		let digest = shipping::digest_of(bytes);
		let name = digest.strip_prefix("sha256:").expect("a digest");
		std::fs::write(blobs.join(name), bytes).expect("a file");
		json!({ "digest": digest, "size": bytes.len() })
	};
	let manifest = json!({
		"schemaVersion": 2,
		"mediaType": "application/vnd.oci.image.manifest.v1+json",
		"config": keep(b"{}"),
		"layers": [keep(b"the base"), keep(layer), keep(b"the base")],
	});
	let digest = keep(manifest.to_string().as_bytes())["digest"]
		.as_str()
		.expect("a digest")
		.to_owned();
	std::fs::write(directory.path().join("digest"), &digest).expect("a file");
	spoil(directory.path());
	let packed = archive::pack(
		directory.path(),
		&archive::PackOptions {
			use_git: false,
			..archive::PackOptions::default()
		},
	)
	.expect("packs");
	(packed, digest)
}

/// Where a cloud that stores images itself runs, on a database of its own.
async fn app_that_stores_images() -> App {
	support::app_with(
		leptoskit_db::testing::sqlite_migrated(leptoskit_cloud::MIGRATIONS).await,
		support::images::stored_here,
	)
	.await
}

/// The worker hands over what the build command left, only the layers the
/// project doesn't have, and the release names the image and how to pull
/// it.
#[tokio::test(flavor = "multi_thread")]
async fn a_built_image_is_handed_to_the_cloud() {
	let app = app_that_stores_images().await;
	let shop = Shop::open(&app).await;
	let bench = Bench::pair(&app, &shop.ops, "builder-real").await;
	let worker = bench.worker(BUILDS_AN_IMAGE);

	for (layer, handed_over) in [
		(
			b"layer 1",
			"worker: storing the image: 3 of its 3 layers are new, 0.0 MiB",
		),
		(
			b"layer 2",
			"worker: storing the image: 1 of its 3 layers are new, 0.0 MiB",
		),
	] {
		let (source, image) = image_source(layer, |_| {});
		let number = deploy(&shop, &source).await;
		let step = worker.step().await.expect("a step");
		let BuildOutcome::Succeeded(output) = reported(&step) else {
			panic!("{step:?}");
		};
		assert_eq!(output.image.digest.as_str(), image);
		assert_eq!(output.steps.last().expect("a step").name, "store the image");
		assert_eq!(
			log_of(&shop, number).await[2..],
			[
				handed_over.to_owned(),
				format!("worker: stored the image {image}"),
			]
		);

		let release = shop.cluster.take().await;
		assert_eq!(
			release["input"]["spec"]["processes"][0]["image"]["digest"],
			image
		);
		assert_eq!(
			release["image_pull"]["registry"],
			app.origin.strip_prefix("http://").expect("http")
		);
		shop.cluster
			.finish(&release, shipping::applied())
			.await
			.expect(200);
		assert_eq!(
			shop.state("production", number).await,
			json!({ "state": "live" })
		);
		assert_eq!(bench.left_in_workspace(), Vec::<String>::new());
	}
}

/// What is done to a source's image before it is packed.
type Spoil = Box<dyn FnOnce(&Path)>;

/// What a build command left that isn't the image it named fails the build,
/// and a link in it is never followed out of the build's directory.
#[tokio::test(flavor = "multi_thread")]
async fn an_image_that_isnt_what_it_says_fails_the_build() {
	let app = app_that_stores_images().await;
	let shop = Shop::open(&app).await;
	let bench = Bench::pair(&app, &shop.ops, "builder-real").await;
	let worker = bench.worker(BUILDS_AN_IMAGE);
	let layer = shipping::digest_of(b"layer 1");
	let layer_file = layer.strip_prefix("sha256:").expect("a digest").to_owned();
	let in_image = |name: &str| format!("image/blobs/sha256/{name}");
	let at = in_image(&layer_file);
	let missing = in_image(&"1".repeat(64));

	let not_left = format!("the build command didn't leave the layer {layer} in its image");
	let cases: [(Spoil, String); 5] = [
		(
			Box::new(|source| {
				std::fs::write(source.join("digest"), format!("sha256:{}", "1".repeat(64)))
					.expect("a file");
			}),
			format!(
				"the build command didn't leave its image where it was told to: the layout has no \
				 manifest sha256:{}",
				"1".repeat(64)
			),
		),
		(
			Box::new(move |source| {
				std::fs::write(source.join("digest"), format!("sha256:{}", "1".repeat(64)))
					.expect("a file");
				std::fs::write(source.join(missing), "{}").expect("a file");
			}),
			"the build command didn't leave its image where it was told to: its manifest isn't \
			 what its digest says"
				.to_owned(),
		),
		(
			Box::new({
				let at = at.clone();
				move |source| std::fs::remove_file(source.join(at)).expect("removes")
			}),
			not_left.clone(),
		),
		(
			Box::new(move |source| {
				std::fs::write(source.join(at), "longer than it").expect("a file");
			}),
			format!("the layer {layer} has 14 bytes, and the image says 7"),
		),
		(
			Box::new(move |source| {
				std::fs::write(source.join("link"), layer_file).expect("a file");
			}),
			not_left,
		),
	];

	for (spoil, reason) in cases {
		let (source, _) = image_source(b"layer 1", spoil);
		let number = deploy(&shop, &source).await;
		let step = worker.step().await.expect("a step");
		let BuildOutcome::Failed { reason: said, .. } = reported(&step) else {
			panic!("{step:?}");
		};
		assert_eq!(*said, reason);
		assert!(
			log_of(&shop, number)
				.await
				.contains(&format!("worker: {reason}"))
		);
		assert_eq!(
			shop.state("production", number).await,
			json!({ "state": "failed", "stage": "building", "blocker": "build_failed" })
		);
	}
}

/// A build that fails says why, and the deployment fails with its reason.
#[tokio::test(flavor = "multi_thread")]
async fn a_build_that_fails_fails_the_deployment() {
	let app = support::app().await;
	let shop = Shop::open(&app).await;
	let bench = Bench::pair(&app, &shop.ops, "builder-real").await;
	let worker = bench.worker(
		r#"echo "error: expected ;" >&2
printf '%s' '{"result":"failed","reason":"src/main.rs:1: expected `;`"}' > "$LEPTOSKIT_BUILD_OUTPUT"
exit 101"#,
	);
	let number = deploy(&shop, &source("notes v0.1.0")).await;
	let step = worker.step().await.expect("a step");
	assert_eq!(
		reported(&step),
		&BuildOutcome::Failed {
			reason: "src/main.rs:1: expected `;`".to_owned(),
			steps: Vec::new(),
		}
	);
	assert_eq!(
		shop.state("production", number).await,
		json!({ "state": "failed", "stage": "building", "blocker": "build_failed" })
	);

	assert!(
		log_of(&shop, number)
			.await
			.contains(&"error: expected ;".to_owned())
	);
	assert_eq!(bench.left_in_workspace(), Vec::<String>::new());
	assert_eq!(bench.job_files(), Vec::<String>::new());
}

/// Cancelling a deployment reaches its build at the next renewal: the
/// build command is stopped, and the worker says it stopped.
#[tokio::test(flavor = "multi_thread")]
async fn cancelling_a_deployment_stops_its_build() {
	let app = support::app().await;
	let shop = Shop::open(&app).await;
	let bench = Bench::pair(&app, &shop.ops, "builder-real").await;
	let worker = bench.worker("echo started; sleep 300");
	let number = deploy(&shop, &source("notes v0.1.0")).await;
	let cancel = async {
		// Once the build has said it started, it is running.
		for _ in 0..200 {
			if log_of(&shop, number).await.contains(&"started".to_owned()) {
				break;
			}

			tokio::time::sleep(Duration::from_millis(50)).await;
		}

		shop.on("cancel_deployment", "production", number)
			.await
			.expect(200);
	};
	let started = Instant::now();
	let (step, ()) = tokio::join!(worker.step(), cancel);
	assert_eq!(reported(&step.expect("a step")), &BuildOutcome::Stopped);
	assert!(started.elapsed() < Duration::from_secs(60));
	assert_eq!(
		shop.state("production", number).await,
		json!({ "state": "cancelled" })
	);
	assert_eq!(bench.left_in_workspace(), Vec::<String>::new());
	assert_eq!(bench.job_files(), Vec::<String>::new());
}

/// A project whose unpack is still going when a stop lands: 15,000
/// modules, each in its own nested directory, under the 20,000 entries an
/// archive may hold.
fn big_source() -> archive::Packed {
	let directory = tempfile::tempdir().expect("a directory");

	for module in 0..15_000 {
		let module = directory
			.path()
			.join(format!("src/modules/{module}/nested/deeper"));
		std::fs::create_dir_all(&module).expect("a directory");
		std::fs::write(module.join("module.rs"), "pub fn main() {}\n").expect("a file");
	}

	archive::pack(
		directory.path(),
		&archive::PackOptions {
			use_git: false,
			..archive::PackOptions::default()
		},
	)
	.expect("packs")
}

/// A stop that lands while the source is still unpacking reaches the build
/// at the next renewal, and the fetch waits for the unpack it started: the
/// build command never runs, the cancelled build's directory goes, and
/// nothing writes it back.
#[tokio::test(flavor = "multi_thread")]
async fn cancelling_while_the_source_unpacks_leaves_nothing_behind() {
	let app = support::app().await;
	let shop = Shop::open(&app).await;
	let bench = Bench::pair(&app, &shop.ops, "builder-real").await;
	let worker = bench.worker(BUILDS);
	let number = deploy(&shop, &big_source()).await;

	// The deployment is cancelled the moment the unpack is under way:
	// entries of the source are on disk, and not all of them yet.
	let cancel = async {
		for _ in 0..2_000 {
			if let Some(build) = entries(&bench.workspace())
				.into_iter()
				.find(|name| name.starts_with("build-"))
			{
				let modules = bench
					.workspace()
					.join(&build)
					.join("source")
					.join("src")
					.join("modules");
				let unpacked = entries(&modules).len();

				if unpacked > 0 && unpacked < 15_000 {
					break;
				}
			}

			tokio::time::sleep(Duration::from_millis(10)).await;
		}

		shop.on("cancel_deployment", "production", number)
			.await
			.expect(200);
	};
	let (step, ()) = tokio::join!(worker.step(), cancel);
	assert_eq!(reported(&step.expect("a step")), &BuildOutcome::Stopped);

	// The stop reached the unpack: the build command never ran.
	let log = log_of(&shop, number).await;
	assert!(
		!log.iter().any(|line| line.contains("Compiling")),
		"{log:?}"
	);
	assert_eq!(
		shop.state("production", number).await,
		json!({ "state": "cancelled" })
	);

	// Nothing of the build is left, and nothing has written it back.
	assert_eq!(bench.left_in_workspace(), Vec::<String>::new());
	assert_eq!(bench.job_files(), Vec::<String>::new());
	assert_eq!(worker.step().await.expect("a step"), Step::Idle);
	assert_eq!(bench.left_in_workspace(), Vec::<String>::new());
}

/// The successful outcome of the build `assignment`, as a worker saves it.
fn built(assignment: &leptoskit_cloud::workers::Assignment) -> JobOutcome {
	let assignment = serde_json::to_value(assignment).expect("an assignment");
	serde_json::from_value(shipping::built(&assignment, b"image", &[])).expect("an outcome")
}

/// A worker that died after saving an outcome sends it when it returns;
/// one that died mid-build drops its marker, waits out the lease, and is
/// given the build again.
#[tokio::test(flavor = "multi_thread")]
async fn a_worker_that_died_picks_up_where_it_can() {
	let app = support::app().await;
	let shop = Shop::open(&app).await;
	let bench = Bench::pair(&app, &shop.ops, "builder-real").await;
	let first = deploy(&shop, &source("notes v0.1.0")).await;

	// It claimed the build, built it, wrote the outcome down, and died
	// before the control plane heard.
	let assignment = bench
		.control()
		.claim(0)
		.await
		.expect("claims")
		.expect("a job");
	{
		let state = bench.state();
		state
			.start_job(&Marker {
				job: assignment.job,
				attempt: assignment.attempt,
				kind: JobKind::BuildServer,
			})
			.expect("marks");
		state
			.save_job(&Saved {
				job: assignment.job,
				attempt: assignment.attempt,
				outcome: built(&assignment),
			})
			.expect("saves");
	}
	assert_eq!(
		shop.state("production", first).await,
		json!({ "state": "building" })
	);
	let worker = bench.worker(BUILDS);
	// Back again, it reports what it saved before asking for anything.
	assert_eq!(worker.step().await.expect("a step"), Step::Idle);

	assert_eq!(
		shop.state("production", first).await,
		json!({ "state": "rolling_out" })
	);
	assert_eq!(bench.job_files(), Vec::<String>::new());
	drop(worker);
	let release = shop.cluster.take().await;
	shop.cluster
		.finish(&release, shipping::applied())
		.await
		.expect(200);

	// The next build it claimed and died in the middle of.
	let second = deploy(&shop, &source("notes v0.2.0")).await;
	let assignment = bench
		.control()
		.claim(0)
		.await
		.expect("claims")
		.expect("a job");
	assert_eq!(assignment.attempt, 1);
	bench
		.state()
		.start_job(&Marker {
			job: assignment.job,
			attempt: assignment.attempt,
			kind: JobKind::BuildServer,
		})
		.expect("marks");
	let worker = bench.worker(BUILDS);
	// The marker is dropped, and the control plane still counts the build
	// as this worker's until the lease runs out.
	assert_eq!(worker.step().await.expect("a step"), Step::Held);
	assert_eq!(bench.job_files(), Vec::<String>::new());
	shop.lapse_leases().await;

	shop.sweep().await;
	let step = worker.step().await.expect("a step");
	assert!(
		matches!(reported(&step), BuildOutcome::Succeeded(_)),
		"{step:?}"
	);
	assert_eq!(
		shop.state("production", second).await,
		json!({ "state": "rolling_out" })
	);
	assert!(
		log_of(&shop, second)
			.await
			.contains(&"Compiling notes v0.2.0".to_owned())
	);
}

/// A job that isn't a build, started and never reported, is never run
/// again: the worker refuses to go on until it is forgotten.
#[tokio::test(flavor = "multi_thread")]
async fn a_started_job_of_unknown_effect_stops_the_worker() {
	let app = support::app().await;
	let shop = Shop::open(&app).await;
	let bench = Bench::pair(&app, &shop.ops, "builder-real").await;
	let job = uuid::Uuid::from_u128(9);
	bench
		.state()
		.start_job(&Marker {
			job,
			attempt: 1,
			kind: JobKind::Release,
		})
		.expect("marks");
	let worker = bench.worker(BUILDS);
	let refused = worker.step().await.expect_err("refuses");
	assert!(
		matches!(refused, RunError::Unreconciled { job: found, kind: JobKind::Release } if found == job),
		"{refused}"
	);

	assert_eq!(bench.job_files(), ["jobs"]);
}

/// A revoked worker is told so, and stops.
#[tokio::test(flavor = "multi_thread")]
async fn a_revoked_worker_stops() {
	let app = support::app().await;
	let shop = Shop::open(&app).await;
	let bench = Bench::pair(&app, &shop.ops, "builder-real").await;
	let worker = bench.worker(BUILDS);
	assert_eq!(worker.step().await.expect("a step"), Step::Idle);
	app.call(
		"revoke_worker",
		json!({ "worker": bench.identity.worker }),
		shop.as_ops(),
	)
	.await
	.expect(200);
	let (_never, shutdown) = tokio::sync::watch::channel(false);
	let stopped = tokio::time::timeout(Duration::from_secs(30), worker.run(shutdown))
		.await
		.expect("the loop ends");

	assert!(matches!(stopped, Err(RunError::Revoked)), "{stopped:?}");
}

/// The loop stops when it is asked to, and the key it kept never reaches
/// the database as text or the worker's own printed forms.
#[tokio::test(flavor = "multi_thread")]
async fn the_loop_stops_when_asked_and_the_key_stays_put() {
	let app = support::app().await;
	let shop = Shop::open(&app).await;
	let bench = Bench::pair(&app, &shop.ops, "builder-real").await;
	let worker = bench.worker(BUILDS);
	let number = deploy(&shop, &source("notes v0.1.0")).await;
	let (halt, shutdown) = tokio::sync::watch::channel(false);
	let asked = async {
		for _ in 0..400 {
			if shop.state("production", number).await == json!({ "state": "rolling_out" }) {
				break;
			}

			tokio::time::sleep(Duration::from_millis(50)).await;
		}

		halt.send(true).expect("the loop listens");
	};
	let (ran, ()) = tokio::join!(
		tokio::time::timeout(Duration::from_secs(60), worker.run(shutdown)),
		asked
	);
	ran.expect("the loop ends").expect("without an error");
	assert_eq!(
		shop.state("production", number).await,
		json!({ "state": "rolling_out" })
	);

	let secret = bench
		.identity
		.key
		.rsplit('_')
		.next()
		.expect("a secret")
		.to_owned();
	assert_eq!(app.find_in_every_table(&secret).await, Vec::<String>::new());
	assert!(!format!("{:?}", bench.identity).contains(&secret));
	assert!(!format!("{worker:?}").contains(&secret));
}

/// A cluster worker with `concurrency > 1` runs releases for distinct
/// environments genuinely in parallel (proven with a synchronization barrier),
/// leaves no per-job marker files behind, and reports all environments in one
/// `report_status_batch` call while untracking unknown ones.
#[tokio::test(flavor = "multi_thread")]
async fn concurrent_cluster_worker_runs_releases_in_parallel_and_batches_status() {
	use std::sync::Arc;
	use std::sync::atomic::AtomicUsize;
	use std::sync::atomic::Ordering;

	use leptoskit_cloud_runtime::Applied;
	use leptoskit_cloud_runtime::EnvironmentRef;
	use leptoskit_cloud_runtime::LogLine;
	use leptoskit_cloud_runtime::LogQuery;
	use leptoskit_cloud_runtime::NamedRef;
	use leptoskit_cloud_runtime::Observed;
	use leptoskit_cloud_runtime::ObservedProcess;
	use leptoskit_cloud_runtime::ProcessState;
	use leptoskit_cloud_runtime::ReleaseSpec;
	use leptoskit_cloud_runtime::Runtime;
	use leptoskit_cloud_runtime::RuntimeError;
	use leptoskit_cloud_runtime::RuntimeFuture;
	use leptoskit_cloud_runtime::SecretValues;
	use leptoskit_cloud_worker::cluster::ClusterRole;
	use leptoskit_cloud_worker::cluster::Pending;
	use leptoskit_cloud_worker::cluster::Place;

	struct ParallelRuntime {
		barrier: Arc<tokio::sync::Barrier>,
		active: Arc<AtomicUsize>,
		peak: Arc<AtomicUsize>,
	}

	impl Runtime for ParallelRuntime {
		fn apply(&self, spec: &ReleaseSpec) -> RuntimeFuture<'_, Result<Applied, RuntimeError>> {
			let environment = spec.environment.clone();
			let deployment = spec.deployment;
			let processes = spec
				.processes
				.iter()
				.map(|process| process.name.clone())
				.collect();
			Box::pin(async move {
				let now = self.active.fetch_add(1, Ordering::SeqCst) + 1;
				self.peak.fetch_max(now, Ordering::SeqCst);
				// Every release waits until all 3 environments are executing
				// concurrently — a sequential worker would deadlock and time
				// out!
				self.barrier.wait().await;
				self.active.fetch_sub(1, Ordering::SeqCst);
				Ok(Applied {
					environment,
					deployment,
					processes,
					kept: Vec::new(),
				})
			})
		}

		fn destroy(
			&self,
			_environment: &EnvironmentRef,
		) -> RuntimeFuture<'_, Result<(), RuntimeError>> {
			Box::pin(async { Ok(()) })
		}

		fn suspend(
			&self,
			_environment: &EnvironmentRef,
			_hibernate: bool,
		) -> RuntimeFuture<'_, Result<(), RuntimeError>> {
			Box::pin(async { Ok(()) })
		}

		fn status(
			&self,
			environment: &EnvironmentRef,
		) -> RuntimeFuture<'_, Result<Observed, RuntimeError>> {
			let env = environment.clone();
			Box::pin(async move {
				Ok(Observed {
					environment: env,
					processes: vec![ObservedProcess {
						name: "app".to_owned(),
						ready_replicas: 1,
						desired_replicas: 1,
						image: "registry.example.test/app@sha256:aa".to_owned(),
						state: ProcessState::Ready,
						observed_restarts: 0,
						last_oom_kill: None,
					}],
					database_bytes: None,
					egress_bytes: None,
				})
			})
		}

		fn logs(
			&self,
			_environment: &EnvironmentRef,
			_query: &LogQuery,
		) -> RuntimeFuture<'_, Result<Vec<LogLine>, RuntimeError>> {
			Box::pin(async { Ok(Vec::new()) })
		}
	}

	struct ParallelPlace {
		barrier: Arc<tokio::sync::Barrier>,
		active: Arc<AtomicUsize>,
		peak: Arc<AtomicUsize>,
	}

	impl Place for ParallelPlace {
		fn runtime(
			&self,
			_secrets: SecretValues,
		) -> Pending<'_, Result<Box<dyn Runtime>, RuntimeError>> {
			let barrier = Arc::clone(&self.barrier);
			let active = Arc::clone(&self.active);
			let peak = Arc::clone(&self.peak);
			Box::pin(async move {
				Ok(Box::new(ParallelRuntime {
					barrier,
					active,
					peak,
				}) as Box<dyn Runtime>)
			})
		}
	}

	let app = support::app().await;
	let shop = Shop::open(&app).await;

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

	// Build all three environments first so 3 cluster Release jobs sit queued.
	let digest = shop.upload(b"parallel cluster worker").await;

	for env_name in ["production", "staging", "preview"] {
		shop.deploy(env_name, &digest, json!({})).await.expect(200);
		let build = shop.build.take().await;
		shop.build
			.finish(&build, shipping::built(&build, b"v1", &[]))
			.await
			.expect(200);
	}

	// Pair a real cluster worker for `eu-one` with concurrency = 4.
	let issued = app
		.call(
			"issue_pairing",
			json!({ "role": "cluster", "cluster": "eu-one" }),
			shop.as_ops(),
		)
		.await
		.expect(200)
		.json();
	let control = Control::new(&app.origin, "/rpc", None).expect("client");
	let paired = control
		.pair(
			issued["code"].as_str().expect("code"),
			"cluster-concurrent",
			Vec::new(),
		)
		.await
		.expect("pairs");
	let dir = tempfile::tempdir().expect("tempdir");
	let state_dir = dir.path().join("state");
	let state = State::open(&state_dir).expect("state");
	state
		.pair(&Identity {
			origin: app.origin.clone(),
			rpc: "/rpc".to_owned(),
			key: paired.key.clone(),
			worker: paired.worker.id,
			name: paired.worker.name.clone(),
			role: paired.worker.role,
			capabilities: Vec::new(),
		})
		.expect("stores identity");
	let authed = Control::new(&app.origin, "/rpc", Some(Key::new(paired.key))).expect("authed");

	let active = Arc::new(AtomicUsize::new(0));
	let peak = Arc::new(AtomicUsize::new(0));
	let place = Arc::new(ParallelPlace {
		barrier: Arc::new(tokio::sync::Barrier::new(3)),
		active: Arc::clone(&active),
		peak: Arc::clone(&peak),
	});
	let cluster_role = ClusterRole::new(place);
	let mut settings = Settings::new(dir.path().join("workspace"));
	settings.wait_seconds = 0;
	settings.concurrency = 4;
	settings.status_every = None;
	let worker = Worker::new(
		authed,
		state,
		CommandBuilder::new("false", Vec::new()),
		settings,
	)
	.expect("worker")
	.with_cluster(cluster_role.clone());

	let (halt, shutdown) = tokio::sync::watch::channel(false);
	let waiter = async {
		for _ in 0..400 {
			let live_count = futures::future::join_all(
				["production", "staging", "preview"]
					.into_iter()
					.map(|env| shop.state(env, 1)),
			)
			.await
			.into_iter()
			.filter(|state| *state == json!({ "state": "live" }))
			.count();

			if live_count == 3 {
				break;
			}

			tokio::time::sleep(Duration::from_millis(25)).await;
		}

		halt.send(true)
	};
	let (ran, halted) = tokio::join!(
		tokio::time::timeout(Duration::from_secs(30), worker.run(shutdown)),
		waiter
	);
	ran.expect("worker completed within timeout")
		.expect("worker exited cleanly");

	halted.expect("shutdown");
	assert_eq!(
		peak.load(Ordering::SeqCst),
		3,
		"all three cluster releases should execute concurrently"
	);

	// No stale per-job markers or empty `jobs/` directory remain.
	let leftover: Vec<String> = entries(&state_dir)
		.into_iter()
		.filter(|name| name != "worker.json" && name != "lock")
		.collect();
	assert_eq!(leftover, Vec::<String>::new());

	// Track an extra ghost environment and run `report_status_once()` to verify
	// concurrent scraping + `report_status_batch` + untracking unknown envs.
	let ghost_id = uuid::Uuid::now_v7();
	cluster_role.track(EnvironmentRef {
		organization: NamedRef {
			slug: "ghost".to_owned(),
			id: uuid::Uuid::now_v7(),
		},
		project: NamedRef {
			slug: "ghost".to_owned(),
			id: uuid::Uuid::now_v7(),
		},
		environment: NamedRef {
			slug: "ghost".to_owned(),
			id: ghost_id,
		},
	});
	assert_eq!(worker.report_status_once().await, 3);
	assert!(
		!cluster_role
			.tracked_environments()
			.iter()
			.any(|env| env.environment.id == ghost_id),
		"unknown environment should be untracked after report_status_batch"
	);

	for env_name in ["production", "staging", "preview"] {
		let status = app
			.call(
				"environment_status",
				json!({
					"organization": shop.org,
					"project": "notes",
					"environment": env_name,
				}),
				shop.as_ana(),
			)
			.await
			.expect(200)
			.json();
		assert_eq!(status["processes"][0]["ready"], 1, "{env_name}: {status}");
	}
}
