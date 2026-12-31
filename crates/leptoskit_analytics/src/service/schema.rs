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
];

#[cfg(all(test, feature = "service"))]
mod tests {
	use super::MIGRATION_SQL;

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
