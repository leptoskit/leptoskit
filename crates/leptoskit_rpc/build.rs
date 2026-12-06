//! Recompiles the client when the build's `[rpc]` mounts or default transport
//! change. `leptoskit dev` and `leptoskit build` pass `leptoskit.toml`'s
//! `[rpc].path`, live mount, and `default_transport` as `LEPTOSKIT_RPC_PATH`,
//! `LEPTOSKIT_RPC_LIVE_PATH`, and `LEPTOSKIT_RPC_DEFAULT_TRANSPORT`, which
//! `client::ClientConfig` reads as its defaults, so a build made through the
//! CLI follows the configuration. Without this script, cargo wouldn't recompile
//! the client when the configuration changed.

fn main() {
	println!("cargo::rerun-if-env-changed=LEPTOSKIT_RPC_PATH");
	println!("cargo::rerun-if-env-changed=LEPTOSKIT_RPC_LIVE_PATH");
	println!("cargo::rerun-if-env-changed=LEPTOSKIT_RPC_DEFAULT_TRANSPORT");
}
