# Who may see and change what

Every server function that touches drafts has to remember the same rule: a draft is only for its author. Forget it once, and someone reads another person's drafts. Write the rule on the table instead, and every query obeys it:

```rust
/// The signed-in author, which the request sets.
pub struct Viewer(pub Id<Author>);

#[table(name = "articles", public)]
#[db::policy(select, |article, cx| article.published.eq(true)
	| cx.global(|viewer: &Viewer| article.author_id.eq(viewer.0)))]
#[db::policy(insert, update, delete, |article, cx| cx.global(|viewer: &Viewer| article.author_id.eq(viewer.0)),
	message = "Only the author can change an article")]
#[db::policy(deny update, |article, _| article.locked.eq(true), message = "Locked articles can't change")]
pub struct Article {
	pub id: Id<Article>,
	pub author_id: Id<Author>,
	pub published: bool,
	pub locked: bool,
}
```

Give each request a `Db` that knows who it's for:

```rust
let db = db.with_context(Context::new().with(Viewer(session.author_id)));

let visible = Article::query().all(&db).await?;   // published, plus this author's drafts
```

A rule is `|row, cx| …`, a condition built the same way as a `filter`, that can read the request's globals. A global is any value you add to the `Context`, found by its type. `cx.global(|viewer: &Viewer| …)` builds a condition from one, and matches nothing when the request doesn't have it, so a signed-out request is never mistaken for an author.

How rules combine:

- **No policies:** a table with none is open to server code, as before.
- **Default deny:** once a table has a policy, an action is refused unless a rule allows it.
- **`deny` wins:** a matching `deny` overrides every allow, even an administrator's.
- **Silent filters:** reads, updates, and deletes skip the rows the request may not touch, so they simply aren't there. That includes counts and links.
- **Checked writes:** an insert, or an update whose result isn't allowed, fails with `DbError::Forbidden`, carrying the rule's `message`, and nothing is written. Policies check the row as stored, defaults included. An upsert can't take over a row its request may not change.

A `Db` made by `Db::connect` acts for an empty context, so a forgotten `with_context` refuses rather than reveals. Work no request asked for, such as migrations and nightly jobs, bypasses policies explicitly, and says why:

```rust
let admin = db.system("nightly purge");
```

Part of a request's own work may need the same, once your code has checked the request may do it: keeping another pack's rows in step, say, whose rules see only the request's own. `tx.system("…")` acts as the system in the request's transaction, so that part commits or rolls back with the rest, and the audit log records the reason with the request's actor:

```rust
let tx = db.begin().await?;
NewProject { team_id, name }.insert(&tx).await?;
let system = tx.system("a project's owner joins its team")?;
NewTeamMember { team_id, account: me }.insert(&system).await?;
tx.commit().await?;
```

