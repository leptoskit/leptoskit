# The database

Most apps keep their data in a database, and three things go wrong with it again and again. The tables in the code drift from the tables in the database. Migrations get written by hand and break on the one machine that had different data. And a row with a password hash or an email address ends up serialized straight into a response.

leptoskit's database layer answers each one. You declare the tables as Rust structs. `leptoskit db` generates the migrations by comparing those structs with the last migration. Every table also gets a `Public…` type, which leaves out the private columns and is the only form of a row a client ever receives. Postgres is the default; SQLite works the same way.

This page sets a database up, declares tables, and reads and writes them. The rest has a page each:

- [Links between tables](database/links.md): one row pointing at another, many-to-many links, and fetching linked rows in one query.
- [Who may see and change what](database/policies.md): rules on the table that every query obeys.
- [Run your own code when rows change](database/hooks.md): hooks on writes, and an audit log.
- [Views](database/views.md), [search text](database/search.md), [places and shapes](database/places.md), and [similar meaning](database/similar-meaning.md).
- [Refetch what changed](database/live.md): live tables, so clients see other people's writes.
- [Migrations](database/migrations.md): how `leptoskit db` writes, runs, and rolls them back.

## Start with a database

To undo a schema release, see [rolling back a migration](database/migrations.md#rolling-back-a-migration).

```sh
leptoskit new my_app --db          # Postgres
leptoskit new my_app --db sqlite   # SQLite
```

Next to the usual crates, the scaffold adds:

- `my_app_db`, the crate that declares the tables, with an example `Note` table;
- `migrations/`, empty until you create the first migration;
- a `[db]` table in `leptoskit.toml`;
- a server that applies pending migrations before it serves the first request;
- a `notes` query and an `add_note` mutation in `my_app_shared`, which every platform calls by name, and which the server answers at `POST /api/notes` and `POST /api/add_note` and over its live socket. They're published, so `leptoskit rpc generate` writes clients for them; [Sharing the RPC](13-sharing-the-rpc.md#in-a-new-app) shows one.

The app's home screen is a small notes screen built from those two operations. It shows loading, empty, failed, and loaded states, checks the body before it sends it, reports the save result, and has a Refresh button. In the browser it follows the live socket; native hosts (including iOS, Android, macOS, Linux, Windows, and the terminal) call the server through the HTTP plugin and Refresh.

Create the first migration, then run the app:

```sh
leptoskit db migration create init
leptoskit dev
```

A Postgres app reads its database from `DATABASE_URL`. While you develop, `leptoskit dev` provides one, as the next section explains. A SQLite app uses `my_app.sqlite3` in the directory it starts from, unless `DATABASE_URL` names another database. Keep a deployed app's `DATABASE_URL` in [Monosecret](secrets.md), leptoskit's secret manager; new projects resolve their secret manifest automatically during development.

## A database while you develop

A Postgres app needs a Postgres server, and installing and configuring one is a chore that has nothing to do with your app. So when `DATABASE_URL` isn't set, `leptoskit dev` runs one for you and hands the app server its URL:

```console
$ leptoskit dev
[db] downloading Postgres 18 once into /home/ada/.cache/leptoskit/postgresql; later runs reuse it
[db] started Postgres at postgres://postgres:***@localhost:54123/my_app?sslmode=disable
[web] running the app server on http://127.0.0.1:3000
```

- **The first run** downloads Postgres once, about 100 MB, into `~/.cache/leptoskit/postgresql` (or `$XDG_CACHE_HOME/leptoskit/postgresql`). Every project on the machine reuses it.
- **Your data** lives in the project's `.leptoskit/db/postgres`, which the scaffold's `.gitignore` leaves out, so it survives restarts. Delete that directory to start from nothing.
- **The server** listens only on this machine, on a port chosen on the first run, with a password kept in the same directory. It stops when `leptoskit dev` does.
- **`leptoskit db`** uses the same database when `DATABASE_URL` isn't set: `leptoskit db migrate`, `status`, and `reset` start it for the command, or use it while `leptoskit dev` has it running.

If the project uses [devenv](https://devenv.sh) and its `devenv.nix` turns on `services.postgres`, `leptoskit dev` uses that server instead and downloads nothing. Run `leptoskit dev` inside `devenv shell`, with `devenv up` running, and it creates the app's database there if it's missing:

```nix
# devenv.nix
{ ... }: {
  services.postgres.enable = true;
}
```

### A database for each branch

Switching git branches with one development database mixes them up: a feature branch adds a column, and back on `main` the app fails on a table it doesn't expect. So on the development Postgres each branch gets its own database, copied from the main branch's, rows and all, the first time you use the branch:

```console
$ git switch -c feat/karma
$ leptoskit dev
[db] branch `feat/karma` has its own database, `my_app__feat_karma`, copied from `my_app`
```

`leptoskit dev` follows `git switch` while it runs: it stops the app server, moves to the branch's database, brings it in step with the tables, and restarts the server on it. `leptoskit db migrate`, `status`, `push`, and `reset` use the branch's database too. The main branch, `main` or `master` or whatever `origin` points at, keeps the app's database, and so does a detached `HEAD`.

Postgres copies a database only while nothing is connected to it, so stop a `psql` session on the main branch's database before using a new branch. `leptoskit db branch list` shows each branch's database, and `leptoskit db branch prune --yes` deletes those whose branch is deleted or merged into the main branch; without `--yes` it only says what it would delete. Set `branch_databases = false` under `[db]` to share one database across branches. A database you name with `DATABASE_URL`, and SQLite apps, are left as they are.

To use a database of your own, set `DATABASE_URL`, and `leptoskit dev` leaves it to you. To never start one, set `dev_server = "off"` under `[db]`. To skip the download, set `LEPTOSKIT_POSTGRES_BIN` to the `bin` directory of a Postgres you've installed; `leptoskit dev` runs that instead. SQLite apps need no server, so none of this applies to them.

### See the data in a browser

While you build a feature you want to look at the rows it writes, and check that someone who isn't signed in can't see a draft. A SQL shell shows every row, whatever your policies say. The studio shows the database as your app sees it:

```console
$ leptoskit db studio
leptoskit db studio: http://127.0.0.1:52311/?token=6f3c…
```

Open that address. The studio runs inside your db crate's tests, so it reads each table through its own policies, as the viewer you pick at the top of the page:

- **Nobody**: an anonymous request, the default.
- **A persona**: a kind of request with an identity you type. With `leptoskit::auth`, `account` views the data as a signed-in account, by its ID. Register your own with `register_persona!` for the globals your policies read.
- **`system`**: every row, bypassing policies. You type why, and the audit log records it.

It has pages for each table's rows, with paging, a filter, and sorting by any column; the schema the next migration would see; the migrations and which this database has; the SQL each table's policies add for the current viewer; the audit log; and the live changes the viewer hears of. Columns marked `secret` always show as `‹secret›`.

**Changing rows.** Edits appear only in edit mode, which the header turns on. Each change shows what it will do and waits for you to confirm it, then runs through the table's own `save` or `delete`, as the current viewer, with its hooks, rules, policies, and audit log. A change the viewer may not make is refused with the policy's message.

**Who can reach it.** It listens on `127.0.0.1` only, on a free port unless you pass `--port`, and answers only requests that carry the token printed for this run and name that address, so other machines and other sites in your browser can't use it. `leptoskit dev --studio` runs it beside the app.

**It never ships.** The studio exists only in builds with debug assertions: `leptoskit db studio` builds your db crate's tests with the `studio` feature of `leptoskit_db` (or `db-studio` of `leptoskit`), and a release build leaves all of it out, even with the feature on.

## Declare a table

A table is a struct with `#[table]`. Each field is a column, and `#[db(...)]` adds the rules the database enforces:

```rust
use leptoskit_db::Id;
use leptoskit_db::Timestamp;
use leptoskit_db::table;

/// Someone with an account.
#[table(name = "users", public)]
pub struct User {
	pub id: Id<User>,
	#[db(unique, min_len = 3, max_len = 32, regex = "^[a-z0-9_]+$")]
	pub handle: String,
	#[db(private)]
	pub email: String,
	#[db(secret)]
	pub password_hash: String,
	#[db(min = 0, default = 0)]
	pub karma: i32,
	#[db(created_at)]
	pub created_at: Timestamp,
	#[db(updated_at)]
	pub updated_at: Timestamp,
}

/// Something a user wrote.
#[table(name = "posts", public, index(author_id))]
pub struct Post {
	pub id: Id<Post>,
	#[db(on_delete = cascade)]
	pub author_id: Id<User>,
	#[db(min_len = 1, max_len = 200)]
	pub title: String,
	#[db(one_of("draft", "published"), default = "draft")]
	pub status: String,
}

leptoskit_db::export_schema!();
```

That declares:

- `User`, the full row, which exists only on the server;
- `NewUser`, to insert one, without the ID or the timestamps, which the database fills in;
- `PublicUser`, which leaves out `email` and `password_hash` and is serializable. `public` on the table is what generates it;
- `UserColumns`, the typed columns that queries use.

IDs are UUIDv7 values, typed by their table: an `Id<User>` can't be passed where an `Id<Post>` is expected, and a field of type `Id<User>` is a foreign key to `users`.

The rules come in four kinds:

- **Text:** `min_len`, `max_len`, `regex`, `one_of(...)`.
- **Numbers:** `min`, `max`.
- **Keys and indexes:** `unique`, `key`, `index(...)`, `on_delete`.
- **Timestamps:** `created_at`, `updated_at`, `deleted_at`.

The rules are checked twice. Rust validates a row before it's written, so the error names the column. The database checks again with constraints, so a row written another way can't break them.

`export_schema!()` lets `leptoskit db` read the tables. It does nothing in a normal build.

## Private and secret columns

`#[db(private)]` leaves a column out of the `Public…` type. Use it for what only the server needs, such as an email address. `#[db(secret)]` does the same, and also hides the value from the row's `Debug` output, so a password hash never reaches a log line.

A client compiles only the `Public…` types. `User` itself is an empty type in the browser and in native apps. `Id<User>` still works there, but nothing on a client can build or read a full user. Return `PublicUser` from the server:

```rust
pub async fn profile(
	Extension(db): Extension<Db>,
	Path(id): Path<Id<User>>,
) -> Result<Json<PublicUser>, StatusCode> {
	let user = User::get(&db, id).await.map_err(status)?;
	Ok(Json(user.into()))
}
```

`status` turns a `DbError` into an HTTP status, as in the scaffold's `rpc` module.

### Show private columns to the people they belong to

Someone looking at their own account should see their email address; nobody else should. With only `PublicUser`, the server either leaves the email out for everyone or writes a second struct by hand and copies fields into it, which drifts the first time a column changes. Declare the audience on the table instead, and mark which private columns it sees:

```rust
#[table(name = "users", public, projection(SelfUser))]
pub struct User {
	pub id: Id<User>,
	pub handle: String,
	#[db(private, in(SelfUser))]
	pub email: Email,
	#[db(private)]
	pub risk_score: i32,
	#[db(secret)]
	pub password_hash: String,
}

// The signed-in user's own account.
pub async fn me(db: Db, id: Id<User>) -> Result<SelfUser, DbError> {
	Ok(User::get(&db, id).await?.into())
}
```

`SelfUser` holds every public column, plus `email`. It is serializable, carries the same rules for forms and generated clients as `PublicUser`, and, like it, compiles on every platform, so the web, iOS, Android, macOS, Windows, Linux, terminal, and HarmonyOS clients all receive the same type. A table can declare several projections, `projection(SelfUser, Staff)`, and a column can be in several, `in(SelfUser, Staff)`. A `secret` column is never in one: it never leaves the server.

## Values that are valid by construction

A handle shows up in many places: the users table, a mention in a comment, a form, a URL. Repeating `min_len = 4, max_len = 20, regex = …` on every column is how one of them ends up checked differently. Declare the rules once, on a type:

```rust
use leptoskit_db::Scalar;

/// A public handle.
#[derive(Scalar, Clone, Debug, PartialEq, Eq, Hash)]
#[db(min_len = 4, max_len = 20, regex = "^[a-z0-9_]+$", normalize(trim, lowercase))]
pub struct Handle(String);

let handle = Handle::parse(" Ifiok_Jr ")?;   // "ifiok_jr"
assert!(Handle::parse("no").is_err());
```

A scalar can only be made through `parse`, which normalizes the value and then checks it, so a `Handle` that exists is valid. Use it as a column type, and every column of that type gets the rules as database checks:

```rust
#[table(name = "users", public)]
pub struct User {
	pub id: Id<User>,
	#[db(unique)]
	pub handle: Handle,
	#[db(private)]
	pub email: Email,
}

User::query().filter(|user| user.handle.eq(Handle::parse("Ada")?)).first(&db).await?;
```

The same type works on the client. `PublicUser` carries a `Handle`. Deserializing one goes through `parse`, so bad input never reaches a server function, and its JSON Schema carries the rules for generated clients. A form can call `Handle::parse` before it sends anything.

A scalar wraps a `String` or a number. Text scalars take `min_len`, `max_len`, `regex`, and `normalize` (`trim`, `lowercase`, `uppercase`, or several: `normalize(trim, lowercase)`). Number scalars take `min` and `max`:

```rust
#[derive(Scalar, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[db(min = 1, max = 5)]
pub struct Stars(i16);
```

Three come built in:

- `Email`, trimmed and lowercased. Its check is pragmatic: one `@`, no spaces, and a dot in the domain.
- `Url`, for `http` and `https` addresses.
- `Slug`, such as `hello-world-2`.

Two more come with the `solana` feature of `leptoskit_db`, which sign-in turns on: `Pubkey`, a Solana address such as `9WzDXwBbmkg8ZTbNMqUxvQRAyrZzDsGYdLVL9zYtAWWM`, and `Signature`. Both are base58 text and parse strictly: the text must decode to exactly 32 bytes for an address, or 64 for a signature, so an address that parses is one a wallet could hold. `to_bytes()` and `from_bytes()` convert to and from the raw bytes.

```rust
use leptoskit::db::Pubkey;

#[table(name = "vaults")]
pub struct Vault {
	pub id: Id<Vault>,
	/// Who may change the vault: whoever holds this wallet.
	pub treasury: Pubkey,
}
```

A rule can then say "the owner of this wallet", with the signed-in person's linked wallets; see [wallets in rules](23-sign-in.md#rules-about-the-signed-in-person).

Postgres checks a `regex` in the database. SQLite leaves it to the app, and a row whose value breaks the pattern can't be read back as the scalar.

## Columns many tables share

Most tables want `created_at` and `updated_at`, and an order wants a billing address and a shipping address with the same columns. Declare a set of columns once with `#[db::mixin]`, and flatten it into any table:

```rust
/// A postal address.
#[db::mixin(index(city))]
pub struct Address {
	#[db(max_len = 100)]
	pub street: String,
	pub city: String,
	#[db(private)]
	pub notes: Option<String>,
}

#[table(name = "orders", public)]
pub struct Order {
	pub id: Id<Order>,
	pub total: i64,
	#[db(flatten, prefix = "billing_")]
	pub billing: Address,
	#[db(flatten, prefix = "shipping_")]
	pub shipping: Address,
	#[db(flatten)]
	pub times: db::Timestamps,
}

order.billing.city;                                         // fields live where you'd expect
Order::query().filter(|order| order.billing_city.eq("Lagos")); // columns keep flat names
```

The table gets the mixin's columns as if they were declared in place: `billing_street`, `billing_city`, and so on. A `prefix` lets one mixin appear twice. The mixin's own rules come along: its fields' `#[db(...)]` options, and the indexes and unique constraints on `#[db::mixin(...)]`.

What the other generated types hold:

- **`PublicOrder`** nests each mixin as its public type. Here that's `PublicAddress`, which leaves out `notes`.
- **`NewOrder`** takes a mixin whole when an insert provides all of its fields. A mixin the database layer fills in completely, such as `db::Timestamps`, is left out of the insert type. A mixin it fills in partly gets a `New…` struct of the remaining fields.

Three mixins come built in:

- `db::Timestamps`: `created_at` and `updated_at`.
- `db::SoftDelete`: `deleted_at`, so deleting the row hides it rather than removing it.
- `db::Versioned`: a `version` for optimistic concurrency. `save` writes the row only while its version is the one it read, then increments it, so two people editing the same row can't silently overwrite each other. The second save fails with `DbError::Stale`; read the row again and retry. Bulk updates increment the version too.

To write code once for every table with a mixin, use `HasMixin`:

```rust
fn created<T: db::HasMixin<db::Timestamps>>(row: &T) -> db::Timestamp {
	row.mixin().created_at
}
```

## Columns the database computes

Handles should be unique whatever their case, so `Ada` and `ada` can't both sign up, and found the same way. Lowercasing in every query can't use an index, and storing a lowercase copy yourself means every write has to remember to update it. Let the database compute the copy instead:

```rust
#[table(name = "users", public)]
pub struct User {
	pub id: Id<User>,
	pub handle: String,
	#[db(generated = "lower(handle)", unique)]
	pub handle_key: String,
	#[db(generated(postgres = "char_length(handle)", sqlite = "length(handle)"))]
	pub handle_length: i32,
}

let ada = NewUser { handle: "Ada".into() }.insert(&db).await?;
assert_eq!(ada.handle_key, "ada");
User::query().filter(|user| user.handle_key.eq("ada")).one(&db).await?;
```

A generated column is SQL over the row's other columns, which the database stores with the row and recomputes on every write, so it can be indexed and unique like any other. Write one expression for both databases with `generated = "…"`, or one each with `generated(postgres = "…", sqlite = "…")` where their functions differ.

- **Nothing writes it.** `NewUser` has no `handle_key`. `insert`, `upsert`, and `save` return the row with the values the database computed, and `User::update().set(…)` on a generated column fails with `DbError::Encode`. Until the row is written, `NewUser::into_row()` holds the type's `Default` value, so a generated column's type must have one.
- **Reads see it.** Filters, orderings, shapes, and the `Public…` type read it like any column; mark it `private` to keep it on the server.
- **What it can't be.** A generated column can't be the key, a link, a timestamp, or have a `default` or rules such as `min_len`; put rules on the columns it's computed from. A schema pack's tables can't have one, since its SQL is written for particular databases.
- **Changing one.** To change how a column is computed, add a new column under another name and drop the old one: `leptoskit db migration create` refuses to change the expression in place, since the migration would also have to rebuild its indexes. Postgres won't change the type of a column while a generated column reads it, so drop the generated column in the migration that changes the type, which drops it first, and add it back in the next one.

## Read and write

```rust
let ada = NewUser {
	handle: "ada".into(),
	email: "ada@example.com".into(),
	password_hash,
	karma: 0,
}
.insert(&db)
.await?;

let top = User::query()
	.filter(|user| user.karma.gte(10) & user.handle.contains("a"))
	.order_by(|user| user.karma.desc())
	.limit(20)
	.all(&db)
	.await?;

let mut user = User::get(&db, ada.id).await?;
user.karma += 1;
user.save(&db).await?;

User::update()
	.filter(|user| user.handle.eq("ada"))
	.set(|user| user.karma, 7)
	.run(&db)
	.await?;
```

Queries end in `all`, `first`, `one`, `count`, `exists`, `delete`, or `destroy`. `User::find` returns `Option<User>`, and `User::get` returns an error when no row matches. To insert a row, or update it when a unique column already has the value, use `upsert(&db, |user| user.handle)`.

A table with a `deleted_at` column deletes softly. `delete` sets the timestamp, queries skip those rows unless you add `with_deleted()`, and `destroy` removes the row for good.

Transactions commit when the closure returns `Ok` and roll back otherwise:

```rust
let post = db
	.transaction(async |tx| {
		let author = NewUser { /* ... */ }.insert(tx).await?;
		NewPost { author_id: author.id, title: "Hello".into(), status: "draft".into() }
			.insert(tx)
			.await
	})
	.await?;
```

`DbError` says what went wrong (`NotFound`, `Conflict`, `ForeignKey`, `Check`, or `Invalid`) and names the table, never the values, so passing it on with `?` can't leak data.

### Code that only reads

A helper that only looks things up shouldn't be able to change anything by mistake. Take `&impl db::Read` instead of `&impl db::Connection`:

```rust
async fn unread_count(db: &impl db::Read, user: Id<User>) -> db::Result<u64> {
	Message::query().filter(|message| message.to_id.eq(user) & message.read_at.is_null()).count(db).await
}
```

Every query, count, `get`, `find`, link accessor, shape, search, and nearest-place lookup takes a `Read`, and `Db` and `Tx` are both, so callers pass what they already have. Writes need a `Connection`, so `insert`, `save`, `update`, and `delete` don't compile inside such a function. Like the rest of the database layer, this runs on the server.

`db::Tracked` wraps a connection and records what each read through it looked at: the table, the filter combined with the access policy and soft deletes, the order and limit, and the keys of the rows it returned. It only reads. An `#[rpc::query]` body reads through one, which is why a query can't write, and how real-time queries tell which writes can change their results. SQL you write yourself has to say which tables it reads before a tracked connection will run it:

```rust
let rows = db::Statement::new("SELECT count(*) FROM posts WHERE score > $1", vec![db::Value::Int(10)])
	.reads::<Post>()
	.fetch(&tracked)
	.await?;
```

## Tables that come from a library

Some features bring their own tables: sign-in needs accounts and sessions, and an audit log needs its entries. A library ships them as a **schema pack**, and your app adds it in the crate that declares your tables:

```rust
leptoskit::db::packs!(leptoskit_auth);
```

The pack's tables join your schema, in the pack's own namespace (`auth.sessions` on Postgres, `auth_sessions` on SQLite). They show up in your next `leptoskit db migration create` for you to review, like changes to your own tables. Your code reads them, and links to them with `Id<auth::Account>`, under the pack's policies. Only the pack's own functions write them: their generated write methods are private to the pack's crate.

`packs!` is also the app's declaration of which packs it expects. The snapshot written beside each migration records every pack and the tables it owns, so a pack cannot quietly fall out of the link and turn into a set of dropped tables:

- Export refuses when `packs!` names a pack that exports no tables, including before the first migration exists.
- `db migration create`, `db push`, `db migration consolidate`, and the development watch refuse to remove a pack the latest snapshot recorded, or one a push recorded, until you name it with `--drop-pack <name>`. `--allow-destructive` does not cover a pack removal: accidentally dropping an omitted dependency looks exactly like deliberately deleting every table the pack owns.
- A pack that a declared pack builds on is expected too, so `packs!(leptoskit_idp)` without the `auth` pack says which one is missing.
- Changes inside a present pack, such as adding a column to one of its tables, are ordinary changes and need no special flag.

Push mode records changes to pack membership even when the tables stay the same. That record protects a newly linked pack on the next push. To commit a membership change that needs no SQL, use `db migration create record_packs --empty`; migration creation also checks the pack membership in any development push it adopts. Amending or consolidating a draft checks both the schema being replaced and its earlier migration baseline.

To write a pack, give its tables a `pack`, and declare the pack's identity and tables once, so `packs!` can link every one of them even when the app never names a pack type:

```rust
#[db::table(name = "sessions", pack = "auth")]
pub struct Session { … }

leptoskit_db::schema_pack!(
	name = "auth",
	tables = [Session, /* every table the pack owns */],
);
```

A pack serves apps on either database, so its tables must work on both. Exporting the schema refuses pack tables with a type only one database has, a raw SQL default or check, or a link to a table outside the pack. A pack must own at least one table; `live` and `audit` are leptoskit's builtin packs and follow the `live` and `audit` table flags instead.

## When two accounts merge

With [sign-in](23-sign-in.md), people can merge a second account into their main one and bring its data along, as described in [merging accounts](auth/merging.md). Your tables say how their rows move, so most apps write no merge code.

The schema already knows which tables hold an account's data: every foreign key to `auth.accounts`, or to a table that shares the account's key, such as your `users`. Each table's rows move by its `on_account_merge` strategy:

```rust
#[table(name = "posts")]                                                   // reassign, the default
pub struct Post { /* author_id: Id<Account> */ }

#[table(name = "follows", unique(follower_id, topic), on_account_merge = reassign_skip_conflicts)]
pub struct Follow { /* follower_id: Id<Account>, topic: String */ }

#[table(name = "prefs", on_account_merge = keep_newest)]                   // one row each, with updated_at
pub struct Pref { /* #[db(unique)] user_id: Id<Account>, … */ }

#[table(name = "drafts", on_account_merge = keep_survivor)]
pub struct Draft { /* user_id: Id<Account> */ }

#[table(name = "balances", on_account_merge = custom)]                     // your OnMerge moves them
pub struct Balance { /* #[db(unique)] user_id: Id<Account>, cents: i64 */ }
```

| Strategy                  | What happens to the other account's rows                                                  |
| ------------------------- | ----------------------------------------------------------------------------------------- |
| `reassign` (the default)  | They move. One that breaks a unique constraint stops the whole merge, and nothing changes |
| `reassign_skip_conflicts` | They move, except those that would duplicate one of the survivor's, which are dropped     |
| `keep_newest`             | For one row per account: whichever of the two rows was updated more recently stays        |
| `keep_survivor`           | They're dropped; the survivor's rows are the ones that count                              |
| `custom`                  | Your `auth::OnMerge::merge_custom` moves them, in the merge's transaction                 |

A table keyed by the account, such as `users`, keeps the survivor's row; `OnMerge::merge_profile` can copy anything worth keeping from the other one before it's deleted. Its strategy may only be `keep_survivor` (the default) or `custom`.

A reference inside a unique constraint, like `follows` above, would collide if moved blindly, so `leptoskit db check` fails until its table says what to do:

```text
merging accounts can't bring their data along until every table says how:
  follows.follower_id is in a unique constraint, so merging accounts could collide: add `on_account_merge = reassign_skip_conflicts`, `keep_survivor`, `keep_newest`, or `custom` to #[db::table]
```

Until every table is covered, and while any table is `custom` without your `OnMerge`, people can still merge accounts, but only by moving the sign-in methods and deleting the other account's data. A strategy changes no tables, so it never needs a migration. Foreign keys only count when they're declared: a column marked `no_foreign_key` isn't found.

## Configuration

```toml
[db]
dialect = "postgres" # or "sqlite"
crate = "my_app_db" # the crate that declares the tables; this is the default
features = ["server"] # the features that compile its server side
migrations = "migrations" # relative to the project root
url_env = "DATABASE_URL" # where status, migrate, and reset find the database
dev_server = "auto" # "devenv", "embedded", or "off"; Postgres only
watch = "migrate" # or "push", "report", or "off"
branch_databases = true # a database per git branch on the development Postgres
policies = "orm" # or "rls": Postgres enforces policies too
live_capture = "triggers" # or "replication": read live changes from Postgres's write-ahead log
live_retention_minutes = 15 # how long the change log is kept; 0 keeps all of it

[db.geo]
geopackage = false # SQLite: keep GeoPackage metadata for GIS tools
```

An empty `[db]` table uses every default. `dev_server` picks the development database when `DATABASE_URL` isn't set: `auto` uses devenv's `services.postgres` when `devenv.nix` turns it on and the embedded server otherwise, `devenv` and `embedded` choose one, and `off` starts none. `watch` says what `leptoskit dev` does when the tables change.
