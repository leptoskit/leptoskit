//! Durable logical bytes for one isolated analytics database. Writers measure
//! only the primary keys they touch, on both sides of the write. A sweep
//! reconciles the total from surviving rows, including after an upgrade.

use leptoskit_db::Column as _;
use leptoskit_db::DbError;
use leptoskit_db::Dialect;
use leptoskit_db::Read as _;
use leptoskit_db::Result;
use leptoskit_db::Statement;
use leptoskit_db::Timestamp;
use leptoskit_db::Tx;
use leptoskit_db::Value;

use super::run;
use crate::service::persons::placeholders;

pub(in crate::service) const FULL: &str = "the managed analytics storage allowance is full";

#[derive(Clone, Copy)]
pub(in crate::service) enum Table {
	Events,
	Contexts,
	Sessions,
	Definitions,
	Schemas,
	Metrics,
	Warnings,
}

impl Table {
	// Charge UTF-8 bytes plus 128 bytes per row for fixed-width fields,
	// timestamps and row overhead. Count even empty rows on both engines.
	async fn bytes(self, tx: &Tx, keys: Option<&[Value]>) -> Result<i64> {
		let (table, key, text) = match self {
			Self::Events => ("events", "uuid", "name distinct_id properties"),
			Self::Contexts => ("contexts", "id", "properties"),
			Self::Sessions => (
				"sessions",
				"id",
				"distinct_id entry_url entry_pathname exit_url exit_pathname channel referrer_domain utm_source utm_medium utm_campaign device_type browser os",
			),
			Self::Definitions => ("event_definitions", "name", "name"),
			Self::Schemas => ("event_schemas", "schema_id", "name fields"),
			Self::Metrics => (
				"apm_windows",
				"id",
				"metric unit service instance release environment operation attributes bucket_counts bounds",
			),
			Self::Warnings => ("ingestion_warnings", "id", "reason detail"),
		};

		let lengths = text
			.split_whitespace()
			.map(|column| format!("octet_length(\"{column}\")"))
			.collect::<Vec<_>>()
			.join(" + ");
		let mut sql =
			format!("SELECT CAST(COALESCE(SUM(128 + {lengths}), 0) AS BIGINT) FROM {table}");

		if matches!(self, Self::Warnings) {
			sql.push_str(" WHERE reason <> 'crashes_rate_limited'");
		}

		let Some(keys) = keys else {
			return total(tx, Statement::new(sql, vec![])).await;
		};

		let join = if matches!(self, Self::Warnings) {
			"AND"
		} else {
			"WHERE"
		};

		let mut bytes = 0;

		for chunk in keys.chunks(500) {
			let params = placeholders(tx.dialect(), chunk.len());
			let query = format!("{sql} {join} {key} IN ({params})");
			bytes += total(tx, Statement::new(query, chunk.to_vec())).await?;
		}

		Ok(bytes)
	}
}

async fn total(tx: &Tx, statement: Statement) -> Result<i64> {
	let rows = tx.fetch(statement).await?;

	match rows.first().and_then(|row| row.first()) {
		Some(Value::Int(bytes)) => Ok(*bytes),
		_ => Err(DbError::Query("invalid analytics byte count".into())),
	}
}

pub(super) async fn refresh(tx: &Tx) -> Result<i64> {
	let mut bytes = 0;
	for table in [
		Table::Events,
		Table::Contexts,
		Table::Sessions,
		Table::Definitions,
		Table::Schemas,
		Table::Metrics,
		Table::Warnings,
	] {
		bytes += table.bytes(tx, None).await?;
	}
	save(tx, bytes).await?;
	Ok(bytes)
}

async fn save(tx: &Tx, bytes: i64) -> Result<()> {
	run(
		tx,
		"UPDATE analytics_retention SET usage_bytes = ?1 WHERE id = 1",
		vec![Value::Int(bytes)],
	)
	.await?;
	Ok(())
}

/// SQLite begins IMMEDIATE. PostgreSQL serializes usage writers and sweeps
/// on this project's row, so another replica cannot spend the same bytes.
pub(super) async fn lock(tx: &Tx) -> Result<(Option<Timestamp>, Option<i64>)> {
	let lock = match tx.dialect() {
		Dialect::Sqlite => "",
		Dialect::Postgres => " FOR UPDATE",
	};

	let rows = tx
		.fetch(Statement::new(
			format!(
				"SELECT expired_through, usage_bytes FROM analytics_retention WHERE id = 1{lock}"
			),
			vec![],
		))
		.await?;
	let Some([cutoff, bytes]) = rows.first().map(Vec::as_slice) else {
		return Err(DbError::Query("missing analytics retention row".into()));
	};
	Ok((
		Option::<Timestamp>::from_value(cutoff.clone())?,
		Option::<i64>::from_value(bytes.clone())?,
	))
}

pub(in crate::service) struct Storage {
	pub(in crate::service) cutoff: Option<Timestamp>,
	limit: u64,
	bytes: i64,
	changes: Vec<(Table, Vec<Value>)>,
}

impl Storage {
	pub(in crate::service) async fn begin(tx: &Tx, limit: u64) -> Result<Self> {
		let (cutoff, stored) = lock(tx).await?;

		let bytes = match stored {
			Some(bytes) => bytes,
			None => refresh(tx).await?,
		};

		if bytes.cast_unsigned() >= limit {
			return Err(full());
		}

		Ok(Self {
			cutoff,
			limit,
			bytes,
			changes: Vec::new(),
		})
	}

	/// Deduplicate before chunking, including keys shared by multiple submissions.
	pub(in crate::service) async fn track<K: Ord>(
		&mut self,
		tx: &Tx,
		table: Table,
		keys: impl Iterator<Item = K>,
		value: impl Fn(K) -> Value,
	) -> Result<()> {
		let mut keys: Vec<_> = keys.collect();
		keys.sort_unstable();
		keys.dedup();
		let keys: Vec<_> = keys.into_iter().map(value).collect();
		self.bytes -= table.bytes(tx, Some(&keys)).await?;
		self.changes.push((table, keys));
		Ok(())
	}

	/// Warnings always have new UUIDs. There are no old rows to subtract.
	pub(in crate::service) fn warnings(&mut self, keys: Vec<Value>) {
		self.changes.push((Table::Warnings, keys));
	}

	pub(in crate::service) async fn finish(mut self, tx: &Tx) -> Result<()> {
		for (table, keys) in self.changes {
			self.bytes += table.bytes(tx, Some(&keys)).await?;
		}

		if self.bytes.cast_unsigned() > self.limit {
			return Err(full());
		}

		save(tx, self.bytes).await
	}
}

fn full() -> DbError {
	DbError::Forbidden {
		table: "analytics_retention".into(),
		message: FULL.into(),
	}
}

pub(in crate::service) fn is_full(error: &DbError) -> bool {
	matches!(error, DbError::Forbidden { table, .. } if table == "analytics_retention")
}

pub(in crate::service) fn rpc_error(error: &DbError) -> leptoskit_rpc::Error {
	if is_full(error) {
		leptoskit_rpc::Error::too_many(FULL)
	} else {
		leptoskit_rpc::Error::retry(error.to_string())
	}
}
