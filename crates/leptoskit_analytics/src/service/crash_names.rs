//! The names of a web build's functions, which turn `wasm-function[812]` in
//! a crash report into `app::budget::save`.
//!
//! A release client has no names in it. `lk build` writes them to a file
//! when `bundle.function_names` is on, and the app's server sends that file
//! here when it starts, before anyone meets the build. A report says which
//! build it's from, so its functions are named as it's stored, and the same
//! mistake is one issue in every version.
//!
//! Only the app's server can send names. A report can only point at them.

use std::collections::BTreeMap;
use std::collections::HashMap;
use std::io::Read as _;

use leptoskit_db::Db;
use leptoskit_db::DbError;
use leptoskit_db::Read as _;
use leptoskit_db::Tx;
use leptoskit_db::Value;
use serde::Deserialize;
use sha2::Digest as _;
use sha2::Sha256;
use uuid::Uuid;

use super::crash_store::run;
use super::crash_store::statement;
use super::managed;
use crate::crash::Few;
use crate::crash::Frame;
use crate::crash::Id;
use crate::crash::Report;
use crate::crash::SourceFile;
use crate::crash::Symbol;

/// The most builds whose names are kept. A new one replaces the one the app
/// sent longest ago.
pub const MAX_BUILDS: u32 = 20;

/// How many functions' names are in one row.
pub const BLOCK: usize = 256;

/// The largest file of names, compressed.
pub const MAX_BODY_BYTES: usize = 8 << 20;

/// The largest file of names once decompressed.
const MAX_NAMES_BYTES: u64 = 64 << 20;

/// The file `lk build` writes, once decompressed.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Names {
	build: Id,
	/// Each module's functions, in its order. One without a name is empty.
	modules: BTreeMap<SourceFile, Vec<String>>,
}

/// Why a file of names wasn't stored.
pub(super) enum NamesError {
	Unreadable,
	Db(DbError),
}

/// Stores the names in `file`, or notes that they're still in use.
pub(super) async fn store(
	db: &Db,
	file: &[u8],
	now: leptoskit_db::Timestamp,
	admission: Option<&managed::Admission>,
) -> Result<(), NamesError> {
	let json = flate2::read::GzDecoder::new(file).take(MAX_NAMES_BYTES);
	let names: Names = serde_json::from_reader(std::io::BufReader::new(json))
		.map_err(|_| NamesError::Unreadable)?;
	write(db, names, now, admission)
		.await
		.map_err(NamesError::Db)
}

async fn write(
	db: &Db,
	names: Names,
	now: leptoskit_db::Timestamp,
	admission: Option<&managed::Admission>,
) -> Result<(), DbError> {
	let build = Value::Uuid(Uuid::from_bytes(names.build.0));
	let tx = db.begin().await?;
	let known = "UPDATE \"crash_builds\" SET \"at\" = ?2 WHERE \"id\" = ?1";
	let at = Value::Timestamp(now);

	// Each of the app's servers sends its build when it starts, perhaps at
	// once: the first to add the row adds the names.
	if run(&tx, known, vec![build.clone(), at.clone()]).await? > 0 {
		return managed::commit(tx, admission).await;
	}

	let add = "INSERT INTO \"crash_builds\" (\"id\", \"at\") VALUES (?1, ?2) ON CONFLICT (\"id\") \
	           DO NOTHING";

	if run(&tx, add, vec![build.clone(), at]).await? == 0 {
		return managed::commit(tx, admission).await;
	}

	for (module, functions) in &names.modules {
		for (block, functions) in functions.chunks(BLOCK).enumerate() {
			let lines: Vec<String> = functions
				.iter()
				.map(|name| Symbol::simplified(name))
				.map(|name| name.map_or_else(String::new, |name| name.as_str().to_owned()))
				.collect();
			let mut hash = Sha256::new();
			hash.update(names.build.0);
			hash.update(module.as_str());
			hash.update(block.to_le_bytes());
			let mut id = [0; 16];
			id.copy_from_slice(&hash.finalize()[..16]);
			let args = vec![
				Value::Uuid(Uuid::from_bytes(id)),
				build.clone(),
				Value::Text(module.as_str().to_owned()),
				Value::Int(i64::try_from(block).unwrap_or(i64::MAX)),
				Value::Text(lines.join("\n")),
			];
			let add = "INSERT INTO \"crash_names\" (\"id\", \"build\", \"module\", \"block\", \
			           \"names\") VALUES (?1, ?2, ?3, ?4, ?5)";
			run(&tx, add, args).await?;
		}
	}

	delete_old(&tx, MAX_BUILDS).await?;
	managed::commit(tx, admission).await
}

