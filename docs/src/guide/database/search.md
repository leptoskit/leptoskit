# Search text

A search box that matches with `ilike '%rust%'` misses `Rust's`, can't rank the best match first, and reads every row. Mark the text columns to search, and the table gets a full-text index that the migrations create and every write keeps current:

```rust
#[table(name = "articles", public, search(language = "english"))]
#[db::policy(select, |article, cx| article.published.eq(true)
	| cx.global(|viewer: &Viewer| article.author_id.eq(viewer.0)))]
pub struct Article {
	pub id: Id<Article>,
	pub author_id: Id<User>,
	#[db(search(weight = A))]
	pub title: String,
	#[db(search(weight = C))]
	pub body: Option<String>,
	pub published: bool,
}

let hits = Article::query()
	.search("passkeys rust")
	.limit(10)
	.all(&db)
	.await?;
```

`search` returns the matching rows, best first. A match in a column with a higher weight counts more: `A` most, then `B`, `C`, and `D`, which is what `#[db(search)]` alone gives. The text reads like a web search box:

| You type          | It finds rows that                      |
| ----------------- | --------------------------------------- |
| `passkeys rust`   | contain both words                      |
| `"memory safety"` | contain the phrase, words in that order |
| `rust -java`      | contain `rust` and not `java`           |
| `rust OR go`      | contain either                          |
| `concur*`         | contain a word starting with `concur`   |

Punctuation and stray quotes never make the search fail; a search with nothing to match, such as `-java` alone, finds nothing. A search has at most 32 words and phrases.

The search is a query like any other: the table's `select` policy decides which rows it can find, soft-deleted rows stay hidden unless you add `with_deleted()`, and `filter`, `order_by` (to break ties between equally good matches), `limit`, `offset`, `first`, and `count` work as they do on `query()`.

To show why a row matched, ask for highlights. `hits` returns each row with its rank (higher is better) and the highlights, in the order you asked:

```rust
let hits = Article::query()
	.search("passkeys")
	.highlight(|article| article.title)
	.excerpt(|article| article.body, 20)
	.hits(&db)
	.await?;

for segment in hits[0].highlights[0].segments() {
	// `segment.text`, and `segment.matched` for the words that matched.
}
```

`highlight` returns a column's whole text and `excerpt` about that many words (2 to 64) around the best matches. A highlight is plain text in runs, never HTML, so render each run escaped, with matched runs wrapped in `<mark>` or styled as you like. Matches are marked on their way from the database with two private-use characters, U+E000 and U+E001, so highlighted text leaves those two out.

A results page usually wants more than the row: who wrote it, how many comments it has. End a search with `shape::<S>()` to get each match as a [shape](links.md#fetch-linked-rows-in-one-query) instead, in one query, still ranked, filtered, and highlighted:

```rust
let hits = Article::query()
	.search("passkeys")
	.highlight(|article| article.title)
	.limit(10)
	.shape::<ArticleCard>()
	.hits(&db)
	.await?;
```

`all`, `first`, and `hits` work as on the search, and each nested row follows its own table's policy, as in any shape.

**Languages.** `search(language = …)` decides how text is split into words. `simple`, the default, lowercases words and keeps each one as written, so `apple` doesn't find `apples`. `english` reduces words to their stem, so `passkey` finds `passkeys`. On Postgres, any text search configuration the server has works, such as `german`; SQLite has only `simple` and `english`, and the migration is refused for others.

**On each database.** Postgres keeps a generated `tsvector` column, `lk_search`, with a GIN index, and ranks with `ts_rank`. SQLite keeps a copy of the searched text in an FTS5 table, `<table>_lk_search`, numbered by a second table that maps each entry to its row's key, with triggers that update both on every write; it ranks with `bm25`, weighted like Postgres. Both follow every write, including raw SQL. They split words slightly differently: Postgres's `english` leaves out stopwords such as `the` and `again`, which SQLite's keeps, and excerpts may choose different words. Ranks order rows the same way on both, but their values differ.

**Migrations.** Adding `search` to a table indexes the rows it already has. Changing which columns are searched, their weights, or the language, renaming the table, or renaming or retyping a searched or key column recreates the index; it holds only words derived from the table, so nothing is lost. Searched columns must hold text (`String`, `Option<String>`, or a text scalar such as `Email`) and can't be generated.
