//! An environment's managed database on a private, throwaway Postgres,
//! made and dropped as a cluster's worker does.
//!
//! Without Postgres binaries the tests are skipped, unless
//! `LEPTOSKIT_REQUIRE_POSTGRES` is set.

#![cfg(unix)]

#[path = "../../leptoskit_cloud/tests/support/postgres.rs"]
mod server;

use std::collections::BTreeSet;

use leptoskit_cloud::size::Backups;
use leptoskit_cloud::size::DatabaseExtension;
use leptoskit_cloud::size::DatabaseSize;
use leptoskit_cloud::workers::DatabaseStep;
use leptoskit_cloud_worker::Postgres;
use leptoskit_cloud_worker::cluster::Databases as _;
use leptoskit_cloud_worker::cluster::analytics_database_name;

const NAME: &str = "env_0123456789abcdef0123456789abcdef";

/// The administrator's address on `server`, and a client for it.
async fn administrator(server: &server::Postgres) -> (String, tokio_postgres::Client) {
	let mut address = url::Url::parse(&server.database()).expect("an address");
	address.set_path("/postgres");
	address.set_query(Some("sslmode=disable"));
	let address = address.to_string();
	let (client, connection) = tokio_postgres::connect(&address, tokio_postgres::NoTls)
		.await
		.expect("connects");
	tokio::spawn(connection);
	(address, client)
}

fn step(name: &str) -> DatabaseStep {
	DatabaseStep {
		name: name.to_owned(),
		role: name.to_owned(),
		size: DatabaseSize::Shared,
		backups: Backups::default(),
		storage_limit_bytes: None,
		dedicated: false,
		shard: None,
		extensions: BTreeSet::new(),
	}
}

#[tokio::test]
async fn a_database_is_made_kept_to_its_role_and_dropped() {
	let Some(server) = server::Postgres::start() else {
		return;
	};
	let (address, admin) = administrator(&server).await;
	let postgres = Postgres::new(&address).expect("an address");
	admin
		.batch_execute("CREATE DATABASE monitoring")
		.await
		.expect("another database");

	postgres
		.ensure(&step(NAME), "first-password")
		.await
		.expect("made");
	// Again, with a new password: nothing else changes.
	postgres
		.ensure(&step(NAME), "second'password")
		.await
		.expect("made again");

	let role = admin
		.query_one(
			"SELECT rolcanlogin, rolsuper, rolcreatedb, rolcreaterole, rolreplication, \
			 rolbypassrls, rolconnlimit FROM pg_roles WHERE rolname = $1",
			&[&NAME],
		)
		.await
		.expect("the role");
	assert!(role.get::<_, bool>(0), "logs in");

	for column in 1..=5 {
		assert!(!role.get::<_, bool>(column), "attribute {column}");
	}

	assert_eq!(
		role.get::<_, i32>(6),
		i32::try_from(leptoskit_cloud_worker::postgres::CONNECTION_LIMIT).expect("small")
	);

	let owner: String = admin
		.query_one(
			"SELECT pg_get_userbyid(datdba) FROM pg_database WHERE datname = $1",
			&[&NAME],
		)
		.await
		.expect("the database")
		.get(0);
	assert_eq!(owner, NAME);

	// Only its role connects to it, and it connects to nothing every
	// later database is copied from.
	for (database, allowed) in [(NAME, true), ("template1", false), ("postgres", false)] {
		let may: bool = admin
			.query_one(
				"SELECT has_database_privilege($1, $2, 'CONNECT')",
				&[&NAME, &database],
			)
			.await
			.expect("asks")
			.get(0);
		assert_eq!(may, allowed, "{database}");
	}

	let public: bool = admin
		.query_one(
			"SELECT bool_or(acl::text LIKE '=%') FROM pg_database, unnest(datacl) AS acl WHERE \
			 datname = $1",
			&[&NAME],
		)
		.await
		.expect("asks")
		.get::<_, Option<bool>>(0)
		.unwrap_or(false);
	assert!(!public, "PUBLIC may not connect");

	// Every other database that takes connections is closed to PUBLIC too.
	let open: Vec<String> = admin
		.query(
			"SELECT datname FROM pg_database AS d WHERE datallowconn AND (datacl IS NULL OR \
			 EXISTS (SELECT 1 FROM aclexplode(d.datacl) AS acl WHERE acl.grantee = 0)) ORDER BY \
			 datname",
			&[],
		)
		.await
		.expect("asks")
		.iter()
		.map(|row| row.get(0))
		.collect();
	assert_eq!(open, Vec::<String>::new());

	// The password was sent as a verifier, never as itself.
	let password: String = admin
		.query_one(
			"SELECT rolpassword FROM pg_authid WHERE rolname = $1",
			&[&NAME],
		)
		.await
		.expect("the password")
		.get(0);
	assert!(password.starts_with("SCRAM-SHA-256$"), "{password}");

	postgres.remove(NAME).await.expect("dropped");
	postgres
		.remove(NAME)
		.await
		.expect("dropping again is nothing");
	let left = admin
		.query(
			"SELECT 1 FROM pg_database WHERE datname = $1 UNION ALL SELECT 1 FROM pg_roles WHERE \
			 rolname = $1",
			&[&NAME],
		)
		.await
		.expect("asks");
	assert!(left.is_empty());
}

/// Whether `admin`'s server offers `extension`. One that doesn't fails the
/// test where `LEPTOSKIT_REQUIRE_POSTGRES_EXTENSIONS` names it, as it does in
/// CI for PostGIS and pgvector.
async fn offers(admin: &tokio_postgres::Client, extension: DatabaseExtension) -> bool {
	let name = extension.name();
	let offered = admin
		.query_opt(
			"SELECT 1 FROM pg_available_extensions WHERE name = $1",
			&[&name],
		)
		.await
		.expect("asks")
		.is_some();
	let required = std::env::var("LEPTOSKIT_REQUIRE_POSTGRES_EXTENSIONS").unwrap_or_default();
	assert!(
		offered || !required.split(',').any(|required| required.trim() == name),
		"LEPTOSKIT_REQUIRE_POSTGRES_EXTENSIONS names `{name}`, but this Postgres can't create it"
	);
	offered
}

/// The administrator's own session in the database `name`.
async fn administrator_inside(address: &str, name: &str) -> tokio_postgres::Client {
	let mut inside = url::Url::parse(address).expect("an address");
	inside.set_path(name);
	let (client, connection) = tokio_postgres::connect(inside.as_str(), tokio_postgres::NoTls)
		.await
		.expect("connects");
	tokio::spawn(connection);
	client
}

fn with(name: &str, extension: DatabaseExtension) -> DatabaseStep {
	DatabaseStep {
		extensions: BTreeSet::from([extension]),
		..step(name)
	}
}

fn with_postgis(name: &str) -> DatabaseStep {
	with(name, DatabaseExtension::Postgis)
}

/// What an app that keeps places does in its migrations.
const PLACES: &str = "CREATE EXTENSION IF NOT EXISTS postgis; CREATE TABLE places (name TEXT \
                      PRIMARY KEY, at geography(Point, 4326) NOT NULL); CREATE INDEX places_at \
                      ON places USING gist (at); INSERT INTO places VALUES ('Lagos', \
                      ST_MakePoint(3.3792, 6.5244)::geography);";

/// The names of the places within 50 km of Ikeja.
const NEARBY: &str = "SELECT name FROM places WHERE ST_DWithin(at, ST_MakePoint(3.3515, \
                      6.6018)::geography, 50000)";

