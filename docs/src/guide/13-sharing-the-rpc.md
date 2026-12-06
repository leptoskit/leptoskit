# Sharing the RPC: clients for any language

A leptos server function is already an RPC with a route, an encoding, and a typed payload. This chapter is about **publishing** that RPC: marking which functions are part of it, and generating typed clients — TypeScript, Python, Go, Rust, Dart, and a command line — directly from the codebase, docs included. Nothing new is served: the generated clients call the same routes the app itself uses.

```text
app crate ── #[api] #[server] fns ──► spec (routes, schemas, docs) ──► OpenAPI
                                            │
                                            └─► leptoskit rpc generate
                                                ├─► TypeScript client (fetch)
                                                ├─► Python client (stdlib + optional httpx)
                                                ├─► Go client (net/http)
                                                ├─► Rust client crate (reqwest)
                                                ├─► Dart client (package:http)
                                                ├─► CLI (one command per function)
                                                │   (every client also watches queries,
                                                │    sends mutations, and joins channels
                                                │    over the live socket)
                                                └─► openapi.json / openapi.yaml
```

[`examples/harbor`](https://github.com/leptoskit/leptoskit/tree/main/examples/harbor) publishes three server functions this way and commits the TypeScript client `leptoskit rpc generate` writes for them; its tests fail when the client falls behind the code.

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
leptoskit_rpc = "0.1"
schemars = "1"

[features]
ssr = ["leptos/ssr", "leptoskit_rpc/ssr", "dep:leptos_axum"]
```

If the app reaches `leptoskit_rpc` through the `leptoskit` crate instead, enable `rpc` for the client side and `rpc-ssr` from the `ssr` feature, which also turns on the server-side registration and the `leptoskit::rpc::spec` module, and write `#[api(crate = "leptoskit::rpc")]`. `rpc-axum` adds the OpenAPI router described below.

```toml
[dependencies]
leptoskit = { version = "0.1", features = ["rpc"] }

[features]
ssr = ["leptos/ssr", "leptoskit/rpc-ssr", "dep:leptos_axum"]
```

Then put `#[api]` above `#[server]`. Every argument type and the `Ok` type of the return value must implement `schemars::JsonSchema` — one derive next to `Serialize`/`Deserialize`:

```rust
use leptos::prelude::*;
use leptoskit_rpc::api;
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
- **One route per function.** Two functions named `list` in different modules would both answer `/api/list`, and leptos would quietly run only one of them. `export_if_requested`, which `main` calls first, checks every start: when two functions share a name or a route, the server exits with the pair instead of starting, and exporting the spec fails the same way. Give one of them its own `#[api(name = "...")]`, which renames the operation and moves its route with it.
- **Descriptions**, registered under the `ssr` feature: the route, the encodings, the doc comment, deprecation, tags, and a JSON Schema (via [`schemars`](https://docs.rs/schemars)) for every argument and the return value, honoring `serde` attributes exactly. Argument attributes `#[server(default)]` and `#[server(rename = "...")]` are honored, and `#[server(skip)]` arguments, which the server never reads, are left out of the clients.
- **Docs on everything.** The doc comment travels with the function into every generated client. Each argument is documented by its own doc comment, or else by its entry in the `# Arguments` section — rustdoc's own convention, `*`name`- description` lines, which may wrap — in `--help` texts, parameter doc comments, docstrings, and the OpenAPI descriptions. Property docs on the types (the `/// The identifier.` above) land on the generated model fields.
- **`internal` means unpublicized, not private.** An internal function is still callable — everything on the internet is — it is simply left out of generated clients and the OpenAPI document unless `--include-internal` is passed.

Options: `internal`, `name = "..."` (the operation name and the route, when the function name is taken; letters, digits, `_`, and `-`), `tag = "..."` (repeatable), and `crate = "..."` (the path to `leptoskit_rpc` when it is reached through the `leptoskit` crate: `crate = "leptoskit::rpc"`).

`#[api]` refuses, at compile time and pointing at the cause, what no generated client could call:

- websocket protocols (`protocol = Websocket<...>`), streaming encodings (`Streaming`, `StreamingText`, as `input`, `output`, or inside `protocol = Http<...>`), and multipart forms (`MultipartFormData`). These have no single JSON request and response. An `Http<Input, Output>` protocol of ordinary encodings is fine;
- `#[server(flatten)]` arguments, whose fields travel at the top level of the request, where generated clients would nest them under the argument. Pass the fields as separate arguments, or the struct as one named argument;
- the positional form without its fourth argument, `#[server(Name, "/api")]`, whose route would keep the checkout hash. Add the endpoint, `#[server(Name, "/api", "Url", "name")]`, or use the named form;
- functions named with a raw identifier such as `r#type`, which leptos cannot generate. Rename the function and keep the published name with `#[api(name = "type")]`. Raw argument names are fine and go on the wire without the `r#`.

Encodings that compile but that generated clients cannot build or decode, such as CBOR, are published and then skipped by the generators, as described under [generating clients](#generating-clients).

## Queries and mutations

A leptos `#[server]` function only exists where leptos does. A native app runs its interface as a Wasm guest with no server functions in it, so on iOS, Android, macOS, Windows, Linux, and HarmonyOS a screen can't call one the way a browser page does. Queries and mutations are operations that every platform calls the same way: by name, with their arguments as one value.

```rust
use leptoskit_rpc as rpc;

/// The caller's notes, newest first.
#[api(tag = "notes")]
#[rpc::query]
pub async fn notes(cx: &rpc::QueryCx, limit: u32) -> rpc::Result<Vec<PublicNote>> {
	let notes = Note::query()
		.order_by(|note| note.created_at.desc())
		.limit(u64::from(limit.min(100)))
		.all(cx.db())
		.await?;
	Ok(notes.into_iter().map(Into::into).collect())
}

/// Keeps a note for the signed-in person.
#[api(tag = "notes")]
#[rpc::mutation]
pub async fn add_note(cx: &rpc::MutationCx, title: String) -> rpc::Result<Id<Note>> {
	let me = cx.require::<auth::SignedIn>()?;
	if title.trim().is_empty() {
		return Err(rpc::Error::invalid("a note needs a title"));
	}
	let note = NewNote { owner: me.account, title }.insert(cx.tx()).await?;
	Ok(note.id)
}
```

Put this in the crate the app shares between its server and its screens. On every platform, each function becomes a struct of its arguments, named in `PascalCase`: `Notes { limit }` and `AddNote { title }`. Any screen sends one:

```rust
let latest = rpc::client::call(Notes { limit: 20 }).await?;
let id = rpc::client::call(AddNote { title: "Milk".into() }).await?;
```

### What each platform does

| Where                                                       | What `call` does                                                                                                                                                     |
| ----------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| The web                                                     | A same-origin `fetch` to `POST /api/<name>`, which carries the session cookie                                                                                        |
| iOS, Android, macOS, Windows, Linux, and HarmonyOS (guests) | The same request through the HTTP plugin, so add `"http"` to `[native] plugins` and the server to its allowed origins. Add `"crypto"` too (see below)                |
| The server, while it renders a page                         | Runs the operation in process, as the person whose request is being rendered, with no HTTP hop                                                                       |
| The terminal                                                | In process, when the terminal build includes the server (`server` and a database). A terminal app that is only a client of a remote server can't call operations yet |

A guest build contains the argument structs and the client, and nothing else: the bodies, and every database type they use, exist only in the server build.

### The context

The first argument is the context, and the body can only do what its context allows:

- **`QueryCx`** reads. `cx.db()` is the database as the caller: their access policies apply to every row, and it has no write methods, so a query that tries to write doesn't compile.
- **`MutationCx`** writes in one transaction, `cx.tx()`, as the caller. On Postgres the transaction is `SERIALIZABLE`; SQLite runs one writer at a time, so it already is. When another transaction gets in its way, the whole body runs again, up to five more times, or `#[rpc::mutation(retries = N)]`. So a mutation must not reach the outside world itself: `cx.after_commit(async move { … })` runs work, such as sending an email, once the transaction has committed.
- Both have `cx.get::<T>()` and `cx.require::<T>()`, which read what policies read, such as the signed-in person. `require` fails with `rpc::Error::Unauthorized` when it isn't there.

A body returns `rpc::Result<T>`. `?` on a database error turns a missing row into `NotFound`, a policy's refusal into `Forbidden`, a broken rule into `Invalid`, and anything else into a `Server` error that says nothing about the database.

### Saying no with a reason

A screen often has to say why something didn't happen, and what to do about it: "wait 30 seconds", "your notebook is full, delete a note", "your session ended, sign in again". The message alone is not enough for that, because the screen would have to compare sentences, and the sentence changes when someone rewords it. So an operation can refuse with a code, a short name that stays the same:

```rust
#[rpc::mutation]
pub async fn add_note(cx: &rpc::MutationCx, title: String) -> rpc::Result<Id<Note>> {
	let me = cx.require::<auth::SignedIn>()?;
	if let Some(wait) = too_soon(cx, &me).await? {
		// 429, with a `Retry-After` header.
		return Err(rpc::Error::rate_limited(wait));
	}
	if count_notes(cx, &me).await? >= 50 {
		// 409, with a code this app chose.
		return Err(rpc::Error::refused("notes_full", "Your notebook is full"));
	}
	// …
}
```

The caller gets `FnError::Refused`, with the status, the code, the message, and how long to wait when the server said:

```rust
let notice = RwSignal::new(String::new());

let save = move |title: String| async move {
	match rpc::client::call(AddNote { title }).await {
		Ok(_) => notice.set(String::new()),
		Err(FnError::Refused { code, retry_after: Some(wait), .. }) if code == rpc::RATE_LIMITED => {
			notice.set(format!("Too fast. Try again in {} seconds.", wait.as_secs()));
		}
		Err(FnError::Refused { code, .. }) if code == "notes_full" => {
			notice.set("Your notebook is full. Delete a note to make room.".to_owned());
		}
		Err(error) => notice.set(error.message().to_owned()),
	}
};

Text(move || notice.get()).role(Role::Status)
```

`error.code()` and `error.retry_after()` read the same two values without a `match`.

- **`rpc::Error::rate_limited(wait)`** answers `429`. Its code is `rate_limited` (`rpc::RATE_LIMITED`). The wait is sent in whole seconds, rounded up, so a caller never comes back early.
- **`rpc::Error::refused(code, message)`** answers `409`. For another status, build the variant: `rpc::Error::Refused { code, message, status: 401 }`. Only a rate limit carries a wait.
- A code is part of your API once a client matches on it, so keep it stable and change the message freely.
- A refusal is never retried.

This works the same on every platform and over every way an operation is called: a plain call, a live mutation or subscription over the socket, and a stream. Sign-in refusals (`leptoskit_auth::ErrorResponse`) have the same three parts, `error`, `message`, and `retry_after`, so both read alike. The generated clients for other languages carry the code and the wait too; see [Errors](#errors).

An app built before this release reads a refusal as an `other` error whose text is the raw `Refused|{…}` body, so release the server after the clients that call it, or keep using plain errors for operations old clients still call.

### Serving them

The server merges one router, which answers `POST /api/<name>` for every query and mutation. With [sign-in](23-sign-in.md), each runs as the signed-in person:

```rust
let rpc = leptoskit::rpc::server::Server::new(db.clone()).identify(auth.clone());
let app = Router::new()
	.merge(rpc.router())
	.merge(auth.router())
	.layer(auth.layer());
```

Without `identify`, every caller is anonymous. Anything that implements `rpc::Identify`, such as an API-key check, can tell callers apart instead. Server code calls operations directly with `rpc::call(&db, AddNote { … })`: a mutation still gets its transaction and retries.

### Limiting how often, how long, and how much

Every query, mutation, and action you write is a public endpoint the moment the server is deployed. A script can call your search query a thousand times a second, send a 2 MiB note body, or ask for a report that takes a minute to build, and nothing in the operation's body stops it. The server can, before the body runs:

```rust
use leptoskit::rpc::server::{Rate, RateLimit, Server};

let rpc = Server::new(db.clone())
	.identify(auth.clone())
	// Where callers come from, when a proxy in front of the server says.
	.client_ip_header("fly-client-ip")
	// 120 calls a minute from an address nobody is signed in from, 600 for
	// someone signed in.
	.rate_limit(RateLimit::new());
```

`RateLimit::new()` lets a caller spend their whole allowance at once and then refills it evenly, so a page that makes a handful of calls never notices it and a script settles at two calls a second. A caller nobody signed in is counted by their address, with IPv6 counted by its /64, which is what one machine is usually given. Someone signed in is counted as themselves, so everyone behind one office network doesn't share an allowance. Change either with `.anonymous(Rate::per_minute(60))` and `.signed_in(Rate::per_second(20))`, and count every session of one person together with `.key(…)`. Your own [services](32-services.md), and the app calling them, aren't counted unless you say so with `.internal(…)`.

An operation that costs more than most says so where it is declared:

```rust
#[rpc::mutation(rate_limit = 5 / 1h, max_body = 16KiB)]
pub async fn send_invite(cx: &rpc::MutationCx, email: String) -> rpc::Result<()> { … }

#[rpc::query(timeout = 10s)]
pub async fn yearly_report(cx: &rpc::QueryCx, year: i32) -> rpc::Result<Report> { … }
```

| Option                | What it does                                                                                           | When it is refused                     |
| --------------------- | ------------------------------------------------------------------------------------------------------ | -------------------------------------- |
| `rate_limit = 5 / 1h` | Each caller may call this five times an hour, on top of the server's `RateLimit`, and even without one | `429`, code `rate_limited`, and a wait |
| `timeout = 10s`       | A call still running after ten seconds is stopped. A mutation's transaction rolls back                 | `504`, code `timed_out`                |
| `max_body = 16KiB`    | The arguments may be at most 16 KiB, in place of the server's `max_body`, 2 MiB unless you change it   | `413`, code `too_large`                |

Durations take `ms`, `s`, `m`, `h`, or `d`, and sizes `B`, `KiB`, or `MiB`. `Server::timeout(…)` and `Server::max_body(…)` set the defaults for every operation that doesn't set its own.

Each refusal reaches the client as `FnError::Refused` with its code, on every platform and in every generated client, so a screen handles it the way [Saying no with a reason](#saying-no-with-a-reason) shows. The limits apply to every call a client sends: `POST /rpc/<name>`, and the subscriptions, mutations, actions, and streams a [live connection](24-real-time.md) sends, each counted as one call. A live connection that goes over its allowance is answered for that one frame and stays open. Calls the server makes while it renders a page are already inside a request it counted, and aren't counted again.

For any other rule, write a guard. It sees the operation's name and kind, who is calling, and from where, and its error is the answer:

```rust
use leptoskit::rpc::server::{Call, Guard};

/// Only people who are signed in may call anything outside `public.*`.
struct SignedInOnly;

impl Guard for SignedInOnly {
	fn check<'a>(&'a self, call: &'a Call<'a>) -> BoxFuture<'a, rpc::Result<()>> {
		let allowed = call.name.starts_with("public.") || call.identity.caller.is_some();
		Box::pin(std::future::ready(if allowed {
			Ok(())
		} else {
			Err(rpc::Error::unauthorized("sign in first"))
		}))
	}
}

let rpc = Server::new(db).identify(auth).rate_limit(RateLimit::new()).guard(SignedInOnly);
```

The rate limit counts first, then guards run in the order you add them.

The counts live in the server's memory, so with three servers behind a load balancer a caller gets three times the allowance. To share one count, implement `RateStore` over Redis or your database and pass it with `RateLimit::new().store(…)`. Only use `client_ip_header` when your proxy always sets that header: without a proxy, a client can write any address it likes there.

### Calls that run once

On a phone, the commonest real-time bug is "did my send go through?": the request arrived, the answer was lost, and sending again saves it twice. A mutation called with an `Idempotency-Key` header runs once: the server keeps a receipt, and a repeat with the same key and arguments gets the first call's result back. A repeat with the same key and other arguments is refused with `409`. Each signed-in session's keys are its own.

The app's own client does this for you: every `call` of a mutation sends a fresh key, and sends the same key again when the network drops the answer. In a native app the key comes from the crypto plugin when the app has it, and is harder to guess. Receipts live in the `rpc` schema pack's `rpc.receipts` table, which joins your migrations once you add `leptoskit::db::packs!(leptoskit_rpc)` next to your tables. Delete old ones now and then with `rpc::server::receipts::prune`.

### Caching

`use_rpc_query` reads a query through `leptoskit_query`, cached by its arguments, shared by every screen that reads it, and carried from the server's render to the browser. `mutation_scope` is a `leptoskit_query` mutation, so an optimistic update is its `with_on_mutate`:

```rust
let notes = use_rpc_query(move || Notes { limit: 20 });
let add = use_mutation(mutation_scope::<AddNote>().with_on_success_async(|args| async move {
	args.client.invalidate_scope(&query_scope::<Notes>()).await;
}));
add.mutate(AddNote { title: "Milk".into() });
```

### Setting it up

Through the `leptoskit` crate, `rpc` adds the client, `web` and `guest` give it a way to reach the server, `server` serves operations and calls them in process while rendering, and `db-postgres` or `db-sqlite` runs them on the database. Write `#[rpc::query(crate = "leptoskit::rpc")]` and `#[api(crate = "leptoskit::rpc")]` when the app reaches `leptoskit_rpc` through `leptoskit`. With [sign-in](23-sign-in.md), its `client::configure` sets up this client too, so a native app's calls carry its access token; otherwise call `leptoskit::rpc::client::configure(ClientConfig::new().origin("https://notes.example"))` when a native app starts.

In a browser hydration entrypoint (`hydrate_body` or `hydrate_lazy`), `leptoskit_rpc::client::configure(ClientConfig::new())` may be called before mounting `App`: with the `web` feature on `wasm32`, `configure` initializes `leptoskit_reactive::Executor` with `wasm-bindgen` automatically when no local executor is installed yet, so starting the live client and offline queue does not panic before hydration begins. If you run custom startup code that spawns tasks through `any_spawner::Executor` before `hydrate_body` / `hydrate_lazy`, initialize `any_spawner::Executor::init_wasm_bindgen()` first.

Without `#[api]`, a query or mutation is still served and callable by the app's own screens; it just isn't in the published spec. With it, generated clients call it like any other function, as below.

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

The generated app serves the operations at `path` (`/rpc` by default, with the JSON routes also kept on the legacy `/api` prefix) and the live socket at `live_path`. Unset, the socket stays at `/live`; set `path` without `live_path`, and the socket follows the operations at `{path}/live`. The spec export carries both mounts, so generated clients call the operations and open the socket where the app serves them. The app's own client follows them too: `leptoskit dev` and `leptoskit build` compile the browser and native clients with the configured mounts, and `ClientConfig::rpc_path` and `live_path` name them by hand when a build doesn't go through the CLI. A service's operations keep the default mounts under the service's prefix: `[rpc].path` moves the app's own. For example:

```toml
[rpc]
path = "/api/v2" # POST /api/v2/<op>, and /api/<op> for older JSON callers
live_path = "/ws" # the live socket; omit it for /api/v2/live
```

## Generating clients

```bash
leptoskit rpc generate                     # the configured targets, or all of them
leptoskit rpc generate --target rust --build   # ...and cargo-check the Rust crates
leptoskit rpc generate --target typescript --out web/api --package @acme/todos
leptoskit rpc generate --from spec.json --target cli
```

| Target       | Writes                                                                                                                                                                                                         |
| ------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `typescript` | A dependency-free `index.ts` over `fetch` and `live.ts` over the global `WebSocket`, plus `package.json` and `tsconfig.json`. Errors classify into `FnError`.                                                  |
| `python`     | A package with `TypedDict` models, a standard-library `Client`, an `httpx`-backed `AsyncClient` (the `async` extra), and `live.py` over `websockets` (the `live` extra).                                       |
| `go`         | A package over `net/http` with struct models, `json` tags, and string-enum types, and `live.go` over `github.com/gorilla/websocket`.                                                                           |
| `rust`       | A `reqwest` crate with serde models reproducing the wire shapes — string enums, tagged enums, `Option` — depending on neither leptos nor `leptoskit_rpc`; its default `live` feature adds `tokio-tungstenite`. |
| `dart`       | A package over `package:http` with model classes and `fromJson`/`toJson`, and `lib/src/live.dart` over `package:web_socket_channel`.                                                                           |
| `cli`        | A clap command line, one kebab-case command per function, each `--flag` parsed as JSON into the function's own type; `--watch` on queries, and a `join` command per channel.                                   |
| `openapi`    | `openapi.json` and `openapi.yaml`.                                                                                                                                                                             |

Functions whose encodings a client cannot speak (CBOR and friends) are skipped with the reason recorded in that client's README rather than failing the run.

### Schema fidelity and `--strict`

Every schema becomes a type in each client, but some JSON Schemas describe more than a target's type system can carry. By default the generators still produce a client and use the target's broad type where they must:

| Schema                                | TypeScript | Python    | Go                 | Rust / CLI          | Dart            |
| ------------------------------------- | ---------- | --------- | ------------------ | ------------------- | --------------- |
| `true`, `{}`, an untyped map or array | `unknown`  | `Any`     | `any`              | `serde_json::Value` | `dynamic`       |
| A union that is not a serde enum      | a union    | a `Union` | `any`              | `serde_json::Value` | `dynamic`       |
| A tagged serde enum                   | a union    | a `Union` | `any`              | a Rust enum         | `dynamic`       |
| A fixed-length tuple (`prefixItems`)  | a tuple    | a `tuple` | `[]any`            | a Rust tuple        | `List<dynamic>` |
| A `$ref` to a schema the spec lacks   | `unknown`  | `Any`     | `any`              | `serde_json::Value` | `dynamic`       |
| `type: ["string", "integer"]`         | `unknown`  | `Any`     | `any`              | `serde_json::Value` | `dynamic`       |
| `allOf` with more than one member     | `unknown`  | `Any`     | `any`              | `serde_json::Value` | `dynamic`       |
| `int64` / `uint64`                    | `number`   | `int`     | `int64` / `uint64` | `i64` / `u64`       | `int`           |

Free-form JSON is intentional, so it does not produce a warning. Other mappings can lose structure for particular targets. TypeScript's `number` cannot represent every 64-bit integer exactly. Dart's `int` uses signed 64-bit values on the VM and has JavaScript number limits when compiled for the web; see [Dart's integer representation](https://api.dart.dev/dart-core/int-class.html). Strict generation diagnoses both targets unless the schema declares a range within JavaScript's safe integers.

An `Option` argument may be omitted, because the server reads a missing key as `None`, so the spec marks it optional. Generated clients follow the spec’s `required` flag rather than inferring it from nullability. A spec from another server that lists a nullable argument as required produces a required argument, which needs an explicit value or null.

Dart keeps requiredness and nullability separate: a required nullable field or argument is still required, and its `null` is written to JSON. An optional nullable value uses the three-state `Presence` wrapper, so omitting it, sending `null`, and sending a value stay distinct. Go and Rust still omit optional nullable fields, so those fields cannot send explicit null separately from absence. Objects that combine named fields with explicit `additionalProperties` produce a warning because the generated model has no field or index signature for the extra keys.

`leptoskit rpc generate` prints a warning for each such mapping, with the schema path that caused it:

```text
warning: typescript: components.Account.properties.id: `uint64` is rendered as `number`, which cannot represent integers beyond 2^53-1 exactly
```

The warning names the generated fallback, not a validation rule the client enforces. Pass `--strict` to fail instead, before any file is written:

```bash
leptoskit rpc generate --target typescript --strict
```

Strict runs the same diagnostics for every requested target first. If a diagnostic is found, no client files are written; fix the schema or generate that target without `--strict`. These checks cover known representation losses, not full JSON Schema validation or proof that every value round-trips. The OpenAPI target preserves schema nodes and does not run typed-client diagnostics.

### Optional values in Go

When an endpoint has a default, omitting its argument and sending a zero value can mean different things. Generated Go clients use pointers for optional arguments and fields: `nil` omits the value, while `&enabled` sends `false` when `enabled` is false. The same applies to zero numbers and empty strings. This works in Go clients on any platform, for HTTP and live calls. HTTP and live calls preserve empty collections. Query and form requests encode an empty collection as `key=`, and an explicit null as a bare `key`, matching the server codec. A typed list or map reads `key=` as empty, but a free-form JSON value (`serde_json::Value`) reads it as an empty string, so send free-form values that may be empty collections with JSON encoding. Strict generation reports this encoding limitation for free-form parameters, including nested values and referenced schemas.

After regenerating an older client, pass addresses for optional arguments you previously supplied directly. Optional nullable fields can still collapse JSON null into absence; `--strict` reports this limitation for fields, and for arguments whose schema declares a default. A plain `Option` argument loses nothing, because the server reads an omitted one as `None`. An `Option` argument with a server default function, `#[server(default = "...")]`, is the exception: Go and Rust clients cannot send an explicit null for it. New specs record the presence of that default without running it, so `--strict` reports the limitation. Regenerate older saved specs to receive this check. A `#[serde(default = "...")]` on an optional nullable model field also remains subject to strict field diagnostics.

Exported schemas now carry `x-leptoskit-server-default: true` for arguments with server defaults. `rpc check` compares schema declarations conservatively and reports the added annotation as a change against an older export. If you pin compatibility baselines, review that change before replacing the independently selected baseline. The annotation records the default's presence; it does not establish that the default function's behavior is unchanged.

### Optional values in Python

Omitting an optional argument lets the server apply its default. Passing `None` sends an explicit null. To forward an optional argument without sending it, import `UNSET` from the generated package and pass that value. This works for synchronous, asynchronous and live calls:

```python
from my_api import Client, UNSET

api = Client()
api.update_note(note=None)  # clear the nullable note
api.update_note(note=UNSET)  # leave the argument absent
```

After regenerating, replace `None` with `UNSET` wherever you previously used `None` to mean omission. Dictionary model fields retain their usual distinction: a missing key is absent, and a key with `None` is null.

### Optional and nullable values in Dart

A Dart nullable type has two states, so it cannot tell an omitted optional field from an explicit `null`. Generated Dart clients therefore keep the two dimensions separate:

- A **required nullable** field or argument is `required` and its type is nullable. Its key is always written, including when its value is `null`.
- An **optional non-nullable** field or argument is a nullable Dart type. Omitting it leaves the key out; `false`, `0`, an empty string, an empty list, and an empty map are all written to JSON and live payloads. Query-string and form requests preserve empty collections too.
- An **optional nullable** field or argument is a `Presence<T?>` with three states: `const Presence<T?>.absent()` leaves the key out, `Presence<T?>.present(null)` writes `null`, and `Presence<T?>.present(value)` writes the value. Free-form JSON that admits `null` uses the same wrapper when it is optional.

```dart
final todo = Todo(
  id: 1,
  title: 'Milk',
  note: const Presence<String?>.present(null), // send "note": null
  // An optional non-nullable field is simply omitted.
);

// Reading a nullable optional field:
if (todo.note.isPresent) {
  show(todo.note.value); // may be null
}
```

A JSON Schema default is an annotation: a field listed as required still needs an explicit value. A null-only schema uses Dart's `Null` value type in fields, collections, and channels. Decoding a model rejects missing required properties, including required nullable properties.

Regenerating changes the Dart signatures of optional nullable fields and arguments from `T?` to `Presence<T?>`. Required nullable fields become required constructor arguments and required operation arguments. An `Option` argument of a server function is optional, so it also becomes `Presence<T?>`: a call that passed `limit: 5` now passes `limit: const Presence<int?>.present(5)`, or leaves `limit` out. JSON, live, query-string and form calls preserve all three states. A channel's optional presence argument also uses `null` for absence, so a presence schema that itself allows `null` is reported too.

### What regeneration overwrites

Every generated file is either **code** — the typed client, the commands, the OpenAPI document — or **scaffolding** — manifests (`package.json`, `pyproject.toml`, `go.mod`, `Cargo.toml`, `pubspec.yaml`), `tsconfig.json`, `.gitignore`, READMEs. Code has to track the RPC and is always rewritten. Generated Rust clients and CLIs now require `serde_qs` 1.1.3 to match the server URL codec. Update an existing generated package’s manifest when regenerating its code.

Scaffolding is yours once it exists, so `--scaffold` (or `scaffold` on a `[[rpc.targets]]` entry) decides how much of a package is generated:

| Mode     | Code   | Scaffolding                                                      |
| -------- | ------ | ---------------------------------------------------------------- |
| `create` | always | only where the file does not exist yet — the default             |
| `full`   | always | always, overwriting your edits (useful for CI or a fresh start)  |
| `files`  | always | never: you define the package and point it at the generated code |

`leptoskit rpc generate` reports what it kept, and how to rewrite it.

### The clients in use

TypeScript:

```ts
import { Client, FnError } from "@acme/todos";

const api = new Client({ serverUrl: "https://api.todos.example" });
try {
	const todos = await api.listTodos({ filter: "all", limit: 20 }); // Todo[]
} catch (error) {
	if (error instanceof FnError && error.retryable) {
		// a network or server failure: safe to try again
	}
}
```

Python:

```python
from todos_api import Client, FnError

api = Client("https://api.todos.example")
try:
    todos = api.list_todos(filter="all", limit=20)  # list[Todo]
except FnError as error:
    ...
```

The command line:

```bash
todos-cli --server-url https://api.todos.example list-todos --filter '"all"' --limit '20'
```

Mutations take an optional idempotency key: `idempotencyKey` in TypeScript's options and Dart's named arguments, `idempotency_key=` in Python, a context from `WithIdempotencyKey` in Go, `Client::with_idempotency_key` in Rust, and `--idempotency-key` on the command line. Send the same key again when a call's answer was lost, and it still runs once.

Every `--flag` takes one JSON value — `'"all"'` for the enum, `'20'` for the number, `'["urgent"]'` for a list — parsed into the function's own type, so invalid input is rejected before anything is sent:

```
error: invalid value '"bogus"' for '--filter <FILTER>': not valid JSON for this argument:
unknown variant `bogus`, expected one of `all`, `done`, `pending`
```

## Live updates in generated clients

A dashboard written in TypeScript, a Flutter app, a Python script that reacts to new orders: each wants to know the moment something changes, not to ask every few seconds. Every generated client keeps its one-shot calls and also speaks the live socket the app's own screens use, at `/live` on the same server: a query can be watched, a mutation can be sent over the socket, and a channel can be joined.

Live queries keep a screen current; they do not deliver an event for every write. If a connection falls behind, the server combines pending query changes into the latest values or errors. This applies to the app's web client and the generated clients below. Use durable jobs for work that must run for each recorded event.

### Publishing a channel

Queries and mutations are published by `#[api]` already. Put `#[api]` above a channel to publish it too, with its join arguments, its messages, and its presence:

```rust
/// What a reader shows the others in a notebook.
#[derive(Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct Reader {
	pub name: String,
}

/// What readers send each other.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
pub struct Typing {
	pub until_ms: u32,
}

/// Who is reading a notebook, and who is typing.
#[api]
#[rpc::channel(message = Typing, presence = Reader, authorize = may_read)]
pub struct NotebookRoom {
	pub notebook: String,
}
```

The message and presence types need `JsonSchema`, like every published type. A generated client meets the app's own screens in the same room: it names the room after the join arguments exactly as the app's client does.

### The live side in each language

TypeScript, in browsers, Deno, Bun, and Node 22 or newer:

```ts
const api = new Client({
	serverUrl: "https://notes.example",
	live: { token: () => accessToken },
});

const stop = api.notes.subscribe({ limit: 20 }, (notes) => render(notes));
const id = await api.addNote.live({ title: "Milk" }); // resolves once `notes` shows it
const room = api.notebookRoom.join({ notebook: "groceries" }, {
	presence: { name: "Ada" },
	onPresence: (readers) => showReaders(readers),
	onSignal: (typing, from) => showTyping(from),
});
room.signal({ until_ms: 3000 });
api.live.onStatus((status) => banner(status.state)); // connecting, live, reconnecting, offline
```

Python 3.11 or newer, with the `live` extra (`pip install "todos-api[live]"`):

```python
api = Client("https://notes.example", live=LiveOptions(token=lambda: access_token))

with api.notes.watch(limit=20) as notes:
    for value in notes:  # the first value, then every change
        render(value)

note_id = api.add_note.live(title="Milk")
room = api.notebook_room.join({"notebook": "groceries"}, presence={"name": "Ada"},
                              on_signal=lambda typing, sender: show_typing(sender))
```

`AsyncClient` has the same members: `async for value in api.notes.watch(limit=20)` and `await api.add_note.live(title="Milk")`.

Go:

```go
client.LiveOptions = notes.LiveOptions{Token: func(ctx context.Context) (string, error) { return accessToken, nil }}
defer client.Live().Close()

sub, err := client.SubscribeNotes(ctx, 20)
for value := range sub.Values() { render(value) }

id, err := client.AddNoteLive(ctx, "Milk")
room, err := client.JoinNotebookRoom(ctx, notes.NotebookRoom{Notebook: "groceries"}, &notes.Reader{Name: "Ada"})
for signal := range room.Signals() { showTyping(signal.From) }
```

Rust, on tokio (the crate's default `live` feature):

```rust
let api = Client::with_server_url("https://notes.example").with_live_token(|| Some(access_token()));

let mut notes = api.notes_watch(20); // a `Stream` of every new value
while let Some(value) = notes.next().await { render(value?); }

let id = api.add_note_live("Milk".into()).await?;
let mut room = api.join_notebook_room(NotebookRoom { notebook: "groceries".into() }, Some(Reader { name: "Ada".into() }));
room.signal(&Typing { until_ms: 3_000 });
```

Dart and Flutter, on every platform Flutter runs on:

```dart
final api = Client(serverUrl: 'https://notes.example', live: LiveOptions(token: () => accessToken));

StreamBuilder(stream: api.notes.watch(limit: 20), builder: (context, snapshot) => ...);
final id = await api.addNote.live(title: 'Milk');
final room = api.notebookRoom.join(NotebookRoom(notebook: 'groceries'), presence: Reader(name: 'Ada'));
room.signals.listen((signal) => showTyping(signal.from));
```

The command line prints one line of JSON per value until you press Ctrl-C:

```bash
notes-cli notes --limit 20 --watch
notes-cli notebook-room-join --notebook '"groceries"' --presence '{"name":"Ada"}'
```

The channel command prints each signal and each change of presence as a line of JSON, and sends each line you type as a signal.

### What the live side does for you

- **One connection.** Every subscription, live mutation, and channel shares one WebSocket, opened the first time one is used.
- **Small updates.** A list of rows with ids changes by patch, so a 2,000-row list costs about one row per update. Every update in one change applies together, so two watched queries never disagree.
- **Your own writes.** A live mutation resolves once your client's subscriptions show its write, so a screen never flickers back to the old value. If none of them changes, it resolves after a short wait anyway (two seconds by default, configurable), so it never hangs.
- **Reconnecting.** A dropped connection comes back with a growing, randomized delay (from a quarter of a second up to 30 seconds), subscribes again, joins channels again, and sends again any mutation whose answer was lost, with the same idempotency key, so it runs once. A mutation sent while offline waits for the connection. When the server is restarting, it says how long to wait, and the client does.
- **Signing in.** A native or server-side client passes a token provider; the client sends the token on every connect and again when the server says it's about to expire. A browser page on the app's own origin needs nothing: its session cookie rides along.
- **A status to show.** Each client reports `connecting`, `live`, `reconnecting` (with the attempt and the next delay), or `offline`, for a connection banner.

Channel signals reach everyone else in the room at most once and are never stored; anything that must survive belongs in a live table and a watched query.

Not there yet: the clients use only the WebSocket, so a network that blocks WebSocket upgrades blocks the live side too until the server's server-sent-events fallback lands; actions and streams don't run over the socket; and a channel whose join arguments hold decimal numbers or nested objects may name its room differently from the app's own client, so keep them to strings, integers, and enums.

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

A `refused` error is an operation [saying no with a reason](#saying-no-with-a-reason). It carries the reason's code and, for a rate limit, how long to wait. The wait is also in the response's `Retry-After` header.

| Language   | Where the code and the wait are                                                       |
| ---------- | ------------------------------------------------------------------------------------- |
| Rust       | `Error::Refused { status, code, message, retry_after }`, the wait as a `Duration`     |
| TypeScript | `error.code` and `error.retryAfter`, in seconds                                       |
| Dart       | `error.code` and `error.retryAfter`, a `Duration`                                     |
| Go         | `err.Code` and `err.RetryAfter`, a `time.Duration` that is zero when there is no wait |
| Python     | `error.code` and `error.retry_after`, in seconds                                      |

Over the live connection, each language's `LiveError` has the same two values beside its `status`. Regenerate a client to get them: a client generated earlier reports a refusal as `other`, with the body in `raw`. In Rust, `Error` gained a variant, so a `match` over it without a wildcard arm needs a new arm after regenerating.

Custom error types are not described yet. A server function whose error type is its own, rather than `ServerFnError`, sends errors in that type's encoding: the OpenAPI document marks them `x-leptoskit-error-encoding: custom` with no schema, and every generated client reports them as `other`, with the raw body in its `raw` field (`Error::Fn`'s message in Rust) for you to decode.

## How the wire protocol is spoken

The generated clients reproduce what leptos's own codecs do, per function:

- `#[server]` (default) sends `POST` with a form-urlencoded body, nested values in brackets and arrays by index, exactly as `serde_qs` writes them;
- `#[server(input = GetUrl)]` sends `GET` with the same encoding in the query string, and `DeleteUrl` sends `DELETE` the same way;
- `PatchUrl` and `PutUrl` send `PATCH` and `PUT` with the form-urlencoded body, and `PatchJson` and `PutJson` with a JSON body;
- `#[server(input = Json)]` sends `POST` with a JSON body, absent optional arguments omitted so the server's `#[server(default)]` applies;
- queries and mutations send `POST /rpc/<name>` (also mounted on `/api/<name>` for JSON) with either a JSON body or, when binary wire is enabled, an LKW v1 columnar binary body (`application/vnd.leptoskit.wire.v1`), and a mutation may carry an `Idempotency-Key` header. The spec marks them with `kind`, and the OpenAPI document with `x-leptoskit-kind`;
- responses match the negotiated transport (`application/json` or `application/vnd.leptoskit.wire.v1`); errors are the `text/plain` `Kind|message` body above;
- the live side speaks the app's own socket protocol, `leptoskit.live.v1.json`, at the spec's live path (`/live` unless the server nests it elsewhere), and the AsyncAPI document describes its subscriptions, mutations, and channels.

Because the schemas come from `schemars`, `serde` attributes — `rename_all`, `tag`, `default`, `skip` — are already reflected in the generated types; the clients do not guess.

### Binary wire in generated clients

Every generated client — TypeScript, Python (`Client` and `AsyncClient`), Go, Dart, and Rust — includes a built-in LKW v1 binary codec with zero extra runtime dependencies for the non-Rust targets. Once `[rpc] transports = ["json", "wire"]` is enabled on the server, callers can opt into binary wire per client while JSON callers keep working on the same routes:

- **TypeScript:** `new Client({ serverUrl: "https://api.todos.example", transport: "wire" })`
- **Python:** `Client("https://api.todos.example", transport="wire")` (and `AsyncClient(..., transport="wire")`)
- **Go:** `&todos.Client{ServerURL: "https://api.todos.example", Transport: todos.TransportWire}`
- **Dart / Flutter:** `Client(serverUrl: 'https://api.todos.example', transport: WireTransport.wire)`
- **Rust:** `Client::with_server_url("https://api.todos.example").with_wire()`
- **Command line (`--target cli`):** `todos-cli --transport wire …` (accepts `json`, `wire`, `wire+raw`, `wire+lz4`, or `wire+deflate`, or reads `<CLI>_TRANSPORT` / `LEPTOSKIT_RPC_TRANSPORT`)

Setting `default_transport = "wire"` in `leptoskit.toml` — or passing `--transport json,wire --default-transport wire` to `leptoskit rpc generate` — makes `"wire"` the default transport for newly generated clients, so callers do not need to pass the option explicitly. See [RPC wire](../rpc/wire.md) for compression modes and platform behavior.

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

## Coexisting product RPCs and machine Axum routers

Many production servers expose two distinct HTTP surfaces from the same process:

- **Product RPCs (Class A):** UI-facing `#[api]` server functions, `#[rpc::query]`, and `#[rpc::mutation]` operations served under `/rpc` / `/api`, published in OpenAPI and generated clients, and authenticated with the app's user session (browser cookies or native bearer tokens via `Identify`).
- **Machine APIs (Class B):** webhooks (GitHub, Stripe), OIDC / workload token exchanges, embed endpoints, or raw streaming/CLI endpoints built as plain Axum routers that must **not** appear in `#[api]` / OpenAPI or use cookie auth.

Keep Class B endpoints as ordinary Axum handlers on a dedicated sub-router (never annotated with `#[api]` or `#[server]`), apply their own auth middleware with `.layer(...)`, and merge or nest them **before** `.leptoskit_routes(...)`:

```rust,ignore
use axum::Router;
use axum::routing::post;
use leptoskit::server::LeptoskitRoutes as _;

fn machine_api_router(state: MachineState) -> Router {
	Router::new()
		.route("/webhooks/github", post(handle_github_webhook))
		.route("/oidc/exchange", post(exchange_oidc_token))
		.route("/cli/tasks/{id}", post(ingest_cli_task))
		.layer(axum::middleware::from_fn_with_state(
			state.clone(),
			verify_machine_auth,
		))
		.with_state(state)
}

let app = Router::new()
	// 1. Machine APIs under dedicated prefixes with their own auth layer
	//    (invisible to `#[api]` / OpenAPI / generated SDKs).
	.nest("/machine", machine_api_router(machine_state))
	// 2. Product RPCs + live socket (cookie / first-party Identify auth).
	.merge(rpc_server.router())
	// 3. Static assets and SSR / file-router pages last so catch-all routes
	//    never shadow machine or RPC paths.
	.leptoskit_routes(ssr, routes, shell);
```

Key rules to avoid route or schema collisions:

1. **Mount order:** attach plain Axum machine routers and `rpc_server.router()` before `.leptoskit_routes(...)` so a root `+not-found.rs` catch-all never intercepts machine requests, and keep machine routes on a non-overlapping prefix (such as `/machine/*` or `/webhooks/*`) instead of `/rpc/*` or `/api/*`.
2. **OpenAPI / SDK isolation:** plain Axum routes are never discovered by `leptoskit_rpc::spec::export_if_requested()`. If you have internal `#[api]` server functions that should stay out of public SDKs, mark them `#[api(internal)]` or filter them with `[rpc] exclude = ["internal_*"]`.
3. **Separate auth boundaries:** scope webhook HMAC or OIDC bearer verification onto the machine `Router` itself via `.layer(...)`, and leave first-party session cookie / `Identify` middleware on the product RPC and SSR routers. Neither surface needs `leptoskit_idp` unless you opt into it.
