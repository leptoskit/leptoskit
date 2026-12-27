use std::path::PathBuf;

use leptoskit_cloud::archive;
use ring::signature::Ed25519KeyPair;
use ring::signature::KeyPair;

use super::*;
use crate::app_cli::publish;
use crate::app_cli::targets;
use crate::app_cli::workspace;
use crate::cloud::deploy::pack_project;
use crate::cloud::deploy::resolve_build_layout;

fn key() -> Ed25519KeyPair {
	Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap()
}

fn config(root: &Path) -> LeptoskitConfig {
	let raw = format!(
		r#"
		[app]
		name = "notes"
		version = "1.2.3"
		[cli]
		enabled = true
		name = "notes-tool"
		[cli.publish]
		provider = "cloud"
		targets = ["x86_64-pc-windows-msvc", "aarch64-apple-darwin"]
		public_key = "{}"
	"#,
		hex::encode(key().public_key().as_ref())
	);
	fs::write(root.join("leptoskit.toml"), raw).unwrap();
	LeptoskitConfig::load_from(root).unwrap()
}

fn stage(root: &Path, config: &LeptoskitConfig) -> PathBuf {
	let out = workspace(root).unwrap();
	let targets = targets(&config.cli, vec![], true).unwrap();
	let signer = publish::Signer::new(config, key(), false).unwrap();
	publish::distribute(signer, &out, &targets, |target| {
		Ok(target.as_bytes().to_vec())
	})
	.unwrap();
	out.join("releases/notes-tool-v1.2.3")
}

fn pack(root: &Path, config: &LeptoskitConfig) -> Result<archive::Packed> {
	pack_project(
		&resolve_build_layout(root, config)?,
		config,
		BTreeMap::new(),
	)
}

#[test]
fn cloud_publish_requires_matching_targets_before_building() {
	let root = tempfile::tempdir().unwrap();
	let root = root.path();
	let config = config(root);
	let out = workspace(root).unwrap();
	let expected = targets(&config.cli, vec![], true).unwrap();

	for dry_run in [false, true] {
		let signer = publish::Signer::new(&config, key(), dry_run).unwrap();
		assert!(publish::distribute(signer, &out, &expected[..1], |_| panic!()).is_err());
	}

	assert!(!out.join("releases").exists());
	assert!(
		pack(root, &config)
			.unwrap_err()
			.to_string()
			.contains("lk cli publish")
	);
}

#[test]
fn cloud_deploy_packs_only_verified_downloads_for_nested_app_with_custom_assets() {
	let context = tempfile::tempdir().unwrap();
	let app = context.path().join("apps/notes");
	fs::create_dir_all(&app).unwrap();
	config(&app);
	let path = app.join("leptoskit.toml");
	let raw = fs::read_to_string(&path).unwrap();
	fs::write(
		path,
		format!("{raw}\n[cloud]\ncontext = '../..'\n[build.inputs]\nassets = 'static/files'\n"),
	)
	.unwrap();
	let config = LeptoskitConfig::load_from(&app).unwrap();

	let dir = stage(&app, &config);
	let page = fs::read_to_string(dir.join(INDEX)).unwrap();
	for text in [
		"Windows x86-64",
		"macOS ARM64",
		"notes-tool --help",
		"manifest.json",
		"SHA-256",
	] {
		assert!(page.contains(text), "{text}");
	}
	fs::write(dir.join(INDEX), "<script>unexpected()</script>").unwrap();
	fs::write(dir.join("unrelated.pem"), "secret").unwrap();
	let packed = pack(&app, &config).unwrap();
	assert_eq!(packed.files.len(), 7);
	assert!(
		packed
			.files
			.iter()
			.all(|file| file == "apps/notes/leptoskit.toml"
				|| file.starts_with("apps/notes/static/files/cli/"))
	);

	assert!(!app.join("static").exists());
	let unpacked = tempfile::tempdir().unwrap();
	archive::unpack(&packed.bytes[..], unpacked.path(), &Limits::DEFAULT).unwrap();
	let dest = unpacked.path().join("apps/notes/static/files/cli");
	assert_eq!(fs::read_to_string(dest.join(INDEX)).unwrap(), page);
	let data = fs::read(dest.join(release::FILE)).unwrap();
	assert_eq!(data, fs::read(dir.join(release::FILE)).unwrap());
	let signed: SignedRelease = serde_json::from_slice(&data).unwrap();
	let manifest = signed
		.verify("notes", public_key(&config).unwrap())
		.unwrap();

	for artifact in &manifest.artifacts {
		assert!(page.contains(&format!("href=\"./{}\"", artifact.file)));
		artifact
			.verify(&fs::read(dest.join(&artifact.file)).unwrap())
			.unwrap();
		let (checksum, line) = artifact.checksum();
		assert_eq!(fs::read_to_string(dest.join(checksum)).unwrap(), line);
	}
}

