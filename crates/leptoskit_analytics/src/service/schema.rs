//! The SQL of the service's migrations, without the database: what the
//! admin reads to show which tables and columns the service keeps.

/// Each migration's `migration.sql`, in the order they apply. The same text
/// as [`MIGRATIONS`](super::MIGRATIONS), whose test keeps the two in step.
pub static MIGRATION_SQL: &[&str] = &[
	include_str!("../../migrations/20261110T112905_init/migration.sql"),
	include_str!("../../migrations/20261111T173606_apm_windows/migration.sql"),
	include_str!("../../migrations/20261111T232350_event_schemas/migration.sql"),
	include_str!("../../migrations/20261114T163741_persons_groups_sessions/migration.sql"),
	include_str!("../../migrations/20261114T210115_insights/migration.sql"),
	include_str!("../../migrations/20261230T143919_crashes/migration.sql"),
	include_str!("../../migrations/20261230T170320_crash_names/migration.sql"),
	include_str!("../../migrations/20261231T181414_metric_receipt/migration.sql"),
	include_str!("../../migrations/20261231T182955_retention_cutoff/migration.sql"),
	include_str!("../../migrations/20270102T025900_usage_storage/migration.sql"),
];

#[cfg(all(test, feature = "service"))]
mod tests {
	use super::MIGRATION_SQL;

	#[test]
	fn both_migration_snapshots_match_the_service_tables() {
		use leptoskit_db::Dialect;

		for (dialect, snapshot) in [
			(
				Dialect::Sqlite,
				leptoskit_db::migration_schema!("migrations"),
			),
			(
				Dialect::Postgres,
				leptoskit_db::migration_schema!("migrations-postgres"),
			),
		] {
			let declared = leptoskit_db::schema(dialect).unwrap().to_json();
			assert_eq!(snapshot, Some(declared.as_str()), "{dialect:?}");
		}
	}

	#[test]
	fn the_sql_is_every_migration_s_in_order() {
		let migrations: Vec<&str> = super::super::MIGRATIONS
			.iter()
			.map(|migration| migration.sql.as_ref())
			.collect();
		assert_eq!(
			MIGRATION_SQL, migrations,
			"add the new migration's `migration.sql` to `MIGRATION_SQL`"
		);
	}
}