#[tokio::test]
async fn a_database_whose_app_needs_postgis_has_it_and_is_restored_with_it() {
	let Some(server) = server::Postgres::start() else {
		return;
	};
	let (address, admin) = administrator(&server).await;
	let postgres = Postgres::new(&address).expect("an address");

	if !offers(&admin, DatabaseExtension::Postgis).await {
		let refused = postgres
			.ensure(&with_postgis(NAME), "pw")
			.await
			.expect_err("refused");
		assert!(refused.contains("[postgres].image"), "{refused}");
		return;
	}

	// The app was deployed before it kept places, and its role may not
	// create the extension.
	postgres.ensure(&step(NAME), "pw").await.expect("made");
	let before = connect_as_tenant(&address, NAME, "pw").await;
	before
		.batch_execute(PLACES)
		.await
		.expect_err("its role may not");

	postgres
		.ensure(&with_postgis(NAME), "pw")
		.await
		.expect("extended");
	before
		.batch_execute("SELECT 1")
		.await
		.expect_err("sessions without the extension's names are ended");
	let tenant = connect_as_tenant(&address, NAME, "pw").await;
	tenant.batch_execute(PLACES).await.expect("migrates");

	// Neither deploying again nor a deploy that no longer asks for it takes
	// it away, and an open session stays.
	postgres
		.ensure(&with_postgis(NAME), "pw")
		.await
		.expect("made again");
	let near = tenant.query(NEARBY, &[]).await.expect("searches");
	assert_eq!(near.len(), 1);
	postgres.ensure(&step(NAME), "pw").await.expect("kept");

	// The tenant can't put anything where the administrator installs.
	tenant
		.batch_execute("CREATE TABLE extensions.trap ()")
		.await
		.expect_err("closed to the tenant");

	let directory = tempfile::tempdir().expect("a directory");
	let dump = directory.path().join("places.dump");
	postgres
		.dump_database(NAME, None, &dump)
		.await
		.expect("dumped");
	let tenant = connect_as_tenant(&address, NAME, "pw").await;
	tenant
		.batch_execute("DELETE FROM places")
		.await
		.expect("deletes");
	postgres
		.restore_database(NAME, &dump)
		.await
		.expect("restored");

	let tenant = connect_as_tenant(&address, NAME, "pw").await;
	let near = tenant.query(NEARBY, &[]).await.expect("searches again");
	assert_eq!(near.len(), 1);
	tenant
		.batch_execute("CREATE TABLE extensions.trap ()")
		.await
		.expect_err("still closed to the tenant");
}

#[tokio::test]
async fn a_database_whose_app_needs_vectors_has_them_and_is_restored_with_them() {
	let Some(server) = server::Postgres::start() else {
		return;
	};
	let (address, admin) = administrator(&server).await;

	if !offers(&admin, DatabaseExtension::Vector).await {
		return;
	}

	let postgres = Postgres::new(&address).expect("an address");
	postgres.ensure(&step(NAME), "pw").await.expect("made");
	connect_as_tenant(&address, NAME, "pw")
		.await
		.batch_execute("CREATE EXTENSION vector")
		.await
		.expect_err("its role may not");
	postgres
		.ensure(&with(NAME, DatabaseExtension::Vector), "pw")
		.await
		.expect("extended");
	connect_as_tenant(&address, NAME, "pw")
		.await
		.batch_execute(
			"CREATE EXTENSION IF NOT EXISTS vector; CREATE TABLE notes (body TEXT PRIMARY KEY, \
			 meaning vector(3) NOT NULL); CREATE INDEX notes_meaning ON notes USING hnsw (meaning \
			 vector_l2_ops); INSERT INTO notes VALUES ('near', '[1,0,0]'), ('far', '[0,9,9]');",
		)
		.await
		.expect("migrates");

	let directory = tempfile::tempdir().expect("a directory");
	let dump = directory.path().join("notes.dump");
	postgres
		.dump_database(NAME, None, &dump)
		.await
		.expect("dumped");
	postgres
		.restore_database(NAME, &dump)
		.await
		.expect("restored");

	let nearest: String = connect_as_tenant(&address, NAME, "pw")
		.await
		.query_one(
			"SELECT body FROM notes ORDER BY meaning <-> '[1,0,1]' LIMIT 1",
			&[],
		)
		.await
		.expect("searches")
		.get(0);
	assert_eq!(nearest, "near");
}

#[tokio::test]
async fn an_extension_brings_the_ones_it_requires() {
	let Some(server) = server::Postgres::start() else {
		return;
	};
	let (address, admin) = administrator(&server).await;

	if !offers(&admin, DatabaseExtension::Pgrouting).await {
		return;
	}

	let postgres = Postgres::new(&address).expect("an address");
	let step = with(NAME, DatabaseExtension::Pgrouting);
	postgres.ensure(&step, "pw").await.expect("made");
	postgres.ensure(&step, "pw").await.expect("made again");
	let tenant = connect_as_tenant(&address, NAME, "pw").await;
	tenant.batch_execute(PLACES).await.expect("migrates");

	let directory = tempfile::tempdir().expect("a directory");
	let dump = directory.path().join("roads.dump");
	postgres
		.dump_database(NAME, None, &dump)
		.await
		.expect("dumped");
	postgres
		.restore_database(NAME, &dump)
		.await
		.expect("restored");
	connect_as_tenant(&address, NAME, "pw")
		.await
		.batch_execute("SELECT pgr_version()")
		.await
		.expect("routes");
}

#[tokio::test]
async fn postgis_an_operator_added_by_hand_stays_where_it_is() {
	let Some(server) = server::Postgres::start() else {
		return;
	};
	let (address, admin) = administrator(&server).await;

	if !offers(&admin, DatabaseExtension::Postgis).await {
		return;
	}

	let postgres = Postgres::new(&address).expect("an address");
	postgres.ensure(&step(NAME), "pw").await.expect("made");
	administrator_inside(&address, NAME)
		.await
		.batch_execute("CREATE EXTENSION postgis SCHEMA public")
		.await
		.expect("by hand");

	postgres
		.ensure(&with_postgis(NAME), "pw")
		.await
		.expect("made again");
	let tenant = connect_as_tenant(&address, NAME, "pw").await;
	tenant.batch_execute(PLACES).await.expect("migrates");

	let directory = tempfile::tempdir().expect("a directory");
	let dump = directory.path().join("places.dump");
	postgres
		.dump_database(NAME, None, &dump)
		.await
		.expect("dumped");
	postgres
		.restore_database(NAME, &dump)
		.await
		.expect("restored");

	let tenant = connect_as_tenant(&address, NAME, "pw").await;
	let near = tenant.query(NEARBY, &[]).await.expect("searches");
	assert_eq!(near.len(), 1);
}

#[tokio::test]
async fn a_schema_the_tenant_made_is_never_installed_into() {
	let Some(server) = server::Postgres::start() else {
		return;
	};
	let (address, admin) = administrator(&server).await;

	if !offers(&admin, DatabaseExtension::Postgis).await {
		return;
	}

	let postgres = Postgres::new(&address).expect("an address");
	postgres.ensure(&step(NAME), "pw").await.expect("made");
	let tenant = connect_as_tenant(&address, NAME, "pw").await;
	tenant
		.batch_execute("CREATE SCHEMA extensions")
		.await
		.expect("its own database");

	let refused = postgres
		.ensure(&with_postgis(NAME), "pw")
		.await
		.expect_err("refused");
	assert!(refused.contains("rename it"), "{refused}");

	// One the administrator made is no better while the tenant may create
	// in it.
	administrator_inside(&address, NAME)
		.await
		.batch_execute(&format!(
			"DROP SCHEMA extensions; CREATE SCHEMA extensions; GRANT CREATE ON SCHEMA extensions \
			 TO {NAME}"
		))
		.await
		.expect("a schema");
	let refused = postgres
		.ensure(&with_postgis(NAME), "pw")
		.await
		.expect_err("refused");
	assert!(refused.contains("rename it"), "{refused}");
}

