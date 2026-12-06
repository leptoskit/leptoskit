//! Entry point for `mcp_budget_example`.
//!
//! Supports `LEPTOSKIT_MCP_SPEC_OUT=<path>` (used automatically by
//! `leptoskit mcp spec` and `leptoskit mcp plugin generate`), or runs as a
//! local `stdio` MCP server when invoked directly.

use mcp_budget_example::build_mcp_server;
use mcp_budget_example::load_example_config;

#[tokio::main]
async fn main() {
	let config = load_example_config().expect("example leptoskit.toml parses");
	let server = build_mcp_server(&config).expect("example MCP server builds");

	// Exits cleanly after writing the manifest JSON when invoked by
	// `leptoskit mcp spec` or `leptoskit mcp plugin generate`.
	server.export_manifest_if_requested();

	if let Err(error) = server.serve_stdio(leptoskit_mcp::Caller::anonymous()).await {
		eprintln!("mcp-budget stdio server exited with error: {error}");
		std::process::exit(1);
	}
}
