//! Images the cloud stores itself: handed over by the build worker that made
//! them, and pulled with their project's login. Run on SQLite
//! (`deployments.rs`) and Postgres (`postgres.rs`).

use leptoskit_cloud::server::ControlConfig;
use leptoskit_cloud::tables::ImageObject;
use serde_json::Value;
use serde_json::json;

use super::Answer;
use super::App;
use super::As;
use super::shipping::Shop;
use super::shipping::Worker;
use super::shipping::applied;
use super::shipping::built;
use super::shipping::digest_of;
use super::shipping::put;

const MANIFEST: &str = "application/vnd.oci.image.manifest.v1+json";

/// The control plane stores images itself.
pub fn stored_here(config: &mut ControlConfig) {
	config.registry = None;
}

fn piece(bytes: &[u8]) -> Value {
	json!({ "digest": digest_of(bytes), "size": bytes.len() })
}

/// The manifest of an image of `layers` whose configuration is `config`, as
/// a builder writes one.
fn manifest(config: &[u8], layers: &[&[u8]]) -> String {
	json!({
		"schemaVersion": 2,
		"mediaType": MANIFEST,
		"config": {
			"mediaType": "application/vnd.oci.image.config.v1+json",
			"digest": digest_of(config),
			"size": config.len(),
		},
		"layers": layers
			.iter()
			.map(|layer| json!({
				"mediaType": "application/vnd.oci.image.layer.v1.tar+gzip",
				"digest": digest_of(layer),
				"size": layer.len(),
			}))
			.collect::<Vec<_>>(),
	})
	.to_string()
}

/// The job a build worker that can hand over images is given now, if any.
async fn claim(worker: &Worker<'_>) -> Option<Value> {
	let assignment = worker
		.call("claim", json!({ "wait_seconds": 0, "image_uploads": true }))
		.await
		.expect(200)
		.json();
	(!assignment.is_null()).then_some(assignment)
}

async fn begin(worker: &Worker<'_>, build: &Value, blobs: Vec<Value>) -> Answer {
	worker
		.call(
			"begin_image_upload",
			json!({ "job": build["job"], "attempt": build["attempt"], "blobs": blobs }),
		)
		.await
}

async fn complete(worker: &Worker<'_>, build: &Value, manifest: &str) -> Answer {
	worker
		.call(
			"complete_image_upload",
			json!({ "job": build["job"], "attempt": build["attempt"], "manifest": manifest }),
		)
		.await
}

/// Hands over the image of `layers`, and returns its manifest.
async fn hand_over(shop: &Shop<'_>, build: &Value, config: &[u8], layers: &[&[u8]]) -> String {
	let pieces: Vec<&[u8]> = std::iter::once(config)
		.chain(layers.iter().copied())
		.collect();
	let places = begin(
		&shop.build,
		build,
		pieces.iter().map(|bytes| piece(bytes)).collect(),
	)
	.await
	.expect(200)
	.json();

	for (bytes, place) in pieces.iter().zip(places.as_array().expect("places")) {
		if place["status"] == "upload" {
			assert_eq!(put(shop.app, &place["ticket"], bytes).await, 200);
		}
	}

	let manifest = manifest(config, layers);
	complete(&shop.build, build, &manifest).await.expect(200);
	manifest
}

/// Deploys `bytes` to production, and returns the deployment's number and
/// its build.
async fn building(shop: &Shop<'_>, bytes: &[u8]) -> (u64, Value) {
	let digest = shop.upload(bytes).await;
	let number = shop
		.deploy("production", &digest, json!({ "database": "sqlite" }))
		.await
		.expect(200)
		.json()["number"]
		.as_u64()
		.expect("a number");
	let build = claim(&shop.build).await.expect("the build");
	(number, build)
}

