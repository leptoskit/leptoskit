//! How big a process is, how many replicas run, whether they sleep, and the
//! database and region an environment uses.
//!
//! | Size | CPU request / limit (millicores) | Memory (MiB) |
//! | ---- | -------------------------------- | ------------ |
//! | xs   | 100 / 500                        | 128          |
//! | s    | 250 / 1000                       | 256          |
//! | m    | 500 / 2000                       | 512          |
//! | l    | 1000 / 2000                      | 1024         |
//! | xl   | 2000 / 4000                      | 2048         |
//!
//! [`Scale::new`] holds `min <= max` and `1 <= max <= 20`; [`check_sleep`]
//! holds that sleeping when idle is `min = 0`. A [`DatabaseSize`] is
//! `shared` or a dedicated instance with 1, 2, or 4 GiB.
//!
//! The types are defined once, in [`leptoskit_config::cloud`], because the
//! `[cloud]` table parses them; this module re-exports them so the cloud's
//! own code has one place to name them from.

pub use leptoskit_config::cloud::Backups;
pub use leptoskit_config::cloud::DatabaseInstance;
pub use leptoskit_config::cloud::DatabaseSize;
pub use leptoskit_config::cloud::MAX_REPLICAS;
pub use leptoskit_config::cloud::Region;
pub use leptoskit_config::cloud::RegionError;
pub use leptoskit_config::cloud::Scale;
pub use leptoskit_config::cloud::ScaleError;
pub use leptoskit_config::cloud::Size;
pub use leptoskit_config::cloud::Sleep;
pub use leptoskit_config::cloud::SleepError;
pub use leptoskit_config::cloud::UnknownChoice;
pub use leptoskit_config::cloud::check_sleep;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;

/// A Postgres extension that only a superuser may create, which the cloud
/// creates for an app whose migrations use it.
#[derive(
	Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum DatabaseExtension {
	/// `PostGIS`: location columns.
	Postgis,
	/// `pgRouting`: routes along a road network in `PostGIS`.
	Pgrouting,
	/// `pgvector`: embeddings and nearest-neighbour search.
	Vector,
}

impl DatabaseExtension {
	/// Every extension the cloud creates.
	pub const ALL: &'static [Self] = &[Self::Postgis, Self::Pgrouting, Self::Vector];

	/// The extension's name in Postgres.
	#[must_use]
	pub const fn name(self) -> &'static str {
		match self {
			Self::Postgis => "postgis",
			Self::Pgrouting => "pgrouting",
			Self::Vector => "vector",
		}
	}

	/// The extensions a migration's SQL creates. A name outside
	/// [`Self::ALL`] is left to Postgres, which lets a database's owner
	/// create the extensions it trusts.
	pub fn created_by(sql: &str) -> impl Iterator<Item = Self> {
		let statements: Vec<String> = without_comments(sql)
			.split(';')
			.map(|statement| {
				statement
					.split_whitespace()
					.collect::<Vec<_>>()
					.join(" ")
					.to_ascii_lowercase()
			})
			.collect();
		Self::ALL.iter().copied().filter(move |extension| {
			statements.iter().any(|statement| {
				statement
					.strip_prefix("create extension ")
					.map(|rest| rest.strip_prefix("if not exists ").unwrap_or(rest))
					.and_then(|rest| rest.split(' ').next())
					.is_some_and(|name| name.trim_matches('"') == extension.name())
			})
		})
	}
}

/// `sql` with a space for each comment, which may hold a `;` or a quote. What
/// a string or a quoted name holds is no comment.
fn without_comments(sql: &str) -> String {
	let mut kept = String::with_capacity(sql.len());
	let mut rest = sql;

	while let Some(at) = rest.find(['\'', '"', '-', '/']) {
		let (before, from) = rest.split_at(at);
		kept.push_str(before);
		let length = if from.starts_with("--") {
			kept.push(' ');
			from.find('\n').unwrap_or(from.len())
		} else if from.starts_with("/*") {
			kept.push(' ');
			block_comment(from)
		} else {
			let length = match from.chars().next() {
				Some(quote @ ('\'' | '"')) => {
					from[1..].find(quote).map_or(from.len(), |end| end + 2)
				}
				_ => 1,
			};
			kept.push_str(&from[..length]);
			length
		};
		rest = &from[length..];
	}

	kept.push_str(rest);
	kept
}

/// The length of the block comment `sql` starts with. Postgres lets one hold
/// another.
fn block_comment(sql: &str) -> usize {
	let mut depth = 0_usize;
	let mut at = 0;

	while let Some(found) = sql[at..].find(['/', '*']) {
		at += found;

		if sql[at..].starts_with("/*") {
			depth += 1;
			at += 2;
		} else if sql[at..].starts_with("*/") {
			depth -= 1;
			at += 2;

			if depth == 0 {
				return at;
			}
		} else {
			at += 1;
		}
	}

	sql.len()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_migrations_extensions_are_read_from_its_sql() {
		for sql in [
			"CREATE EXTENSION IF NOT EXISTS postgis;",
			"CREATE TABLE a ();\n-- places\ncreate extension\n\tif not exists \"postgis\" -- 3\n;",
			"CREATE EXTENSION postgis WITH SCHEMA public;",
			"-- Enable PostGIS; needed for geography\nCREATE EXTENSION postgis;",
			"/* places; /* it's */ maps; */ CREATE EXTENSION /* 3 */ postgis;",
			"INSERT INTO a VALUES ('-- ; it''s', \"/*\"); CREATE EXTENSION postgis;",
			"SELECT 4 - 2 / 1; CREATE EXTENSION postgis",
		] {
			assert_eq!(
				DatabaseExtension::created_by(sql).collect::<Vec<_>>(),
				[DatabaseExtension::Postgis],
				"{sql}"
			);
		}
		assert_eq!(
			DatabaseExtension::created_by(
				"CREATE EXTENSION vector; CREATE EXTENSION pgrouting CASCADE;"
			)
			.collect::<Vec<_>>(),
			[DatabaseExtension::Pgrouting, DatabaseExtension::Vector]
		);
		for sql in [
			"",
			"-- CREATE EXTENSION postgis;",
			"-- first;\n-- CREATE EXTENSION postgis;",
			"/* first; CREATE EXTENSION postgis; */",
			"/* first; CREATE EXTENSION postgis;",
			"CREATE EXTENSION IF NOT EXISTS pg_trgm;",
			"CREATE EXTENSION postgis_topology;",
			"DROP EXTENSION postgis;",
		] {
			assert_eq!(DatabaseExtension::created_by(sql).next(), None, "{sql}");
		}
	}
}