#[tokio::test]
async fn only_an_environments_names_are_touched() {
	let Some(server) = server::Postgres::start() else {
		return;
	};
	let (address, admin) = administrator(&server).await;
	let postgres = Postgres::new(&address).expect("an address");

	for name in [
		"postgres",
		"env_x",
		"ENV_0123456789ABCDEF0123456789ABCDEF",
		"env_0123\"; DROP",
		"ana_x",
		"ana_0123456789ABCDEF0123456789ABCDEF",
		"ana_0123456789abcdef0123456789abcdef0",
	] {
		assert_eq!(
			postgres.ensure(&step(name), "password").await,
			Err("its name isn't an environment's".to_owned()),
			"{name}"
		);
		assert_eq!(
			postgres.remove(name).await,
			Err("its name isn't an environment's".to_owned()),
			"{name}"
		);
	}

	let superuser: bool = admin
		.query_one(
			"SELECT rolsuper FROM pg_roles WHERE rolname = 'postgres'",
			&[],
		)
		.await
		.expect("asks")
		.get(0);
	assert!(superuser);
}

#[tokio::test]
async fn a_role_found_there_is_made_plain_again() {
	let Some(server) = server::Postgres::start() else {
		return;
	};
	let (address, admin) = administrator(&server).await;
	let postgres = Postgres::new(&address).expect("an address");
	let quoted = format!("\"{NAME}\"");
	admin
		.batch_execute(&format!(
			"CREATE ROLE {quoted} LOGIN VALID UNTIL '2000-01-01'; CREATE ROLE helper; CREATE ROLE \
			 elevated; GRANT elevated TO {quoted}; GRANT {quoted} TO helper; ALTER ROLE {quoted} \
			 SET search_path = 'elsewhere'; ALTER ROLE {quoted} IN DATABASE postgres SET work_mem \
			 = '1MB'"
		))
		.await
		.expect("a role with extras");

	postgres
		.ensure(&step(NAME), "password")
		.await
		.expect("made");

	let memberships: i64 = admin
		.query_one(
			"SELECT count(*) FROM pg_auth_members WHERE member = (SELECT oid FROM pg_roles WHERE \
			 rolname = $1) OR roleid = (SELECT oid FROM pg_roles WHERE rolname = $1)",
			&[&NAME],
		)
		.await
		.expect("asks")
		.get(0);
	assert_eq!(memberships, 0);
	let settings: i64 = admin
		.query_one(
			"SELECT count(*) FROM pg_db_role_setting WHERE setrole = (SELECT oid FROM pg_roles \
			 WHERE rolname = $1)",
			&[&NAME],
		)
		.await
		.expect("asks")
		.get(0);
	assert_eq!(settings, 0);
	let forever: bool = admin
		.query_one(
			"SELECT rolvaliduntil = 'infinity' FROM pg_roles WHERE rolname = $1",
			&[&NAME],
		)
		.await
		.expect("asks")
		.get(0);
	assert!(forever);
}

#[tokio::test]
async fn a_database_someone_else_owns_is_never_adopted() {
	let Some(server) = server::Postgres::start() else {
		return;
	};
	let (address, admin) = administrator(&server).await;
	let postgres = Postgres::new(&address).expect("an address");
	admin
		.batch_execute(&format!("CREATE DATABASE \"{NAME}\""))
		.await
		.expect("a database of the administrator's");

	assert_eq!(
		postgres.ensure(&step(NAME), "password").await,
		Err("its database is there already, owned by another role".to_owned())
	);
	assert!(postgres.remove(NAME).await.is_err());

	let mut other = step(NAME);
	other.role = "env_ffffffffffffffffffffffffffffffff".to_owned();
	assert_eq!(
		postgres.ensure(&other, "password").await,
		Err("its role isn't named as its database is".to_owned())
	);
}

/// Keep the fixture's administrator on trust, but actually check collector passwords.
async fn require_tenant_passwords(admin: &tokio_postgres::Client) {
	let hba: String = admin
		.query_one("SHOW hba_file", &[])
		.await
		.expect("fixture")
		.get(0);
	std::fs::write(
		hba,
		"host all postgres 127.0.0.1/32 trust\nhost all all 127.0.0.1/32 scram-sha-256\n",
	)
	.expect("configure the private server");
	assert!(
		admin
			.query_one("SELECT pg_reload_conf()", &[])
			.await
			.expect("reload")
			.get::<_, bool>(0)
	);
}

#[tokio::test]
async fn analytics_logins_are_isolated_and_rotation_closes_only_the_old_sessions() {
	let Some(server) = server::Postgres::start() else {
		return;
	};
	let (address, admin) = administrator(&server).await;
	require_tenant_passwords(&admin).await;
	let postgres = Postgres::new(&address).expect("address");
	let [first, second] = [env_ref(1), env_ref(2)];
	let a = analytics_database_name(&first);
	let b = analytics_database_name(&second);
	postgres
		.ensure_analytics(&first, "old")
		.await
		.expect("create");
	let initial = connect_as_tenant(&address, &a, "old").await;
	initial
		.batch_execute("CREATE TABLE events (id int)")
		.await
		.expect("write");
	let restricted: bool = admin
		.query_one(
			"SELECT rolcanlogin AND NOT (rolsuper OR rolcreatedb OR rolcreaterole OR \
			 rolreplication OR rolbypassrls OR rolinherit) AND rolconnlimit = $2 \
			 FROM pg_roles JOIN pg_database ON datdba = pg_roles.oid \
			 WHERE datname = $1 AND rolname = $1",
			&[
				&a,
				&i32::try_from(leptoskit_cloud_worker::postgres::CONNECTION_LIMIT).expect("limit"),
			],
		)
		.await
		.expect("its own login owns the database")
		.get(0);
	assert!(restricted);
	postgres
		.ensure_analytics(&first, "old")
		.await
		.expect("repeat");
	postgres
		.ensure_analytics(&second, "other")
		.await
		.expect("create");
	let old = connect_as_tenant(&address, &a, "old").await;
	let other = connect_as_tenant(&address, &b, "other").await;

	for (role, database, password) in [(&a, &b, "old"), (&b, &a, "other")] {
		let denied = tenant_connection(&address, role, database, password)
			.await
			.expect_err("isolated");
		assert_eq!(
			denied.code(),
			Some(&tokio_postgres::error::SqlState::INSUFFICIENT_PRIVILEGE)
		);
	}

	postgres
		.ensure_analytics(&first, "new")
		.await
		.expect("rotate");
	old.simple_query("SELECT 1")
		.await
		.expect_err("old session ended");
	other.simple_query("SELECT 1").await.expect("unaffected");
	let rejected = tenant_connection(&address, &a, &a, "old")
		.await
		.expect_err("revoked");
	assert_eq!(
		rejected.code(),
		Some(&tokio_postgres::error::SqlState::INVALID_PASSWORD)
	);
	connect_as_tenant(&address, &a, "new")
		.await
		.batch_execute("INSERT INTO events VALUES (1)")
		.await
		.expect("data survived");

	postgres.remove_analytics(&first).await.expect("remove");
	postgres.remove_analytics(&first).await.expect("repeat");
	let left = admin
		.query(
			"SELECT 1 FROM pg_database WHERE datname = $1 UNION ALL SELECT 1 FROM pg_roles \
			 WHERE rolname = $1",
			&[&a],
		)
		.await
		.expect("catalog");
	assert!(left.is_empty());
	other
		.simple_query("SELECT 1")
		.await
		.expect("still connected");
}