/// Asks for `path` as a container runtime does, with `login` when there is
/// one.
async fn ask(
	app: &App,
	method: reqwest::Method,
	path: &str,
	login: Option<(&str, &str)>,
) -> reqwest::Response {
	let mut request = app.client.request(method, format!("{}{path}", app.origin));

	if let Some((username, password)) = login {
		request = request.basic_auth(username, Some(password));
	}

	request.send().await.expect("the control plane answers")
}

fn header<'r>(response: &'r reqwest::Response, name: &str) -> &'r str {
	response
		.headers()
		.get(name)
		.unwrap_or_else(|| panic!("no `{name}`: {response:?}"))
		.to_str()
		.expect("text")
}

async fn assert_manifest_caching(
	app: &App,
	manifest_path: &str,
	login: (&str, &str),
	image: &str,
	manifest: &str,
) {
	let expected_etag = format!("\"{image}\"");

	for method in [reqwest::Method::HEAD, reqwest::Method::GET] {
		let answer = ask(app, method.clone(), manifest_path, Some(login)).await;
		assert_eq!(answer.status(), 200);
		assert_eq!(header(&answer, "docker-content-digest"), image);
		assert_eq!(header(&answer, "etag"), expected_etag);
		assert_eq!(
			header(&answer, "cache-control"),
			"private, max-age=31536000, immutable"
		);
		assert_eq!(header(&answer, "content-type"), MANIFEST);
		assert_eq!(
			header(&answer, "content-length"),
			manifest.len().to_string()
		);

		if method == reqwest::Method::GET {
			assert_eq!(answer.text().await.expect("a body"), manifest);
		}
	}

	let (username, password) = login;
	let cached = app
		.client
		.get(format!("{}{manifest_path}", app.origin))
		.basic_auth(username, Some(password))
		.header("if-none-match", &expected_etag)
		.send()
		.await
		.expect("conditional manifest pull");
	assert_eq!(cached.status(), 304);
	assert_eq!(header(&cached, "etag"), expected_etag);
	assert_eq!(header(&cached, "docker-content-digest"), image);
	assert_eq!(
		header(&cached, "cache-control"),
		"private, max-age=31536000, immutable"
	);
	assert!(cached.bytes().await.expect("empty 304 body").is_empty());

	let refreshed = app
		.client
		.get(format!("{}{manifest_path}", app.origin))
		.basic_auth(username, Some(password))
		.header("if-none-match", "\"sha256:0000\"")
		.send()
		.await
		.expect("mismatched conditional manifest pull");
	assert_eq!(refreshed.status(), 200);
	assert_eq!(refreshed.text().await.expect("manifest body"), manifest);
}

