//! Batch inserts (`leptoskit_db::insert_many`) and file-backed SQLite PRAGMAs.

#![cfg(feature = "sqlite")]

use leptoskit_db::AfterInsert;
use leptoskit_db::BeforeWrite;
use leptoskit_db::Connection;
use leptoskit_db::Context;
use leptoskit_db::Db;
use leptoskit_db::DbError;
use leptoskit_db::Id;
use leptoskit_db::Read;
use leptoskit_db::Statement;
use leptoskit_db::Timestamp;
use leptoskit_db::Value;
use leptoskit_db::WriteContext;
use leptoskit_db::insert_many;
use leptoskit_db::policy;
use leptoskit_db::table;
use leptoskit_db_schema::RequireHints;
use leptoskit_db_schema::Schema;

/// Five non-generated columns so SQLite chunks at `900 / 5 = 180` rows.
#[table(name = "batch_entries")]
pub struct Entry {
	pub id: Id<Self>,
	#[db(unique, max_len = 32)]
	pub code: String,
	pub label: String,
	pub amount: i64,
	#[db(created_at)]
	pub created_at: Timestamp,
	#[db(generated = "lower(code)")]
	pub code_lower: String,
}

struct Viewer(Id<Owner>);

#[table(name = "batch_owners")]
pub struct Owner {
	pub id: Id<Self>,
	pub name: String,
}

#[table(name = "batch_notes")]
#[policy(
	select,
	insert,
	update,
	delete,
	|note, cx| cx.global(|viewer: &Viewer| note.owner_id.eq(viewer.0)),
	message = "Only the owner can insert a note"
)]
pub struct Note {
	pub id: Id<Self>,
	pub owner_id: Id<Owner>,
	#[db(max_len = 32)]
	pub title: String,
}

#[table(name = "batch_hooked_items", hooks(before_write, after_insert))]
pub struct HookedItem {
	pub id: Id<Self>,
	pub label: String,
	pub quantity: i64,
	pub doubled: i64,
}

#[table(name = "batch_hook_logs")]
pub struct HookLog {
	pub id: Id<Self>,
	pub item_id: Id<HookedItem>,
	pub label: String,
}

impl BeforeWrite for HookedItem {
	fn before_write(&mut self, _cx: &WriteContext<'_, Self>) -> leptoskit_db::Result<()> {
		if self.quantity < 0 {
			return Err(DbError::Forbidden {
				table: "batch_hooked_items".into(),
				message: "quantity must be non-negative".into(),
			});
		}

		self.doubled = self.quantity * 2;
		Ok(())
	}
}

impl AfterInsert for HookedItem {
	async fn after_insert(&self, tx: &impl Connection) -> leptoskit_db::Result<()> {
		NewHookLog {
			item_id: self.id,
			label: self.label.clone(),
		}
		.insert(tx)
		.await?;
		Ok(())
	}
}

async fn setup_sqlite() -> Db {
	let db = Db::connect("sqlite::memory:").await.unwrap();
	let dialect = db.dialect();
	let schema = leptoskit_db::schema(dialect).unwrap();
	let empty = Schema::empty(dialect);
	let plan = leptoskit_db_schema::diff(&empty, &schema, &mut RequireHints).unwrap();
	let migration = leptoskit_db_schema::render(&plan, &empty, &schema);
	db.run_script(&migration.statements.join(";\n"))
		.await
		.unwrap();
	db
}

fn make_entry(index: usize) -> Entry {
	NewEntry {
		code: format!("CODE-{index:04}"),
		label: format!("Entry {index}"),
		amount: i64::try_from(index).unwrap(),
	}
	.into_row()
}

