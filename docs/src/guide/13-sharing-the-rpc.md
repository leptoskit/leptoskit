# Sharing the RPC: clients for any language

A leptoskit server function is already an RPC with a route, an encoding, and a typed payload.

This chapter is about **publishing** that RPC: marking which functions are part of it, and generating typed clients — TypeScript, Python, Go, Rust, Dart, and a command line — directly from the codebase, docs included. Nothing new is served: the generated clients call the same routes the app itself uses.

```text
the app's #[api] functions
↓
spec (routes, schemas, docs)
├─ → OpenAPI
└─ → leptoskit rpc generate
    ├─ → TypeScript (fetch)
    ├─ → Python (stdlib, httpx)
    ├─ → Go (net/http)
    ├─ → Rust crate (reqwest)
    ├─ → Dart (package:http)
    ├─ → CLI (one per function)
    └─ → openapi.json, .yaml
```

`leptoskit rpc generate` writes a typed client in each language, and every client also watches queries, sends mutations and joins channels over the live socket.

[`examples/harbor`](https://github.com/leptoskit/leptoskit/tree/main/examples/harbor) publishes three server functions this way and commits the TypeScript client `leptoskit rpc generate` writes for them; its tests fail when the client falls behind the code.

This page publishes functions, exports their spec and checks it. The larger parts have pages of their own:

- [Queries and mutations](sharing-the-rpc/queries-and-mutations.md): functions that native apps and other clients call by name, with their context, refusals, limits, caching and calls that run once.
- [Generating clients](sharing-the-rpc/clients.md): typed clients in TypeScript, Python, Go, Rust and Dart, a command line, and OpenAPI.
- [Live updates in generated clients](sharing-the-rpc/live-updates.md): the live socket from each language: watched queries, channels and presence.
- [How the wire protocol is spoken](sharing-the-rpc/wire.md): the encodings each generated client reproduces, binary included.
- [RPCs beside plain Axum routers](sharing-the-rpc/axum-routers.md): keeping webhooks and other machine endpoints out of the published RPC.

## In a new app

A new app publishes its RPC from the start. Its backend's `health` check is an `#[api]` server function at `GET /api/health`. With `--db` or `--auth`, the app's `_shared` crate also declares a `notes` query and an `add_note` mutation, which the browser, the native apps, and the server all call by name. Any program can then use them, written in any language the generators support, without this repository or a Rust toolchain:

```sh
leptoskit new notes --db sqlite
cd notes
leptoskit db migration create init
leptoskit rpc generate --target typescript --out ../notes-client
leptoskit dev
```

`rpc generate` builds the server and asks it for the spec, and the server answers before it reads its configuration, opens the database, or loads sign-in's keys, so the export needs none of them. In `../notes-client`, next to the generated `index.ts`, a script that runs under Node 22 or newer, or Deno:

```ts
import { Client } from "./index.ts";

const api = new Client({ serverUrl: "http://127.0.0.1:3000" });

// Called with the notes now, and again whenever a write changes them.
const stop = api.notes.subscribe((notes) => {
	console.log(notes.map((note) => note.body));
});

// Resolves once the subscription above shows the new note.
await api.addNote.live({ body: "Milk" });
```

When the server restarts, the client reconnects, subscribes again, and receives what changed while it was away. With `--auth`, each call runs as whoever signed in, and each person only sees their own notes: give the client the person's access token, as an `Authorization: Bearer …` entry in `headers` for calls and as `live: { token }` for the socket. A failed call rejects with an `FnError` carrying the status: `400` for an empty note, `401` before sign-in.

## Publishing functions

Add `leptoskit_rpc` to the app, and enable its `ssr` feature from the app's own `ssr` feature so the server build registers the descriptions:

```toml
[dependencies]
leptoskit_rpc = "0.6.0"
schemars = "1"

[features]
ssr = ["leptoskit/ssr", "leptoskit_rpc/ssr"]
```

If the app reaches `leptoskit_rpc` through the `leptoskit` crate instead, enable `rpc` for the client side and `rpc-ssr` from the `ssr` feature, which also turns on the server-side registration and the `leptoskit::rpc::spec` module, and write `#[api(crate = "leptoskit::rpc")]`. `rpc-axum` adds the OpenAPI router described below.

```toml
[dependencies]
leptoskit = { version = "0.6.0", features = ["rpc"] }

[features]
ssr = ["leptoskit/server", "leptoskit/rpc-ssr"]
```

Then put `#[api]` above `#[server]`. Every argument type and the `Ok` type of the return value must implement `schemars::JsonSchema` — one derive next to `Serialize`/`Deserialize`:

```rust
use leptoskit::rpc::api;
use leptoskit::rpc::server_fn::ServerFnError;
use leptoskit::rpc::server_fn::server;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;

/// One todo item.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
pub struct Todo {
	/// The identifier.
	pub id: u64,
	/// What to do.
	pub title: String,
	/// Free-form labels.
	#[serde(default)]
	pub tags: Vec<String>,
}

/// Lists todos.
///
/// # Arguments
///
/// * `filter` - Which todos to list.
/// * `limit` - How many to return.
#[api(tag = "todos")]
#[server]
pub async fn list_todos(
	filter: TodoFilter,
	limit: Option<u32>,
) -> Result<Vec<Todo>, ServerFnError> {
	// ...
}

/// Flushes caches. Callable, just not publicized.
#[api(internal)]
#[server]
pub async fn flush_caches() -> Result<(), ServerFnError> {
	// ...
}

/// A plain server function: private to the app, invisible to clients.
#[server]
pub async fn track_click(id: u64) -> Result<(), ServerFnError> {
	// ...
}
```

What `#[api]` does:

- **Stable routes.** Unless `#[server]` sets an `endpoint`, the route becomes `/api/<name>`: the function name, or the `#[api(name = "...")]` you gave it. The default `#[server]` endpoint embeds a hash of the absolute path of the crate, which changes between checkouts — fine for an app calling itself, useless for a published client.
- **One route per function.** Two functions named `list` in different modules would both answer `/api/list`, and the router would quietly bind only one of them. `export_if_requested`, which `main` calls first, checks every start: when two functions share a name or a route, the server exits with the pair instead of starting, and exporting the spec fails the same way. Give one of them its own `#[api(name = "...")]`, which renames the operation and moves its route with it.
- **Descriptions**, registered under the `ssr` feature: the route, the encodings, the doc comment, deprecation, tags, and a JSON Schema (via [`schemars`](https://docs.rs/schemars)) for every argument and the return value, honoring `serde` attributes exactly. Argument attributes `#[server(default)]` and `#[server(rename = "...")]` are honored, and `#[server(skip)]` arguments, which the server never reads, are left out of the clients.
- **Docs on everything.** The doc comment travels with the function into every generated client. Each argument is documented by its own doc comment, or else by its entry in the `# Arguments` section — rustdoc's own convention, `*`name`- description` lines, which may wrap — in `--help` texts, parameter doc comments, docstrings, and the OpenAPI descriptions. Property docs on the types (the `/// The identifier.` above) land on the generated model fields.
- **`internal` means unpublicized, not private.** An internal function is still callable — everything on the internet is — it is simply left out of generated clients and the OpenAPI document unless `--include-internal` is passed.

Options: `internal`, `name = "..."` (the operation name and the route, when the function name is taken; letters, digits, `_`, and `-`), `tag = "..."` (repeatable), and `crate = "..."` (the path to `leptoskit_rpc` when it is reached through the `leptoskit` crate: `crate = "leptoskit::rpc"`).

`#[api]` refuses, at compile time and pointing at the cause, what no generated client could call:

- websocket protocols (`protocol = Websocket<...>`), streaming encodings (`Streaming`, `StreamingText`, as `input`, `output`, or inside `protocol = Http<...>`), and multipart forms (`MultipartFormData`). These have no single JSON request and response. An `Http<Input, Output>` protocol of ordinary encodings is fine;
- `#[server(flatten)]` arguments, whose fields travel at the top level of the request, where generated clients would nest them under the argument. Pass the fields as separate arguments, or the struct as one named argument;
- the positional form without its fourth argument, `#[server(Name, "/api")]`, whose route would keep the checkout hash. Add the endpoint, `#[server(Name, "/api", "Url", "name")]`, or use the named form;
- functions named with a raw identifier such as `r#type`, which the server macro cannot generate. Rename the function and keep the published name with `#[api(name = "type")]`. Raw argument names are fine and go on the wire without the `r#`.

Encodings that compile but that generated clients cannot build or decode, such as CBOR, are published and then skipped by the generators, as described under [generating clients](sharing-the-rpc/clients.md).

## Exporting the spec

The spec comes from the server binary itself, so it always matches the code that was just compiled. Call `export_if_requested` first thing in `main`:

```rust
#[cfg(feature = "ssr")]
#[tokio::main]
async fn main() {
	leptoskit_rpc::spec::export_if_requested();
	// ...mount the app and serve as usual
}
```

When the `LEPTOSKIT_RPC_SPEC_OUT` environment variable is unset it checks that no two functions share a name or a route, then returns. When `leptoskit rpc` sets it, the spec is written there and the process exits before anything binds a port. Title, version, description, and servers come from `leptoskit.toml`; `export_if_requested_with` takes them from code instead.

```bash
leptoskit rpc list                     # name, route, summary per published function
leptoskit rpc spec --format openapi    # the OpenAPI 3.1 document (also openapi-yaml, json)
leptoskit rpc spec --include-internal  # the team's view
```

Every `leptoskit rpc` command accepts `--from <file-or-url>` to use a saved spec instead of building and running the server. The spec is also a document the server can serve: with the `axum` feature, `leptoskit_rpc::spec::openapi_router(&options)?` answers `openapi.json` and `openapi.yaml` wherever it is nested, for Swagger UI, Redoc, or any OpenAPI toolchain.

One thing to know: descriptions register when the crate that defines them is linked into the binary. Every real server binary uses its app library (it mounts the app), so this holds in practice; a `main` that references nothing from the library would export an empty spec, and the CLI says so.

## Configuring

Names, directories, and exclusions live under `[rpc]` in `leptoskit.toml`:

```toml
[rpc]
title = "Todos RPC" # defaults to "<app.name> RPC"
description = "The todo backend."
servers = [
	"https://api.todos.example",
] # the first is the clients' default origin
exclude = ["debug_*"] # name globs left out of everything generated
include_internal = false # true for an internal package

[[rpc.targets]] # what `leptoskit rpc generate` writes by default
language = "typescript"
package = "@acme/todos"

[[rpc.targets]]
language = "python"
package = "todos-api"

[[rpc.targets]]
language = "openapi"
out = "docs/openapi"
```

The generated app serves the operations at `path` (`/rpc` by default, with JSON routes also available on `/api`) and the live socket at `live_path`. Unset, the socket stays at `/live`; set `path` without `live_path`, and the socket follows the operations at `{path}/live`. The spec export carries both mounts, so generated clients call the operations and open the socket where the app serves them. The app's own client follows them too: `leptoskit dev` and `leptoskit build` compile the browser and native clients with the configured mounts, and `ClientConfig::rpc_path` and `live_path` name them by hand when a build doesn't go through the CLI. A service's operations keep the default mounts under the service's prefix: `[rpc].path` moves the app's own. For example:

```toml
[rpc]
path = "/api/v2" # POST /api/v2/<op>
live_path = "/ws" # the live socket; omit it for /api/v2/live
```

## Errors

Every client classifies failures the way `leptoskit_rpc::FnError` does, parsed from the server's `Kind|message` error text:

| `ServerFnError` variant                             | kind      | retryable |
| --------------------------------------------------- | --------- | --------- |
| `Request`                                           | `network` | yes       |
| `ServerError`, `MiddlewareError`, `WrappedServerFn` | `server`  | no        |
| `Args`, `MissingArg`                                | `invalid` | no        |
| `Deserialization`, `Serialization`                  | `decode`  | no        |
| `Refused`                                           | `refused` | no        |
| anything else                                       | `other`   | no        |

Only `network` failures are retryable: the request never got an answer. A `server` error is final, because a function reports a refusal such as "not found" (`ServerFnError::new`) the same way as an outage.

A `refused` error is an operation [saying no with a reason](sharing-the-rpc/queries-and-mutations.md#saying-no-with-a-reason). It carries the reason's code and, for a rate limit, how long to wait. The wait is also in the response's `Retry-After` header.

| Language   | Where the code and the wait are                                                       |
| ---------- | ------------------------------------------------------------------------------------- |
| Rust       | `Error::Refused { status, code, message, retry_after }`, the wait as a `Duration`     |
| TypeScript | `error.code` and `error.retryAfter`, in seconds                                       |
| Dart       | `error.code` and `error.retryAfter`, a `Duration`                                     |
| Go         | `err.Code` and `err.RetryAfter`, a `time.Duration` that is zero when there is no wait |
| Python     | `error.code` and `error.retry_after`, in seconds                                      |

Over the live connection, each language's `LiveError` exposes the same `code` and `retryAfter` / `retry_after` fields alongside its `status`.

Custom error types are not described yet. A server function whose error type is its own, rather than `ServerFnError`, sends errors in that type's encoding: the OpenAPI document marks them `x-leptoskit-error-encoding: custom` with no schema, and every generated client reports them as `other`, with the raw body in its `raw` field (`Error::Fn`'s message in Rust) for you to decode.

## Checking compatibility

Installed apps and published SDKs are a wire contract. Record the published spec before a release:

```bash
leptoskit rpc spec --out rpc.json
```

Then, in CI, compare the next revision with it:

```bash
leptoskit rpc check --against rpc.json
```

It checks the HTTP and live contracts used by browser, native, and generated clients. It fails on removed functions or channels; changed routes, operation kinds, request/response/error encodings, or live paths; changed argument, result, message, or presence schemas; removed arguments; new required arguments; arguments becoming required; and new OAuth scopes. It follows named schemas, including recursive types, so changing a type behind the same `$ref` is checked too. Channel join field order matters because it determines the room key.

The comparison is conservative: any schema change needs review, even if some clients could accept it. Missing or external references and dynamic reference resolution also need review. Documentation on operations can change, and new operations or optional arguments can be added. The check compares declarations; it cannot prove that handler behavior, authorization rules, or runtime versions remain compatible. Use `rpc generate --strict` separately to check each target language's schema support.

Keep the previous published spec as the baseline. Current `rpc.exclude` settings affect the new contract and cannot hide a removal from the baseline. Internal operations are included only with `--include-internal`. Fix the break or give the operation a new name, and keep the old one as a deprecated alias until installed clients have moved on. Changing the spec's version label alone does not preserve their contract.

`--from` reads the current spec from a file or URL instead of building the server, so the check runs without a toolchain.

### Checking every supported client generation

When more than one client protocol generation is still installed, checking one baseline is not enough: a change can be compatible with the newest client and still break the oldest. Describe the still-supported generations in a supported-client manifest and pass it with `--manifest`:

```json
{
	"leptoskit_rpc_clients": 1,
	"protocol_minimum": 1,
	"current_protocol": 3,
	"generations": [
		{ "protocol": 1, "status": "supported", "baseline": "rpc/v1.json" },
		{
			"protocol": 2,
			"status": "deprecated",
			"baseline": "rpc/v2.json",
			"deprecated_in_protocol": 3
		},
		{ "protocol": 3, "status": "current", "baseline": "rpc/current.json" }
	]
}
```

```bash
leptoskit rpc check --manifest rpc-clients.json --from current.json
```

The manifest is JSON with a version marker and no unknown fields. It stays beside the baselines and is read only by `rpc check`; it adds no metadata to the exported spec or the server runtime. `protocol_minimum` is the explicit oldest still-supported client protocol generation. Every generation from 1 through `current_protocol` must be listed, without gaps or duplicates. Every `current`, `supported`, and `deprecated` generation has a frozen baseline path relative to the manifest's directory, and the check loads and compares every one of them with the same conservative comparison. Baseline paths must stay inside the manifest's directory and name distinct regular files: absolute paths, `..`, symlink files, symlinked directories that escape the manifest directory, devices, and aliases that normalize or resolve to the same file (including `./` spellings) are rejected. Normal subdirectories are allowed. That includes the current generation: a deployment with only protocol 1 still fails when its shipped baseline changes, and an operation shipped in the current generation cannot break unnoticed for clients already using it. A break is reported with its protocol generation and baseline, including the oldest supported client.

Create the first manifest and its current baseline outside the check, before the first release, for example by running `leptoskit rpc spec --out rpc/current.json` and committing that file with the manifest. `rpc check` never creates or refreshes a baseline; changing the baseline is a separate, reviewable release step.

Treat the manifest and its frozen baselines as trusted, protected release inputs: keep them behind code review and branch protection, and do not let untrusted changes replace a baseline to make a breaking change pass. `rpc check` only reads the manifest and baselines and never writes them.

Protocol generation numbers belong to the RPC contract, not to native app releases or code-push bundle versions. Many native and bundle versions can speak the same protocol generation, so the manifest keeps protocol generations separate: use the generation numbers you assign to the RPC protocol, never an app version or bundle version, in `protocol`, `protocol_minimum`, `current_protocol`, `deprecated_in_protocol`, or `retired_in_protocol`.

Retiring a generation is explicit and staged:

1. Mark it `deprecated` with `deprecated_in_protocol` set to a later protocol generation (`protocol < deprecated_in_protocol <= current_protocol`). Keep its `baseline`: deprecated clients are still checked.
2. Later, after at least one protocol generation has passed, mark it `retired` with both `deprecated_in_protocol` and `retired_in_protocol` (`protocol < deprecated_in_protocol < retired_in_protocol <= current_protocol`), remove its `baseline`, and raise `protocol_minimum` past it. Retired entries stay in the manifest so dropping one creates a missing-generation error; their baseline files are no longer read.

For example, to retire protocol 1 after it was deprecated in protocol 2:

```json
{
	"protocol_minimum": 2,
	"generations": [
		{
			"protocol": 1,
			"status": "retired",
			"deprecated_in_protocol": 2,
			"retired_in_protocol": 3
		},
		{ "protocol": 2, "status": "supported", "baseline": "rpc/v2.json" },
		{ "protocol": 3, "status": "current", "baseline": "rpc/current.json" }
	]
}
```

The check rejects an invalid manifest or baseline instead of skipping it: a missing or malformed baseline, a missing protocol generation or gap, a duplicate protocol or baseline, a still-supported generation below `protocol_minimum`, a retired generation without staged deprecation, a retired generation at or above `protocol_minimum`, a retired entry that still lists a baseline, an unknown field or version marker, or an unknown status. A missing baseline file for any `current`, `supported`, or `deprecated` generation fails the check. `--against` remains available for a single baseline; `--manifest` and `--against` cannot be combined.