#[test]
fn cloud_deploy_resolves_default_frontend_and_refuses_conflicting_assets() {
	let root = tempfile::tempdir().unwrap();
	let root = root.path();
	config(root);
	let path = root.join("leptoskit.toml");
	let raw = fs::read_to_string(&path).unwrap().replace(
		"[app]",
		"[app]\ndefault_target = 'site'\nplatforms = ['web']",
	);
	fs::write(
		path,
		format!(
			"{raw}
		[frontends.site]
		package = 'site'
		[frontends.site.inputs]
		assets = 'site/images'
		[targets.site]
		frontend = 'site'
		platform = 'web'
	"
		),
	)
	.unwrap();
	let config = LeptoskitConfig::load_from(root).unwrap();
	stage(root, &config);

	let dest = "site/images/cli/index.html";
	assert!(
		pack(root, &config)
			.unwrap()
			.files
			.iter()
			.any(|file| file == dest)
	);
	fs::create_dir_all(root.join("site/images/cli")).unwrap();
	fs::write(root.join(dest), "existing page").unwrap();
	assert!(pack(root, &config).is_err());
	assert_eq!(
		fs::read_to_string(root.join(dest)).unwrap(),
		"existing page"
	);
}

#[test]
fn cloud_deploy_rejects_tampered_files_and_untrusted_key() {
	let root = tempfile::tempdir().unwrap();
	let root = root.path();
	let mut config = config(root);
	let dir = stage(root, &config);
	let packed = pack(root, &config).unwrap();
	assert!(
		packed
			.files
			.iter()
			.any(|file| file == "assets/cli/index.html")
	);
	let file = "notes-tool-v1.2.3-aarch64-apple-darwin.tar.gz";
	for path in [
		dir.join(file),
		dir.join(format!("{file}.sha256")),
		dir.join(release::FILE),
	] {
		let original = fs::read(&path).unwrap();
		let mut changed = original.clone();
		changed[0] ^= 1;
		fs::write(&path, changed).unwrap();
		assert!(pack(root, &config).is_err());
		fs::remove_file(&path).unwrap();
		assert!(pack(root, &config).is_err());
		fs::write(&path, original).unwrap();
	}

	let pin = config.cli.publish.public_key.replace("00".repeat(32));
	assert!(pack(root, &config).is_err());
	config.cli.publish.public_key = pin;
	let signed_path = dir.join(release::FILE);
	let mut signed: SignedRelease =
		serde_json::from_slice(&fs::read(&signed_path).unwrap()).unwrap();
	signed.signature = "00".repeat(64);
	fs::write(signed_path, serde_json::to_vec(&signed).unwrap()).unwrap();

	assert!(pack(root, &config).is_err());
}

#[test]
fn cloud_deploy_rejects_even_signed_mismatches() {
	let root = tempfile::tempdir().unwrap();
	let root = root.path();
	let config = config(root);
	let path = stage(root, &config).join(release::FILE);
	let original = fs::read(&path).unwrap();
	let changes: &[fn(&mut Manifest)] = &[
		|m| m.app = "other".into(),
		|m| m.name = "other".into(),
		|m| m.version = "1.2.2".parse().unwrap(),
		|m| m.artifacts[0].file = "../archive.tar.gz".into(),
		|m| m.artifacts[0].executable = "other".into(),
		|m| m.artifacts[0].target = "x86_64-pc-windows-msvc".into(),
		|m| m.artifacts[0].size += 1,
		|m| m.artifacts[0].size = u64::MAX,
		|m| m.artifacts[0].sha256 = "00".repeat(32),
		|m| m.artifacts.truncate(1),
	];

	for change in changes {
		let mut release: SignedRelease = serde_json::from_slice(&original).unwrap();
		change(&mut release.manifest);
		let signed = release.manifest.sign(&key()).unwrap();
		fs::write(&path, serde_json::to_vec(&signed).unwrap()).unwrap();
		assert!(pack(root, &config).is_err(), "{signed:?}");
	}
}

#[cfg(unix)]
#[test]
fn cloud_deploy_refuses_symlinks_in_the_stage() {
	let root = tempfile::tempdir().unwrap();
	let root = root.path();
	let config = config(root);
	let dir = stage(root, &config);
	for path in [
		dir.join(release::FILE),
		dir.clone(),
		root.join(".leptoskit/cli"),
	] {
		let real = path.with_extension("original");
		fs::rename(&path, &real).unwrap();
		std::os::unix::fs::symlink(&real, &path).unwrap();
		assert!(pack(root, &config).is_err());
		fs::remove_file(&path).unwrap();
		fs::rename(real, path).unwrap();
	}
}
