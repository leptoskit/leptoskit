//! The source archive: what goes in, determinism, the bounds, secrets, and
//! unpacking hostile archives.

#![cfg(unix)]

use std::collections::BTreeMap;
use std::fs;
use std::io::Read as _;
use std::io::Write as _;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::Command;
use std::time::Duration;
use std::time::SystemTime;

use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use leptoskit_cloud::archive::Digest;
use leptoskit_cloud::archive::Limits;
use leptoskit_cloud::archive::PackError;
use leptoskit_cloud::archive::PackOptions;
use leptoskit_cloud::archive::Packed;
use leptoskit_cloud::archive::UnpackError;
use leptoskit_cloud::archive::pack;
use leptoskit_cloud::archive::pack_with_app_assets;
use leptoskit_cloud::archive::pack_with_app_ignore;
use leptoskit_cloud::archive::unpack;
use tempfile::TempDir;

fn write(root: &Path, path: &str, contents: &str) {
	let full = root.join(path);
	fs::create_dir_all(full.parent().unwrap()).unwrap();
	fs::write(full, contents).unwrap();
}

/// A project with files to keep, files `.gitignore` and the always-excluded
/// directories leave out, an executable, and a symlink inside the root.
fn project() -> TempDir {
	let root = tempfile::tempdir().unwrap();
	let path = root.path();
	write(path, "Cargo.toml", "[package]\nname = \"notes\"\n");
	write(path, "leptoskit.toml", "[cloud]\nproject = \"notes\"\n");
	write(path, "src/main.rs", "fn main() {}\n");
	write(path, "src/lib.rs", "pub fn notes() {}\n");
	write(path, ".gitignore", "ignored.txt\n/cache/\n");
	write(path, "ignored.txt", "left out\n");

	write(path, "cache/blob", "left out\n");
	write(path, "target/debug/notes", "left out\n");
	write(path, "crates/inner/target/x", "left out\n");
	write(path, "node_modules/x/index.js", "left out\n");
	write(path, "dist/app.js", "left out\n");
	write(path, ".leptoskit/db/data", "left out\n");
	write(path, "scripts/build.sh", "#!/bin/sh\n");
	fs::set_permissions(
		path.join("scripts/build.sh"),
		fs::Permissions::from_mode(0o750),
	)
	.unwrap();

	symlink("src/lib.rs", path.join("lib.rs")).unwrap();
	root
}

const KEPT: [&str; 7] = [
	".gitignore",
	"Cargo.toml",
	"leptoskit.toml",
	"lib.rs",
	"scripts/build.sh",
	"src/lib.rs",
	"src/main.rs",
];

fn walk() -> PackOptions {
	PackOptions {
		use_git: false,
		..PackOptions::default()
	}
}

fn asset_map(entries: &[(&str, &[u8])]) -> BTreeMap<String, Vec<u8>> {
	entries
		.iter()
		.map(|(path, bytes)| ((*path).to_owned(), (*bytes).to_vec()))
		.collect()
}

fn packed(root: &Path, options: &PackOptions) -> Packed {
	pack(root, options).unwrap_or_else(|error| panic!("{error}"))
}

#[test]
fn a_walk_keeps_the_project_and_leaves_out_ignored_and_built_files() {
	let root = project();
	let archive = packed(root.path(), &walk());
	assert_eq!(archive.files, KEPT);
	assert_eq!(archive.digest, Digest::of(&archive.bytes));
	let expected_bytes: u64 = KEPT
		.iter()
		.filter(|path| **path != "lib.rs")
		.map(|path| fs::metadata(root.path().join(path)).unwrap().len())
		.sum();
	assert_eq!(archive.uncompressed_bytes, expected_bytes);
}

#[test]
fn packing_is_deterministic() {
	let root = project();
	let first = packed(root.path(), &walk());
	let second = packed(root.path(), &walk());
	assert_eq!(first.bytes, second.bytes);
	assert_eq!(first.digest, second.digest);

	// Times and non-executable permission bits don't reach the archive.
	let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
	fs::File::options()
		.write(true)
		.open(root.path().join("src/main.rs"))
		.unwrap()
		.set_modified(old)
		.unwrap();
	fs::set_permissions(
		root.path().join("Cargo.toml"),
		fs::Permissions::from_mode(0o600),
	)
	.unwrap();
	fs::set_permissions(
		root.path().join("scripts/build.sh"),
		fs::Permissions::from_mode(0o700),
	)
	.unwrap();
	let third = packed(root.path(), &walk());
	assert_eq!(first.bytes, third.bytes);

	write(root.path(), "src/main.rs", "fn main() { }\n");
	assert_ne!(packed(root.path(), &walk()).digest, first.digest);
}

#[test]
fn unpacking_restores_files_modes_and_links() {
	let root = project();
	let archive = packed(root.path(), &walk());
	let destination = tempfile::tempdir().unwrap();
	let out = destination.path().join("source");
	let unpacked = unpack(archive.bytes.as_slice(), &out, &Limits::DEFAULT).unwrap();
	assert_eq!(unpacked.files, KEPT);
	assert_eq!(unpacked.bytes, archive.uncompressed_bytes);

	for path in KEPT {
		assert_eq!(
			fs::read(out.join(path)).unwrap(),
			fs::read(root.path().join(path)).unwrap(),
			"{path}"
		);
	}

	let mode = |path: &str| {
		fs::symlink_metadata(out.join(path))
			.unwrap()
			.permissions()
			.mode() & 0o7777
	};
	assert_eq!(mode("scripts/build.sh"), 0o755);
	assert_eq!(mode("src/main.rs"), 0o644);
	assert_eq!(
		fs::read_link(out.join("lib.rs")).unwrap(),
		Path::new("src/lib.rs")
	);
	assert!(!out.join("ignored.txt").exists());
}

