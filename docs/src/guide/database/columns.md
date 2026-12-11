# Shared and computed columns

Two kinds of column save writing the same thing twice: a set of columns declared once and used by many tables, and a column the database computes from the others.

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

order.billing.city; // fields live where you'd expect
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
	#[db(generated(
		postgres = "char_length(handle)",
		sqlite = "length(handle)"
	))]
	pub handle_length: i32,
}

let ada = NewUser { handle: "Ada".into() }.insert(&db).await?;
assert_eq!(ada.handle_key, "ada");
User::query().filter(|user| user.handle_key.eq("ada")).one(&db).await?;
```

A generated column is SQL over the row's other columns, which the database stores with the row and recomputes on every write, so it can be indexed and unique like any other. Write one expression for both databases with `generated = "…"`, or one each with `generated(postgres = "…", sqlite = "…")` where their functions differ.

- **Nothing writes it.** `NewUser` has no `handle_key`. `insert`, `upsert`, and `save` return the row with the values the database computed, and `User::update().set(…)` on a generated column fails with `DbError::Encode`. Until the row is written, `NewUser::into_row()` holds the type's `Default` value, so a generated column's type must have one.
- **Reads see it.** Filters, orderings, shapes, and the public type read it like any column; mark it `private` to keep it on the server.
- **What it can't be.** A generated column can't be the key, a link, a timestamp, or have a `default` or rules such as `min_len`; put rules on the columns it's computed from. A schema pack's tables can't have one, since its SQL is written for particular databases.
- **Changing one.** To change how a column is computed, add a new column under another name and drop the old one: `leptoskit db migration create` refuses to change the expression in place, since the migration would also have to rebuild its indexes. Postgres won't change the type of a column while a generated column reads it, so drop the generated column in the migration that changes the type, which drops it first, and add it back in the next one.