/// Deletes all but the `keep` builds sent last.
pub(super) async fn delete_old(tx: &Tx, keep: u32) -> Result<(), DbError> {
	let kept = "(SELECT \"id\" FROM \"crash_builds\" ORDER BY \"at\" DESC, \"id\" LIMIT ?1)";

	for delete in [
		format!("DELETE FROM \"crash_names\" WHERE \"build\" NOT IN {kept}"),
		format!("DELETE FROM \"crash_builds\" WHERE \"id\" NOT IN {kept}"),
	] {
		run(tx, &delete, vec![Value::Int(keep.into())]).await?;
	}

	Ok(())
}

/// Names the functions in `report` that have only an index, when the names
/// of its build are here. One that can't be told stays as it is: no name is
/// better than a wrong one.
pub(super) async fn name(db: &Db, report: &mut Report) -> Result<(), DbError> {
	let Some(build) = report.build else {
		return Ok(());
	};
	let build = Value::Uuid(Uuid::from_bytes(build.0));
	let mut frames = report.frames.clone().into_vec();
	let mut blocks: HashMap<(String, usize), Vec<String>> = HashMap::new();
	// Safari doesn't say which module a function is in, which is clear only
	// when there's one.
	let leaves_out_module = |frame: &Frame| frame.function.is_some() && frame.place.is_none();
	let only_module = if frames.iter().any(leaves_out_module) {
		single_module(db, &build).await?
	} else {
		None
	};

	for frame in &mut frames {
		let (None, Some(function)) = (&frame.symbol, frame.function) else {
			continue;
		};
		let module = frame.place.as_ref().map(|place| place.file.as_str());
		let Some(module) = module.or(only_module.as_deref()) else {
			continue;
		};
		let function = usize::try_from(function).unwrap_or(usize::MAX);
		let key = (module.to_owned(), function / BLOCK);

		if !blocks.contains_key(&key) {
			let names = block(db, &build, &key.0, key.1).await?;
			blocks.insert(key.clone(), names);
		}

		frame.symbol = blocks[&key]
			.get(function % BLOCK)
			.and_then(|name| Symbol::new(name.as_str()));
	}

	report.frames = Few::first(frames);
	Ok(())
}

/// The build's module, when it has one.
async fn single_module(db: &Db, build: &Value) -> Result<Option<String>, DbError> {
	let sql = "SELECT DISTINCT \"module\" FROM \"crash_names\" WHERE \"build\" = ?1 LIMIT 2";
	let rows = db
		.fetch(statement(db.dialect(), sql, vec![build.clone()]))
		.await?;

	Ok(
		match rows.iter().map(Vec::as_slice).collect::<Vec<_>>()[..] {
			[[Value::Text(module)]] => Some(module.clone()),
			_ => None,
		},
	)
}

/// The names in one row, or none when there's no such row.
async fn block(db: &Db, build: &Value, module: &str, block: usize) -> Result<Vec<String>, DbError> {
	let sql = "SELECT \"names\" FROM \"crash_names\" WHERE \"build\" = ?1 AND \"module\" = ?2 AND \
	           \"block\" = ?3";
	let args = vec![
		build.clone(),
		Value::Text(module.to_owned()),
		Value::Int(i64::try_from(block).unwrap_or(i64::MAX)),
	];
	let rows = db.fetch(statement(db.dialect(), sql, args)).await?;

	Ok(match rows.first().map(Vec::as_slice) {
		Some([Value::Text(names)]) => names.split('\n').map(str::to_owned).collect(),
		_ => Vec::new(),
	})
}
