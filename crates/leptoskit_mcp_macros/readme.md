# leptoskit_mcp_macros

<!-- {=crateBadges|replace:"CRATE_NAME":"leptoskit_mcp_macros"} -->

<p align="center">
  <a href="https://crates.io/crates/leptoskit_mcp_macros"><img alt="crates.io" src="https://img.shields.io/crates/v/leptoskit_mcp_macros.svg"></a>
  <a href="https://docs.rs/leptoskit_mcp_macros"><img alt="docs.rs" src="https://docs.rs/leptoskit_mcp_macros/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/blob/main/Cargo.toml"><img alt="MSRV" src="https://img.shields.io/badge/MSRV-1.95.0-blue.svg"></a>
  <a href="https://opensource.org/license/unlicense"><img alt="License: Unlicense" src="https://img.shields.io/badge/license-Unlicense-blue.svg"></a>
</p>

<!-- {/crateBadges} -->

<!-- {=mcpMacrosSummary} -->

Procedural macros (`#[mcp::tool]`, `#[mcp::hidden]`, `#[mcp::resource]`, `#[mcp::prompt]`, `#[mcp::app]`, `#[mcp::event]`) for publishing typed RPC operations and standalone handlers as MCP capabilities through `leptoskit_mcp` or `leptoskit::mcp`.

<!-- {/mcpMacrosSummary} -->

Procedural macros behind `leptoskit_mcp`:

- `#[mcp::tool]` — exposes an existing `#[api]` / `#[rpc::*]` operation or a standalone `async fn` as an MCP tool with automatic JSON Schema, annotations, and scope metadata;
- `#[mcp::hidden]` — opts an `#[api]` operation out of automatic MCP exposure (`expose = "scoped"` or `"public"`);
- `#[mcp::resource]` — registers a static URI resource or `{param}` URI template;
- `#[mcp::prompt]` — registers an MCP prompt with typed arguments.

Use these attributes through `leptoskit_mcp` (or `leptoskit::mcp`).