/// A build hands its image over layer by layer, the release's cluster is
/// told how to pull it, and that login opens it and nothing else. No
/// registry is configured, and nobody gave the project access to one.
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn an_image_is_stored_and_only_its_project_can_pull_it(app: &App) {
	let shop = Shop::open(app).await;
	let (number, build) = building(&shop, b"first").await;
	let input = &build["input"];
	let host = app.origin.strip_prefix("http://").expect("http");
	let repository = input["image_repository"].as_str().expect("a repository");
	let name = repository
		.strip_prefix(&format!("{host}/"))
		.expect("an image named after the control plane");
	assert_eq!(input["image_upload"], true);
	assert_eq!(
		name,
		format!(
			"{}/{}",
			input["tenant"]["organization"].as_str().expect("an ID"),
			input["tenant"]["project"].as_str().expect("an ID"),
		)
	);

	let (config, layer): (&[u8], &[u8]) = (b"{\"os\":\"linux\"}", b"a layer");
	let manifest = manifest(config, &[layer]);
	let image = digest_of(manifest.as_bytes());

	// Nothing is stored on the worker's word: not a layer nobody asked
	// about, one that never arrived, or one of another size.
	complete(&shop.build, &build, &manifest)
		.await
		.refused(404, "image_upload_missing");
	let places = begin(&shop.build, &build, vec![piece(config), piece(layer)])
		.await
		.expect(200)
		.json();
	assert_eq!(put(app, &places[0]["ticket"], config).await, 200);
	complete(&shop.build, &build, &manifest)
		.await
		.refused(404, "image_upload_missing");
	assert_ne!(put(app, &places[1]["ticket"], b"other layer").await, 200);
	begin(
		&shop.build,
		&build,
		vec![json!({ "digest": digest_of(layer), "size": 1 })],
	)
	.await
	.refused(409, "image_size_conflict");

	// A lost answer is asked for again, and answered with a new address.
	let again = begin(&shop.build, &build, vec![piece(layer)])
		.await
		.expect(200)
		.json();
	assert_eq!(put(app, &again[0]["ticket"], layer).await, 200);
	let named = json!({ "repository": repository, "digest": image });

	for _ in 0..2 {
		let stored = complete(&shop.build, &build, &manifest).await;
		assert_eq!(stored.expect(200).json(), named);
	}

	shop.build
		.finish(&build, built(&build, manifest.as_bytes(), &[]))
		.await
		.expect(200);
	let release = shop.cluster.take().await;
	let login = &release["image_pull"];
	assert_eq!(login["registry"], host);
	let username = login["username"].as_str().expect("a username");
	let password = login["password"].as_str().expect("a password");
	assert_eq!(
		release["input"]["spec"]["processes"][0]["image"], named,
		"{release}"
	);
	shop.cluster.finish(&release, applied()).await.expect(200);
	assert_eq!(
		shop.state("production", number).await,
		json!({ "state": "live" })
	);

	// It is worked out, and kept nowhere.
	assert_eq!(
		app.find_in_every_table(password).await,
		Vec::<String>::new()
	);

	let at = |kind: &str, digest: &str| format!("/v2/{name}/{kind}/{digest}");
	let manifest_path = at("manifests", &image);
	let layer_path = at("blobs", &digest_of(layer));

	for login in [
		None,
		Some((username, "lki_guessed")),
		Some(("someone", password)),
	] {
		for path in ["/v2/", &manifest_path, &layer_path] {
			let refused = ask(app, reqwest::Method::GET, path, login).await;
			assert_eq!(refused.status(), 401, "{path} with {login:?}");
			assert!(header(&refused, "www-authenticate").starts_with("Basic "));
		}
	}

	let login = Some((username, password));
	assert_eq!(
		ask(app, reqwest::Method::GET, "/v2/", login).await.status(),
		200
	);

	assert_manifest_caching(app, &manifest_path, (username, password), &image, &manifest).await;

	let head = ask(app, reqwest::Method::HEAD, &layer_path, login).await;
	assert_eq!(head.status(), 200);
	assert_eq!(header(&head, "content-length"), layer.len().to_string());
	// The client follows the redirect to the store, as a runtime does.
	let answer = ask(app, reqwest::Method::GET, &layer_path, login).await;
	assert!(answer.url().path().contains("/storage/"), "{answer:?}");
	assert_eq!(answer.bytes().await.expect("a body"), layer);

	for path in [
		at("manifests", "latest"),
		at("manifests", &digest_of(layer)),
		at("blobs", &image),
		at("blobs", &digest_of(b"nothing")),
	] {
		let unknown = ask(app, reqwest::Method::GET, &path, login).await;
		assert_eq!(unknown.status(), 404, "{path}");
	}

	// Another project of the same organisation has its own images and its
	// own login.
	app.project(shop.as_ana(), &shop.org, "other").await;
	let other = name.replace(
		input["tenant"]["project"].as_str().expect("an ID"),
		&uuid::Uuid::now_v7().to_string(),
	);
	let refused = ask(
		app,
		reqwest::Method::GET,
		&format!("/v2/{other}/manifests/{image}"),
		login,
	)
	.await;
	assert_eq!(refused.status(), 401);
}