#[tokio::test]
async fn a_direct_database_grant_blocks_changes_to_both_analytics_tenants() {
	let Some(server) = server::Postgres::start() else {
		return;
	};
	let (address, admin) = administrator(&server).await;
	require_tenant_passwords(&admin).await;
	let postgres = Postgres::new(&address).expect("address");
	let [first, second] = [env_ref(1), env_ref(2)];
	let a = analytics_database_name(&first);
	let b = analytics_database_name(&second);
	let tenants = [(&first, &a), (&second, &b)];

	for (environment, _) in tenants {
		postgres
			.ensure_analytics(environment, "original")
			.await
			.expect("create");
	}

	// One grant compromises both the database and the login with access to it.
	// Even a privilege that cannot open a connection can prevent DROP ROLE.
	for (database, grantee, privilege) in [(&a, &b, "CONNECT"), (&b, &a, "TEMPORARY")] {
		admin
			.batch_execute(&format!(
				"GRANT {privilege} ON DATABASE {database} TO {grantee}"
			))
			.await
			.expect("direct grant");

		for (environment, name) in tenants {
			let session = connect_as_tenant(&address, name, "original").await;
			postgres
				.ensure_analytics(environment, "replacement")
				.await
				.expect_err("refuse rotation");
			postgres
				.remove_analytics(environment)
				.await
				.expect_err("refuse removal");
			session
				.simple_query("SELECT 1")
				.await
				.expect("session intact");
			connect_as_tenant(&address, name, "original").await;
		}

		let still_allowed: bool = admin
			.query_one(
				"SELECT has_database_privilege($1, $2, $3)",
				&[grantee, database, &privilege],
			)
			.await
			.expect("check grant")
			.get(0);
		assert!(
			still_allowed,
			"the worker must leave the administrator's grant in place"
		);
		admin
			.batch_execute(&format!(
				"REVOKE {privilege} ON DATABASE {database} FROM {grantee}"
			))
			.await
			.expect("administrator revokes the grant");
	}

	for (environment, name) in tenants {
		postgres
			.ensure_analytics(environment, "replacement")
			.await
			.expect("rotation allowed");
		connect_as_tenant(&address, name, "replacement").await;
		postgres
			.remove_analytics(environment)
			.await
			.expect("removal allowed");
	}
}

#[tokio::test]
async fn analytics_refuses_foreign_ownership_and_unrestricted_roles_before_any_change() {
	let Some(server) = server::Postgres::start() else {
		return;
	};
	let (address, admin) = administrator(&server).await;
	let postgres = Postgres::new(&address).expect("address");
	let environment = env_ref(3);
	let name = analytics_database_name(&environment);
	admin
		.batch_execute(&format!("CREATE ROLE {name} LOGIN NOINHERIT"))
		.await
		.expect("role");
	admin
		.batch_execute(&format!("CREATE DATABASE {name}"))
		.await
		.expect("foreign database");
	let connected = connect_as_tenant(&address, &name, "trust").await;

	for owner in ["postgres", &name] {
		if owner == name {
			admin
				.batch_execute(&format!(
					"ALTER DATABASE {name} OWNER TO {name}; ALTER ROLE {name} CREATEDB"
				))
				.await
				.expect("unsafe login");
		}

		postgres
			.ensure_analytics(&environment, "replacement")
			.await
			.expect_err("refuse rotation");
		postgres
			.remove_analytics(&environment)
			.await
			.expect_err("refuse removal");
		connected
			.simple_query("SELECT 1")
			.await
			.expect("session intact");
		let state = admin
			.query_one(
				"SELECT pg_get_userbyid(datdba), datacl IS NULL, rolpassword IS NULL, rolcreatedb \
				 FROM pg_database JOIN pg_authid ON rolname = datname WHERE datname = $1",
				&[&name],
			)
			.await
			.expect("database and role intact");
		assert_eq!(state.get::<_, String>(0), owner);
		assert!(state.get::<_, bool>(1));
		assert!(state.get::<_, bool>(2));
		assert_eq!(state.get::<_, bool>(3), owner == name);
	}
}

#[tokio::test]
async fn ordinary_jobs_cannot_manage_archive_or_meter_analytics() {
	let Some(server) = server::Postgres::start() else {
		return;
	};
	let (address, _admin) = administrator(&server).await;
	let postgres = Postgres::new(&address).expect("address");
	let environment = env_ref(4);
	let name = analytics_database_name(&environment);
	postgres
		.ensure_analytics(&environment, "private")
		.await
		.expect("create");
	let mut spoof = step(NAME);
	spoof.role.clone_from(&name);
	assert!(postgres.ensure(&spoof, "bad").await.is_err());
	let directory = tempfile::tempdir().expect("directory");
	let dump = directory.path().join("analytics.dump");

	for result in [
		postgres.ensure(&step(&name), "bad").await,
		postgres.remove(&name).await,
		postgres.dump_database(&name, None, &dump).await.map(drop),
		postgres.restore_database(&name, &dump).await,
		postgres.measure_database_bytes(&name).await.map(drop),
		postgres.set_read_only(&name, true).await,
		postgres.enforce_storage_quota(&name, 1).await.map(drop),
	] {
		assert_eq!(result, Err("its name isn't an environment's".to_owned()));
	}

	assert!(!dump.exists());
	assert!(
		!postgres
			.measure_all_database_bytes()
			.await
			.expect("sizes")
			.contains_key(&name)
	);
}

/// A service that closes its other connections once one is ended: they are
/// gone before their turn comes, and that isn't a failure to end them.
#[tokio::test]
async fn sessions_that_close_by_themselves_do_not_fail_a_rotation() {
	let Some(server) = server::Postgres::start() else {
		return;
	};
	let (address, admin) = administrator(&server).await;
	let postgres = Postgres::new(&address).expect("an address");
	let name = "ntf_0123456789abcdef0123456789abcdef";
	postgres.ensure(&step(name), "old").await.expect("made");

	let mut pool = Vec::new();

	for _ in 0..4 {
		pool.push(connect_as_tenant(&address, name, "old").await);
	}

	let closing = tokio::spawn(async move {
		while !pool.iter().any(tokio_postgres::Client::is_closed) {
			tokio::time::sleep(std::time::Duration::from_millis(1)).await;
		}
	});

	postgres.ensure(&step(name), "new").await.expect("rotated");
	closing.await.expect("the service noticed");

	let open: i64 = admin
		.query_one(
			"SELECT count(*) FROM pg_stat_activity WHERE usename = $1",
			&[&name],
		)
		.await
		.expect("the sessions")
		.get(0);
	assert_eq!(open, 0, "no session of the old password is left");
	connect_as_tenant(&address, name, "new").await;
}

#[tokio::test]
async fn a_hosted_notifications_database_is_made_closed_and_dropped() {
	let Some(server) = server::Postgres::start() else {
		return;
	};
	let (address, admin) = administrator(&server).await;
	let postgres = Postgres::new(&address).expect("an address");
	let name = "ntf_0123456789abcdef0123456789abcdef";

	assert_eq!(postgres.ensure(&step(name), "password").await, Ok(()));

	// Its role may connect, now that `PUBLIC` is shut out, and no one else.
	let (allowed, public): (bool, bool) = admin
		.query_one(
			"SELECT datallowconn, EXISTS (SELECT 1 FROM aclexplode(datacl) AS acl WHERE \
			 acl.grantee = 0) FROM pg_database WHERE datname = $1",
			&[&name],
		)
		.await
		.map(|row| (row.get(0), row.get(1)))
		.expect("asks");
	assert!(allowed);
	assert!(!public);

	let mut own = url::Url::parse(&address).expect("an address");
	own.set_username(name).expect("a user");
	own.set_password(Some("password")).expect("a password");
	own.set_path(&format!("/{name}"));
	let connected = tokio_postgres::connect(own.as_str(), tokio_postgres::NoTls).await;
	assert!(connected.is_ok(), "{:?}", connected.err());
	drop(connected);

	assert_eq!(postgres.remove(name).await, Ok(()));
	let left = admin
		.query_opt(
			"SELECT 1 FROM pg_database WHERE datname = $1 UNION SELECT 1 FROM pg_roles WHERE \
			 rolname = $1",
			&[&name],
		)
		.await
		.expect("asks");
	assert!(left.is_none());
}

