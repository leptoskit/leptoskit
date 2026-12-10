# Links between tables

Rows point at other rows: a post at its author, a post at its tags, a budget at a person or a team. An `Id<T>` column makes the link, and the table says what happens to its rows when the row it points at goes away. A shape then fetches a row with everything it links to in one query.

## Follow links

An `Id<T>` column links to `T`. Each link gets an accessor named after the field, without its `_id`, and a query for the rows pointing at a given row:

```rust
#[table(name = "posts", public)]
pub struct Post {
	pub id: Id<Post>,
	#[db(on_delete = cascade, backlink = posts)]
	pub author_id: Id<User>,
	pub editor_id: Option<Id<User>>,
	pub title: String,
}

let author: User = post.author(&db).await?;
let editor: Option<User> = post.editor(&db).await?;
let theirs = Post::by_author(user.id)
	.order_by(|post| post.title.asc())
	.all(&db)
	.await?;
```

`backlink = posts` adds the reverse to `User`: `user.posts()` is the same query as `Post::by_author(user.id)`, so it filters, orders, and counts like any other:

```rust
let latest = user
	.posts()
	.order_by(|post| post.title.desc())
	.limit(5)
	.all(&db)
	.await?;
```

Links follow the same rule as every query: a soft-deleted row isn't there. A required link to one fails with `DbError::NotFound`, and an optional link returns `None`. A backlink can only be added to a table declared in the same crate, because Rust only allows a type's own crate to add methods to it. For a table from another crate, use `Post::by_author(user.id)`.

## When a linked row is deleted

A link says what happens to its rows when the row they point at is deleted:

| `#[db(on_delete = …)]` | What happens                                                                                     |
| ---------------------- | ------------------------------------------------------------------------------------------------ |
| `restrict`             | The delete fails while rows point at it. The default for a required link.                        |
| `set_null`             | The link becomes `None`. The default for an optional link.                                       |
| `cascade`              | The rows pointing at it are deleted too.                                                         |
| `deferred_restrict`    | Like `restrict`, but checked when the transaction commits, so rows can be inserted in any order. |

These apply to real deletes, which the database carries out. A soft delete is an update the database knows nothing about, so ask for it on the link:

```rust
#[table(name = "members")]
pub struct Member {
	pub id: Id<Member>,
	#[db(on_soft_delete = cascade)]
	pub club_id: Id<Club>,
	#[db(flatten)]
	pub deleted: db::SoftDelete,
}

club.delete(&db).await?;                       // the club's members are soft-deleted too
Club::query().filter(…).delete(&db).await?;    // and for every club a bulk delete reaches
```

Soft-deleting a club soft-deletes its members at the same moment, then whatever cascades from them, and so on, all in one transaction. Inside your own transaction, it joins yours and rolls back with it. Rows already deleted keep their original time, which also ends cycles in a tree. Both tables need a soft-delete column for this.

## Many-to-many links

A post has many tags, and a tag is on many posts. An `Id<T>` column can't say that, so this needs a table in between whose rows each pair a post with a tag, and often say something about the pair, such as where the tag sits in the post's list. Declare that table with `#[db::link]`, and write only what the link itself holds:

```rust
/// A tag on a post.
#[db::link(name = "post_tags", from = Post as tags, to = Tag as posts)]
pub struct PostTag {
	pub position: i16,
	#[db(created_at)]
	pub added_at: Timestamp,
}

post.tags().add(&db, tag.id, PostTagProperties { position: 0 }).await?;

let tags: Vec<(Tag, PostTag)> =
	post.tags().order_by(|link| link.position.asc()).all(&db).await?;
let ids: Vec<Id<Tag>> = post.tags().ids(&db).await?;
let tagged = tag.posts().count(&db).await?;
let has_it = post.tags().contains(&db, tag.id).await?;

post.tags().remove(&db, tag.id).await?;

// Exactly these tags, in this order: the rest are removed.
post.tags()
	.set(
		&db,
		[
			(rust, PostTagProperties { position: 0 }),
			(sql, PostTagProperties { position: 1 }),
		],
	)
	.await?;
```

The macro adds the two ends, `post_id` and `tag_id`, which together are the table's key, so a post holds each tag once. Adding the same tag again replaces the link's properties. Deleting a post or a tag for good deletes its links. `PostTagProperties` holds everything an insert would provide except the two ends; a link with nothing else on it takes `()`. Write it as `db::link`: a bare `#[link]` is Rust's own attribute for native libraries.

