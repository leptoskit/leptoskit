# Migrations

Each migration is a directory under `migrations/`. It holds `migration.sql` and `schema.json`, a snapshot of the tables after it runs. `registry.txt` lists the migrations in order. `leptoskit db migration create <name>` compares your tables with the latest snapshot and writes the SQL for the difference:

```console
$ leptoskit db migration create add karma
reading the tables in my_app_db
  + column users.karma (int32)
wrote migration 20261028T120000_add_karma in migrations/20261028T120000_add_karma
review migration.sql, then commit it with schema.json and registry.txt
```

It needs no database, so it gives the same result on every machine.

- **Renames.** When a column disappears and another appears, it asks whether that was a rename. Say so in the code to skip the question: `#[db(renamed_from = "handle")]`. Once the migration exists the hint does nothing, so remove it whenever you like.
- **Deleting data.** A step that would delete data, such as dropping a column, stops unless you pass `--allow-destructive`.
- **Removing a schema pack.** A pack the latest snapshot recorded can only disappear when you name it with `--drop-pack <name>`; `--allow-destructive` alone is not enough, because a missing `packs!` entry or dependency looks the same as a deliberate removal. Name each pack once, and only when it is actually gone from the export.
- **Data changes.** `--empty` writes a migration with no schema changes, for SQL you write yourself.
- **SQLite rebuilds.** Changes that SQLite can't make in place, such as adding a check, rebuild the table and copy its rows across.

Run `leptoskit db check` in CI. It fails when the tables changed without a migration. With sign-in's tables, it also fails when a table that holds an account's data can't follow a merge of two accounts; see [when two accounts merge](../22-database.md#when-two-accounts-merge).

## While `leptoskit dev` runs

Stopping the dev loop to write a migration after every change to a table breaks your flow. So `leptoskit dev` watches the crate that declares the tables, and when they change it compares them with the latest migration before it rebuilds the app:

```console
reading the tables in my_app_db
[db] the tables changed since the latest migration:
  + column notes.pinned (bool)
[db] wrote migration 20261030T141502_column_notes_pinned_bool; review it, then commit it with schema.json and registry.txt
[db] applied 20261030T141502_column_notes_pinned_bool to the development database
[web] rebuilt in 9.1s
```

- **Changes that keep every row**, such as a new table, column, or index, become a migration, as `leptoskit db migration create` would write it, applied to the development database straight away. Each change is its own migration; review them before you commit, as you would one you wrote.
- **Changes that would delete data**, such as removing a column, write and apply nothing. `leptoskit dev` lists them and asks you to run `leptoskit db migration create <name> --allow-destructive` yourself, so data is never deleted without you saying so.
- **Changes that need an answer**, such as a column that disappeared while another appeared, write nothing either. Mark a rename with `#[db(renamed_from = "...")]`, or run `leptoskit db migration create` and answer its question.
- **A migration the database refuses**, such as a new check that existing rows break, is removed again, and the error says why.

Set `watch = "report"` under `[db]` to only print what changed, or `watch = "off"` to ignore the tables.

### Push changes without migrations

While an idea takes shape, the tables change many times, and a migration for each step is noise to review and squash later. Set `watch = "push"` under `[db]`, and `leptoskit dev` applies each change straight to the development database without writing a migration:

```console
[db] pushed to the development database:
  + column notes.pinned (bool)
```

When the tables are right, `leptoskit db migration create <name>` writes one migration from the latest committed one to the tables as they are now, and the development database takes it over without running it, so its rows stay. `leptoskit db push` does what the dev loop does, outside it.

- **Deleting data needs consent.** A push that would drop a column or a table pushes nothing and says so; `leptoskit db push --allow-destructive` pushes it.
- **No migration lands on top of pushes.** While the development database has pushes, the server refuses to apply a migration it hasn't had, such as a teammate's you just pulled, and says to create your migration or `leptoskit db reset --yes`. Migrations it already has are fine, so the server still starts.
- **`leptoskit db status`** says when the database has pushes no migration records yet.

The server applies migrations as it starts:

```rust
let db = leptoskit::db::Db::connect(&url).await?;
for name in db.migrate(my_app_db::MIGRATIONS).await? {
	println!("applied migration {name}");
}
```

`migrations!("../migrations")` embeds them in the binary, and the build fails if one is missing or unlisted. Each migration runs in its own transaction. It's recorded in `_leptoskit_migrations` with a checksum of its SQL. On Postgres, an advisory lock keeps two servers from migrating at once. If an applied migration's SQL has changed since, the server stops rather than guessing. Applied migrations are history: make the change in a new one.

The rest of the commands work against a database:

| Command                    | What it does                                                                                                 |
| -------------------------- | ------------------------------------------------------------------------------------------------------------ |
| `leptoskit db status`      | Lists applied and pending migrations.                                                                        |
| `leptoskit db migrate`     | Applies pending migrations without starting the server.                                                      |
| `leptoskit db reset --yes` | Recreates a local database from the migrations, deleting its data. It refuses any database that isn't local. |
| `leptoskit db push`        | Applies the tables to the database without a migration, as push mode does.                                   |
| `leptoskit db branch list` | Lists each branch's database on the development Postgres; `prune --yes` deletes those of finished branches.  |

