//! The client compiles no large dependencies: §16 of the design keeps JSON,
//! UUID, time, compression, regex, and async-runtime crates out of apps'
//! bundles. `cargo deny` can't check this, because the service uses some of
//! them legitimately.
//!
//! The `ops` feature is the service's reads without the service, for the
//! admin and an app's server: it compiles no database and no server.
//!
//! Analytics is opt in: `leptoskit` with its default features, and `lk`,
//! compile none of it. The admin, which reads it, is installed on its own.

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

/// Packages that only an app which asks for analytics compiles.
const ANALYTICS: &[&str] = &[
	"leptoskit_analytics",
	"leptoskit_admin",
	"leptoskit_admin_pages",
];

#[test]
fn neither_leptoskit_nor_lk_compiles_analytics() {
	for package in ["leptoskit", "leptoskit_cli"] {
		let tree = tree_of(package, &[], None, "normal,build");
		let found: Vec<&str> = tree
			.lines()
			.filter_map(|line| line.split_whitespace().next())
			.filter(|name| ANALYTICS.contains(name))
			.collect();
		assert!(
			found.is_empty(),
			"{package} with its default features depends on {found:?}:\n{tree}"
		);
		assert!(
			tree.lines()
				.any(|line| line.starts_with(&format!("{package} "))),
			"the tree is {package}'s:\n{tree}"
		);
	}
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
	tree_of("leptoskit_analytics", features, target, "normal")
}

/// The dependencies of `package` along `edges` that `cargo tree` lists for
/// these features, one package per line, for `target` or else the host.
fn tree_of(package: &str, features: &[&str], target: Option<&str>, edges: &str) -> String {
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
			package,
			"--edges",
			edges,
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
