# Queries and mutations

A `#[server]` function is tied to web-style HTTP calls.

A native app runs its interface as a Wasm guest with no server functions compiled into it, so on iOS, Android, macOS, Windows, Linux, and HarmonyOS a screen cannot call one directly the way a browser page does. Queries and mutations are operations that every platform calls the same way: by name, with their arguments as one value.

```rust
use leptoskit_rpc as rpc;

/// The caller's notes, newest first.
#[api(tag = "notes")]
#[rpc::query]
pub async fn notes(
	cx: &rpc::QueryCx,
	limit: u32,
) -> rpc::Result<Vec<PublicNote>> {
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
pub async fn add_note(
	cx: &rpc::MutationCx,
	title: String,
) -> rpc::Result<Id<Note>> {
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

## What each platform does

| Where                                                       | What `call` does                                                                                                                                                     |
| ----------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| The web                                                     | A same-origin `fetch` to `POST /api/<name>`, which carries the session cookie                                                                                        |
| iOS, Android, macOS, Windows, Linux, and HarmonyOS (guests) | The same request through the HTTP plugin, so add `"http"` to `[native] plugins` and the server to its allowed origins. Add `"crypto"` too (see below)                |
| The server, while it renders a page                         | Runs the operation in process, as the person whose request is being rendered, with no HTTP hop                                                                       |
| The terminal                                                | In process, when the terminal build includes the server (`server` and a database). A terminal app that is only a client of a remote server can't call operations yet |

A guest build contains the argument structs and the client, and nothing else: the bodies, and every database type they use, exist only in the server build.

## The context

The first argument is the context, and the body can only do what its context allows:

- **`QueryCx`** reads. `cx.db()` is the database as the caller: their access policies apply to every row, and it has no write methods, so a query that tries to write doesn't compile.
- **`MutationCx`** writes in one transaction, `cx.tx()`, as the caller. On Postgres the transaction is `SERIALIZABLE`; SQLite runs one writer at a time, so it already is. When another transaction gets in its way, the whole body runs again, up to five more times, or `#[rpc::mutation(retries = N)]`. So a mutation must not reach the outside world itself: `cx.after_commit(async move { … })` runs work, such as sending an email, once the transaction has committed.
- Both have `cx.get::<T>()` and `cx.require::<T>()`, which read what policies read, such as the signed-in person. `require` fails with `rpc::Error::Unauthorized` when it isn't there.

A body returns `rpc::Result<T>`. `?` on a database error turns a missing row into `NotFound`, a policy's refusal into `Forbidden`, a broken rule into `Invalid`, and anything else into a `Server` error that says nothing about the database.

## Saying no with a reason

A screen often has to say why something didn't happen, and what to do about it: "wait 30 seconds", "your notebook is full, delete a note", "your session ended, sign in again". The message alone is not enough for that, because the screen would have to compare sentences, and the sentence changes when someone rewords it. So an operation can refuse with a code, a short name that stays the same:

```rust
#[rpc::mutation]
pub async fn add_note(
	cx: &rpc::MutationCx,
	title: String,
) -> rpc::Result<Id<Note>> {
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
		Err(FnError::Refused { code, retry_after: Some(wait), .. })
			if code == rpc::RATE_LIMITED =>
		{
			notice.set(format!(
				"Too fast. Try again in {} seconds.",
				wait.as_secs()
			));
		}
		Err(FnError::Refused { code, .. }) if code == "notes_full" => {
			notice.set(
				"Your notebook is full. Delete a note to make room."
					.to_owned(),
			);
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

This works the same on every platform and over every way an operation is called: a plain call, a live mutation or subscription over the socket, and a stream. Sign-in refusals (`leptoskit_auth::ErrorResponse`) have the same three parts, `error`, `message`, and `retry_after`, so both read alike. The generated clients for other languages carry the code and the wait too; see [Errors](../13-sharing-the-rpc.md#errors).

## Serving them

The server merges one router, which answers `POST /api/<name>` for every query and mutation. With [sign-in](../23-sign-in.md), each runs as the signed-in person:

```rust
let rpc =
	leptoskit::rpc::server::Server::new(db.clone()).identify(auth.clone());
let app = Router::new()
	.merge(rpc.router())
	.merge(auth.router())
	.layer(auth.layer());