They read the URL from `--url`, or from `DATABASE_URL`. A Postgres app with neither uses [the development database](../22-database.md#a-database-while-you-develop).

## Explicit expansion windows

An older server normally refuses to start after a newer server applies a migration it does not know. For an application that deliberately supports overlapping versions, a migration window records the exact schema checkpoints those versions can share.

This protocol is for PostgreSQL servers. It does not run in browser or native clients, and SQLite rejects it. Managed deployment still requires maintenance for a schema change; preparing a window does not enable an automatic online deployment.

For example, after generating an expansion that adds a nullable column without a default, prepare a window from the last migration in the older build through the current registry:

```sh
lk db migration window --baseline 20261107T1200_initial --out expansion-window.json
```

The command reads the committed snapshots and SQL, writes a new file, and prints its SHA-256. It does not connect to a database, change migration checksums, or overwrite an existing file. Keep the digest in your approved release inputs separately from the file being delivered.

New database scaffolds embed their checkpoint and call `Db::migrate_startup`. With neither window variable set, startup uses ordinary strict migrations. To use a reviewed window, deliver its file and set both `LEPTOSKIT_MIGRATION_WINDOW` to its path and `LEPTOSKIT_MIGRATION_WINDOW_SHA256` to the independently approved digest. An incomplete configuration, changed file, or checkpoint outside the window stops startup. Existing applications need the startup integration before either version participates.

Both builds must already use the window protocol. At startup, each supplies its own embedded migrations and the snapshot beside its own last migration:

```rust
use leptoskit::db::MigrationWindow;

let window = MigrationWindow::from_json_pinned(&window_json, &approved_sha256)?;
db.migrate_in_window(MIGRATIONS, EMBEDDED_SCHEMA, &window).await?;
```

`EMBEDDED_SCHEMA` is the contents of that build's committed `schema.json`, included when it is compiled. Do not take it from the supplied window. Install the baseline using ordinary migrations before starting an expansion window. The older build can restart after the expansion; it leaves the new columns and history intact. A build outside the window, changed SQL, missing or unknown history, and unrecorded development pushes all fail.

For an existing server, `migration_schema!("../migrations")` embeds the latest snapshot as `Option<&'static str>`; pass it with your embedded `MIGRATIONS` to `Db::migrate_startup`. A server can also call `export_migration_contract_if_requested` before reading configuration or connecting to its database, returning immediately when it reports an export. Verified packaging uses this executable export to compare the checkpoint with the reproduced source. Exporting metadata alone does not authorize a release or prove the running server's behavior.

When a verified managed release descriptor includes a window, deployment delivers its exact file and startup pin automatically. The file is mounted read-only and checked before success is recorded. A conflicting host file stops deployment instead of being overwritten. First deploy the baseline without a window; window-bearing releases require that baseline to exist. Schema changes still require `--maintenance`, even when their window has been prepared.

The supported structural changes are plain new tables, nullable columns without defaults or generated expressions, and comments. Every SQL byte must match the supported generator. Custom SQL, changed constraints, indexes, renames, and dropped objects require a separately reviewed rollout. Your application must name columns in reads and writes and tolerate the new shape; a window does not prove business logic, positional inserts, `SELECT *`, or trigger behavior compatible.

All pending expansions and their history entries share one PostgreSQL transaction. Lock waits are limited to five seconds, statements to thirty seconds, and the attempt to sixty seconds. On timeout or a lost connection, inspect history before retrying: a commit may have reached the server. A digest binds the document's bytes; release approval and verifying the physical database remain separate responsibilities.

## Rolling back a migration

If a release changed the schema, restarting its previous image can fail because that image does not know the newer migrations. New `lk db migration create` migrations include `migration.sql` (up), `down.sql` (reverse), and `schema.json`. Existing migration directories remain valid; they need an authored, reviewed `down.sql` before they can be reversed.

For SQLite and Postgres, stop every application instance and job worker using the database, take and verify a backup, then run from the checkout that still contains the newer migrations:

```sh
lk db rollback --steps 1 --yes
```

The database comes from `db.url_env`, or `--url`. This command reverses the newest applied migration. Increase `--steps` to reverse several, newest first. It checks the applied forward SQL checksums and requires an intact registry prefix before running. Every selected reverse must be available before work begins. Schema changes and the corresponding history deletion commit together for each migration. If a later reverse fails, earlier successful reversals stay committed: inspect database status before retrying. On Postgres the operation shares the forward migration advisory lock. On SQLite each reverse uses an immediate transaction and checks foreign keys after table rebuilds.

An existing database that adopted a release consolidation retains the original migration rows as well as the consolidated row. That history is not an intact prefix of the shorter registry, so automatic rollback refuses it before running any reverse SQL. Use a reviewed forward repair or a verified backup recovery for that case; do not delete history rows to make rollback pass. A fresh database that applied only the consolidated registry can still use its reviewed reverse migrations.

For a rename or an added index, the generator can usually write a direct reverse. For data migrations and destructive changes, it writes `-- leptoskit: irreversible` into `down.sql`. A schema reverse cannot recreate deleted rows or reconstruct a dropped required column's values. Implement and review the missing recovery SQL before removing the marker; rollback refuses unresolved markers. Even an automatic down migration can delete data written since the up migration, such as rows in a newly added table. `--yes` acknowledges that risk; it does not restore data.

After reversal, check out the matching earlier application and start it against that schema. Restarting the newer build instead reapplies its pending up migrations. Forward checksums remain enforced; do not edit applied `migration.sql`. Rollback never automatically restores a backup or treats an unknown newer schema as compatible.