#[tokio::test]
async fn shared_database_disk_metering_and_read_only_quota_enforcement() {
	let Some(server) = server::Postgres::start() else {
		return;
	};
	let (address, _admin) = administrator(&server).await;
	let postgres = Postgres::new(&address).expect("an address");

	let env_a = "env_11111111111111111111111111111111";
	let env_b = "env_22222222222222222222222222222222";
	let ntf_a = "ntf_11111111111111111111111111111111";
	postgres.ensure(&step(env_a), "pw-a").await.expect("env_a");
	postgres.ensure(&step(env_b), "pw-b").await.expect("env_b");
	postgres.ensure(&step(ntf_a), "pw-n").await.expect("ntf_a");

	// Non-managed names are rejected before issuing any SQL.
	assert!(postgres.measure_database_bytes("postgres").await.is_err());
	assert!(postgres.set_read_only("postgres", true).await.is_err());
	assert!(
		postgres
			.enforce_storage_quota("template1", 1)
			.await
			.is_err()
	);

	// Single-DB and batch size measurement return realistic positive sizes and
	// batch measurement only reports env_* tenant databases.
	let size_a = postgres
		.measure_database_bytes(env_a)
		.await
		.expect("measure env_a");
	assert!(
		size_a > 0,
		"expected positive pg_database_size, got {size_a}"
	);

	let all_sizes = postgres
		.measure_all_database_bytes()
		.await
		.expect("measure all");
	assert_eq!(all_sizes.len(), 2, "{all_sizes:?}");
	assert_eq!(all_sizes.get(env_a), Some(&size_a));
	assert!(all_sizes.contains_key(env_b));
	assert!(!all_sizes.contains_key(ntf_a));

	// Connect as tenant env_a and create a table while read-write.
	let connect_tenant = |db_name: &str, pw: &str| {
		let mut url = url::Url::parse(&address).expect("url");
		url.set_username(db_name).expect("user");
		url.set_password(Some(pw)).expect("pw");
		url.set_path(&format!("/{db_name}"));
		async move {
			let (client, connection) = tokio_postgres::connect(url.as_str(), tokio_postgres::NoTls)
				.await
				.expect("tenant connects");
			tokio::spawn(connection);
			client
		}
	};

	let tenant = connect_tenant(env_a, "pw-a").await;
	tenant
		.batch_execute(
			"CREATE TABLE items (id INT PRIMARY KEY, body TEXT); INSERT INTO items VALUES (1, \
			 'ok');",
		)
		.await
		.expect("initial write succeeds");
	drop(tenant);

	// Enforce a quota smaller than env_a's current size -> flips read-only.
	let (measured, read_only) = postgres
		.enforce_storage_quota(env_a, 1)
		.await
		.expect("enforce low quota");
	assert!(measured >= size_a);
	assert!(read_only);
	assert!(
		postgres
			.read_only_databases()
			.await
			.expect("read_only_databases")
			.contains(env_a)
	);

	// New tenant sessions can SELECT, while INSERT / CREATE TABLE fail with
	// SQLSTATE 25006 (read_only_sql_transaction).
	let read_only_client = connect_tenant(env_a, "pw-a").await;
	let body: String = read_only_client
		.query_one("SELECT body FROM items WHERE id = 1", &[])
		.await
		.expect("SELECT still succeeds in read-only mode")
		.get(0);
	assert_eq!(body, "ok");

	let insert_err = read_only_client
		.batch_execute("INSERT INTO items VALUES (2, 'blocked')")
		.await
		.expect_err("INSERT must be blocked when read-only");
	assert_eq!(
		insert_err.code().map(tokio_postgres::error::SqlState::code),
		Some("25006")
	);
	let ddl_err = read_only_client
		.batch_execute("CREATE TABLE blocked (id INT)")
		.await
		.expect_err("CREATE TABLE must be blocked when read-only");
	assert_eq!(
		ddl_err.code().map(tokio_postgres::error::SqlState::code),
		Some("25006")
	);
	drop(read_only_client);

	// Redeploying with a storage_limit_bytes still below current size keeps
	// the database read-only despite `ALTER DATABASE ... RESET ALL`.
	let mut over_quota_step = step(env_a);
	over_quota_step.storage_limit_bytes = Some(1);
	postgres
		.ensure(&over_quota_step, "pw-a")
		.await
		.expect("re-ensure preserves quota");
	assert!(
		postgres
			.read_only_databases()
			.await
			.expect("read_only_databases")
			.contains(env_a)
	);

	// Raising the quota above current size restores read-write immediately.
	let (measured_after, read_only_after) = postgres
		.enforce_storage_quota(env_a, measured.saturating_add(1024 * 1024))
		.await
		.expect("enforce higher quota");
	assert!(measured_after > 0);
	assert!(!read_only_after);
	assert!(
		!postgres
			.read_only_databases()
			.await
			.expect("read_only_databases")
			.contains(env_a)
	);

	let restored_client = connect_tenant(env_a, "pw-a").await;
	restored_client
		.batch_execute("INSERT INTO items VALUES (2, 'restored')")
		.await
		.expect("writes succeed again once back under quota");
	let count: i64 = restored_client
		.query_one("SELECT count(*) FROM items", &[])
		.await
		.expect("count")
		.get(0);
	assert_eq!(count, 2);
}

#[derive(Clone)]
struct NoopPlace;

impl leptoskit_cloud_worker::cluster::Place for NoopPlace {
	fn runtime(
		&self,
		_secrets: leptoskit_cloud_runtime::SecretValues,
	) -> leptoskit_cloud_worker::cluster::Pending<
		'_,
		Result<Box<dyn leptoskit_cloud_runtime::Runtime>, leptoskit_cloud_runtime::RuntimeError>,
	> {
		Box::pin(async {
			Ok(Box::new(leptoskit_cloud_runtime::testing::Fake::new())
				as Box<dyn leptoskit_cloud_runtime::Runtime>)
		})
	}
}

fn env_ref(id_num: u128) -> leptoskit_cloud_runtime::EnvironmentRef {
	let id = uuid::Uuid::from_u128(id_num);
	leptoskit_cloud_runtime::EnvironmentRef {
		organization: leptoskit_cloud_runtime::NamedRef {
			slug: "acme".to_owned(),
			id: uuid::Uuid::from_u128(10),
		},
		project: leptoskit_cloud_runtime::NamedRef {
			slug: "notes".to_owned(),
			id: uuid::Uuid::from_u128(20),
		},
		environment: leptoskit_cloud_runtime::NamedRef {
			slug: format!("env-{id_num}"),
			id,
		},
	}
}

async fn connect_as_tenant(
	admin_address: &str,
	db_name: &str,
	password: &str,
) -> tokio_postgres::Client {
	tenant_connection(admin_address, db_name, db_name, password)
		.await
		.expect("tenant connects")
}

async fn tenant_connection(
	admin_address: &str,
	role: &str,
	db_name: &str,
	password: &str,
) -> Result<tokio_postgres::Client, tokio_postgres::Error> {
	let mut url = url::Url::parse(admin_address).expect("url");
	url.set_username(role).expect("user");
	url.set_password(Some(password)).expect("pass");
	url.set_path(&format!("/{db_name}"));
	let (client, connection) = tokio_postgres::connect(url.as_str(), tokio_postgres::NoTls).await?;
	tokio::spawn(connection);
	Ok(client)
}

