# Streams

Some server output isn't a query over rows: a model's answer arriving a token at a time, a long import's log, a file being tailed. A stream sends it over the same connection as the live queries, at the pace the screen takes it:

```rust
#[rpc::stream]
pub async fn answer(
	cx: &rpc::QueryCx,
	prompt: String,
) -> rpc::Result<impl Stream<Item = String>> {
	let me = cx.require_user::<User>()?;
	Ok(my_model::tokens(me, prompt))
}
```

The body runs as the caller, like a query. An item type of `rpc::Result<T>` ends the stream as failed at the first error. On a screen:

```rust
let answer = use_stream(move || {
	Answer {
		prompt: prompt.get(),
	}
});

let text = move || answer.items().get().concat();
let thinking = move || !answer.state().get().is_finished();
```

`use_stream` opens the stream while the component is mounted, opens it again when its arguments change, and cancels it when the component goes away, so the server stops producing. `state()` is `Opening`, `Open`, `Done`, `Failed(error)`, or `Interrupted`.

The client grants the server room for a number of items, and grants more as the screen takes them. The server reads the next item from the body only when it has room, so a phone on a slow network never makes the server hold more than it asked for.

The server also bounds pending stream output independently of those credits. When output is full, producers wait; ordered items and terminal errors are kept. A stream frame larger than 1 MiB ends that stream with a `413` error, so send large results in smaller items.

A stream ends when the connection does. Mark it `resumable` to have it pick up again after a reconnect. It then takes a `cursor` argument, and its items say where they reached:

```rust
impl rpc::Resumable for LogLine {
	type Cursor = u64;

	fn cursor(&self) -> u64 {
		self.offset
	}
}

#[rpc::stream(resumable)]
pub async fn tail(
	cx: &rpc::QueryCx,
	file: String,
	cursor: Option<u64>,
) -> rpc::Result<impl Stream<Item = LogLine>> {
	Ok(read_from(file, cursor.map_or(0, |offset| offset + 1)))
}
```

After a reconnect, the client opens it again with `cursor` set to the last item it received, so nothing repeats and nothing is skipped. Any other stream ends as `Interrupted`. When the state could be a row, such as an import's progress, prefer a live query: it survives reconnects and server restarts on its own.

Streams work over the WebSocket and over the server-sent events fallback in the browser, and over the WebSocket in native apps. `#[api]` publishes a stream to the spec as a `stream` operation: it appears in `/asyncapi.json`, describing one item, and not in `/openapi.json`, because there is nothing to call once over HTTP. Generated clients don't open streams yet.

## Streams without a database

Not every server has a database. A service that reports an operation's progress, tails a log, or relays what another system sends has something to stream and no rows to watch. The live server above reads the database's change log, so it can't start there, and until now neither could a stream.

Two things remove the database from a stream. The body takes `rpc::StreamCx`, which holds who is calling and nothing else:

```rust
/// How far a deploy has got, a step at a time.
#[rpc::stream]
pub async fn deploy_progress(
	cx: &rpc::StreamCx,
	id: String,
) -> rpc::Result<impl Stream<Item = Step>> {
	let operator = cx.require::<Operator>()?;
	Ok(deploys::watch(operator, id))
}
```

And the server mounts `LiveStreams` in place of `Live`:

```rust
let streams = leptoskit::rpc::server::LiveStreams::new()
	.identify(api_keys)
	.origin("https://myapp.com");
let app = Router::new().merge(streams.router());
```

A screen reads it exactly as before, and it does not know which kind of server answered:

```rust
let progress = use_stream(move || DeployProgress { id: id.get() });

Text(move || progress.items().get().last().map(|step| step.label.clone()))
```

`StreamCx` has `get::<T>()`, `require::<T>()`, `signed_in()`, and `identity()`, the same as a query's context without `db()`. `identify` takes the same `rpc::Identify` the other servers take, so an API-key check or `leptoskit_auth` decides who is calling.

| What you have                | Feature (`leptoskit_rpc`, or through `leptoskit`) | Mount                | Streams it opens                    |
| ---------------------------- | ------------------------------------------------- | -------------------- | ----------------------------------- |
| A database, and live queries | `live` and a driver, or `rpc-live`                | `Live::new(db)`      | every stream                        |
| No database                  | `live-streams`, or `rpc-live-streams`             | `LiveStreams::new()` | those taking `StreamCx`, or nothing |

- A stream that takes `StreamCx` runs on both servers, so start with it and move to `QueryCx` only when the body reads the database.
- A stream that takes no context argument runs on both too. `rpc::cx()` inside it works only where the server has a database.
- A stream that takes `QueryCx` needs `Live`. In a build without a database driver it does not compile; opened on a `LiveStreams` in a build that has one, it ends as failed and says why.
- `LiveStreams` serves the same three routes as `Live` (`GET /live`, `GET /live/events`, `POST /live/frames`) and the same limits apply to streams and frames. A query, a mutation, an action, or a channel sent to it is answered with a `501` that says the server serves streams only.
- `Live::streams_only()` is another way to write `LiveStreams::new()`, where the build has `live`.
- `LiveStreams` keeps an identity until it expires or the connection ends. `Live` also drops a connection when the rows its sign-in depends on change, such as a deleted session; without a change log there is nothing to notice that with, so give identities an expiry (`IdentityLease::expires_at`) where that matters.
- The `live-streams` feature still compiles `leptoskit_db` for its `Context` type, which is what `Identify` returns. It pulls in no driver, opens no connection, and reads no database settings.

This works over the WebSocket and the server-sent events fallback in the browser, and over the WebSocket in a native app, as every stream does.