#[tokio::test(flavor = "multi_thread")]
async fn insert_many_empty_returns_empty() {
	let db = setup_sqlite().await;
	let inserted = insert_many::<Entry>(&db, Vec::new()).await.unwrap();
	assert!(inserted.is_empty());
	assert_eq!(Entry::query().count(&db).await.unwrap(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn insert_many_single_row() {
	let db = setup_sqlite().await;
	let row = make_entry(7);
	let expected_id = row.id;

	let inserted = insert_many(&db, vec![row]).await.unwrap();
	assert_eq!(inserted.len(), 1);
	assert_eq!(inserted[0].id, expected_id);
	assert_eq!(inserted[0].code, "CODE-0007");
	assert_eq!(inserted[0].code_lower, "code-0007");
	assert_eq!(inserted[0].amount, 7);

	let fetched = Entry::get(&db, expected_id).await.unwrap();
	assert_eq!(fetched.code, "CODE-0007");
	assert_eq!(fetched.code_lower, "code-0007");
}

#[tokio::test(flavor = "multi_thread")]
async fn insert_many_chunks_over_250_rows_in_order() {
	let db = setup_sqlite().await;
	let total = 375;
	let rows: Vec<Entry> = (0..total).map(make_entry).collect();
	let expected_ids: Vec<Id<Entry>> = rows.iter().map(|row| row.id).collect();

	let inserted = insert_many(&db, rows).await.unwrap();
	assert_eq!(inserted.len(), total);

	for (index, row) in inserted.iter().enumerate() {
		assert_eq!(row.id, expected_ids[index]);
		assert_eq!(row.code, format!("CODE-{index:04}"));
		assert_eq!(row.code_lower, format!("code-{index:04}"));
		assert_eq!(row.amount, i64::try_from(index).unwrap());
	}

	assert_eq!(
		Entry::query().count(&db).await.unwrap(),
		u64::try_from(total).unwrap()
	);
}

#[tokio::test(flavor = "multi_thread")]
async fn insert_many_validation_failure_is_atomic() {
	let db = setup_sqlite().await;
	let mut rows: Vec<Entry> = (0..260).map(make_entry).collect();
	rows[200].code = "x".repeat(40);

	let err = insert_many(&db, rows).await.unwrap_err();
	assert!(
		matches!(err, DbError::Invalid(_)),
		"expected Invalid, got {err:?}"
	);
	assert_eq!(Entry::query().count(&db).await.unwrap(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn insert_many_multi_chunk_conflict_rolls_back_all_chunks() {
	let db = setup_sqlite().await;
	let mut rows: Vec<Entry> = (0..260).map(make_entry).collect();
	// Duplicate a code from chunk 1 inside chunk 2 (>180 rows).
	let duplicate_code = rows[0].code.clone();
	rows[210].code = duplicate_code;

	let err = insert_many(&db, rows).await.unwrap_err();
	assert!(
		matches!(err, DbError::Conflict { .. }),
		"expected Conflict, got {err:?}"
	);
	assert_eq!(Entry::query().count(&db).await.unwrap(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn insert_many_enforces_policies_atomically() {
	let db = setup_sqlite().await;
	let system = db.system("seed owners");
	let alice = NewOwner {
		name: "Alice".into(),
	}
	.insert(&system)
	.await
	.unwrap();
	let bob = NewOwner { name: "Bob".into() }
		.insert(&system)
		.await
		.unwrap();

	let as_alice = db.with_context(Context::new().with(Viewer(alice.id)));

	let allowed = vec![
		NewNote {
			owner_id: alice.id,
			title: "first".into(),
		}
		.into_row(),
		NewNote {
			owner_id: alice.id,
			title: "second".into(),
		}
		.into_row(),
	];
	let inserted = insert_many(&as_alice, allowed).await.unwrap();
	assert_eq!(inserted.len(), 2);
	assert_eq!(inserted[0].title, "first");
	assert_eq!(inserted[1].title, "second");

	// Batch containing one disallowed row must fail and commit none of its rows.
	let mixed = vec![
		NewNote {
			owner_id: alice.id,
			title: "third-should-rollback".into(),
		}
		.into_row(),
		NewNote {
			owner_id: bob.id,
			title: "forbidden".into(),
		}
		.into_row(),
	];
	let err = insert_many(&as_alice, mixed).await.unwrap_err();
	assert!(
		matches!(err, DbError::Forbidden { .. }),
		"expected Forbidden, got {err:?}"
	);
	assert_eq!(Note::query().count(&system).await.unwrap(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn insert_many_preserves_hooks_atomically() {
	let db = setup_sqlite().await;

	let valid = vec![
		NewHookedItem {
			label: "alpha".into(),
			quantity: 3,
			doubled: 0,
		}
		.into_row(),
		NewHookedItem {
			label: "beta".into(),
			quantity: 5,
			doubled: 0,
		}
		.into_row(),
	];
	let inserted = insert_many(&db, valid).await.unwrap();
	assert_eq!(inserted.len(), 2);
	assert_eq!(inserted[0].doubled, 6);
	assert_eq!(inserted[1].doubled, 10);
	assert_eq!(HookLog::query().count(&db).await.unwrap(), 2);

	let failing = vec![
		NewHookedItem {
			label: "gamma".into(),
			quantity: 4,
			doubled: 0,
		}
		.into_row(),
		NewHookedItem {
			label: "invalid".into(),
			quantity: -1,
			doubled: 0,
		}
		.into_row(),
	];
	let err = insert_many(&db, failing).await.unwrap_err();
	assert!(
		matches!(err, DbError::Forbidden { .. }),
		"expected Forbidden, got {err:?}"
	);
	assert_eq!(HookedItem::query().count(&db).await.unwrap(), 2);
	assert_eq!(HookLog::query().count(&db).await.unwrap(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn sqlite_file_connections_enable_memory_temp_store_and_cache_size() {
	let dir = tempfile::tempdir().unwrap();
	let path = dir.path().join("perf.sqlite");
	let url = format!("sqlite://{}", path.display());
	let db = Db::connect(&url).await.unwrap();

	let temp_store = db
		.fetch(Statement {
			sql: "PRAGMA temp_store".into(),
			args: Vec::new(),
		})
		.await
		.unwrap();
	assert_eq!(temp_store, vec![vec![Value::Int(2)]]);

	let cache_size = db
		.fetch(Statement {
			sql: "PRAGMA cache_size".into(),
			args: Vec::new(),
		})
		.await
		.unwrap();
	assert_eq!(cache_size, vec![vec![Value::Int(-16000)]]);
}
