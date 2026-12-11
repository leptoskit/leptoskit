# Views

Some reads are the same aggregate everywhere: each author's post count, a leaderboard. Declare it once as a view, which the migrations create, and read it like a table:

```rust
/// How much each author has written.
#[db::view(name = "author_stats", public, sql = "
	SELECT author_id, count(*) AS posts, max(score) AS best
	FROM posts WHERE deleted_at IS NULL GROUP BY author_id")]
#[db::policy(select, |stats, cx| cx.global(|viewer: &Viewer| stats.author_id.eq(viewer.0)))]
pub struct AuthorStats {
	pub author_id: Id<User>,
	pub posts: i64,
	#[db(private)]
	pub best: i64,
}

let busy = AuthorStats::query().filter(|stats| stats.posts.gt(10)).all(&db).await?;
let author = busy[0].author(&db).await?;
```

The struct's fields are the query's columns, in order; a field takes only `column`, `private`, `secret`, and `in(...)`, and `public` and `projection(...)` give it client types as on a table. When the databases need different SQL, write `sql(postgres = "…", sqlite = "…")`.

A view's query reads every row of its tables, whatever their policies (unless [the database enforces policies too](policies.md#enforce-policies-in-the-database-too)), so give the view its own `#[db::policy(select, …)]` rules: they apply to it as to a table, and a view with none is open to server code, as a table with none is. Nothing writes to a view; a bulk write on one fails with `DbError::ReadOnly`.

`materialized` keeps the rows the query returned until you refresh it, for queries too slow to run on every read:

```rust
#[db::view(
	name = "leaderboard",
	materialized,
	sql = "SELECT author_id, count(*) FROM posts GROUP BY author_id"
)]
pub struct Leaderboard {
	pub author_id: Id<User>,
	pub posts: i64,
}

Leaderboard::refresh(&db).await?;
```

On Postgres it's a materialized view. SQLite has none, so it's a table that `refresh` empties and fills again in one transaction. Either way, readers see the old rows or the new ones, never a mix.

A materialized view takes `index(...)` and `unique(...)` over its columns, as a table does. On Postgres, `refresh` locks out readers while the query runs; with a `unique(...)` index the view also gets `refresh_concurrently`, which lets them carry on and changes only the rows that differ. On SQLite, `refresh_concurrently` is `refresh`, whose transaction already lets readers carry on.

```rust
#[db::view(name = "leaderboard", materialized, unique(author_id), index(posts), sql = "…")]
pub struct Leaderboard { … }

Leaderboard::refresh_concurrently(&db).await?;
```

A view can read another view: migrations create each view after the views its query names, and drop it before them. Shapes can start from a view, too: `AuthorStats::query().shape::<StatsCard>()` with `#[db(from = AuthorStats)]`, following the view's `Id<T>` columns with `via`.

A view's SQL reads its tables directly, so a tracked read can't see what it read. Name them with `reads(...)`, as in `#[db::view(name = "author_stats", reads(Post), sql = "…")]`; a tracked read of a view that doesn't fails with `DbError::UndeclaredRead` rather than miss a change. A materialized view holds its own rows until it's refreshed, so it needs none.

Migrations create views after every table change and drop them before. A view's SQL isn't parsed, so when a migration changes a table in a way a view could notice, it drops and recreates every view, which refills materialized ones.
