# Refetch what changed

A page that lists posts shows stale data the moment someone else writes one, and polling every few seconds is wasteful and still late. Mark the table `live`, and every committed write to it says which rows changed, so each client refetches exactly the queries those rows touch:

```rust
#[table(name = "posts", public, live)]
#[db::policy(select, |post, cx| post.published.eq(true) | cx.global(|viewer: &Viewer| post.author_id.eq(viewer.0)))]
pub struct Post { … }
```

On the server, give each signed-in client a feed of changes made from its request's handle, and send each one over whatever your app uses to push to clients, such as server-sent events or a WebSocket:

```rust
let mut changes = request_db.changes().await?;
loop {
	let invalidation = changes.next().await?;
	send(serde_json::to_string(&invalidation)?).await?;
}
```

On the client, in the web app or the native app's interface, tag queries with the tables and rows they read, and apply each invalidation with `leptoskit_query` (with the `db` feature, which `leptoskit`'s `db` and `query` features turn on together):

```rust
use leptoskit_query::live::{row_tag, table_tag};

fn posts() -> QueryScope<(), Vec<PublicPost>, ServerFnError> {
	QueryScope::new(|()| list_posts())
		.with_tags_for(|()| vec![table_tag("posts")])
}

fn post() -> QueryScope<Id<Post>, PublicPost, ServerFnError> {
	QueryScope::new(get_post)
		.with_tags_for(|id| vec![row_tag("posts", [id])])
}

client.apply_invalidation(&invalidation);
```

A change to a post refetches queries tagged with its table and with its own row, and nothing else.

- **Invalidate, don't replicate.** An invalidation carries the table and the changed rows' keys, never their data. The refetch goes through the same policies as any query.
- **Nobody learns about rows they can't see.** A subscriber hears of a change only when its `select` policy allows the row as it was before the write or as it is after it, so a post made private still reaches the readers who saw it, and a private draft reaches only its author. Secret columns never take part, so a policy that reads one never matches a change: it fails closed.
- **Every write counts, whoever makes it.** Marking a table `live` gives it triggers in its next migration, which record every insert, update, and delete in the database's change log as part of the same transaction. Writes from your app, from raw SQL, from `psql`, and from other services all reach subscribers, and so do the rows the database deletes or empties through `on_delete` cascades.
- **Only what commits, in order.** Each transaction that wrote a live table gets the next number in one version line when it commits, and never one that rolls back. A feed hears each transaction once, all of its rows together, in commit order.
- **Every server hears every change.** On Postgres, a commit wakes every server sharing the database through `LISTEN`/`NOTIFY`; the first `changes()` call opens a listening connection. On SQLite, commits through your app wake its own feeds at once, and another server process writing to the same file wakes them within a quarter of a second. Writes from a process that isn't a leptoskit app, such as the `sqlite3` shell, are recorded too, and reach subscribers with your app's next write.
- **Nothing is missed when a connection drops.** A feed reads the change log after the last version it heard, so a subscriber that falls behind, or a server that loses its connection to the database for a while, catches up on every change instead of starting over.
- **Resume where a client left off.** `next_versioned()` returns each invalidation with its version, and `changes_since(version)` starts a feed after it, so a client that reconnects hears only what it missed.

## Keep the change log small

The change log keeps a copy of each written row, without its `secret` columns. Leave out a large column that no screen filters on, such as an image or a vector, with `#[db(live = skip)]`:

```rust
#[table(name = "photos", public, live)]
pub struct Photo {
	pub id: Id<Photo>,
	pub caption: String,
	#[db(live = skip)]
	pub thumbnail: Vec<u8>,
}
```

A skipped column is still named when an update changes it, but its value never enters the log, so, as with a secret column, a policy that reads it never matches a change.

Old entries are pruned on a schedule. The background job workers (`rpc::server::Jobs`, see [Background work](../24-background-work.md)) do it for you, keeping the last 15 minutes unless `[db] live_retention_minutes` says otherwise. An app without job workers starts the same upkeep when its server starts:

```rust
let upkeep = db.live_maintenance(
	Duration::from_secs(15 * 60),
	Duration::from_secs(60),
);
// …and at shutdown:
upkeep.shutdown().await;
```

