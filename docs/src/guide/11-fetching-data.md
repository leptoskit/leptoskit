# Fetching data

`leptoskit_query` is TanStack Query for leptoskit: a cache of async state shared by every component that reads it, kept fresh in the background, and exposed through fine-grained signals. It lives in the `leptoskit_query` crate and behind the `query` feature of the `leptoskit` meta crate.

```toml
[dependencies]
leptoskit = { version = "0.6.0", features = ["query"] }
```

[`examples/harbor`](https://github.com/leptoskit/leptoskit/tree/main/examples/harbor) is a complete app built this way: a ferry departures board with a cached query per day, a booking that shows before the server confirms it and rolls back when it refuses, and an infinite log.

## Provide a client

One `QueryClient` holds every query and mutation. Provide it at the root; it also wires the cache to window focus and network events in the browser.

```rust
use leptoskit::prelude::*;
use leptoskit::query::prelude::*;

#[component]
pub fn App() -> Element {
	QueryClient::new().provide();
	// ...
	View()
}
```

## Define a scope

Where TanStack identifies a query with an array key like `['todo', id]`, here the first part — _which fetcher_ — is a typed `QueryScope`, and the rest is a typed key. Define scopes as plain functions; a scope's identity comes from its fetcher, so every call names the same cache entries.

```rust
use std::time::Duration;

use leptoskit::query::prelude::*;

fn todo() -> QueryScope<u32, Todo, ApiError> {
	QueryScope::new(|id| async move { fetch_todo(id).await })
		.with_stale_time(Duration::from_secs(30))
		.with_tags_for(|id| vec![tag!["todos", id]])
}
```

Everything the fetch depends on belongs in the key, exactly as TanStack asks of query keys. A fetcher over a server function is the common case:

```rust
fn todo() -> QueryScope<u32, Todo, ServerFnError> {
	QueryScope::new(|id| get_todo(id))
}
```

A fetcher that captures a value — an API client, a base path — needs a name, because its type cannot tell two such scopes apart. Give it one with `with_name`:

```rust
fn resource(path: &'static str) -> QueryScope<u32, Item, ApiError> {
	QueryScope::new(move |id| fetch_item(path, id)).with_name(path)
}
```

`resource("users")` and `resource("posts")` now keep separate caches. Without the name, the first use of such a scope panics, rather than letting every scope built from that closure share one cache.

## Read it in a component

`use_query` takes the scope and a reactive key. The handle it returns is `Copy`, like a signal, and every accessor is a reactive read.

```rust
use leptoskit::native::reactive::Show;
use leptoskit::prelude::*;
use leptoskit::query::prelude::*;

#[derive(Props)]
pub struct TodoViewProps {
	pub id: RwSignal<u32>,
}

#[component]
pub fn TodoView(props: TodoViewProps) -> Element {
	let id = props.id;
	let todo = use_query(todo(), move || id.get());
	View()
		.class("gap-3")
		.child(Show(move || todo.is_loading(), || Text("Loading…")))
		.child(Show(move || todo.is_error(), || Text("Something went wrong")))
		.child(Text(move || {
			todo.data().map(|item| item.title).unwrap_or_default()
		}))
		.child(Button("Refresh").on_press(move || {
			todo.refetch();
		}))
}
```

A leptoskit screen rebuilds when the data it read arrives, and the rebuild runs `use_query` again. That is fine: a query mounted within two seconds of its last fetch takes that fetch's data or error instead of fetching again, and a fetch already running is shared, so a screen fetches once rather than in a loop. Set the window with `with_mount_dedupe(Duration::from_millis(500))` on `QueryDefaults`, a scope's `QueryOptions`, or one `use_query_with`; `Duration::ZERO` turns it off. A stale time still decides when a later visit fetches again.

A key closure may return `Option<K>`: `None` disables the query until the key is known, which is how dependent queries are written. `use_query_with` adds per-observer options such as `keep_previous_data()` for pagination, `with_enabled`, placeholder and initial data, or a different stale time.

When a fetch fails, the query tries again up to three times over about seven seconds, and only then shows the error. That helps with a dropped connection, but not with an answer such as "not found". Say which errors are answers with `.with_final_errors(|error| …)` on the scope, and a query shows those at once. The queries of [your own server](sharing-the-rpc/queries-and-mutations.md) do this already: an error your server answers with shows at once, and a lost connection is tried again.

## Write with a mutation

A `MutationScope` is `useMutation`'s options. `on_mutate` runs first and whatever it returns is the _context_ every later callback receives — the place to remember what an optimistic update should roll back to.

```rust
fn add_todo() -> MutationScope<String, Todo, ApiError, Option<Vec<Todo>>> {
	MutationScope::new(|title: String| async move { create_todo(title).await })
		.with_on_mutate_sync(|args| {
			// A refetch already on its way would land on top of the
			// optimistic list, so stop it first.
			args.client.cancel_queries(QueryFilter::key(&todos(), &()));
			let previous = args.client.get_query_data(&todos(), &());
			args.client.update_query_data(&todos(), (), |list| {
				let mut list = list.unwrap_or_default();
				list.push(Todo::pending(&args.variables));
				Some(list)
			});
			previous
		})
		.with_on_error(|args| {
			match args.context {
				Some(previous) => {
					args.client.set_query_data(&todos(), (), previous)
				}
				// Nothing was cached before, so the optimistic list goes too.
				None => {
					args.client.remove_queries(QueryFilter::key(&todos(), &()))
				}
			}
		})
		.with_on_settled_async(|args| async move {
			args.client.invalidate_scope(&todos()).await;
		})
}
```

`use_mutation(add_todo())` returns a handle with `mutate`, `mutate_async`, `is_pending`, `error`, and the rest. An awaited `on_settled` keeps the mutation pending until the refetch it triggers has landed, so a form can stay disabled until the list is really up to date.

## Infinite queries

An `InfiniteQueryScope` pages in either direction. The fetcher receives the page param; `with_next_page_param` derives the next one from the pages so far.

```rust
fn feed() -> InfiniteQueryScope<UserId, Cursor, FeedPage, ApiError> {
	InfiniteQueryScope::new(
		|ctx| async move { fetch_feed(ctx.key, ctx.page_param).await },
		Cursor::start(),
	)
	.with_next_page_param(|ctx| ctx.page.next_cursor.clone())
	.with_max_pages(5)
}
```

`use_infinite_query` returns a handle with `pages`, `items_with(|page| &page.posts)`, `has_next_page`, `fetch_next_page`, and `is_fetching_next_page`, plus everything a plain query offers.

## Invalidate

`args.client.invalidate_scope(&todos())` marks every todo query stale and refetches the ones on screen. Invalidate one key with `invalidate_query`, a hierarchy with `invalidate_tag(tag!["users", 7])`, or anything a `QueryFilter` can describe — by scope, by key predicate, by staleness, by fetch status.

## Server rendering

A plain query does not fetch during SSR; the browser fetches after hydration. Add `.with_ssr()` to a scope whose data is serializable and the server fetches it, streams it with the HTML, and the browser starts from that data, with no loading state. Add `.with_ssr_errors()` too when the error type is serializable, so a query that failed on the server shows the same error in the browser instead of loading again. RPC queries from `use_rpc_query` do both.

Read such queries inside a `Suspense` boundary. On the server, reading a query that is still loading — `query.data()`, `query.is_loading()`, or `query.await` — holds the boundary until the query settles, so the page shows the data or the error, and the browser's first render matches the server HTML without a hydration mismatch.

A query the server rendered doesn't fetch while the page hydrates. Once hydration finishes, it refetches only if it would have on mount: stale data in the background, and an error again unless the scope turns `retry_on_mount` off.

Give those scopes a stale time, such as `.with_stale_time(Duration::from_secs(30))`. Data counts as stale the moment it is fetched unless a scope says otherwise, so without one the browser refetches it in the background right after hydrating. If you dehydrate the cache yourself with `client.dehydrate()` — to embed it in a page or save it to storage — name the scopes too: the browser, or the next build, is another program, and only a name identifies a scope in both.

## Across tabs

```rust
let client = QueryClient::new();
client.provide();
let _sync = client.broadcast("my-app");
```

Every tab that joins the same channel shares cache writes: log in on one tab and the others have the user. Only scopes with `.with_ssr()` take part, since the data has to be serialized. Outside the browser, `LocalBroadcast` syncs clients in one process and `BroadcastTransport` adapts anything else.

## Native and embedded hosts

The library never assumes a browser. Where it runs decides who provides time and events:

- **Browser** — the default `browser` feature uses `setTimeout`, `Date.now()`, and the document's visibility and connectivity events.
- **Server and native** — tokio (or a helper thread) and `SystemTime` cover time; the shell reports focus and connectivity with `FocusManager::set_focused` and `OnlineManager::set_online`, and calls `client.mount()` if it does not use `provide()`.
- **A native Wasm guest** — build with the `guest` feature instead of `browser`. The runtime reports the time before each call into the guest, and the reserved `leptoskit.timer` plugin schedules real, cancellable sleeps. Retry backoff, debounce, and cache expiry wait there instead of firing at once. Dropping a waiting future cancels its timer.
- **Wasm hosted outside a browser by another shell** — build with `--no-default-features`, then `install_clock` and `install_sleep` before creating a client. Everything else is unchanged.

Every generated macOS, iOS, Android, Windows, Linux, terminal, and experimental HarmonyOS host provides the timer plugin automatically. Custom shells without it can install their own sleeper with `install_sleep`.