Narrow what you read with `filter(|tag| …)` on the linked rows and `filter_link(|link| …)` on the links' own columns, and page with `limit` and `offset`. Links come in the order `order_by` gives, or else in the order of the linked rows' keys.

- **Both ends must be visible.** A link is there only when the request may see both its ends: a soft-deleted tag, or a post the request's policies hide, takes its links with it. Adding a link to a row the request can't see fails with `DbError::NotFound`.
- **Links are a table.** A link takes `#[db::policy]` rules like any table, and every option of `#[db::table]`. To say who may tag a post, write the rule on the link.
- **A table can link to itself.** Name the two columns: `#[db::link(name = "follows", from = User as following, to = User as followers, from_column = "follower_id", to_column = "followed_id")]`.
- **One owner per row.** `exclusive` lets each `to` row be linked from one `from` row only, so a second post pinning the same tag fails with `DbError::Conflict`.
- **Both tables in one crate.** `post.tags()` and `tag.posts()` are methods on the linked tables, so, as with backlinks, both must be declared in the crate that declares the link. For others, `Links::<PostTag, _, _>::forward(post_id)` and `Links::<PostTag, _, _>::backward(tag_id)` do the same.
- **Replacing every link at once.** `set` adds, updates, and removes links in one transaction. It replaces only what the request sees: a link to a row it can't see stays, and filters narrow it, so `post.tags().filter(|tag| tag.kind.eq("topic")).set(…)` leaves other tags alone. If a policy keeps a link from being removed, the whole change fails with `DbError::Forbidden`.
- **A schema pack's links** are read like any other, but only the pack adds or removes them.

## A link to one of several tables

A budget can belong to a person or to a team. Two optional columns, `person_id` and `team_id`, let a budget belong to both or to neither, and every new kind of owner adds another column and another check. Instead, declare what can own a budget as an enum, one variant per table, and link to the enum:

```rust
/// Anything that can own a budget.
#[db::polymorphic(name = "actors", public)]
pub enum Actor {
	Person(Person),
	Team(Team),
}

#[table(name = "people", public, extends = Actor)]
pub struct Person {
	pub id: Id<Person>,
	pub name: String,
}

#[table(name = "teams", public, extends = Actor)]
pub struct Team {
	pub id: Id<Team>,
	pub title: String,
}

#[table(name = "budgets", public)]
pub struct Budget {
	pub id: Id<Budget>,
	#[db(backlink = budgets)]
	pub owner_id: Id<Actor>,
	pub name: String,
}

let budget = NewBudget { owner_id: team.id.upcast(), name: "Q3".into() }
	.insert(&db)
	.await?;

match budget.owner(&db).await? {
	Actor::Person(person) => println!("{}'s budget", person.name),
	Actor::Team(team) => println!("the {} team's budget", team.title),
}

let everyone: Vec<Actor> = Actor::query().all(&db).await?;
let teams =
	Actor::query().only([ActorKind::Team]).limit(20).all(&db).await?;
let theirs =
	Actor::get(&db, budget.owner_id).await?.budgets().all(&db).await?;
```

The `match` must handle every variant, so adding one, say `Actor::Bot`, points the compiler at every place that has to deal with it. Each table that is a variant says so with `extends`, and the enum lists it; the build fails if either is missing.

