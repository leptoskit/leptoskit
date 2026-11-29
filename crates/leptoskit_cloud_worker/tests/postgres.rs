//! An environment's managed database on a private, throwaway Postgres,
//! made and dropped as a cluster's worker does.
//!
//! Without Postgres binaries the tests are skipped, unless
//! `LEPTOSKIT_REQUIRE_POSTGRES` is set.

#![cfg(unix)]

#[path = "../../leptoskit_cloud/tests/support/postgres.rs"]
mod server;

use leptoskit_cloud::size::Backups;
use leptoskit_cloud::size::DatabaseSize;
use leptoskit_cloud::workers::DatabaseStep;
use leptoskit_cloud_worker::Postgres;
use leptoskit_cloud_worker::cluster::Databases as _;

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

	let mut other = step(NAME);
	other.role = "env_ffffffffffffffffffffffffffffffff".to_owned();
	assert_eq!(
		postgres.ensure(&other, "password").await,
		Err("its role isn't named as its database is".to_owned())
	);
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
