//! Extensions that only a superuser may create, in environments' databases.
//!
//! The worker creates them in a schema of its own, [`SCHEMA`], which every
//! environment's database has on its search path. An extension's script runs
//! as the administrator and finds names in the schema it installs into, so
//! that schema must never be one the tenant can put objects in, as `public`
//! is.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use leptoskit_cloud::size::DatabaseExtension;
use postgres_protocol::escape::escape_identifier;

use super::Postgres;
use super::said;

/// The schema the worker creates extensions in.
const SCHEMA: &str = "extensions";

/// The statement that puts [`SCHEMA`] on `database`'s search path. A
/// database without the schema passes over it.
pub(super) fn search_path(database: &str) -> String {
	format!(
		"ALTER DATABASE {} SET search_path = \"$user\", public, {SCHEMA}",
		escape_identifier(database)
	)
}

impl Postgres {
	/// Creates `wanted` in `database` where they are missing, and says
	/// whether any was.
	pub(super) async fn create_extensions(
		&self,
		database: &str,
		wanted: &BTreeSet<DatabaseExtension>,
	) -> Result<bool, String> {
		if wanted.is_empty() {
			return Ok(false);
		}

		let client = self.connect_inside(database).await?;
		let installed = installed(&client).await?;
		let missing: BTreeMap<_, _> = wanted
			.iter()
			.filter(|extension| !installed.contains_key(extension))
			.map(|extension| (*extension, SCHEMA.to_owned()))
			.collect();
		create(&client, &missing).await?;

		Ok(!missing.is_empty())
	}

	/// The extensions in `database` that its own role may not create, and
	/// the schema each is in.
	pub(super) async fn extensions_in(
		&self,
		database: &str,
	) -> Result<BTreeMap<DatabaseExtension, String>, String> {
		installed(&self.connect_inside(database).await?).await
	}

	/// Creates `extensions`, each in its schema, in `database`, which no
	/// tenant may have reached yet.
	pub(super) async fn copy_extensions(
		&self,
		database: &str,
		extensions: &BTreeMap<DatabaseExtension, String>,
	) -> Result<(), String> {
		if extensions.is_empty() {
			return Ok(());
		}

		create(&self.connect_inside(database).await?, extensions).await
	}

	/// The administrator's connection to a tenant's `database`. The tenant
	/// owns the database's settings, so names are looked up in `pg_catalog`
	/// alone, whatever they say.
	async fn connect_inside(&self, database: &str) -> Result<tokio_postgres::Client, String> {
		let client = self.connect_to(Some(database)).await?;
		client
			.batch_execute("SET search_path = pg_catalog")
			.await
			.map_err(|error| said(&error))?;
		Ok(client)
	}
}

async fn installed(
	client: &tokio_postgres::Client,
) -> Result<BTreeMap<DatabaseExtension, String>, String> {
	let rows = client
		.query(
			"SELECT e.extname::text, n.nspname::text FROM pg_extension e JOIN pg_namespace n ON \
			 n.oid = e.extnamespace",
			&[],
		)
		.await
		.map_err(|error| said(&error))?;
	Ok(rows
		.iter()
		.filter_map(|row| {
			let name: &str = row.get(0);
			DatabaseExtension::ALL
				.iter()
				.find(|extension| extension.name() == name)
				.map(|extension| (*extension, row.get(1)))
		})
		.collect())
}

/// Creates `extensions`, and what they require, such as `PostGIS` for
/// `pgRouting`, which may then be there already.
async fn create(
	client: &tokio_postgres::Client,
	extensions: &BTreeMap<DatabaseExtension, String>,
) -> Result<(), String> {
	for (extension, schema) in extensions {
		let name = extension.name();
		let offered = client
			.query_opt(
				"SELECT 1 FROM pg_available_extensions WHERE name = $1",
				&[&name],
			)
			.await
			.map_err(|error| said(&error))?
			.is_some();

		if !offered {
			return Err(format!(
				"the app's migrations create the extension `{name}`, which this cluster's \
				 Postgres doesn't have: its operator chooses an image with it as \
				 `[postgres].image`"
			));
		}

		if schema == SCHEMA {
			make_schema(client).await?;
		}

		client
			.batch_execute(&format!(
				"CREATE EXTENSION IF NOT EXISTS {} WITH SCHEMA {} CASCADE",
				escape_identifier(name),
				escape_identifier(schema)
			))
			.await
			.map_err(|error| {
				format!(
					"the extension `{name}` couldn't be created: {}",
					said(&error)
				)
			})?;
	}

	Ok(())
}