- **Storage.** The enum declares a table of its own, `actors`, with one row per person or team: its key and its kind. A variant's key is also a key of that table, so `Id<Actor>` columns are ordinary foreign keys, and `Id<Person>::upcast()` turns a person's key into an actor's. Inserting a person inserts their `actors` row first, and removing them removes it after, in one transaction.
- **Reading through the enum** runs one query per variant table, each with that table's own policies and soft deletes, and merges the rows in key order: the order they were created in. `only`, `ids`, `after`, `descending`, `limit`, `offset`, `count`, and `with_deleted` apply across all of them. One key, through `Actor::find`, a link, or `id.downcast::<Team>()`, takes two queries: its `actors` row says which table to read.
- **Policies.** `#[db::policy]` rules below `#[db::polymorphic]` govern the `actors` table, and every variant inherits them: a person is visible only when their `actors` row is, and changing or removing one needs that row to allow it too. A rule on the enum sees `id` and `kind`, so `|actor, _| !actor.kind.eq(ActorKind::Bot)` hides every bot, whatever the bots table's own rules say. With `policies = "rls"`, Postgres enforces the inherited rules as well.
- **Soft deletes** stay in the variant table. A soft-deleted person disappears from `Actor::query()` and from links, but keeps their `actors` row, so whatever points at them still holds. `#[db(on_soft_delete = cascade)]` on an `Id<Actor>` column follows a soft delete of any variant.
- **Removing.** Removing a person removes their `actors` row too, so a budget that still points at them stops it, as any required link would.
- **Live changes.** `#[db::polymorphic(…, live)]` records a change to `actors` whenever a row of any kind is added or removed. Tag a list read through the enum with `table_tag("actors")` and each variant's table, so that edits to a person refetch it too.
- **On the client** `Actor` is a marker, like a table, and `PublicActor` holds each variant's public type, tagged with its kind: `{"kind": "team", "row": {…}}`. `ActorKind` names the kinds in both places, and `#[db(rename = "…")]` on a variant changes the kind it stores.
- **What it can't do yet.** A shape can't follow a link to an enum, since its rows come from several tables; load them with the link's accessor. Every variant must be declared in the crate that declares the enum.

## Fetch linked rows in one query

A profile page wants a user's handle, how many posts they've written, and their three latest posts, each with its tags. Fetching the user, then the posts, then each post's tags is one query per row, which gets slower with every post, and leaves you assembling the result by hand. A **shape** says what you want as a struct, and fetches all of it in one statement:

```rust
use leptoskit::db::Shape;

#[derive(Shape, Serialize, Deserialize)]
#[db(from = User, public)]
pub struct ProfileCard {
	pub handle: String,
	#[db(count(posts))]
	pub post_count: i64,
	#[db(via = posts, order_by = |post| post.created_at.desc(), limit = 3)]
	pub latest: Vec<PostTitle>,
	#[db(via = posts, filter = |post| post.pinned.eq(true))]
	pub pinned: Option<PostTitle>,
}

#[derive(Shape, Serialize, Deserialize)]
#[db(from = Post, public)]
pub struct PostTitle {
	pub id: Id<Post>,
	pub title: String,
	#[db(via = tags)]
	pub tags: Vec<TagName>,
}

#[derive(Shape, Serialize, Deserialize)]
#[db(from = Tag, public)]
pub struct TagName {
	pub name: String,
}

let card: ProfileCard = User::query()
	.filter(|user| user.handle.eq(handle))
	.shape()
	.one(&db)
	.await?;
```

Each field reads one thing:

- **A column**, by the field's name: `handle`. To use another name, say which column: `#[db(column = display_name)] pub name: String`.
- **A count**, `#[db(count(posts))]`, of the rows a link reaches, with an optional `filter`.
- **Linked rows**, `#[db(via = posts)]`, as another shape. `via` names any way from this table to another: a link column without its `_id` (`via = author`), a `backlink` (`via = posts`), or a `#[db::link]` method (`via = tags`). The field's type says how many: `Vec<_>` for all of them, `Option<_>` for the first, and the shape itself for the row a required link points at. A `Vec` takes `filter`, where several must all match, `order_by`, where later ones break ties, `limit`, and `offset`; an `Option` takes all but `limit`.

What the query returns follows the same rules as every other query:

- **Policies apply at every level.** A nested post is there only if the request may read it, and a count counts what the request may see, so a shape never reveals more than separate queries would.
- **Soft-deleted rows are left out** of nested rows and counts. A required link to one, such as the author of a post whose author was deleted, fails with `DbError::NotFound`, as `post.author(&db)` does. Add `with_deleted` to a field to include them: `#[db(via = posts, with_deleted)]` for an archive page, or `#[db(via = author, with_deleted)]` to keep showing a deleted author.
- **Nested rows always come in the same order:** `order_by`, then the linked table's key.

`public` on a shape checks, when it compiles, that it reads only public columns and nests only public shapes, so it's safe to return from a server function; without `public`, a shape can read `private` columns, for use on the server. A shape is an ordinary struct on clients, so derive `Serialize` and `Deserialize` and return it from a server function to the web or native app as you would `PublicUser`. On Postgres and SQLite alike, a shape is one statement, with each nested field a subquery; a shape reads at most 100 fields, so nest some in another shape if you need more.