Run it on every server: they take turns, so only one prunes at a time. On Postgres the log is split into partitions, and pruning drops whole partitions rather than deleting rows, so it stays cheap however busy the app is; dropping one locks the log for a moment, and a server that can't get the lock within a second tries again next round. A feed that was further behind than the retention hears `Invalidation::Everything` once and carries on, and `apply_invalidation` refetches every query with a database tag. `Everything` also arrives for a change to a table this build doesn't know, as during a rolling deploy. To prune once, from a script, call `db.prune_changes(Duration::from_secs(15 * 60))`.

`leptoskit db check --live` checks that a database's triggers are the ones the schema expects, which catches a database edited by hand, and warns about wide columns copied into the log.

## Capture changes from the write-ahead log

Capture triggers cost something on every write to a live table: the transaction writes a second row for each row it changes, and each commit takes its version one at a time, at the very end. Most apps never notice. An app committing thousands of transactions a second to live tables does: the version line becomes the limit, and the log doubles the write traffic to those tables.

On Postgres, logical replication lifts both limits. Postgres already writes every change to its write-ahead log, in commit order; replication capture reads it from there instead:

```toml
[db]
live_capture = "replication"
```

The next migration drops the capture triggers and publishes the live tables instead. One of your servers then reads each committed transaction from the write-ahead log and records it in the same change log, with versions in the order Postgres committed them. Writers pay nothing extra, and nothing about feeds, invalidations, policies, or clients changes. The job workers start capture on every server where `leptoskit_rpc` has its `postgres` feature (the `leptoskit` crate's `db-postgres` turns it on); without job workers, start it yourself:

```rust
let capture = db.capture_changes();
// …and at shutdown:
capture.shutdown().await;
```

Every server may run it. One captures at a time, and when that server stops or its connection dies, another takes over within a second.

What's different from triggers:

- **A change reaches the log a moment after it commits**, a tenth of a second by default, rather than with the commit. Feeds already wait for changes, so screens don't notice. Code that must know the log has a write, such as a test that starts a feed right after writing, can wait with `db.live_caught_up().await`.
- **Emptying a table is noticed.** Triggers don't see `TRUNCATE`; replication does, and everyone hears `Everything`.
- **Switching modes costs one refetch.** Writes in the moment between the migration and capture starting can't be read back, so clients hear `Everything` once. Switching back to triggers does the same.
- **Columns Postgres computes itself** (`#[db(generated = …)]`) aren't part of what logical replication sends, so they aren't in the log's copy of the row, and a policy that reads one fails closed, as with a secret column.
- **Actors and origins** are recorded as with triggers, through a small message each transaction that names them writes at commit. Raw SQL that sets `leptoskit.user_id` or `leptoskit.origin` itself is recorded without them.

What it needs:

- **`wal_level = logical`** on the Postgres server, which takes a restart.
- **A role allowed to replicate.** The servers connect as a role with the `REPLICATION` attribute (or a superuser), because capture holds a replication slot. The role that runs migrations must own the live tables to publish them.
- **A direct connection**, as `LISTEN` already needs: capture holds one session for as long as it runs, which PgBouncer in transaction mode can't give it.
- **A managed Postgres that allows logical replication.** Amazon RDS and Aurora turn it on with `rds.logical_replication = 1` in the parameter group, Google Cloud SQL with the `cloudsql.logical_decoding` flag, and Azure Database for PostgreSQL flexible server with `wal_level = logical`; Supabase, Neon (in the project's settings), and Crunchy Bridge allow it too. A service that won't let you create replication slots can't use it: stay with triggers.

Postgres keeps the write-ahead log that capture hasn't read yet. While some server captures, that's a fraction of a second's worth; if none does for a long time, it grows until the disk fills. A server whose capture stops says so on standard error, `db.live_stats().await?.live_capture_lag` reports how many bytes it's behind, and `leptoskit db check --live` warns when nothing is capturing. To stop for good, set `live_capture = "triggers"` and migrate: the next capture check drops the slot.

This is a server setting for Postgres only. SQLite always captures with triggers, and the web and native apps are the same in both modes.
