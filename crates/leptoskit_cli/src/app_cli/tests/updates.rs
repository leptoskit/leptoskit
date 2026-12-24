//! Exercise the standalone verifier against releases produced by the publisher.
use std::process::Command;

use axum::http::{HeaderMap, Uri};
use axum::response::{IntoResponse, Redirect};
use leptoskit_rpc_codegen::Scaffold;
use ring::signature::KeyPair;
use serde_json::Value;

use super::*;

#[test]
fn only_cloud_defaults_to_the_embedded_origin() {
	let mut config = config();
	config.cli.publish.public_key = Some("invalid".into());
	assert!(generate(&config, &spec(), None).is_err());
	config.cli.publish.public_key = Some("ab".repeat(32));
	for (provider, expected) in [
		(Provider::Local, "None"),
		(
			Provider::Cloud,
			r#"Some("https://app.example/assets/cli/manifest.json")"#,
		),
	] {
		config.cli.publish.provider = provider;
		let files = generate(&config, &spec(), Some("https://app.example/".into())).unwrap();
		let update = files
			.files
			.iter()
			.find(|f| f.path == Path::new("src/update.rs"))
			.unwrap();
		assert!(
			update
				.contents
				.contains(&format!("DEFAULT_MANIFEST: Option<&str> = {expected};"))
		);
	}
}

#[test]
fn every_provider_checks_the_signer_before_building_but_allows_dry_runs() {
	let root = tempfile::tempdir().unwrap();
	let mut config = config();
	config.cli.publish.targets = vec![TARGETS[0].into()];
	config.cli.publish.public_key = Some("ab".repeat(32));
	for provider in [
		Provider::Local,
		Provider::Cloud,
		Provider::Github,
		Provider::S3,
	] {
		config.cli.publish.provider = provider;
		let targets = &config.cli.publish.targets;
		let key = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
		let error = publish::Signer::new(&config, key, false)
			.and_then(|signer| {
				publish::distribute(signer, root.path(), targets, |_| {
					panic!("built for {provider:?}")
				})
			})
			.unwrap_err();
		assert!(
			error
				.to_string()
				.contains("does not match [cli.publish].public_key"),
			"{provider:?}: {error}"
		);
		let signer = publish::Signer::load(&config, true).unwrap();
		publish::distribute(signer, root.path(), targets, |_| Ok(b"program".to_vec())).unwrap();
		assert!(root.path().read_dir().unwrap().next().is_none());
	}
}

#[test]
fn only_cloud_requires_a_pin() {
	let mut config = config();
	for provider in [
		Provider::Local,
		Provider::Github,
		Provider::S3,
		Provider::Cloud,
	] {
		config.cli.publish.provider = provider;
		let key = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
		assert_eq!(
			publish::Signer::new(&config, key, false).is_err(),
			provider == Provider::Cloud
		);
	}
}

#[test]
fn local_releases_verify_with_or_without_a_pin() {
	for pinned in [true, false] {
		let root = tempfile::tempdir().unwrap();
		let mut config = config();
		let key = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
		let public_key = hex::encode(key.public_key().as_ref());
		config.cli.publish.public_key = pinned.then(|| public_key.clone());
		let signer = publish::Signer::new(&config, key, false).unwrap();
		publish::distribute(signer, root.path(), &[TARGETS[0].into()], |_| {
			Ok(b"program".to_vec())
		})
		.unwrap();

		let file = root
			.path()
			.join("releases/notes-v1.2.3")
			.join(release::FILE);
		let release: release::SignedRelease =
			serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
		release.verify("notes", &public_key).unwrap();
	}
}

fn release(case: &str, key: &Ed25519KeyPair) -> (Vec<u8>, Vec<u8>, String) {
	let target = crate::wasm::host_target_triple().unwrap();
	let mut manifest = release::Manifest {
		schema_version: 1,

		app: if case == "app" { "other" } else { "notes" }.into(),

		name: if case == "binary" {
			"other"
		} else {
			"note_book"
		}
		.into(),

		version: match case {
			"older" => "1.2.3-rc.1",
			"equal" => "1.2.3+build",
			_ => "1.10.0",
		}
		.parse()
		.unwrap(),
		artifacts: vec![],
	};

	let (mut artifact, mut archive) = release::package(&manifest, target, b"test program").unwrap();
	let file = artifact.file.clone();

	match case {
		"target" => artifact.target = "other".into(),
		"file" => artifact.file = "../other".into(),
		"executable" => artifact.executable = "other".into(),
		"size" => artifact.size = 64 * 1024 * 1024 + 1,
		"duplicate" => manifest
			.artifacts
			.push(release::package(&manifest, target, b"other").unwrap().0),
		"tampered" => archive[0] ^= 1,
		"long" => archive.push(0),
		"short" => archive.truncate(1),
		_ => {}
	}

	manifest.artifacts.push(artifact);
	let mut signed = if case == "key" {
		manifest.sign(&Ed25519KeyPair::from_seed_unchecked(&[8; 32]).unwrap())
	} else {
		manifest.sign(key)
	}
	.unwrap();

	if case == "signature" {
		signed.signature = "00".repeat(64);
	}

	(serde_json::to_vec_pretty(&signed).unwrap(), archive, file)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "builds a standalone generated CLI against the registry and serves loopback releases"]