#[expect(
	clippy::too_many_lines,
	reason = "end-to-end PostgreSQL 16 backup, max_bytes, spoofing, restore, safety-backup, and \
	          rollback integration scenario"
)]
#[tokio::test]
async fn backup_and_restore_round_trips_data_enforces_max_bytes_blocks_spoofing_and_rolls_back() {
	use std::sync::Arc;

	use chrono::Duration as ChronoDuration;
	use chrono::Utc;
	use leptoskit_cloud::workers::BackupDatabaseInput;
	use leptoskit_cloud::workers::BackupOutcome;
	use leptoskit_cloud::workers::MAX_BACKUP_LOCATION;
	use leptoskit_cloud::workers::RestoreDatabaseInput;
	use leptoskit_cloud::workers::RestoreOutcome;
	use leptoskit_cloud::workers::RuntimeValue;
	use leptoskit_cloud_worker::LogSink;
	use leptoskit_cloud_worker::backups::BackupMetadata;
	use leptoskit_cloud_worker::backups::BackupStore;
	use leptoskit_cloud_worker::cluster::ClusterRole;
	use leptoskit_cloud_worker::cluster::database_name;
	use sha2::Digest as _;

	let Some(server) = server::Postgres::start() else {
		return;
	};
	let (address, admin) = administrator(&server).await;
	let postgres = Arc::new(Postgres::new(&address).expect("an address"));

	let env_a = env_ref(0x1111_2222_3333_4444);
	let env_b = env_ref(0x5555_6666_7777_8888);
	let db_a = database_name(&env_a);
	let db_b = database_name(&env_b);

	postgres.ensure(&step(&db_a), "pw-a").await.expect("env_a");
	postgres.ensure(&step(&db_b), "pw-b").await.expect("env_b");

	let tenant_a = connect_as_tenant(&address, &db_a, "pw-a").await;
	tenant_a
		.batch_execute(
			"CREATE TABLE notes (id INT PRIMARY KEY, body TEXT NOT NULL); INSERT INTO notes \
			 VALUES (1, 'v1-alpha'), (2, 'v1-beta');",
		)
		.await
		.expect("seed env_a");
	drop(tenant_a);

	let tenant_b = connect_as_tenant(&address, &db_b, "pw-b").await;
	tenant_b
		.batch_execute(
			"CREATE TABLE secrets (val TEXT NOT NULL); INSERT INTO secrets VALUES ('b-only');",
		)
		.await
		.expect("seed env_b");
	drop(tenant_b);

	let backup_dir = tempfile::tempdir().expect("backup dir");
	let role = ClusterRole::new(Arc::new(NoopPlace))
		.databases(Arc::clone(&postgres) as Arc<dyn leptoskit_cloud_worker::cluster::Databases>)
		.backups(BackupStore::local(backup_dir.path().to_path_buf()));
	let (log, _lines) = LogSink::collecting();

	// 1. Take a real custom-format pg_dump backup of env_a.
	let backup_id = uuid::Uuid::new_v4();
	let outcome = role
		.backup_database(
			&BackupDatabaseInput {
				environment: RuntimeValue(env_a.clone()),
				database: db_a.clone(),
				shard: None,
				backup: backup_id,
				expires_at: Utc::now() + ChronoDuration::hours(24),
				max_bytes: Some(10 * 1024 * 1024),
			},
			&log,
		)
		.await;
	let BackupOutcome::Taken(taken) = outcome else {
		panic!("expected Taken, got {outcome:?}");
	};
	assert!(taken.bytes > 0);
	assert!(taken.location.len() <= MAX_BACKUP_LOCATION);
	assert!(!taken.location.chars().any(char::is_control));

	// Sidecar metadata exists and records exact ownership + sha256 + byte
	// count.
	let meta_path = backup_dir
		.path()
		.join(&db_a)
		.join(format!("{backup_id}.meta.json"));
	let meta: BackupMetadata =
		serde_json::from_slice(&std::fs::read(&meta_path).expect("read meta")).expect("meta json");
	assert_eq!(meta.database, db_a);
	assert_eq!(meta.environment_id, env_a.environment.id);
	assert_eq!(meta.bytes, taken.bytes);

	// 2. max_bytes rejection aborts pg_dump and leaves zero artifact behind.
	let too_small_id = uuid::Uuid::new_v4();
	let rejected = role
		.backup_database(
			&BackupDatabaseInput {
				environment: RuntimeValue(env_a.clone()),
				database: db_a.clone(),
				shard: None,
				backup: too_small_id,
				expires_at: Utc::now() + ChronoDuration::hours(24),
				max_bytes: Some(16),
			},
			&log,
		)
		.await;
	assert!(
		matches!(rejected, BackupOutcome::Failed { .. }),
		"{rejected:?}"
	);
	assert!(
		!backup_dir
			.path()
			.join(&db_a)
			.join(format!("{too_small_id}.dump"))
			.exists()
	);
	assert!(
		!backup_dir
			.path()
			.join(&db_a)
			.join(format!("{too_small_id}.meta.json"))
			.exists()
	);

	// 3. Cross-database location spoofing is rejected without touching env_b.
	let spoofed = role
		.restore_database(
			&RestoreDatabaseInput {
				environment: RuntimeValue(env_b.clone()),
				database: db_b.clone(),
				shard: None,
				backup: backup_id,
				location: taken.location.clone(),
				safety_expires_at: Utc::now() + ChronoDuration::hours(24),
				max_bytes: Some(10 * 1024 * 1024),
			},
			&log,
		)
		.await;
	assert!(
		matches!(&spoofed, RestoreOutcome::Failed { reason } if reason.contains(&db_a)),
		"{spoofed:?}"
	);
	let check_b = connect_as_tenant(&address, &db_b, "pw-b").await;
	let val: String = check_b
		.query_one("SELECT val FROM secrets", &[])
		.await
		.expect("env_b untouched")
		.get(0);
	assert_eq!(val, "b-only");
	drop(check_b);

	// 4. Mutate/drop data in env_a AND hold an active client session open
	//    during restore to prove pg_terminate_backend + atomic swap works.
	let mutator = connect_as_tenant(&address, &db_a, "pw-a").await;
	mutator
		.batch_execute(
			"DROP TABLE notes; CREATE TABLE mutated (x INT PRIMARY KEY); INSERT INTO mutated \
			 VALUES (999);",
		)
		.await
		.expect("mutate env_a");

	let restored = role
		.restore_database(
			&RestoreDatabaseInput {
				environment: RuntimeValue(env_a.clone()),
				database: db_a.clone(),
				shard: None,
				backup: backup_id,
				location: taken.location.clone(),
				safety_expires_at: Utc::now() + ChronoDuration::hours(24),
				max_bytes: Some(10 * 1024 * 1024),
			},
			&log,
		)
		.await;
	drop(mutator);
	let RestoreOutcome::Restored {
		before_restore: Some(safety),
	} = restored
	else {
		panic!("expected Restored with safety backup, got {restored:?}");
	};
	assert!(safety.bytes > 0);

	// Verify restored data + ownership + PUBLIC lockdown on env_a.
	let after_a = connect_as_tenant(&address, &db_a, "pw-a").await;
	let rows: Vec<(i32, String)> = after_a
		.query("SELECT id, body FROM notes ORDER BY id", &[])
		.await
		.expect("notes restored")
		.into_iter()
		.map(|r| (r.get(0), r.get(1)))
		.collect();
	assert_eq!(
		rows,
		vec![(1, "v1-alpha".to_owned()), (2, "v1-beta".to_owned())]
	);
	assert!(
		after_a.query("SELECT x FROM mutated", &[]).await.is_err(),
		"mutated table should be gone after restore"
	);
	drop(after_a);

	let public_can_connect: bool = admin
		.query_one(
			"SELECT bool_or(acl::text LIKE '=%') FROM pg_database, unnest(datacl) AS acl WHERE \
			 datname = $1",
			&[&db_a],
		)
		.await
		.expect("check acl")
		.get::<_, Option<bool>>(0)
		.unwrap_or(false);
	assert!(
		!public_can_connect,
		"PUBLIC must remain revoked after restore"
	);

	// 5. Restore the `before_restore` safety backup to prove it holds the exact
	//    pre-restore mutated state!
	let undo = role
		.restore_database(
			&RestoreDatabaseInput {
				environment: RuntimeValue(env_a.clone()),
				database: db_a.clone(),
				shard: None,
				backup: uuid::Uuid::new_v4(),
				location: safety.location.clone(),
				safety_expires_at: Utc::now() + ChronoDuration::hours(24),
				max_bytes: Some(10 * 1024 * 1024),
			},
			&log,
		)
		.await;
	assert!(matches!(undo, RestoreOutcome::Restored { .. }), "{undo:?}");
	let undone_a = connect_as_tenant(&address, &db_a, "pw-a").await;
	let x: i32 = undone_a
		.query_one("SELECT x FROM mutated", &[])
		.await
		.expect("safety backup restored mutated state")
		.get(0);
	assert_eq!(x, 999);
	drop(undone_a);

	// 6. Corrupt dump (with matching sidecar SHA-256 so it reaches pg_restore)
	//    fails cleanly, removes staging DB, and leaves live env_a intact.
	let corrupt_id = uuid::Uuid::new_v4();
	let corrupt_bytes = b"not-a-valid-pg-custom-dump-archive";
	let corrupt_meta = BackupMetadata {
		backup_id: corrupt_id,
		environment_id: env_a.environment.id,
		database: db_a.clone(),
		expires_at: Utc::now() + ChronoDuration::hours(24),
		sha256: hex::encode(sha2::Sha256::digest(corrupt_bytes)),
		bytes: corrupt_bytes.len() as u64,
	};
	let corrupt_tmp = backup_dir.path().join("corrupt.tmp");
	std::fs::write(&corrupt_tmp, corrupt_bytes).expect("write corrupt");
	let corrupt_loc = BackupStore::local(backup_dir.path().to_path_buf())
		.store_from_file(&corrupt_tmp, &corrupt_meta)
		.await
		.expect("store corrupt");

	let failed_restore = role
		.restore_database(
			&RestoreDatabaseInput {
				environment: RuntimeValue(env_a.clone()),
				database: db_a.clone(),
				shard: None,
				backup: corrupt_id,
				location: corrupt_loc,
				safety_expires_at: Utc::now() + ChronoDuration::hours(24),
				max_bytes: Some(10 * 1024 * 1024),
			},
			&log,
		)
		.await;
	assert!(
		matches!(&failed_restore, RestoreOutcome::Failed { reason } if reason.contains("pg_restore")),
		"{failed_restore:?}"
	);

	// Live env_a still has mutated(999) and no leftover _restore_ staging DBs.
	let intact_a = connect_as_tenant(&address, &db_a, "pw-a").await;
	let x_after: i32 = intact_a
		.query_one("SELECT x FROM mutated", &[])
		.await
		.expect("live DB intact after failed restore")
		.get(0);
	assert_eq!(x_after, 999);
	drop(intact_a);

	let staging_left: i64 = admin
		.query_one(
			"SELECT count(*) FROM pg_database WHERE datname LIKE $1",
			&[&format!("{db_a}_restore_%")],
		)
		.await
		.expect("check staging")
		.get(0);
	assert_eq!(staging_left, 0, "staging database must be cleaned up");
}