/// A layer the project has isn't sent again, a rollback is told how to pull
/// too, and deleting the project deletes its images.
pub async fn layers_are_shared_within_a_project_and_go_with_it(app: &App) {
	let shop = Shop::open(app).await;

	for (source, layer) in [(b"first", b"layer 1"), (b"later", b"layer 2")] {
		let release = ship(&shop, source, &[b"base", layer, b"base"]).await;
		assert!(release["image_pull"]["password"].is_string());
	}

	// Two manifests, two layers of their own, and what they share, once.
	let db = app.system();
	assert_eq!(ImageObject::query().count(&db).await.expect("a count"), 6);
	let (_, build) = building(&shop, b"third").await;
	let places = begin(&shop.build, &build, vec![piece(b"base"), piece(b"new")])
		.await
		.expect(200)
		.json();
	assert_eq!(places[0]["status"], "stored");
	assert_eq!(places[1]["status"], "upload");
	shop.build
		.finish(
			&build,
			json!({ "kind": "build_server", "result": "failed", "reason": "no" }),
		)
		.await
		.expect(200);

	// Nothing goes while the project may run it.
	assert_eq!(shop.sweep().await.images, 0);
	app.call(
		"delete_project",
		json!({ "organization": shop.org, "project": "notes", "confirm": "notes" }),
		shop.as_ana(),
	)
	.await
	.expect(200);
	assert_eq!(shop.sweep().await.images, 7);
	assert_eq!(ImageObject::query().count(&db).await.expect("a count"), 0);
	assert_eq!(shop.sweep().await.images, 0);
}

/// Ships the image of `layers` to production, and returns the release its
/// cluster was given.
async fn ship(shop: &Shop<'_>, source: &[u8], layers: &[&[u8]]) -> Value {
	let (_, build) = building(shop, source).await;
	let manifest = hand_over(shop, &build, b"{}", layers).await;
	shop.build
		.finish(&build, built(&build, manifest.as_bytes(), &[]))
		.await
		.expect(200);
	let release = shop.cluster.take().await;
	shop.cluster.finish(&release, applied()).await.expect(200);
	release
}

/// A project that moves to another organisation keeps its images' name and
/// their login, so what it ran and what it ships next are both pulled with
/// the login its cluster has, and the layers they share are stored once.
pub async fn a_transferred_project_keeps_its_images(app: &App) {
	let mut shop = Shop::open(app).await;
	let before = ship(&shop, b"first", &[b"base", b"layer 1"]).await;
	app.call(
		"create_organization",
		json!({ "slug": "acme", "name": "acme" }),
		shop.as_ana(),
	)
	.await
	.expect(200);
	app.call(
		"transfer_project",
		json!({ "organization": shop.org, "project": "notes", "to": "acme", "confirm": "notes" }),
		shop.as_ana(),
	)
	.await
	.expect(200);
	"acme".clone_into(&mut shop.org);
	let after = ship(&shop, b"later", &[b"base", b"layer 2"]).await;

	// Two manifests and two layers of their own, and what they share, once.
	assert_eq!(
		ImageObject::query()
			.count(&app.system())
			.await
			.expect("a count"),
		6
	);

	let login = &after["image_pull"];
	assert!(login["password"].is_string(), "{after}");
	assert_eq!(*login, before["image_pull"]);
	let host = login["registry"].as_str().expect("a registry");
	let login = (
		login["username"].as_str().expect("a username"),
		login["password"].as_str().expect("a password"),
	);

	for release in [&before, &after] {
		let image = &release["input"]["spec"]["processes"][0]["image"];
		let name = image["repository"]
			.as_str()
			.and_then(|repository| repository.strip_prefix(&format!("{host}/")))
			.expect("an image named after the control plane");
		let digest = image["digest"].as_str().expect("a digest");
		let path = format!("/v2/{name}/manifests/{digest}");
		let answer = ask(app, reqwest::Method::GET, &path, Some(login)).await;
		assert_eq!(answer.status(), 200, "{path}");
	}
}

