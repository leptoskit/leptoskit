# Replaying crashes with traces

An app crashes on a tester's phone after three taps and a background reply, and works every time you try it locally. Runtime logs give you the final panic line, and [DevTools](26-devtools.md) only inspects a live session running under `leptoskit dev` — neither lets you rerun yesterday's crash step by step to see what the screen looked like right before it failed.

On native platforms, your interface runs inside an interpreter as a deterministic Wasm guest. Recording every input that crosses the host boundary — viewport changes, clock readings, user events, and plugin replies — into a `.lktrace` file lets `leptoskit debug` replay the exact same guest binary headlessly on any machine, reproduce the exact same panic, and inspect the element tree before any step.

## Inspecting and replaying a trace

Traces live in `.leptoskit/traces/<id>.lktrace`, with matching guest binaries cached by SHA-256 digest under `.leptoskit/traces/guests/<sha256>.wasm`.

List the traces in your project, inspect one, replay it to confirm it reproduces, and inspect the element tree before the triggering step:

```sh
# 1. List recorded traces (newest first)
leptoskit debug traces

# 2. Read the outcome, header metadata, observation counts, and last 20 inputs
leptoskit debug trace show 1750000000000-notes-ios

# 3. Replay headlessly to confirm the crash reproduces deterministically
leptoskit debug replay 1750000000000-notes-ios

# 4. Inspect the element tree right before step 14
leptoskit debug replay 1750000000000-notes-ios --until 14 --depth 4
```

`leptoskit debug trace show` prints the outcome (including any panic message and `file:line:column`), header fields (app, version, platform, guest SHA-256 digest, source revision, ABI version, redaction policy, and truncation status), observation counts, and the trailing inputs in plain words. When the matching guest binary is cached in `.leptoskit/traces/guests/`, event inputs are resolved to the element they hit (kind, text or label, component, and source location); otherwise they show the wire node id.

`leptoskit debug replay` verifies that the guest binary's SHA-256 digest matches the trace header and prints one of three outcomes:

| Outcome         | What it means                                                              |
| --------------- | -------------------------------------------------------------------------- |
| `Reproduced`    | The guest hit the recorded failure at the same tape step and location.     |
| `Diverged`      | The guest's commits or plugin requests stopped matching the recorded tape. |
| `NotReproduced` | The tape finished cleanly (or stopped at `--until <step>`).                |

Add `--guest <path>` when the guest `.wasm` is not cached in `.leptoskit/traces/guests/`. If the file's SHA-256 digest does not match the trace, `leptoskit debug replay` refuses it and prints both digests. Pass `--json` to any of `traces`, `trace show`, or `replay` for machine-readable output, and `--inputs N` on `trace show` to change how many trailing inputs are printed.

Coding agents connected to `lk mcp serve` or `lk mcp http` have the same offline replay workflow:

<!-- {=mcpTraceTools} -->

| Tool            | CLI equivalent                           | What it does                                                                                                                |
| --------------- | ---------------------------------------- | --------------------------------------------------------------------------------------------------------------------------- |
| `trace_list`    | `lk debug traces`                        | Lists recorded `.lktrace` crash and session files with target, timestamp, and error summary                                 |
| `trace_show`    | `lk debug trace show <trace>`            | Shows trace metadata, outcome, observation counts, and trailing inputs in plain words                                       |
| `trace_replay`  | `lk debug replay <trace>`                | Deterministically replays a sealed `.lktrace` against a Wasm guest and reports `Reproduced`, `Diverged`, or `NotReproduced` |
| `trace_inspect` | `lk debug replay <trace> --until <step>` | Replays up to before a tape step and prints the committed element tree at that moment                                       |

<!-- {/mcpTraceTools} -->

## Platform coverage

Exact deterministic replay works for every native Wasm guest target: **iOS**, **Android**, **macOS**, **Windows**, **Linux**, **HarmonyOS** (experimental), and **Wear OS / watchOS** (experimental).

**Web** and **the terminal** do not produce or replay `.lktrace` files yet: web interfaces compile to browser JavaScript/WebAssembly rather than running inside the native Wasm interpreter, and terminal interfaces run natively in Rust. On the web, inspect live sessions with [DevTools](26-devtools.md) and browser developer tools; on every platform, check [runtime logs](37-reading-logs.md) for failure records.