fn git(root: &Path, args: &[&str]) {
	let mut command = Command::new("git");
	command.arg("-C").arg(root).args(args);

	// The pre-push hook runs these tests with the hook's repository in
	// the environment.
	for variable in [
		"GIT_DIR",
		"GIT_WORK_TREE",
		"GIT_INDEX_FILE",
		"GIT_COMMON_DIR",
	] {
		command.env_remove(variable);
	}

	let output = command.output().expect("git is installed");
	assert!(
		output.status.success(),
		"git {args:?}: {}",
		String::from_utf8_lossy(&output.stderr)
	);
}

#[test]
fn in_a_checkout_git_chooses_the_files() {
	let root = project();
	let path = root.path();
	git(path, &["init", "--quiet"]);
	write(path, "tracked-then-deleted.rs", "gone\n");
	git(path, &["add", "--all"]);
	fs::remove_file(path.join("tracked-then-deleted.rs")).unwrap();
	write(path, "untracked.rs", "kept\n");
	// Git keeps a tracked file even when `.gitignore` names it later.
	write(path, ".gitignore", "ignored.txt\n/cache/\nsrc/main.rs\n");

	let archive = packed(path, &PackOptions::default());
	let mut expected: Vec<&str> = KEPT.to_vec();
	expected.push("untracked.rs");
	expected.sort_unstable();
	assert_eq!(archive.files, expected);

	// A subdirectory of a checkout packs only what is under it.
	let archive = packed(&path.join("src"), &PackOptions::default());
	assert_eq!(archive.files, ["lib.rs", "main.rs"]);
}

#[test]
fn leptoskitignore_leaves_out_more() {
	let root = project();
	write(
		root.path(),
		".leptoskitignore",
		"scripts/\n*.toml\n!leptoskit.toml\n",
	);
	let archive = packed(root.path(), &walk());
	assert_eq!(
		archive.files,
		[
			".gitignore",
			".leptoskitignore",
			"leptoskit.toml",
			"lib.rs",
			"src/lib.rs",
			"src/main.rs",
		]
	);
}

#[test]
fn app_scoped_leptoskitignore_applies_inside_monorepo_context() {
	let root = tempfile::tempdir().unwrap();
	write(
		root.path(),
		"Cargo.toml",
		"[workspace]\nmembers = [\"services/cloud\"]\n",
	);
	write(root.path(), ".leptoskitignore", "unused/\n");
	write(root.path(), "unused/secret.keystore", "ignored\n");
	write(
		root.path(),
		"services/cloud/leptoskit.toml",
		"[app]\nname = \"cloud\"\n",
	);
	write(root.path(), "services/cloud/.leptoskitignore", "scratch/\n");
	write(root.path(), "services/cloud/scratch/tmp.txt", "ignored\n");
	write(root.path(), "scratch/keep.txt", "kept outside app_dir\n");

	let archive = pack_with_app_ignore(root.path(), Some("services/cloud"), &walk())
		.expect("packs monorepo context");
	assert!(archive.files.contains(&"Cargo.toml".to_owned()));
	assert!(
		archive
			.files
			.contains(&"services/cloud/leptoskit.toml".to_owned())
	);
	assert!(archive.files.contains(&"scratch/keep.txt".to_owned()));
	assert!(!archive.files.iter().any(|p| p.starts_with("unused/")));
	assert!(
		!archive
			.files
			.iter()
			.any(|p| p.starts_with("services/cloud/scratch/"))
	);
}

#[test]
fn secret_files_are_refused_unless_ignored() {
	let root = project();
	write(root.path(), ".env", "TOKEN=secret\n");
	write(root.path(), "keys/AuthKey.p8", "key\n");
	let error = pack(root.path(), &walk()).unwrap_err();
	assert!(
		matches!(&error, PackError::Secrets { paths } if paths == &[".env", "keys/AuthKey.p8"])
	);
	let message = error.to_string();
	assert!(message.contains("`.env`, `keys/AuthKey.p8`"), "{message}");
	assert!(message.contains("lk cloud secret set"), "{message}");

	assert!(!message.contains("TOKEN"), "{message}");

	write(root.path(), ".leptoskitignore", "keys/\n");
	write(root.path(), ".gitignore", "ignored.txt\n/cache/\n.env\n");
	let archive = packed(root.path(), &walk());
	assert!(
		!archive
			.files
			.iter()
			.any(|path| path.contains("env") || path.contains("keys"))
	);
}

#[test]
fn links_that_leave_the_project_are_refused() {
	for target in ["../outside", "/etc/hosts", "src/../../outside"] {
		let root = project();
		symlink(target, root.path().join("escape")).unwrap();
		let error = pack(root.path(), &walk()).unwrap_err();
		assert!(
			matches!(&error, PackError::EscapingLink { path, target: found } if path == "escape" && found == target),
			"{target}: {error}"
		);
	}
}