/// A build that says it made an image it never handed over fails, and what
/// nobody finished handing over is deleted.
pub async fn an_image_that_never_arrived_fails_its_deployment(app: &App) {
	let shop = Shop::open(app).await;
	let (number, build) = building(&shop, b"first").await;
	begin(&shop.build, &build, vec![piece(b"layer")])
		.await
		.expect(200);
	shop.build
		.finish(&build, built(&build, b"an image nobody has", &[]))
		.await
		.expect(200);
	let sheet = shop.sheet("production", number).await;
	assert_eq!(sheet["deployment"]["state"]["state"], "failed", "{sheet}");
	assert!(
		sheet
			.to_string()
			.contains("the build finished without handing over its image"),
		"{sheet}"
	);
	assert!(shop.cluster.claim().await.is_none());

	assert_eq!(shop.sweep().await.images, 0);
	ImageObject::update()
		.filter(|row| row.stored_at.is_null())
		.set(
			|row| row.expires_at,
			Some(leptoskit_db::now() - chrono::TimeDelta::seconds(1)),
		)
		.run(&app.system())
		.await
		.expect("the upload lapses");
	assert_eq!(shop.sweep().await.images, 1);
}

/// What isn't one image of a sensible size is refused, and so is a worker
/// that doesn't hold the build. A worker from before images were handed
/// over isn't given a build it couldn't finish.
pub async fn only_the_builds_worker_hands_over_one_image(app: &App) {
	let shop = Shop::open(app).await;
	let digest = shop.upload(b"first").await;
	shop.deploy("production", &digest, json!({}))
		.await
		.expect(200);
	assert!(shop.build.claim().await.is_none());
	let build = claim(&shop.build).await.expect("the build");

	begin(&shop.cluster, &build, vec![piece(b"layer")])
		.await
		.refused(404, "job_not_held");
	complete(&shop.cluster, &build, &manifest(b"{}", &[]))
		.await
		.refused(404, "job_not_held");
	let mut stale = build.clone();
	stale["attempt"] = json!(9);
	begin(&shop.build, &stale, vec![piece(b"layer")])
		.await
		.refused(404, "job_not_held");
	app.call(
		"begin_image_upload",
		json!({ "job": build["job"], "attempt": 1, "blobs": [piece(b"layer")] }),
		As::Session(&shop.ana),
	)
	.await
	.refused(403, "worker_required");

	begin(&shop.build, &build, Vec::new())
		.await
		.refused(400, "image_blobs");
	begin(
		&shop.build,
		&build,
		vec![json!({ "digest": digest_of(b"huge"), "size": 5_u64 << 30 })],
	)
	.await
	.refused(400, "image_too_large");
	let gigabytes = |name: &[u8]| json!({ "digest": digest_of(name), "size": 3_u64 << 30 });
	begin(
		&shop.build,
		&build,
		vec![gigabytes(b"one"), gigabytes(b"two"), gigabytes(b"three")],
	)
	.await
	.refused(400, "image_too_large");

	let index = json!({ "schemaVersion": 2, "manifests": [] }).to_string();
	let old = manifest(b"{}", &[]).replace("\"schemaVersion\":2", "\"schemaVersion\":1");

	for refused in ["not JSON", &index, &old] {
		complete(&shop.build, &build, refused)
			.await
			.refused(400, "image_invalid");
	}
}

/// With a registry of the operator's own, builds push there: nothing is
/// handed over, and a release carries no login.
pub async fn a_registry_of_the_operators_is_pushed_to(app: &App) {
	let shop = Shop::open(app).await;
	let digest = shop.upload(b"first").await;
	shop.deploy("production", &digest, json!({}))
		.await
		.expect(200);
	let build = shop.build.take().await;
	assert!(build["input"].get("image_upload").is_none());
	assert!(
		build["input"]["image_repository"]
			.as_str()
			.expect("a repository")
			.starts_with(super::REGISTRY)
	);
	begin(&shop.build, &build, vec![piece(b"layer")])
		.await
		.refused(400, "image_unexpected");
	shop.build
		.finish(&build, built(&build, b"image", &[]))
		.await
		.expect(200);
	assert!(shop.cluster.take().await.get("image_pull").is_none());
}