type FakeS3Store = std::sync::Arc<std::sync::Mutex<std::collections::BTreeMap<String, Vec<u8>>>>;

async fn fake_backup_s3_handler(
	leptoskit_axum::axum::extract::State(store): leptoskit_axum::axum::extract::State<FakeS3Store>,
	method: leptoskit_axum::axum::http::Method,
	uri: leptoskit_axum::axum::http::Uri,
	headers: leptoskit_axum::axum::http::HeaderMap,
	body: leptoskit_axum::axum::body::Bytes,
) -> leptoskit_axum::axum::response::Response {
	use leptoskit_axum::axum::http::Method;
	use leptoskit_axum::axum::http::StatusCode;
	use leptoskit_axum::axum::response::IntoResponse as _;

	let auth_ok = headers
		.get("authorization")
		.and_then(|v| v.to_str().ok())
		.is_some_and(|a| a.starts_with("AWS4-HMAC-SHA256 Credential=AKIA-BK/"));

	if !auth_ok {
		return StatusCode::FORBIDDEN.into_response();
	}

	let path = uri.path().trim_start_matches('/');
	let mut guard = store.lock().expect("lock");

	if method == Method::GET && uri.query().is_some_and(|q| q.contains("list-type=2")) {
		let bucket_prefix = format!("{path}/");
		let mut xml = String::from("<ListBucketResult>");

		for full_key in guard.keys() {
			if let Some(rel) = full_key.strip_prefix(&bucket_prefix) {
				xml.push_str("<Contents><Key>");
				xml.push_str(rel);
				xml.push_str("</Key></Contents>");
			}
		}

		xml.push_str("</ListBucketResult>");

		return (StatusCode::OK, xml).into_response();
	}

	match method {
		Method::PUT => {
			guard.insert(path.to_owned(), body.to_vec());
			StatusCode::OK.into_response()
		}

		Method::GET => match guard.get(path) {
			Some(bytes) => (StatusCode::OK, bytes.clone()).into_response(),
			None => StatusCode::NOT_FOUND.into_response(),
		},

		Method::DELETE => {
			guard.remove(path);
			StatusCode::NO_CONTENT.into_response()
		}
		_ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
	}
}

async fn spawn_fake_backup_s3() -> (
	std::net::SocketAddr,
	FakeS3Store,
	tokio::task::JoinHandle<()>,
) {
	let objects: FakeS3Store = std::sync::Arc::default();
	let app = leptoskit_axum::axum::Router::new()
		.fallback(leptoskit_axum::axum::routing::any(fake_backup_s3_handler))
		.with_state(std::sync::Arc::clone(&objects));
	let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
		.await
		.expect("bind");
	let addr = listener.local_addr().expect("addr");
	let s3_task = tokio::spawn(async move {
		leptoskit_axum::axum::serve(listener, app)
			.await
			.expect("serve");
	});
	(addr, objects, s3_task)
}