#[test]
fn the_bounds_are_held_and_name_the_file() {
	let root = tempfile::tempdir().unwrap();
	write(root.path(), "a.txt", "0123456789");
	write(root.path(), "b.txt", "0123456789");
	write(root.path(), "c.txt", "0123456789A");
	let limits = |max_files, max_bytes, max_file_bytes| PackOptions {
		limits: Limits {
			max_files,
			max_bytes,
			max_file_bytes,
		},
		use_git: false,
	};

	let error = pack(root.path(), &limits(2, 1000, 1000)).unwrap_err();
	assert!(
		matches!(error, PackError::TooManyFiles { limit: 2 }),
		"{error}"
	);

	let error = pack(root.path(), &limits(10, 1000, 10)).unwrap_err();
	assert!(
		matches!(&error, PackError::FileTooLarge { path, bytes: 11, limit: 10 } if path == "c.txt"),
		"{error}"
	);
	assert!(error.to_string().contains("`c.txt`"), "{error}");

	let error = pack(root.path(), &limits(10, 25, 100)).unwrap_err();
	assert!(
		matches!(error, PackError::TooLarge { limit: 25 }),
		"{error}"
	);

	assert_eq!(
		packed(root.path(), &limits(3, 31, 11)).uncompressed_bytes,
		31
	);
}

/// One entry of a hand-built archive, written without the checks
/// `tar::Builder` makes, as a hostile client would.
enum Raw<'a> {
	File(&'a str, &'a [u8]),
	Directory(&'a str),
	Symlink(&'a str, &'a str),
	HardLink(&'a str, &'a str),
	Fifo(&'a str),
	/// A header that says `size` bytes and carries `data`.
	Sized(&'a str, u64, &'a [u8]),
}

fn hostile(entries: &[Raw<'_>]) -> Vec<u8> {
	let mut builder = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));

	for entry in entries {
		let mut header = tar::Header::new_ustar();

		let (path, link, kind, data): (&str, &str, tar::EntryType, &[u8]) = match *entry {
			Raw::File(path, data) | Raw::Sized(path, _, data) => {
				(path, "", tar::EntryType::Regular, data)
			}
			Raw::Directory(path) => (path, "", tar::EntryType::Directory, &[]),
			Raw::Symlink(path, target) => (path, target, tar::EntryType::Symlink, &[]),
			Raw::HardLink(path, target) => (path, target, tar::EntryType::Link, &[]),
			Raw::Fifo(path) => (path, "", tar::EntryType::Fifo, &[]),
		};

		let old = header.as_old_mut();
		old.name.fill(0);
		old.name[..path.len()].copy_from_slice(path.as_bytes());
		old.linkname.fill(0);
		old.linkname[..link.len()].copy_from_slice(link.as_bytes());

		header.set_entry_type(kind);
		header.set_mode(0o644);
		header.set_size(match *entry {
			Raw::Sized(_, size, _) => size,
			_ => data.len() as u64,
		});

		header.set_cksum();
		builder.append(&header, data).unwrap();
	}

	builder.into_inner().unwrap().finish().unwrap()
}

