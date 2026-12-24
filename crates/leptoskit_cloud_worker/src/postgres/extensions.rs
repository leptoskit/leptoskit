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

		for extension in missing.keys() {
			refuse_open_requirements(&client, *extension).await?;
		}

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
	/// alone, whatever they say. A database over its quota is read-only for
	/// the app, and not for this.
	async fn connect_inside(&self, database: &str) -> Result<tokio_postgres::Client, String> {
		let client = self.connect_to(Some(database)).await?;
		client
			.batch_execute("SET search_path = pg_catalog; SET default_transaction_read_only = off")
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

/// Refuses `extension` when one it requires is somewhere the tenant could
/// have put something, as `PostGIS` is when an operator created it in
/// `public`. Its script, which runs as the administrator, finds names there
/// as well as in its own schema.
async fn refuse_open_requirements(
	client: &tokio_postgres::Client,
	extension: DatabaseExtension,
) -> Result<(), String> {
	let open = client
		.query_opt(
			"WITH RECURSIVE needed (name) AS (SELECT $1::text::name COLLATE \"C\" UNION SELECT \
			 unnest(v.requires) FROM needed JOIN pg_available_extensions a ON a.name = \
			 needed.name JOIN pg_available_extension_versions v ON v.name = a.name AND v.version \
			 = a.default_version) SELECT e.extname::text, n.nspname::text FROM needed JOIN \
			 pg_extension e ON e.extname = needed.name JOIN pg_namespace n ON n.oid = \
			 e.extnamespace WHERE n.nspname NOT IN ('pg_catalog', $2::text) ORDER BY 1 LIMIT 1",
			&[&extension.name(), &SCHEMA],
		)
		.await
		.map_err(|error| said(&error))?;

	let Some(open) = open else {
		return Ok(());
	};
	let (required, schema): (&str, &str) = (open.get(0), open.get(1));

	Err(format!(
		"the extension `{}` requires `{required}`, which is in the schema `{schema}`, where the \
		 app can create objects of its own: its operator moves `{required}` to `{SCHEMA}` first",
		extension.name()
	))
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
/// else owns or may create in is refused, since they could have put anything
/// in it.
async fn make_schema(client: &tokio_postgres::Client) -> Result<(), String> {
	let ours: Option<bool> = client
		.query_opt(
			"SELECT pg_get_userbyid(nspowner) = current_user AND NOT EXISTS (SELECT FROM \
			 aclexplode(nspacl) WHERE privilege_type = 'CREATE' AND grantee <> nspowner) FROM \
			 pg_namespace WHERE nspname = $1",
			&[&SCHEMA],
		)
		.await
		.map_err(|error| said(&error))?
		.map(|row| row.get(0));

	match ours {
		Some(true) => Ok(()),
		Some(false) => Err(format!(
			"its database has a schema named `{SCHEMA}` already that the app can create objects \
			 in, and the cloud keeps extensions in one of that name: rename it"
		)),
		None => client
			.batch_execute(&format!(
				"CREATE SCHEMA {SCHEMA}; GRANT USAGE ON SCHEMA {SCHEMA} TO PUBLIC"
			))
			.await
			.map_err(|error| said(&error)),
	}
}

/// The lines of a dump's table of contents, as `pg_restore --list` prints
/// it, that create an extension the tenant's role may not.
pub(super) fn creating_extensions(contents: &str) -> String {
	lines(contents, |line| {
		let entry = line.split_once("; ").map_or("", |(_, entry)| entry);
		DatabaseExtension::ALL
			.iter()
			.any(|extension| about(entry, &["EXTENSION", "-", extension.name()]))
	})
}

/// The extensions `script` creates, and the schema each goes in, as
/// `pg_restore` writes them out.
pub(super) fn created_by(script: &str) -> BTreeMap<DatabaseExtension, String> {
	script
		.lines()
		.filter_map(|line| {
			let (name, schema) = line
				.strip_prefix("CREATE EXTENSION IF NOT EXISTS ")?
				.strip_suffix(';')?
				.split_once(" WITH SCHEMA ")?;
			let schema = schema
				.strip_prefix('"')
				.and_then(|quoted| quoted.strip_suffix('"'))
				.map_or_else(|| schema.to_owned(), |quoted| quoted.replace("\"\"", "\""));
			DatabaseExtension::ALL
				.iter()
				.find(|extension| extension.name() == name)
				.map(|extension| (*extension, schema))
		})
		.collect()
}

/// What a restore leaves out of a dump's table of contents: `extensions`,
/// which are in the new database already and which the tenant's role may not
/// create.
pub(super) fn without_extensions(
	contents: &str,
	extensions: &BTreeMap<DatabaseExtension, String>,
) -> String {
	lines(contents, |line| !names_extension(line, extensions))
}

fn lines(contents: &str, kept: impl Fn(&str) -> bool) -> String {
	contents
		.lines()
		.filter(|line| kept(line))
		.flat_map(|line| [line, "\n"])
		.collect()
}

/// Whether a line is about one of `extensions`. A line reads `<id>; <table>
/// <object> <kind> <schema> <name> <owner>`, with `-` for no schema.
fn names_extension(line: &str, extensions: &BTreeMap<DatabaseExtension, String>) -> bool {
	let Some((_, entry)) = line.split_once("; ") else {
		return false;
	};

	if extensions.values().any(|used| used == SCHEMA) && about(entry, &["SCHEMA", "-", SCHEMA]) {
		return true;
	}

	extensions.iter().any(|(extension, schema)| {
		let name = extension.name();
		about(entry, &["EXTENSION", "-", name])
			|| about(entry, &["COMMENT", "-", "EXTENSION", name])
			// PostGIS's own table. A dump holds the rows an operator added to
			// it, and only the administrator may add any.
			|| (*extension == DatabaseExtension::Postgis
				&& about(entry, &["TABLE", "DATA", schema, "spatial_ref_sys"]))
	})
}

/// Whether an entry, after its two numbers, is `words` and then its owner. A
/// name may hold spaces, so the entry isn't split at them, and more than one
/// word after `words` belongs to a longer name.
fn about(entry: &str, words: &[&str]) -> bool {
	let Some(entry) = entry.splitn(3, ' ').nth(2) else {
		return false;
	};
	entry
		.strip_prefix(words.join(" ").as_str())
		.is_some_and(|rest| {
			rest.is_empty()
				|| rest
					.strip_prefix(' ')
					.is_some_and(|owner| !owner.contains(' '))
		})
}

#[cfg(test)]
mod tests {
	use super::*;

	const CONTENTS: &str = ";\n; Archive created at 2026-12-24 08:00:00 UTC\n;\n8; 2615 16390 \
	                        SCHEMA - extensions postgres\n9; 2615 16391 SCHEMA - app env_1\n2; \
	                        3079 16392 EXTENSION - postgis \n4410; 0 0 COMMENT - EXTENSION \
	                        postgis \n3; 3079 16393 EXTENSION - pg_trgm \n220; 1259 17480 TABLE \
	                        public places env_1\n4400; 0 16710 TABLE DATA extensions \
	                        spatial_ref_sys postgres\n4401; 0 17490 TABLE DATA app \
	                        spatial_ref_sys env_1\n4402; 0 17500 TABLE DATA extensions \
	                        spatial_ref_sys history env_1\n9; 2615 16411 SCHEMA - extensions \
	                        of ours env_1\n4403; 0 17480 TABLE DATA public places env_1\n";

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

	#[test]
	fn a_dump_says_which_extensions_it_creates_and_where() {
		// The app's role may create `pg_trgm` itself.
		assert_eq!(
			creating_extensions(CONTENTS),
			"2; 3079 16392 EXTENSION - postgis \n"
		);

		let script = "--\n-- Name: postgis; Type: EXTENSION; Schema: -; Owner: -\n--\n\nCREATE \
		              EXTENSION IF NOT EXISTS postgis WITH SCHEMA extensions;\nCREATE EXTENSION \
		              IF NOT EXISTS vector WITH SCHEMA \"My \"\"own\"\"\";\nCREATE EXTENSION IF \
		              NOT EXISTS pg_trgm WITH SCHEMA public;\n";
		assert_eq!(
			created_by(script),
			BTreeMap::from([
				(DatabaseExtension::Postgis, SCHEMA.to_owned()),
				(DatabaseExtension::Vector, "My \"own\"".to_owned()),
			])
		);
	}
}