Under [row-level security](#enforce-policies-in-the-database-too) Postgres filters the transaction itself as the request, so `tx.system` refuses there; begin one on `db.system(…)` instead.

Write `#[db::policy]` below `#[db::table]`, which reads it.

## Rules about linked rows

Many rules depend on other rows: a project is visible to the members of the team that owns it, and a team may have at most ten projects. `cx.count(query)` counts the rows a query finds, so a rule can compare that number:

```rust
/// The signed-in person, which the request sets.
pub struct Viewer(pub Id<Person>);

#[table(name = "projects")]
#[db::policy(select, insert, update, delete, |project, cx| cx.global(|viewer: &Viewer| {
	cx.count(Member::query().filter(|member| {
		member.team_id.eq(project.team_id) & member.person_id.eq(viewer.0)
	}))
	.gt(0)
}))]
#[db::policy(deny insert, |project, cx| cx.count(Project::query()
	.filter(|other| other.team_id.eq(project.team_id))).gt(10),
	message = "A team has at most ten projects")]
pub struct Project {
	pub id: Id<Project>,
	pub team_id: Id<Team>,
	pub name: String,
}
```

Inside the counted query, a column of the row the rule checks, here `project.team_id`, links the two: the count runs for each project the query looks at, inside the same SQL statement, on Postgres and SQLite alike. `cx.exists(query)` is short for `cx.count(query).gt(0)`, and a count compares with `eq`, `ne`, `gt`, `gte`, `lt`, and `lte`.

A count sees what the request may see, just as `query.count(&db)` would:

- **The counted table's rules apply.** Counting members only finds the memberships this request may read. Soft-deleted rows are left out too, unless the query asks for them with `with_deleted()`.
- **A table's own read rule doesn't apply inside itself.** "Members see the members of their teams" counts members while deciding which members are visible; applying that rule again would never end, so inside it the count reads every member. The same goes for two tables whose read rules count each other.
- **Writes count the row being written.** The cap above checks the stored result, so the new project is part of its own count: the eleventh insert is the one refused.
- **The comparison is yours.** A rule that allows when a count is zero, such as "no one has blocked you", allows for a request without the global it reads, unless you wrap it in `cx.global`.

When the query's table is the rule's own, as in the cap, its columns on the right of a comparison are the checked row's: `other.team_id.eq(project.team_id)` compares each counted project with the one being inserted.

## Enforce policies in the database too

Policies filter every query the database layer writes, but not SQL you write yourself, and not a query someone forgets to run through a request's handle. On Postgres, the same rules can also run as row-level security, so the database itself filters every statement, raw SQL included.

The database can't run Rust closures, so rules read the request through settings: globals whose value Postgres sees as `leptoskit.<name>`.

```rust
use leptoskit::db::Setting;

/// The signed-in user.
pub struct Viewer(pub Id<User>);

impl Setting for Viewer {
	const NAME: &'static str = "viewer";
	type Value = Id<User>;

	fn value(&self) -> Id<User> {
		self.0
	}
}

leptoskit::db::register_setting!(Viewer);

#[table(name = "posts", public)]
#[db::policy(select, |post, cx| post.published.eq(true) | post.author_id.eq(cx.setting::<Viewer>()))]
#[db::policy(insert, update, delete, |post, cx| post.author_id.eq(cx.setting::<Viewer>()))]
pub struct Post { … }
```

`cx.setting::<Viewer>()` works whether or not row-level security is on: put `Viewer` in the request's context with `Context::new().with(Viewer(id))`, as any global. A request without it compares with `NULL`, so the rule matches no row, even negated. Empty text counts as no value, because Postgres can't tell the two apart. `leptoskit_auth`'s `SignedIn` is a setting too, named `account`, holding the account's ID.

When a request holds several values, such as the teams someone belongs to, make it a list setting and look the column up in it:

```rust
pub struct Teams(pub Vec<Id<Team>>);

impl ListSetting for Teams {
	const NAME: &'static str = "teams";
	type Item = Id<Team>;

	fn values(&self) -> Vec<Id<Team>> {
		self.0.clone()
	}
}

leptoskit::db::register_list_setting!(Teams);

#[db::policy(select, |project, cx| project.team_id.in_list(cx.setting_list::<Teams>()))]
pub struct Project { … }
```

An empty list holds nothing, so the rule matches no row, and its negation matches every row. A request without the setting matches no row, even negated. `leptoskit_auth`'s `cx.wallets()` is a list setting named `wallets`.

Then turn row-level security on, and connect with it:

```toml
[db]
policies = "rls"
```

```rust
let db = Db::connect(&url).await?.with_row_security()?;
```

The next migration creates a policy for each table with rules, for reads, inserts, updates, and deletes, and forces it on the table's owner too, which apps usually connect as. Every statement then runs in a transaction that first sets each registered setting from the request's context, and `db.system(…)` sets a bypass instead; migrations bypass it as well. Results are the same as without it: the database layer still adds the rules to its queries, and a refused write is still `DbError::Forbidden`. A refused insert names the rule's message as before; a save or upsert that Postgres refuses first carries Postgres's message instead.

- **Exporting fails** when a rule can't run in the database: it reads a global with `cx.global` or `cx.get`, reads a setting nobody registered, or counts rows of its own table, which Postgres would check against the same policy forever. The error names the table.
- **Views** read their tables as whoever reads them (Postgres's `security_invoker`), so the tables' policies filter a view too, raw SQL included, whoever owns it. Under row-level security a view therefore shows a request only the rows it may read in those tables, where without it a view's query reads every row. A materialized view still holds every row: migrations and `refresh` bypass the policies to fill it, whoever refreshes it. Postgres can't filter one as it's read, so its own `select` rules apply to the database layer's queries alone, and raw SQL reads all of it.
- **The audit log** opens to raw SQL only for a request whose context holds an `AuditReader`, since the reader's rule is Rust code: Postgres sees that the request holds one, not what it matches. So raw SQL from such a request reads every entry, while the database layer reads what the rule matches. Requests add entries as they change audited tables, and only `db.system(…)` changes or removes one.
- **What it guards against:** a query that skips the request's handle, and raw SQL. Anyone who can run arbitrary SQL can also change the settings, so it isn't a defence against SQL injection, and Postgres superusers bypass it entirely.
- **Soft deletes are updates to Postgres.** On a table with a `deleted_at` column, the update policy also lets a request change a row its `delete` rules allow, as long as the row it leaves is soft-deleted, since that is how the database layer deletes it. Raw SQL from such a request can change other columns in the same statement.
- **Postgres only.** On SQLite, `policies = "rls"` refuses to export and `with_row_security` fails.
- Each statement outside a transaction becomes a short transaction, so it costs a few more round trips. Postgres also checks a row a write returns against the `select` policy, so a rule that lets a request insert a row it may not read is refused.