/// Unpacks `entries` into a fresh directory inside a parent that a
/// successful escape would write to.
fn unpack_hostile(entries: &[Raw<'_>], limits: &Limits) -> (Result<(), UnpackError>, TempDir) {
	let parent = tempfile::tempdir().unwrap();
	let bytes = hostile(entries);
	let result = unpack(bytes.as_slice(), &parent.path().join("out"), limits).map(|_| ());
	(result, parent)
}

/// Whatever happened, nothing appeared beside the destination.
fn assert_contained(parent: &TempDir) {
	let names: Vec<String> = fs::read_dir(parent.path())
		.unwrap()
		.map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
		.collect();
	assert_eq!(
		names,
		["out"],
		"something was written outside the destination"
	);
}

#[test]
fn hostile_paths_are_refused() {
	for path in [
		"../evil",
		"/tmp/evil",
		"a/../../evil",
		"a//b",
		"./a",
		"a\\b",
	] {
		let (result, parent) = unpack_hostile(&[Raw::File(path, b"x")], &Limits::DEFAULT);
		assert!(
			matches!(&result, Err(UnpackError::Path { path: found, .. }) if found == path),
			"{path}: {result:?}"
		);
		assert_contained(&parent);
	}
}

#[test]
fn links_that_leave_the_destination_are_refused() {
	let cases: [&[Raw<'_>]; 5] = [
		&[Raw::Symlink("escape", "../evil")],
		&[Raw::Symlink("escape", "/etc/passwd")],
		&[Raw::Symlink("deep/escape", "../../evil")],
		// Lexically `sub/evil`, but `sub/up` is the root, so `..` leaves it.
		&[
			Raw::Symlink("sub/up", ".."),
			Raw::Symlink("escape", "sub/up/../evil"),
		],
		&[
			Raw::Symlink("escape", "loop"),
			Raw::Symlink("loop", "escape"),
		],
	];

	for entries in cases {
		let (result, parent) = unpack_hostile(entries, &Limits::DEFAULT);
		assert!(
			matches!(result, Err(UnpackError::EscapingLink { .. })),
			"{result:?}"
		);
		assert_contained(&parent);
		assert!(
			fs::symlink_metadata(parent.path().join("out/escape")).is_err(),
			"no link is created when any is refused"
		);
	}
}

#[test]
fn nothing_is_written_through_a_link() {
	let (result, parent) = unpack_hostile(
		&[Raw::Symlink("dir", "inside"), Raw::File("dir/evil", b"x")],
		&Limits::DEFAULT,
	);
	assert!(
		matches!(&result, Err(UnpackError::ThroughLink { path, link }) if path == "dir/evil" && link == "dir"),
		"{result:?}"
	);
	assert_contained(&parent);

	let (result, _parent) = unpack_hostile(
		&[Raw::File("a/b", b"x"), Raw::Symlink("a", "elsewhere")],
		&Limits::DEFAULT,
	);
	assert!(
		matches!(result, Err(UnpackError::Collision(_))),
		"{result:?}"
	);

	let (result, _parent) = unpack_hostile(
		&[Raw::File("a", b"x"), Raw::File("a", b"y")],
		&Limits::DEFAULT,
	);
	assert!(
		matches!(result, Err(UnpackError::Collision(_))),
		"{result:?}"
	);

	let (result, _parent) = unpack_hostile(
		&[Raw::File("a", b"x"), Raw::File("a/b", b"y")],
		&Limits::DEFAULT,
	);
	assert!(
		matches!(result, Err(UnpackError::Collision(_))),
		"{result:?}"
	);
}

#[test]
fn only_files_directories_and_symlinks_are_accepted() {
	for entries in [
		&[Raw::File("target", b"x"), Raw::HardLink("hard", "target")][..],
		&[Raw::Fifo("pipe")][..],
	] {
		let (result, parent) = unpack_hostile(entries, &Limits::DEFAULT);
		assert!(
			matches!(result, Err(UnpackError::Unsupported { .. })),
			"{result:?}"
		);
		assert_contained(&parent);
	}

	let (result, parent) = unpack_hostile(
		&[
			Raw::Directory("docs/"),
			Raw::File("docs/a.md", b"a"),
			Raw::Symlink("readme.md", "docs/a.md"),
		],
		&Limits::DEFAULT,
	);
	result.unwrap();
	assert_eq!(
		fs::read_to_string(parent.path().join("out/readme.md")).unwrap(),
		"a"
	);
}

#[test]
fn the_bounds_are_read_from_the_headers() {
	let limits = Limits {
		max_files: 2,
		max_bytes: 10,
		max_file_bytes: 6,
	};

	let (result, parent) = unpack_hostile(&[Raw::Sized("huge", 1 << 40, b"")], &limits);
	assert!(
		matches!(&result, Err(UnpackError::FileTooLarge { path, bytes, .. }) if path == "huge" && *bytes == 1 << 40),
		"{result:?}"
	);
	assert!(
		!parent.path().join("out/huge").exists(),
		"refused before writing"
	);

	let (result, _parent) = unpack_hostile(
		&[Raw::File("a", b"123456"), Raw::File("b", b"123456")],
		&limits,
	);
	assert!(
		matches!(result, Err(UnpackError::TooLarge { limit: 10 })),
		"{result:?}"
	);

	let (result, _parent) = unpack_hostile(
		&[
			Raw::File("a", b"1"),
			Raw::File("b", b"2"),
			Raw::File("c", b"3"),
		],
		&limits,
	);
	assert!(
		matches!(result, Err(UnpackError::TooManyFiles { limit: 2 })),
		"{result:?}"
	);
}

#[test]
fn the_destination_must_be_empty() {
	let parent = tempfile::tempdir().unwrap();
	write(parent.path(), "out/existing", "x");
	let bytes = hostile(&[Raw::File("a", b"x")]);
	let result = unpack(
		bytes.as_slice(),
		&parent.path().join("out"),
		&Limits::DEFAULT,
	);
	assert!(
		matches!(result, Err(UnpackError::DestinationNotEmpty(_))),
		"{result:?}"
	);
	assert!(!parent.path().join("out/a").exists());
}

/// Byte limits small enough that a bypass is visible at fixture scale,
/// the way the audit's demonstration sized them.
fn fixture_limits() -> Limits {
	Limits {
		max_files: 10,
		max_bytes: 1024,
		max_file_bytes: 512,
	}
}

/// One entry whose header can say anything a hostile client's can: `size`
/// and `payload` need not agree, a directory or symlink may carry a
/// payload `tar::Builder` would never write, and PAX or GNU records can
/// say what the ustar header hides.
fn raw_entry(
	kind: tar::EntryType,
	name: &str,
	link_name: &str,
	size: u64,
	payload: &[u8],
) -> Vec<u8> {
	let mut header = tar::Header::new_ustar();
	let old = header.as_old_mut();
	old.name.fill(0);
	old.name[..name.len()].copy_from_slice(name.as_bytes());
	old.linkname.fill(0);
	old.linkname[..link_name.len()].copy_from_slice(link_name.as_bytes());
	header.set_entry_type(kind);
	header.set_mode(0o644);
	header.set_size(size);
	header.set_cksum();

	let mut bytes = header.as_bytes().to_vec();
	bytes.extend_from_slice(payload);
	bytes.resize(bytes.len() + (512 - payload.len() % 512) % 512, 0);
	bytes
}

/// One PAX record: the record's own length, then `key=value`, then a
/// newline, as PAX headers spell their extensions.
fn pax_record(key: &str, value: &str) -> Vec<u8> {
	let mut length = key.len() + value.len() + 3;
	length += length.to_string().len();
	format!("{length} {key}={value}\n").into_bytes()
}

/// Packs `entries` as one gzipped tar, ending with the two zero blocks a
/// tar ends with.
fn gzipped_tar(entries: &[Vec<u8>]) -> Vec<u8> {
	let mut bytes = Vec::new();

	for entry in entries {
		bytes.extend_from_slice(entry);
	}

	bytes.extend_from_slice(&[0; 1024]);

	let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
	encoder.write_all(&bytes).unwrap();
	encoder.finish().unwrap()
}

/// The fixture's true decompressed length, so a refusal can be judged
/// against what the stream really carried.
fn decompressed_len(archive: &[u8]) -> u64 {
	let mut plain = Vec::new();
	GzDecoder::new(archive).read_to_end(&mut plain).unwrap();
	plain.len() as u64
}

/// Whatever happened, the destination held nothing and nothing appeared
/// beside it.
fn assert_nothing_written(parent: &TempDir) {
	let written: Vec<String> = fs::read_dir(parent.path().join("out"))
		.unwrap()
		.map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
		.collect();
	assert!(written.is_empty(), "left on disk: {written:?}");
	assert_contained(parent);
}

/// A GNU long-link record and a PAX header whose payloads `tar` buffers
/// whole before the unpacker's loop sees the one entry the archive yields
/// inflate the decompressed stream past the byte limit: the entry the loop
/// would see is within every limit, so only a bound on the stream itself
/// can refuse it.
#[test]
fn a_stream_that_inflates_past_the_byte_limit_is_refused() {
	let limits = fixture_limits();
	let long_payload = vec![b'a'; 64 * 1024];
	let pax_payload = "20 mtime=1700000000\n".repeat(64 * 1024 / 20).into_bytes();
	let entries = [
		raw_entry(
			tar::EntryType::GNULongLink,
			"././@LongLink",
			"",
			long_payload.len() as u64,
			&long_payload,
		),
		raw_entry(
			tar::EntryType::XHeader,
			"PaxHeader",
			"",
			pax_payload.len() as u64,
			&pax_payload,
		),
		raw_entry(tar::EntryType::Regular, "ok.txt", "", 1, b"1"),
	];
	let archive = gzipped_tar(&entries);

	let inflated = decompressed_len(&archive);
	assert!(
		inflated > limits.max_bytes,
		"control: the stream inflates to {inflated} bytes, within the {}-byte budget",
		limits.max_bytes
	);

	let parent = tempfile::tempdir().unwrap();
	let result = unpack(archive.as_slice(), &parent.path().join("out"), &limits);
	assert!(
		matches!(&result, Err(UnpackError::TooInflated)),
		"{result:?}"
	);
	assert_nothing_written(&parent);
}

/// An oversized GNU long-link record is refused before its payload is
/// buffered whole, and a target the stream budget allows but no operating
/// system could create (`PATH_MAX`) is refused with its own error instead
/// of the link call's name-too-long failure.
#[test]
fn an_oversized_long_link_header_is_refused() {
	let limits = fixture_limits();
	let target = vec![b'a'; 1 << 21];
	let entries = [
		raw_entry(
			tar::EntryType::GNULongLink,
			"././@LongLink",
			"",
			target.len() as u64,
			&target,
		),
		raw_entry(tar::EntryType::Symlink, "lnk", "", 0, &[]),
		raw_entry(tar::EntryType::Regular, "ok3.txt", "", 1, b"1"),
	];
	let archive = gzipped_tar(&entries);

	let inflated = decompressed_len(&archive);
	assert!(
		inflated > limits.max_bytes,
		"control: the stream inflates to {inflated} bytes, within the {}-byte budget",
		limits.max_bytes
	);

	let parent = tempfile::tempdir().unwrap();
	let result = unpack(archive.as_slice(), &parent.path().join("out"), &limits);
	assert!(
		matches!(&result, Err(UnpackError::TooInflated)),
		"{result:?}"
	);
	assert_nothing_written(&parent);

	let target = vec![b'a'; 4096];
	let entries = [
		raw_entry(
			tar::EntryType::GNULongLink,
			"././@LongLink",
			"",
			target.len() as u64,
			&target,
		),
		raw_entry(tar::EntryType::Symlink, "lnk", "", 0, &[]),
		raw_entry(tar::EntryType::Regular, "ok3.txt", "", 1, b"1"),
	];
	let archive = gzipped_tar(&entries);
	let parent = tempfile::tempdir().unwrap();
	let result = unpack(archive.as_slice(), &parent.path().join("out"), &limits);
	assert!(
		matches!(&result, Err(UnpackError::Path { reason, .. }) if reason.contains("symlink target")),
		"{result:?}"
	);
	assert_nothing_written(&parent);
}

/// A PAX `size` record that disagrees with the ustar header's zero makes
/// `tar` carry four mebibytes the header-based size check never sees; the
/// entry's real size counts toward the limits.
#[test]
fn a_pax_size_override_counts_toward_the_limits() {
	let limits = fixture_limits();
	let payload = vec![0_u8; 4 * 1024 * 1024];
	let record = pax_record("size", "4194304");
	let entries = [
		raw_entry(
			tar::EntryType::XHeader,
			"PaxHeader",
			"",
			record.len() as u64,
			&record,
		),
		raw_entry(tar::EntryType::Regular, "ok2.txt", "", 0, &payload),
		raw_entry(tar::EntryType::Regular, "after.txt", "", 1, b"1"),
	];
	let archive = gzipped_tar(&entries);

	let inflated = decompressed_len(&archive);
	assert!(
		inflated > limits.max_bytes,
		"control: the stream inflates to {inflated} bytes, within the {}-byte budget",
		limits.max_bytes
	);

	let parent = tempfile::tempdir().unwrap();
	let result = unpack(archive.as_slice(), &parent.path().join("out"), &limits);
	assert!(
		matches!(&result, Err(UnpackError::FileTooLarge { path, bytes, .. }) if path == "ok2.txt" && *bytes == 4_194_304),
		"{result:?}"
	);
	assert_nothing_written(&parent);
}

/// A directory entry whose header declares a four-mebibyte payload makes
/// `tar` read the payload through to reach the next entry, past a byte
/// limit the directory was never counted against; the declared payload
/// counts toward the limits before anything is written.
#[test]
fn a_directory_s_declared_payload_counts_toward_the_limits() {
	let limits = fixture_limits();
	let payload = vec![0_u8; 4 * 1024 * 1024];
	let entries = [
		raw_entry(tar::EntryType::Directory, "big", "", 4_194_304, &payload),
		raw_entry(tar::EntryType::Regular, "ok.txt", "", 1, b"1"),
	];
	let archive = gzipped_tar(&entries);

	let inflated = decompressed_len(&archive);
	assert!(
		inflated > limits.max_bytes,
		"control: the stream inflates to {inflated} bytes, within the {}-byte budget",
		limits.max_bytes
	);

	let parent = tempfile::tempdir().unwrap();
	let result = unpack(archive.as_slice(), &parent.path().join("out"), &limits);
	assert!(
		matches!(&result, Err(UnpackError::FileTooLarge { path, bytes, .. }) if path == "big" && *bytes == 4_194_304),
		"{result:?}"
	);
	assert_nothing_written(&parent);
}

#[test]
fn generated_assets_pack_round_trip_in_root_and_nested_layouts() {
	let root = tempfile::tempdir().unwrap();
	write(
		root.path(),
		"Cargo.toml",
		"[workspace]\nmembers = [\"services/cloud\"]\n",
	);
	write(
		root.path(),
		"services/cloud/leptoskit.toml",
		"[app]\nname = \"cloud\"\n",
	);
	write(root.path(), "services/cloud/src/main.rs", "fn main() {}\n");

	let root_assets = asset_map(&[
		("assets/cli/leptoskit-linux.tar.gz", b"root cli bytes"),
		("assets/cli/leptoskit-macos.tar.gz", b"root mac bytes"),
	]);
	let archive = pack_with_app_assets(root.path(), None, &walk(), root_assets).unwrap();
	assert_eq!(
		archive.files,
		[
			"Cargo.toml",
			"assets/cli/leptoskit-linux.tar.gz",
			"assets/cli/leptoskit-macos.tar.gz",
			"services/cloud/leptoskit.toml",
			"services/cloud/src/main.rs",
		]
	);
	assert_eq!(archive.digest, Digest::of(&archive.bytes));
	assert_eq!(
		archive.uncompressed_bytes,
		fs::metadata(root.path().join("Cargo.toml")).unwrap().len()
			+ fs::metadata(root.path().join("services/cloud/leptoskit.toml"))
				.unwrap()
				.len() + fs::metadata(root.path().join("services/cloud/src/main.rs"))
			.unwrap()
			.len() + b"root cli bytes".len() as u64
			+ b"root mac bytes".len() as u64
	);

	let out = tempfile::tempdir().unwrap();
	let unpacked = unpack(archive.bytes.as_slice(), out.path(), &Limits::DEFAULT).unwrap();
	assert_eq!(unpacked.files, archive.files);
	assert_eq!(unpacked.bytes, archive.uncompressed_bytes);
	for (path, bytes) in [
		(
			"assets/cli/leptoskit-linux.tar.gz",
			b"root cli bytes".as_slice(),
		),
		(
			"assets/cli/leptoskit-macos.tar.gz",
			b"root mac bytes".as_slice(),
		),
	] {
		assert_eq!(fs::read(out.path().join(path)).unwrap(), bytes);
		let mode = fs::symlink_metadata(out.path().join(path))
			.unwrap()
			.permissions()
			.mode() & 0o7777;
		assert_eq!(mode, 0o644, "{path}");
	}

	let nested_assets = asset_map(&[
		("assets/cli/leptoskit-windows.zip", b"nested cli bytes"),
		("downloads/cli/leptoskit.exe", b"nested download bytes"),
	]);
	let nested =
		pack_with_app_assets(root.path(), Some("services/cloud"), &walk(), nested_assets).unwrap();
	assert_eq!(
		nested.files,
		[
			"Cargo.toml",
			"services/cloud/assets/cli/leptoskit-windows.zip",
			"services/cloud/downloads/cli/leptoskit.exe",
			"services/cloud/leptoskit.toml",
			"services/cloud/src/main.rs",
		]
	);

	let out = tempfile::tempdir().unwrap();
	let unpacked = unpack(nested.bytes.as_slice(), out.path(), &Limits::DEFAULT).unwrap();
	assert_eq!(unpacked.files, nested.files);
	for (path, bytes) in [
		(
			"services/cloud/assets/cli/leptoskit-windows.zip",
			b"nested cli bytes".as_slice(),
		),
		(
			"services/cloud/downloads/cli/leptoskit.exe",
			b"nested download bytes".as_slice(),
		),
	] {
		assert_eq!(fs::read(out.path().join(path)).unwrap(), bytes);
		let mode = fs::symlink_metadata(out.path().join(path))
			.unwrap()
			.permissions()
			.mode() & 0o7777;
		assert_eq!(mode, 0o644, "{path}");
	}
	assert!(!out.path().join("assets/cli/leptoskit-windows.zip").exists());
}

#[test]
fn legacy_pack_matches_empty_assets_and_generated_packing_is_deterministic() {
	let root = project();
	let legacy = packed(root.path(), &walk());
	let app_ignore = pack_with_app_ignore(root.path(), None, &walk()).unwrap();
	let empty_assets = pack_with_app_assets(root.path(), None, &walk(), BTreeMap::new()).unwrap();

	for archive in [&app_ignore, &empty_assets] {
		assert_eq!(archive.files, legacy.files);
		assert_eq!(archive.digest, legacy.digest);
		assert_eq!(archive.uncompressed_bytes, legacy.uncompressed_bytes);
		assert_eq!(archive.bytes, legacy.bytes);
	}

	let nested_legacy = pack_with_app_ignore(root.path(), Some("src"), &walk()).unwrap();
	let nested_empty =
		pack_with_app_assets(root.path(), Some("src"), &walk(), BTreeMap::new()).unwrap();
	assert_eq!(nested_legacy.bytes, nested_empty.bytes);

	let mut first_assets = BTreeMap::new();
	first_assets.insert("assets/cli/z.bin".to_owned(), b"zz".to_vec());
	first_assets.insert("assets/cli/a.bin".to_owned(), b"aa".to_vec());
	let mut second_assets = BTreeMap::new();
	second_assets.insert("assets/cli/a.bin".to_owned(), b"aa".to_vec());
	second_assets.insert("assets/cli/z.bin".to_owned(), b"zz".to_vec());

	let first = pack_with_app_assets(root.path(), None, &walk(), first_assets).unwrap();
	let second = pack_with_app_assets(root.path(), None, &walk(), second_assets).unwrap();
	assert_eq!(first.bytes, second.bytes);
	assert_eq!(first.digest, second.digest);
	assert_eq!(first.files, second.files);
	assert_eq!(
		first.files,
		[
			".gitignore",
			"Cargo.toml",
			"assets/cli/a.bin",
			"assets/cli/z.bin",
			"leptoskit.toml",
			"lib.rs",
			"scripts/build.sh",
			"src/lib.rs",
			"src/main.rs",
		]
	);
	assert!(first.files.windows(2).all(|pair| pair[0] < pair[1]));
	assert_eq!(first.uncompressed_bytes, legacy.uncompressed_bytes + 4);

	assert_ne!(first.digest, legacy.digest);
}

#[test]
fn generated_assets_refuse_forbidden_and_ignored_paths() {
	let root = tempfile::tempdir().unwrap();
	write(root.path(), "leptoskit.toml", "[app]\nname = \"notes\"\n");
	write(root.path(), "src/main.rs", "fn main() {}\n");
	write(root.path(), ".leptoskitignore", "ignored/\n");

	for path in [
		"",
		"../escape",
		"/absolute",
		"assets/../escape",
		"assets//double",
		"./assets/dot",
		"assets\\windows",
	] {
		let error = pack_with_app_assets(root.path(), None, &walk(), asset_map(&[(path, b"x")]))
			.unwrap_err();
		assert!(
			matches!(&error, PackError::Path { .. }),
			"{path:?}: {error}"
		);
	}

	for path in [
		"dist/app.js",
		"target/release/app",
		".leptoskit/db/data",
		"node_modules/pkg/index.js",
		".git/config",
		"crates/inner/dist/file.js",
	] {
		let error = pack_with_app_assets(root.path(), None, &walk(), asset_map(&[(path, b"x")]))
			.unwrap_err();
		assert!(
			matches!(&error, PackError::Path { path: found, .. } if found == path),
			"{path}: {error}"
		);
	}

	let error = pack_with_app_assets(
		root.path(),
		None,
		&walk(),
		asset_map(&[("ignored/cli.bin", b"x")]),
	)
	.unwrap_err();
	assert!(
		matches!(&error, PackError::Path { path, .. } if path == "ignored/cli.bin"),
		"{error}"
	);
	assert!(error.to_string().contains(".leptoskitignore"), "{error}");
}

#[test]
fn generated_assets_refuse_nested_root_and_app_ignored_paths() {
	let nested = tempfile::tempdir().unwrap();
	write(nested.path(), "Cargo.toml", "[workspace]\n");
	write(
		nested.path(),
		".leptoskitignore",
		"services/cloud/root-ignored/\n",
	);
	write(
		nested.path(),
		"services/cloud/leptoskit.toml",
		"[app]\nname = \"cloud\"\n",
	);
	write(
		nested.path(),
		"services/cloud/.leptoskitignore",
		"assets/private/\n",
	);

	let error = pack_with_app_assets(
		nested.path(),
		Some("services/cloud"),
		&walk(),
		asset_map(&[("assets/private/key.bin", b"x")]),
	)
	.unwrap_err();
	assert!(
		matches!(&error, PackError::Path { path, .. } if path == "services/cloud/assets/private/key.bin"),
		"{error}"
	);

	let error = pack_with_app_assets(
		nested.path(),
		Some("services/cloud"),
		&walk(),
		asset_map(&[("root-ignored/file.bin", b"x")]),
	)
	.unwrap_err();
	assert!(
		matches!(&error, PackError::Path { path, .. } if path == "services/cloud/root-ignored/file.bin"),
		"{error}"
	);
}

#[test]
fn generated_assets_refuse_secret_paths() {
	let root = tempfile::tempdir().unwrap();
	write(root.path(), "leptoskit.toml", "[app]\nname = \"notes\"\n");

	for path in ["assets/cli/.env", "assets/cli/credentials-prod.toml"] {
		let error =
			pack_with_app_assets(root.path(), None, &walk(), asset_map(&[(path, b"secret")]))
				.unwrap_err();
		assert!(
			matches!(&error, PackError::Secrets { paths } if paths == &[path.to_owned()]),
			"{path}: {error}"
		);
		assert!(error.to_string().contains("lk cloud secret set"), "{error}");
	}

	let nested = tempfile::tempdir().unwrap();
	write(
		nested.path(),
		"services/cloud/leptoskit.toml",
		"[app]\nname = \"cloud\"\n",
	);
	let error = pack_with_app_assets(
		nested.path(),
		Some("services/cloud"),
		&walk(),
		asset_map(&[("assets/cli/AuthKey.p8", b"key")]),
	)
	.unwrap_err();
	assert!(
		matches!(&error, PackError::Secrets { paths } if paths == &["services/cloud/assets/cli/AuthKey.p8".to_owned()]),
		"{error}"
	);
}

#[test]
fn generated_assets_refuse_collisions_with_files_links_and_each_other() {
	let root = project();
	fs::create_dir_all(root.path().join("links")).unwrap();
	symlink("../src/lib.rs", root.path().join("links/item")).unwrap();

	for path in ["src/main.rs", "lib.rs", "links/item"] {
		let error = pack_with_app_assets(
			root.path(),
			None,
			&walk(),
			asset_map(&[(path, b"replacement")]),
		)
		.unwrap_err();
		assert!(
			matches!(&error, PackError::Path { path: found, reason } if found == path && reason.contains("already")),
			"{path}: {error}"
		);
	}

	assert_eq!(
		fs::read_to_string(root.path().join("src/main.rs")).unwrap(),
		"fn main() {}\n"
	);

	for path in ["src/main.rs/child", "lib.rs/child", "links/item/child"] {
		let error = pack_with_app_assets(root.path(), None, &walk(), asset_map(&[(path, b"x")]))
			.unwrap_err();
		assert!(
			matches!(&error, PackError::Path { path: found, .. } if found == path),
			"{path}: {error}"
		);
	}

	for path in ["src", "links"] {
		let error = pack_with_app_assets(root.path(), None, &walk(), asset_map(&[(path, b"x")]))
			.unwrap_err();
		assert!(
			matches!(&error, PackError::Path { path: found, reason: telling, .. } if found == path && telling.contains("directory")),
			"{path}: {error}"
		);
	}

	let error = pack_with_app_assets(
		root.path(),
		None,
		&walk(),
		asset_map(&[("assets/cli", b"file"), ("assets/cli/child", b"x")]),
	)
	.unwrap_err();
	assert!(
		matches!(&error, PackError::Path { path, .. } if path == "assets/cli/child"),
		"{error}"
	);
}

#[test]
fn generated_assets_validate_app_dir_when_joining() {
	let root = tempfile::tempdir().unwrap();
	write(root.path(), "leptoskit.toml", "[app]\nname = \"notes\"\n");

	for app_dir in [
		"",
		".",
		"..",
		"../outside",
		"/absolute",
		"services/../cloud",
		"services//cloud",
		"services/cloud/",
		"services\\cloud",
	] {
		let error = pack_with_app_assets(
			root.path(),
			Some(app_dir),
			&walk(),
			asset_map(&[("assets/cli/tool", b"x")]),
		)
		.unwrap_err();
		assert!(
			matches!(&error, PackError::Path { path, .. } if path == app_dir),
			"{app_dir:?}: {error}"
		);
	}
}

#[test]
fn generated_assets_count_toward_archive_limits() {
	let root = tempfile::tempdir().unwrap();
	write(root.path(), "a.txt", "0123456789");
	write(root.path(), "b.txt", "01234");

	let limits = |max_files, max_bytes, max_file_bytes| PackOptions {
		limits: Limits {
			max_files,
			max_bytes,
			max_file_bytes,
		},
		use_git: false,
	};

	let error = pack_with_app_assets(
		root.path(),
		None,
		&limits(2, 1000, 1000),
		asset_map(&[("assets/cli/one", b"x")]),
	)
	.unwrap_err();
	assert!(
		matches!(error, PackError::TooManyFiles { limit: 2 }),
		"{error}"
	);

	let error = pack_with_app_assets(
		root.path(),
		None,
		&limits(10, 1000, 10),
		asset_map(&[("assets/cli/huge.bin", b"0123456789A")]),
	)
	.unwrap_err();
	assert!(
		matches!(&error, PackError::FileTooLarge { path, bytes: 11, limit: 10 } if path == "assets/cli/huge.bin"),
		"{error}"
	);
	assert!(
		error.to_string().contains("`assets/cli/huge.bin`"),
		"{error}"
	);

	let error = pack_with_app_assets(
		root.path(),
		None,
		&limits(10, 25, 100),
		asset_map(&[("assets/cli/blob.bin", b"0123456789A")]),
	)
	.unwrap_err();
	assert!(
		matches!(error, PackError::TooLarge { limit: 25 }),
		"{error}"
	);

	let archive = pack_with_app_assets(
		root.path(),
		None,
		&limits(3, 26, 11),
		asset_map(&[("assets/cli/blob.bin", b"0123456789A")]),
	)
	.unwrap();
	assert_eq!(archive.files, ["a.txt", "assets/cli/blob.bin", "b.txt"]);
	assert_eq!(archive.uncompressed_bytes, 26);
}