```

Without `identify`, every caller is anonymous. Anything that implements `rpc::Identify`, such as an API-key check, can tell callers apart instead. Server code calls operations directly with `rpc::call(&db, AddNote { … })`: a mutation still gets its transaction and retries.

## Limiting how often, how long, and how much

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

`RateLimit::new()` lets a caller spend their whole allowance at once and then refills it evenly, so a page that makes a handful of calls never notices it and a script settles at two calls a second. A caller nobody signed in is counted by their address, with IPv6 counted by its /64, which is what one machine is usually given. Someone signed in is counted as themselves, so everyone behind one office network doesn't share an allowance. Change either with `.anonymous(Rate::per_minute(60))` and `.signed_in(Rate::per_second(20))`, and count every session of one person together with `.key(…)`. Your own [services](../32-services.md), and the app calling them, aren't counted unless you say so with `.internal(…)`.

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

Each refusal reaches the client as `FnError::Refused` with its code, on every platform and in every generated client, so a screen handles it the way [Saying no with a reason](#saying-no-with-a-reason) shows. The limits apply to every call a client sends: `POST /rpc/<name>`, and the subscriptions, mutations, actions, and streams a [live connection](../24-real-time.md) sends, each counted as one call. A live connection that goes over its allowance is answered for that one frame and stays open. Calls the server makes while it renders a page are already inside a request it counted, and aren't counted again.

For any other rule, write a guard. It sees the operation's name and kind, who is calling, and from where, and its error is the answer:

```rust
use leptoskit::rpc::server::{Call, Guard};

/// Only people who are signed in may call anything outside `public.*`.
struct SignedInOnly;

impl Guard for SignedInOnly {
	fn check<'a>(
		&'a self,
		call: &'a Call<'a>,
	) -> BoxFuture<'a, rpc::Result<()>> {
		let allowed = call.name.starts_with("public.")
			|| call.identity.caller.is_some();
		Box::pin(std::future::ready(if allowed {
			Ok(())
		} else {
			Err(rpc::Error::unauthorized("sign in first"))
		}))
	}
}

let rpc = Server::new(db)
	.identify(auth)
	.rate_limit(RateLimit::new())
	.guard(SignedInOnly);
```

The rate limit counts first, then guards run in the order you add them.

The counts live in the server's memory, so with three servers behind a load balancer a caller gets three times the allowance. To share one count, implement `RateStore` over Redis or your database and pass it with `RateLimit::new().store(…)`. Only use `client_ip_header` when your proxy always sets that header: without a proxy, a client can write any address it likes there.

## Calls that run once

On a phone, the commonest real-time bug is "did my send go through?": the request arrived, the answer was lost, and sending again saves it twice. A mutation called with an `Idempotency-Key` header runs once: the server keeps a receipt, and a repeat with the same key and arguments gets the first call's result back. A repeat with the same key and other arguments is refused with `409`. Each signed-in session's keys are its own.

The app's own client does this for you: every `call` of a mutation sends a fresh key, and sends the same key again when the network drops the answer. In a native app the key comes from the crypto plugin when the app has it, and is harder to guess. Receipts live in the `rpc` schema pack's `rpc.receipts` table, which joins your migrations once you add `leptoskit::db::packs!(leptoskit_rpc)` next to your tables. Delete old ones now and then with `rpc::server::receipts::prune`.

## Caching

`use_rpc_query` reads a query through `leptoskit_query`, cached by its arguments, shared by every screen that reads it, and carried from the server's render to the browser. `mutation_scope` is a `leptoskit_query` mutation, so an optimistic update is its `with_on_mutate`:

```rust
let notes = use_rpc_query(move || Notes { limit: 20 });
let add = use_mutation(mutation_scope::<AddNote>().with_on_success_async(
	|args| async move {
		args.client.invalidate_scope(&query_scope::<Notes>()).await;
	},
));
add.mutate(AddNote { title: "Milk".into() });
```

## Setting it up

Through the `leptoskit` crate, `rpc` adds the client, `web` and `guest` give it a way to reach the server, `server` serves operations and calls them in process while rendering, and `db-postgres` or `db-sqlite` runs them on the database. Write `#[rpc::query(crate = "leptoskit::rpc")]` and `#[api(crate = "leptoskit::rpc")]` when the app reaches `leptoskit_rpc` through `leptoskit`. With [sign-in](../23-sign-in.md), its `client::configure` sets up this client too, so a native app's calls carry its access token; otherwise call `leptoskit::rpc::client::configure(ClientConfig::new().origin("https://notes.example"))` when a native app starts.

In a browser hydration entrypoint (`hydrate_body` or `hydrate_lazy`), `leptoskit_rpc::client::configure(ClientConfig::new())` may be called before mounting `App`: with the `web` feature on `wasm32`, `configure` initializes `leptoskit_reactive::Executor` with `wasm-bindgen` automatically when no local executor is installed yet, so starting the live client and offline queue does not panic before hydration begins. If you run custom startup code that spawns tasks through `any_spawner::Executor` before `hydrate_body` / `hydrate_lazy`, initialize `any_spawner::Executor::init_wasm_bindgen()` first.

Without `#[api]`, a query or mutation is still served and callable by the app's own screens; it just isn't in the published spec. With it, generated clients call it like any other function, as below.
