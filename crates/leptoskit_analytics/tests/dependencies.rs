//! The client compiles no large dependencies: §16 of the design keeps JSON,
//! UUID, time, compression, regex, and async-runtime crates out of apps'
//! bundles. `cargo deny` can't check this, because the service uses some of
//! them legitimately.
//!
//! The `ops` feature is the service's reads without the service, for the
//! admin and an app's server: it compiles no database and no server.

#![cfg(not(target_arch = "wasm32"))]

use std::process::Command;

/// Crates the client must never pull in, directly or through another.
const BANNED: &[&str] = &[
	"serde_json",
	"uuid",
	"chrono",
	"time",
	"flate2",
	"zstd",
	"brotli",
	"miniz_oxide",
	"regex",
	"semver",
	"tokio",
];

#[test]
fn the_client_compiles_none_of_the_banned_crates() {
	check(&[]);
}

#[test]
fn the_browser_client_compiles_none_of_the_banned_crates() {
	check(&["--features", "web"]);
	check(&["--features", "web,derive,typed"]);
}

/// Crates `ops` must never pull in: the service's storage and its server.
const SERVICE_ONLY: &[&str] = &[
	"leptoskit_db",
	"leptoskit_axum",
	"axum",
	"sqlx",
	"rusqlite",
	"libsqlite3-sys",
	"tokio-postgres",
	"flate2",
];

#[test]
fn the_operations_compile_none_of_the_service() {
	let tree = tree(&["--features", "ops"], None);
	let found: Vec<&str> = tree
		.lines()
		.filter_map(|line| line.split_whitespace().next())
		.filter(|name| SERVICE_ONLY.contains(name))
		.collect();
	assert!(found.is_empty(), "`ops` depends on {found:?}:\n{tree}");
	assert!(
		tree.lines().any(|line| line.starts_with("leptoskit_rpc ")),
		"`ops` calls the operations through leptoskit_rpc:\n{tree}"
	);
}

fn check(features: &[&str]) {
	let tree = tree(features, Some("wasm32-unknown-unknown"));
	let found: Vec<&str> = tree
		.lines()
		.filter_map(|line| line.split_whitespace().next())
		.filter(|name| BANNED.contains(name))
		.collect();
	assert!(found.is_empty(), "the client depends on {found:?}:\n{tree}");
	assert_eq!(
		tree.lines()
			.next()
			.and_then(|line| line.split_whitespace().next()),
		Some("leptoskit_analytics")
	);
}

/// The normal dependencies `cargo tree` lists for these features, one
/// package per line, for `target` or else the host.
fn tree(features: &[&str], target: Option<&str>) -> String {
	let output = Command::new(env!("CARGO"))
		.arg("tree")
		.args(features)
		.args(
			target
				.map(|target| ["--target", target])
				.into_iter()
				.flatten(),
		)
		.args([
			"--offline",
			"--package",
			"leptoskit_analytics",
			"--edges",
			"normal",
			"--prefix",
			"none",
			"--format",
			"{p}",
		])
		.current_dir(env!("CARGO_MANIFEST_DIR"))
		.output()
		.expect("cargo runs");
	assert!(
		output.status.success(),
		"{}",
		String::from_utf8_lossy(&output.stderr)
	);
	String::from_utf8(output.stdout).unwrap()
}