/// Makes [`SCHEMA`], unless the administrator already did. One that somebody
/// else owns is refused, since its owner could have put anything in it.
async fn make_schema(client: &tokio_postgres::Client) -> Result<(), String> {
	let ours: Option<bool> = client
		.query_opt(
			"SELECT pg_get_userbyid(nspowner) = current_user FROM pg_namespace WHERE nspname = $1",
			&[&SCHEMA],
		)
		.await
		.map_err(|error| said(&error))?
		.map(|row| row.get(0));

	match ours {
		Some(true) => Ok(()),
		Some(false) => Err(format!(
			"its database has a schema named `{SCHEMA}` already, which the cloud keeps extensions \
			 in: rename it"
		)),
		None => client
			.batch_execute(&format!(
				"CREATE SCHEMA {SCHEMA}; GRANT USAGE ON SCHEMA {SCHEMA} TO PUBLIC"
			))
			.await
			.map_err(|error| said(&error)),
	}
}

/// What a restore leaves out of a dump's table of contents, as `pg_restore
/// --list` prints it: `extensions`, which are in the new database already
/// and which the tenant's role may not create.
pub(super) fn without_extensions(
	contents: &str,
	extensions: &BTreeMap<DatabaseExtension, String>,
) -> String {
	contents
		.lines()
		.filter(|line| !names_extension(line, extensions))
		.fold(String::with_capacity(contents.len()), |mut kept, line| {
			kept.push_str(line);
			kept.push('\n');
			kept
		})
}

/// Whether a line is about one of `extensions`. A line reads `<id>; <table>
/// <object> <kind> <schema> <name> <owner>`, with `-` for no schema.
fn names_extension(line: &str, extensions: &BTreeMap<DatabaseExtension, String>) -> bool {
	let Some((_, entry)) = line.split_once("; ") else {
		return false;
	};
	let words: Vec<&str> = entry.split(' ').skip(2).collect();
	let ours = |name: &str| extensions.keys().any(|extension| extension.name() == name);
	let schema = |name: &str| name == SCHEMA && extensions.values().any(|used| used == SCHEMA);

	match words.as_slice() {
		["EXTENSION", "-", name, ..] | ["COMMENT", "-", "EXTENSION", name, ..] => ours(name),
		["SCHEMA", "-", name, ..] => schema(name),
		// PostGIS's own table. A dump holds the rows an app added to it, and
		// only the administrator may add any.
		["TABLE", "DATA", _, "spatial_ref_sys", ..] => {
			extensions.contains_key(&DatabaseExtension::Postgis)
		}
		_ => false,
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	const CONTENTS: &str = ";\n; Archive created at 2026-12-24 08:00:00 UTC\n;\n8; 2615 16390 \
	                        SCHEMA - extensions postgres\n9; 2615 16391 SCHEMA - app env_1\n2; \
	                        3079 16392 EXTENSION - postgis \n4410; 0 0 COMMENT - EXTENSION \
	                        postgis \n3; 3079 16393 EXTENSION - pg_trgm \n220; 1259 17480 TABLE \
	                        public places env_1\n4400; 0 16710 TABLE DATA extensions \
	                        spatial_ref_sys postgres\n4403; 0 17480 TABLE DATA public places \
	                        env_1\n";

	fn left_out(schema: &str) -> Vec<String> {
		let extensions = BTreeMap::from([(DatabaseExtension::Postgis, schema.to_owned())]);
		let kept = without_extensions(CONTENTS, &extensions);
		CONTENTS
			.lines()
			.filter(|line| !kept.lines().any(|kept| kept == *line))
			.map(str::to_owned)
			.collect()
	}

	#[test]
	fn a_restore_leaves_out_what_the_worker_already_made() {
		assert_eq!(
			left_out(SCHEMA),
			[
				"8; 2615 16390 SCHEMA - extensions postgres",
				"2; 3079 16392 EXTENSION - postgis ",
				"4410; 0 0 COMMENT - EXTENSION postgis ",
				"4400; 0 16710 TABLE DATA extensions spatial_ref_sys postgres",
			]
		);
		// A schema of the app's own keeps its name.
		assert!(
			!left_out("public")
				.iter()
				.any(|line| line.contains("SCHEMA"))
		);
		assert_eq!(without_extensions(CONTENTS, &BTreeMap::new()), CONTENTS);
	}
}
