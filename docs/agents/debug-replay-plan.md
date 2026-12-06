# Plan: traces and replay

Status: **proposed** (revision 1). Builds on the [devtools plan](devtools-plan.md), whose hub, protocol, agents, interface, and MCP tools are on `main`.

## The problem

The devtools show a running app. They say nothing about the app that crashed on a user's phone yesterday. Today a native guest that traps leaves a `WasmError::Trap` string, a panic leaves a log line with the reactive flight recorder's breadcrumbs (`leptoskit_log::panic`), and that is all. An agent handed that can read code and guess. It cannot run the failure, check whether it is real, or prove a fix.

leptoskit can do much better than guessing, because of how native apps run. The interface is a Wasm guest inside an interpreter, and **a Wasm guest is deterministic given its inputs**. It has no clock, no randomness, no threads, and no I/O of its own: everything it learns arrives through a short list of exports the host calls and imports that hand it data. Record those inputs, and the exact same guest replays the exact same run, instruction for instruction, on any machine, to the same trap.

That is record-and-replay debugging (`rr`, Replay.io) with none of their cost: no syscall interception and no CPU counters, just a tape of what crossed one narrow boundary.

Decisions:

- **R1:** a **trace** is a portable file (`.lktrace`) holding everything needed to rerun one guest's life up to a failure: a header, the input tape, observations for checking the replay, and the outcome.
- **R2:** recording happens at the guest boundary in `leptoskit_wasm`, so every host that runs a guest (the generated macOS, iOS, and Android apps through `leptoskit_bridge_ffi`, the Rust desktop backends, and tests) records the same way.
- **R3:** replay is **exact** when the guest's digest matches the trace's, and the replayer says so. Anything less is labelled: **instrumented** (the same inputs against a devtools build of the same source revision, to see state) or **semantic** (inputs described by match key, for the web).
- **R4:** a replay that stops matching its trace **says where** (the step and what differed) instead of silently running on.
- **R5:** recording is **private by default**. Redaction happens in the process at record time, so unredacted data never reaches a trace. Production traces are sealed to the project's public key before they touch disk. Recording in production is off until the app turns it on.
- **R6:** the recorder costs almost nothing until a failure. It appends small values to a bounded buffer; serialization, compression, and sealing happen only when a trace is written.
- **R7:** agents get the whole loop from the CLI and MCP: list traces, read one, replay it, inspect the tree and state at any step, and turn it into a regression test.

## What crosses the boundary

Inputs, which the tape records and replay feeds back:

| Input                            | Where (today)                                                                                                                                                            |
| -------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Start and viewport               | `WasmHost::start`, `set_viewport` (`crates/leptoskit_wasm/src/lib.rs`), `leptoskit_viewport`                                                                             |
| Wire features                    | `leptoskit_wire_features` on load                                                                                                                                        |
| Appearance                       | `set_dark_mode`                                                                                                                                                          |
| Wall clock                       | `leptoskit_clock(unix_ms)` (`lib.rs`, `unix_ms()`)                                                                                                                       |
| Events                           | `dispatch`, `dispatch_wire` → `leptoskit_event(id, kind, ptr, len)`                                                                                                      |
| System Back                      | `system_back`                                                                                                                                                            |
| Timers                           | `pump_timers`, `poll_due_timers`                                                                                                                                         |
| Plugin replies and plugin events | the plugin imports in `crates/leptoskit_wasm/src/plugins.rs`: `resolve`, `submit`, `result_len`, `take_result`, `cancel`, `event_info`, `take_event`, and `wake_plugins` |
| Guest replacement                | `replace_guest` (a hot reload or code push)                                                                                                                              |

The rule, which the tests enforce: **every export call and every import that returns a value or writes guest memory is an input.** Imports that only send (`node_create`, `node_set_props`, `commit`, and the rest) are outputs. The wasm-bindgen shims (`shims.rs`) hand the guest nothing nondeterministic today; a new shim that does must record itself.

Observations, which the tape records so replay can check itself (R4), and which give an agent context:

- each commit: its index and a digest of the committed tree;
- each plugin request the guest makes: plugin, method, and a digest of the body;
- log lines and the reactive flight recorder's breadcrumbs;
- the outcome.

## The trace

`leptoskit_trace`, a new crate with no platform code: the format, the codec, redaction, sealing, and replay's pure parts.

- **Header:** format version, app name and version, platform, leptoskit version, the guest's SHA-256 digest (the code push release identifies a guest the same way), the source revision when the build knows it, the ABI version and wire features, fuel budget, capture reason, and the redaction policy that applied.
- **Tape:** sequence-numbered entries with a millisecond offset from the guest's start. Payloads are bytes.
- **Outcome:** `Trap { message, guest panic }`, `OutOfFuel`, `ResourceLimit`, `ProcessDied` (found unfinished on the next launch), `ErrorBoundary`, or `Captured { note }` for a trace taken on demand.
- **Guest panics.** A guest panic is a bare `unreachable` trap today. The guest's panic hook (`leptoskit_native`'s `guest` feature) writes its message and location into a static buffer that an optional export, `leptoskit_panic_info() -> i64` (pointer and length packed), points at. The host reads it after the trap; memory is still readable then. A guest without the export just has no panic text. No new import, so older hosts still load newer guests.
- **Encoding:** JSON, compressed with `flate2`, behind an 8-byte magic and a version. It is small after compression, and `leptoskit debug trace show --json` can print it as is.
- **Bounds:** the tape keeps the whole life of the guest up to a cap (8 MiB of entries by default). Past the cap the trace is marked `truncated` and can only be replayed semantically. Memory checkpoints, which would lift the cap, are later work ("Later").

## Replay

`leptoskit_wasm::replay` (it needs `WasmHost`), with the outcome types in `leptoskit_trace`:

1. Load the guest named by the trace's digest and refuse a different one for exact replay.
2. Run it in `WasmHost::headless` with plugins served from the tape: every plugin import returns what the trace recorded, in order. A request the trace does not have, or a commit whose tree digest differs, ends the replay as `Diverged { step, expected, found }`.
3. Report `Reproduced { step, outcome }` when the same failure happens at the same step, `Diverged`, or `NotReproduced` when the tape ends cleanly.
4. `--until <step>` stops before a step and returns the element tree there (the devtools `Snapshot` shape, from `NativeSurface::devtools_tree`). Stepping backwards is replaying to an earlier step: cheap, because it is deterministic.
5. **Instrumented replay** feeds the same tape to a guest built with `devtools` from the trace's source revision. The devtools plugin's calls are answered locally and never matched against the tape, so the named state, route, queries, forms, and reactive graph appear at every step. Divergence checking still applies, which is what keeps this honest.
6. **Hypotheses.** A redacted input replays as its placeholder. When replay diverges there, an agent can supply a value (`--set <step>=<json>`) and try again.

## Privacy and security

- **Off in production by default.** `[trace]` in `leptoskit.toml` turns it on, with a sample rate, a size cap, the public key, the plugin policy, and an optional upload endpoint. `leptoskit dev` records every native guest locally, unsealed, into `.leptoskit/traces/`.
- **Redaction at record time.** Text a person types replays as a placeholder of the same length and character classes (`Jo3!` → `Aa0!`), so length and format bugs still reproduce. Secure text (`TextInput::secure`, passwords) becomes a fixed-length placeholder. Each plugin has a policy: `record` (replies as they are), `shape` (length and status, zero-filled), or `omit`. Sensitive plugins (secure store, contacts, location, health, passkeys, local authentication, crypto, clipboard, camera, image and document pickers, SMS, calendar, media library) default to `shape`; HTTP defaults to `shape` except for hosts the config allows; the clock, timers, device, and network status default to `record`.
- **Sealed.** Production traces are encrypted to the project's X25519 public key (an ephemeral key, HKDF-SHA256, XChaCha20-Poly1305, the header as associated data) before they are written. The private key never ships in an app. `leptoskit debug trace keygen` makes the pair; the CLI and MCP read the private key from `LEPTOSKIT_TRACE_KEY` or a file, so it works under Monosecret.
- **Consent.** `leptoskit::trace::set_consent(bool)` lets an app ask its users; without consent nothing is written.
- **Bounded on the device.** A few traces at most, oldest dropped, uploaded on the next launch when an endpoint is configured.

