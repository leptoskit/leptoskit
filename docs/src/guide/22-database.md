# The database

Most apps keep their data in a database, and three things go wrong with it again and again. The tables in the code drift from the tables in the database. Migrations get written by hand and break on the one machine that had different data. And a row with a password hash or an email address ends up serialized straight into a response.

leptoskit's database layer answers each one. You declare the tables as Rust structs. `leptoskit db` generates the migrations by comparing those structs with the last migration. Every table also gets a public type (`PublicUser` for `User`), which leaves out the private columns and is the only form of a row a client ever receives. Postgres is the default; SQLite works the same way.

This page sets a database up, declares tables, and reads and writes them. The rest has a page each:

- [A database while you develop](database/development.md): the Postgres server `leptoskit dev` runs for you, a database for each branch, and a browser view of the data.
- [Links between tables](database/links.md): one row pointing at another, many-to-many links, and fetching linked rows in one query.
- [Who may see and change what](database/policies.md): rules on the table that every query obeys.
- [Run your own code when rows change](database/hooks.md): hooks on writes, and an audit log.
- [Shared and computed columns](database/columns.md): columns declared once for many tables (timestamps, soft deletes, versions), and columns the database computes.
- [Views](database/views.md), [search text](database/search.md), [places and shapes](database/places.md), and [similar meaning](database/similar-meaning.md).
- [Tables that come from a library](database/packs.md): schema packs, such as sign-in's tables.
- [When two accounts merge](database/account-merges.md): how each table's rows follow a merge of two accounts.
- [Refetch what changed](database/live.md): live tables, so clients see other people's writes.
- [Migrations](database/migrations.md): how `leptoskit db` writes, runs, and [rolls them back](database/migrations.md#rolling-back-a-migration).

## Start with a database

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

A Postgres app reads its database from `DATABASE_URL`. While you develop, `leptoskit dev` provides one, as [A database while you develop](database/development.md) explains. A SQLite app uses `my_app.sqlite3` in the directory it starts from, unless `DATABASE_URL` names another database. Keep a deployed app's `DATABASE_URL` in [Monosecret](secrets.md), leptoskit's secret manager; new projects resolve their secret manifest automatically during development.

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
		NewPost {
			author_id: author.id,
			title: "Hello".into(),
			status: "draft".into(),
		}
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
	Message::query()
		.filter(|message| message.to_id.eq(user) & message.read_at.is_null())
		.count(db)
		.await
}
```

Every query, count, `get`, `find`, link accessor, shape, search, and nearest-place lookup takes a `Read`, and `Db` and `Tx` are both, so callers pass what they already have. Writes need a `Connection`, so `insert`, `save`, `update`, and `delete` don't compile inside such a function. Like the rest of the database layer, this runs on the server.

`db::Tracked` wraps a connection and records what each read through it looked at: the table, the filter combined with the access policy and soft deletes, the order and limit, and the keys of the rows it returned. It only reads. An `#[rpc::query]` body reads through one, which is why a query can't write, and how real-time queries tell which writes can change their results. SQL you write yourself has to say which tables it reads before a tracked connection will run it:

```rust
let rows = db::Statement::new(
	"SELECT count(*) FROM posts WHERE score > $1",
	vec![db::Value::Int(10)],
)
.reads::<Post>()
.fetch(&tracked)
.await?;
```

## Private and secret columns

`#[db(private)]` leaves a column out of the public type (`PublicUser`). Use it for what only the server needs, such as an email address. `#[db(secret)]` does the same, and also hides the value from the row's `Debug` output, so a password hash never reaches a log line.

A client compiles only the public types. `User` itself is an empty type in the browser and in native apps. `Id<User>` still works there, but nothing on a client can build or read a full user. Return `PublicUser` from the server:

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
#[db(
	min_len = 4,
	max_len = 20,
	regex = "^[a-z0-9_]+$",
	normalize(trim, lowercase)
)]
pub struct Handle(String);

let handle = Handle::parse(" Ifiok_Jr ")?; // "ifiok_jr"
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

User::query()
	.filter(|user| user.handle.eq(Handle::parse("Ada")?))
	.first(&db)
	.await?;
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