#[tokio::test]
async fn backup_and_restore_over_loopback_s3_http_server() {
	use std::sync::Arc;

	use chrono::Duration as ChronoDuration;
	use chrono::Utc;
	use leptoskit_cloud::workers::BackupDatabaseInput;
	use leptoskit_cloud::workers::BackupOutcome;
	use leptoskit_cloud::workers::RestoreDatabaseInput;
	use leptoskit_cloud::workers::RestoreOutcome;
	use leptoskit_cloud::workers::RuntimeValue;
	use leptoskit_cloud_worker::LogSink;
	use leptoskit_cloud_worker::backups::BackupStore;
	use leptoskit_cloud_worker::cluster::ClusterRole;
	use leptoskit_cloud_worker::cluster::database_name;
	use leptoskit_cloud_worker::s3::S3Client;
	use leptoskit_cloud_worker::s3::S3Credentials;
	use leptoskit_cloud_worker::s3::S3Target;

	let Some(server) = server::Postgres::start() else {
		return;
	};
	let (address, _admin) = administrator(&server).await;
	let postgres = Arc::new(Postgres::new(&address).expect("an address"));
	let (addr, objects, s3_task) = spawn_fake_backup_s3().await;

	let client = S3Client::new(
		S3Target {
			bucket: "lk-backups".to_owned(),
			endpoint: format!("http://{addr}"),
			region: "auto".to_owned(),
			prefix: Some("eu-1".to_owned()),
		},
		S3Credentials::new("AKIA-BK", "SECRET-BK").expect("creds"),
	)
	.expect("s3 client");

	let env = env_ref(0x9999_aaaa_bbbb_cccc);
	let db_name = database_name(&env);
	postgres.ensure(&step(&db_name), "pw-s3").await.expect("db");

	let tenant = connect_as_tenant(&address, &db_name, "pw-s3").await;
	tenant
		.batch_execute(
			"CREATE TABLE ledger (id INT PRIMARY KEY, amount INT); INSERT INTO ledger VALUES (1, \
			 420);",
		)
		.await
		.expect("seed");
	drop(tenant);

	let role = ClusterRole::new(Arc::new(NoopPlace))
		.databases(Arc::clone(&postgres) as Arc<dyn leptoskit_cloud_worker::cluster::Databases>)
		.backups(BackupStore::s3(client));
	let (log, _lines) = LogSink::collecting();

	// Backup into S3 (already expired timestamp so we can also test prune!).
	let backup_id = uuid::Uuid::new_v4();
	let outcome = role
		.backup_database(
			&BackupDatabaseInput {
				environment: RuntimeValue(env.clone()),
				database: db_name.clone(),
				shard: None,
				backup: backup_id,
				expires_at: Utc::now() - ChronoDuration::minutes(5),
				max_bytes: Some(10 * 1024 * 1024),
			},
			&log,
		)
		.await;
	let BackupOutcome::Taken(taken) = outcome else {
		panic!("expected S3 Taken, got {outcome:?}");
	};
	assert!(taken.location.starts_with("s3://lk-backups/eu-1/backups/"));
	assert!(taken.bytes > 0);
	assert_eq!(objects.lock().expect("lock").len(), 2); // .dump + .meta.json

	// Wipe data, then restore from S3.
	let tenant = connect_as_tenant(&address, &db_name, "pw-s3").await;
	tenant
		.batch_execute("DELETE FROM ledger;")
		.await
		.expect("wipe");
	drop(tenant);

	let restored = role
		.restore_database(
			&RestoreDatabaseInput {
				environment: RuntimeValue(env.clone()),
				database: db_name.clone(),
				shard: None,
				backup: backup_id,
				location: taken.location.clone(),
				safety_expires_at: Utc::now() + ChronoDuration::hours(24),
				max_bytes: Some(10 * 1024 * 1024),
			},
			&log,
		)
		.await;
	let RestoreOutcome::Restored {
		before_restore: Some(safety),
	} = restored
	else {
		panic!("expected S3 Restored, got {restored:?}");
	};
	assert!(safety.location.starts_with("s3://lk-backups/eu-1/backups/"));

	let tenant = connect_as_tenant(&address, &db_name, "pw-s3").await;
	let amount: i32 = tenant
		.query_one("SELECT amount FROM ledger WHERE id = 1", &[])
		.await
		.expect("restored row")
		.get(0);
	assert_eq!(amount, 420);
	drop(tenant);

	// Prune removes the expired backup while keeping the non-expired safety
	// backup.
	let pruned = role.prune_expired_backups().await.expect("prune s3");
	assert_eq!(pruned, 1);
	assert_eq!(objects.lock().expect("lock").len(), 2);

	s3_task.abort();
}

/// The script of an extension runs as the administrator and finds names in
/// the schemas of the extensions it requires, too.
#[tokio::test]
async fn an_extension_that_requires_one_in_the_tenants_reach_is_refused() {
	let Some(server) = server::Postgres::start() else {
		return;
	};
	let (address, admin) = administrator(&server).await;

	if !offers(&admin, DatabaseExtension::Pgrouting).await {
		return;
	}

	let postgres = Postgres::new(&address).expect("an address");
	postgres.ensure(&step(NAME), "pw").await.expect("made");
	let inside = administrator_inside(&address, NAME).await;
	inside
		.batch_execute("CREATE EXTENSION postgis SCHEMA public")
		.await
		.expect("by hand");

	let refused = postgres
		.ensure(&with(NAME, DatabaseExtension::Pgrouting), "pw")
		.await
		.expect_err("refused");
	assert!(
		refused.contains("requires `postgis`, which is in the schema `public`"),
		"{refused}"
	);

	// Where only the administrator can put anything, it goes ahead.
	inside
		.batch_execute("DROP EXTENSION postgis")
		.await
		.expect("by hand");
	postgres
		.ensure(&with(NAME, DatabaseExtension::Pgrouting), "pw")
		.await
		.expect("extended");
}

#[tokio::test]
async fn a_database_over_its_quota_stays_read_only_when_an_extension_is_refused() {
	let Some(server) = server::Postgres::start() else {
		return;
	};
	let (address, admin) = administrator(&server).await;

	if !offers(&admin, DatabaseExtension::Postgis).await {
		return;
	}

	let postgres = Postgres::new(&address).expect("an address");
	let full = |step| DatabaseStep {
		storage_limit_bytes: Some(1),
		..step
	};
	postgres
		.ensure(&full(step(NAME)), "pw")
		.await
		.expect("made");
	let inside = administrator_inside(&address, NAME).await;
	inside
		.batch_execute("SET default_transaction_read_only = off")
		.await
		.expect("the administrator may");
	inside
		.batch_execute(&format!(
			"CREATE SCHEMA extensions AUTHORIZATION \"{NAME}\""
		))
		.await
		.expect("by hand");

	postgres
		.ensure(&full(with_postgis(NAME)), "pw")
		.await
		.expect_err("refused");
	assert!(
		postgres
			.read_only_databases()
			.await
			.expect("asks")
			.contains(NAME)
	);

	// The app can't write, and the worker still extends the database.
	inside
		.batch_execute("DROP SCHEMA extensions")
		.await
		.expect("by hand");
	postgres
		.ensure(&full(with_postgis(NAME)), "pw")
		.await
		.expect("extended");
	connect_as_tenant(&address, NAME, "pw")
		.await
		.batch_execute("CREATE TABLE more ()")
		.await
		.expect_err("read-only");
}

/// A table the app named as `PostGIS` names its own keeps its rows, and a
/// backup brings the extensions it was made with.
#[tokio::test]
async fn a_restore_goes_by_the_backup_rather_than_the_live_database() {
	let Some(server) = server::Postgres::start() else {
		return;
	};
	let (address, admin) = administrator(&server).await;

	if !offers(&admin, DatabaseExtension::Postgis).await {
		return;
	}

	let postgres = Postgres::new(&address).expect("an address");
	let directory = tempfile::tempdir().expect("a directory");
	let [without, places] = ["without.dump", "places.dump"].map(|name| directory.path().join(name));
	postgres.ensure(&step(NAME), "pw").await.expect("made");
	postgres
		.dump_database(NAME, None, &without)
		.await
		.expect("dumped");
	postgres
		.ensure(&with_postgis(NAME), "pw")
		.await
		.expect("extended");
	connect_as_tenant(&address, NAME, "pw")
		.await
		.batch_execute(&format!(
			"{PLACES} CREATE SCHEMA app; CREATE TABLE app.spatial_ref_sys (srid INT); INSERT \
			 INTO app.spatial_ref_sys VALUES (4326)"
		))
		.await
		.expect("migrates");
	postgres
		.dump_database(NAME, None, &places)
		.await
		.expect("dumped");
	administrator_inside(&address, NAME)
		.await
		.batch_execute("DROP EXTENSION postgis CASCADE")
		.await
		.expect("by hand");

	postgres
		.restore_database(NAME, &places)
		.await
		.expect("restored");
	let tenant = connect_as_tenant(&address, NAME, "pw").await;
	let near = tenant.query(NEARBY, &[]).await.expect("searches");
	assert_eq!(near.len(), 1);
	let own = tenant
		.query("SELECT srid FROM app.spatial_ref_sys", &[])
		.await
		.expect("reads");
	assert_eq!(own.len(), 1);

	// A backup from before the app kept places still has room for them: the
	// app that runs now makes its tables again.
	postgres
		.restore_database(NAME, &without)
		.await
		.expect("restored");
	connect_as_tenant(&address, NAME, "pw")
		.await
		.batch_execute(PLACES)
		.await
		.expect("migrates");
}