## Surviving a process crash

A trap is caught, so the host writes the trace there. A crash in Swift, Kotlin, or the host's Rust kills the process with the tape in memory. So in production the recorder spills sealed chunks to an append-only file on a background thread, and the next launch turns an unfinished file into a `ProcessDied` trace. Replay may not reproduce a host crash, since the guest did nothing wrong, and says so.

## For agents

The CLI (`crates/leptoskit_cli/src/debug.rs`) and `leptoskit mcp` gain the same operations:

| CLI                                             | MCP               | What                                                                                            |
| ----------------------------------------------- | ----------------- | ----------------------------------------------------------------------------------------------- |
| `lk debug traces`                               | `trace_list`      | Local traces and pulled ones                                                                    |
| `lk debug trace show <trace>`                   | `trace_show`      | Outcome, panic location, versions, last inputs named by node and source line, logs, breadcrumbs |
| `lk debug replay <trace>`                       | `trace_replay`    | Reproduced, diverged, or not                                                                    |
| `lk debug replay <trace> --until <n> [--state]` | `trace_inspect`   | The tree, and with `--instrument` the state, before step `n`                                    |
| `lk debug replay <trace> --emit-test <path>`    | `trace_emit_test` | A regression test that replays the trace                                                        |
| `lk debug replay <trace> --serve`               | —                 | Opens the replay in the debugger with a timeline                                                |
| `lk debug traces pull`                          | —                 | Fetches traces from the configured endpoint                                                     |

The `leptoskit` skill gains a "Debug a crash from a trace" workflow: show, replay, confirm it reproduces, inspect the steps before it, fix, and leave the emitted regression test behind.

## The debugger

- **Replay sessions in the hub.** `POST /api/traces` loads a trace and opens a session on the `replay` platform. A `Seek { step }` command replays to a step and sends a snapshot, so every existing panel works on a replay.
- **New panels:** a timeline (inputs, commits, and the failure, with a scrubber), the failure (message, location with "open in editor", the reactive trail), logs, and the reactive graph, which the protocol already carries (`ReactiveGraphSnapshot`).
- **`leptoskit debug serve`** runs the hub on its own, for traces and for debug builds started outside `leptoskit dev`.
- **The desktop debugger** is the same `devtools/` app built for macOS, Linux, and Windows, which opens a trace file and talks to a hub.
- **The browser panel** already frames the hub's page, so it gains everything above; it also accepts a dropped trace.

## Phases and pull requests

1. `feat(trace)`: `leptoskit_trace`, recording in `WasmHost`, guest panic info, exact replay with divergence, and tests that crash a fixture guest after a sequence of inputs and reproduce it. This plan.
2. `feat(cli)`: `lk debug trace`, `lk debug replay` (with `--until` and `--emit-test`), the MCP tools, `leptoskit dev` recording native guests into `.leptoskit/traces/`, and the skill.
3. `feat(trace)`: production capture: `[trace]`, redaction policies, sealing, consent, spilling, upload, and `traces pull`.
4. `feat(devtools)`: replay sessions in the hub, the timeline, failure, logs, and reactive graph panels, `debug serve`, and instrumented replay.
5. `feat(devtools)`: the desktop debugger, and traces dropped on the browser panel.
6. `feat(trace)`: semantic traces on the web: the web agent records events by match key, server call responses, and the clock, and replays them on a headless guest.

## Later

- Memory checkpoints, so a long session replays from the last checkpoint instead of from the start.
- Bisecting a regression across code push releases with one trace.
- Attaching to a debug build started outside `leptoskit dev` by probing the default hub port.