async fn generated_cli_verifies_downloads() {
	let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
	let origin = format!("http://{}", listener.local_addr().unwrap());
	let key = std::sync::Arc::new(Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap());
	let mut config = config();
	config.cli.name = Some("note_book".into());
	config.cli.publish.provider = Provider::Cloud;
	config.cli.publish.public_key = Some(hex::encode(key.public_key().as_ref()));
	let root = tempfile::tempdir().unwrap();

	let dir = root.path();
	generate(&config, &spec(), Some(origin.clone()))
		.unwrap()
		.write_to(dir, Scaffold::Full)
		.unwrap();
	assert!(
		Command::new("cargo")
			.args(["build", "--quiet"])
			.current_dir(dir)
			.env_remove(leptoskit_config::cli::SIGNING_KEY_ENV)
			.status()
			.unwrap()
			.success()
	);

	let (_, expected, file) = release("cli", &key);
	let (sent, received) = std::sync::mpsc::channel();
	let server = axum::Router::new().fallback(move |uri: Uri, headers: HeaderMap| {
		let path = uri.path().to_owned();
		sent.send((path.clone(), headers)).unwrap();
		let case = path.rsplit('/').nth(1).unwrap();
		let (manifest, archive, file) = release(case, &key);
		let response = match case {
			"redirect" => Redirect::temporary("/assets/cli/manifest.json").into_response(),
			"invalid" => b"invalid json".to_vec().into_response(),
			"oversized" => vec![b' '; 65537].into_response(),
			_ if path.ends_with(&file) => archive.into_response(),
			_ => manifest.into_response(),
		};

		async move { response }
	});
	tokio::spawn(async move { axum::serve(listener, server).await.unwrap() });
	let run = |args: &[&str]| {
		Command::new(dir.join(format!(
			"target/debug/note_book{}",
			std::env::consts::EXE_SUFFIX
		)))
		.current_dir(dir)
		.args(args)
		.env("NOTE_BOOK_TOKEN", "secret")
		.env("NOTE_BOOK_TOKEN_ORIGIN", &origin)
		.output()
		.unwrap()
	};

	for args in [["update", "--help"], ["update", "--snapshot"]] {
		let output = run(&args);
		assert!(output.status.success(), "{output:?}");

		assert!(
			String::from_utf8(output.stdout)
				.unwrap()
				.contains("manifest-url")
		);
	}

	assert!(received.try_recv().is_err());
	let update = |args: &[&str], status: i32| {
		let output = run(&[&["--json", "update"][..], args].concat());
		assert_eq!(output.status.code(), Some(status), "{args:?} {output:?}");
		let (data, empty) = if status == 0 {
			(output.stdout, output.stderr)
		} else {
			(output.stderr, output.stdout)
		};

		assert!(empty.is_empty());
		let result: Value = serde_json::from_slice(&data).unwrap();
		assert_eq!(result["ok"], status == 0);
		assert!(!result.to_string().contains("secret"));
		result
	};
	update(&[], 2);
	update(&["--check", "--download", "archive"], 2);
	for url in [
		"http://example.org",
		"https://secret@example.org",
		"https://example.org/?secret",
		"invalid",
	] {
		update(&["--check", "--manifest-url", url], 2);
	}
	assert!(received.try_recv().is_err());
	let check = update(&["--check", "--server-url", "https://example.invalid"], 0);
	assert_eq!(check["result"]["version"], "1.10.0");
	assert_eq!(check["result"]["available"], true);
	let (path, headers) = received.try_recv().unwrap();

	assert_eq!(path, "/assets/cli/manifest.json");
	assert!(!headers.contains_key("authorization"));
	assert!(received.try_recv().is_err());
	let url = |case: &str| format!("{origin}/{case}/manifest.json");
	let equal = update(&["--check", "--manifest-url", &url("equal")], 0);
	assert_eq!(equal["result"]["available"], false);
	for case in [
		"app",
		"binary",
		"key",
		"signature",
		"invalid",
		"target",
		"duplicate",
		"file",
		"executable",
		"size",
		"older",
		"redirect",
		"oversized",
	] {
		update(&["--check", "--manifest-url", &url(case)], 5);
	}

	for case in ["older", "equal", "tampered", "long", "short"] {
		update(&["--download", "archive", "--manifest-url", &url(case)], 5);
		assert!(!dir.join("archive").exists());
	}

	#[cfg(unix)]
	{
		std::os::unix::fs::symlink("missing", dir.join("link")).unwrap();
		update(&["--download", "link"], 2);
		assert!(!dir.join("missing").exists());
	}
	update(&["--download", "archive"], 0);
	update(&["--download", "archive"], 2);
	assert_eq!(fs::read(dir.join("archive")).unwrap(), expected);

	let requests = received.try_iter().collect::<Vec<_>>();
	assert!(
		requests
			.iter()
			.all(|(_, h)| !h.contains_key("authorization") && !h.contains_key("cookie"))
	);
	assert_eq!(
		requests
			.iter()
			.filter(|(p, _)| p == &format!("/assets/cli/{file}"))
			.count(),
		1
	);
}
