# Long lists, a page at a time

A channel's history, an order queue, or a feed is too long to load at once, and it changes while someone scrolls.

Paging by offset breaks as soon as a row is inserted above the reader: every later page shifts by one, and a row shows up twice or not at all. A paginated live query keeps every loaded page live and keeps its boundaries where they were.

The query takes a `PageArgs` and returns a `Page`, and `rpc::paginate` reads one page of any query:

```rust
#[rpc::query]
pub async fn history(
	cx: &rpc::QueryCx,
	channel: Id<Channel>,
	page: rpc::PageArgs,
) -> rpc::Result<rpc::Page<Message>> {
	let messages =
		Message::query().filter(|message| message.channel.eq(channel));
	rpc::paginate(
		cx.db(),
		messages,
		&page,
		|message| message.id.desc(),
		|message| message.id,
	)
	.await
}
```

The order must be by a unique column, such as the id (leptoskit's ids are ordered by when they were created, so `id.desc()` is newest first). Leave the query itself unordered: a row's place in that order is its cursor.

On a screen, `use_live_paginated` builds the query for each page and loads them a `page_size` at a time:

```rust
let history = use_live_paginated(move |page| History { channel, page }, 50);

let rows = move || history.items();
let older = move || {
	history.has_more().then(|| {
		Button("Older messages").on_press(move || {
			history.load_more();
		})
	})
};
```

Every loaded page is its own live subscription, written into one `leptoskit_query` infinite query. Loading more pins the last page at the row it ended on, the way Convex's paginated queries do. From then on:

- a row inserted into page one makes page one longer, and page two stays as it was;
- a row deleted from page one makes it shorter, without pulling a row back from page two;
- the last page reads up to `page_size` rows after the page before it, so it takes in new rows at its end until the next `load_more`.

So a row is on exactly one page however the data moves, and each page updates live, as a patch of its rows. Each page re-runs only when a write could change its own range.

This works the same on the web and in native apps. While the server renders, and on a platform with no socket, it is an ordinary infinite query that fetches each page once.
