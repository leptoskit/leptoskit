---
"leptoskit_cli": minor
"leptoskit_trace": patch
"leptoskit_wasm": patch
---

# Inspect and replay traces from `lk debug` and `lk mcp`

Add offline trace inspection and deterministic replay to `leptoskit debug` and `leptoskit mcp`:

- **`trace_store`** (`.leptoskit/traces/<id>.lktrace` and content-addressed `.leptoskit/traces/guests/<sha256>.wasm`): lists traces newest first, loads by id or file path, saves traces with optional guest binaries, and verifies guest SHA-256 digests against the store or `--guest <path>`.
- **`lk debug` subcommands**: `lk debug traces [--json]`, `lk debug trace show <trace> [--json] [--inputs N]` (outcome, header metadata, observation counts, and plain-word input descriptions with resolved node targets when the guest is cached), and `lk debug replay <trace> [--until <step>] [--guest <path>] [--depth N] [--json]`.
- **`lk mcp` trace tools**: `trace_list`, `trace_show`, `trace_replay`, and `trace_inspect` with bounded context outputs.
- **Additive replay helpers**: `TreeNode` in `leptoskit_trace` carries optional `label`, `source`, and `component` metadata populated by `leptoskit_wasm::replay`, alongside `replay_with_snapshots` and `EventKind::from_code` / `EventKind::name`.
- **Docs and skill**: adds the trace replay guide and the "Debug a crash from a trace" workflow in `skills/leptoskit/SKILL.md`.
