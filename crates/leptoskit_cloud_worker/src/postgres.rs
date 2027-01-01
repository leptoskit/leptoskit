//! Managed databases on the cluster's shared Postgres server. Ordinary
//! jobs use [`DatabaseStep`]. Collector databases are named only by the
//! worker from a verified [`EnvironmentRef`].
//!
//! The worker connects as an administrator the operator names. Every name
//! is quoted as an identifier and every literal with `postgres-protocol`'s
//! escaping, never spliced in as it came, and a role's password is sent
//! only as a SCRAM verifier made here: the server, its logs, and the
//! network never see it in plain text.
//!
//! Each step checks that it took: a `REVOKE` the server answers with only a
//! warning, such as on a managed server where the administrator isn't the
//! owner, fails the step instead of passing as done.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::path::Path;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use leptoskit_cloud::size::DatabaseExtension;
use leptoskit_cloud::workers::DatabaseStep;
use leptoskit_cloud_runtime::EnvironmentRef;
use postgres_protocol::escape::escape_identifier;
use postgres_protocol::escape::escape_literal;
use rustls::pki_types::CertificateDer;
use rustls::pki_types::pem::PemObject as _;
use sha2::Digest as _;
use tokio::io::AsyncReadExt as _;
use tokio::io::AsyncWriteExt as _;
use tokio::sync::Mutex;

use crate::cluster::Databases;
use crate::cluster::Pending;
use crate::cluster::analytics_database_name;

mod extensions;

/// How many connections an environment's role may hold at once.
pub const CONNECTION_LIMIT: u32 = 20;

/// Default per-database disk storage quota on shared Postgres, in MiB (1 GiB).
pub const DEFAULT_STORAGE_LIMIT_MIB: u64 = 1024;

/// How long one statement, or connecting, may take.
const TIMEOUT: Duration = Duration::from_secs(30);

/// Maximum stderr bytes retained from `pg_dump` / `pg_restore` for diagnostics.
const MAX_TOOL_STDERR: usize = 4096;

/// An archive can contain SQL supplied by a tenant. Authenticate the tool
/// with a short-lived login limited to that tenant, including after RESET ROLE.
struct ArchiveLogin {
	name: String,
	password: String,
}

impl ArchiveLogin {
	async fn create(client: &tokio_postgres::Client, owner: &str) -> Result<Self, String> {
		ours(owner)?;
		let name = format!("lk_archive_{}", uuid::Uuid::new_v4().simple());
		let password = uuid::Uuid::new_v4().simple().to_string();
		let verifier = escape_literal(&postgres_protocol::password::scram_sha_256(
			password.as_bytes(),
		));
		let expires =
			escape_literal(&(chrono::Utc::now() + chrono::Duration::minutes(5)).to_rfc3339());
		let owner = escape_identifier(owner);
		client
			.batch_execute(&format!(
				"CREATE ROLE {name} LOGIN INHERIT CONNECTION LIMIT 1 PASSWORD {verifier} VALID \
				 UNTIL {expires} IN ROLE {owner}"
			))
			.await
			.map_err(|error| said(&error))?;

		Ok(Self { name, password })
	}

	async fn remove(self, client: &tokio_postgres::Client) -> Result<(), String> {
		client
			.batch_execute(&format!("DROP ROLE {}", escape_identifier(&self.name)))
			.await
			.map_err(|error| format!("couldn't remove archive login: {}", said(&error)))
	}
}

/// Databases outside the managed namespaces that still let `PUBLIC`
/// connect or make temporary tables. An absent ACL allows both by default.
const STILL_OPEN: &str = "SELECT datname FROM pg_database AS d WHERE datallowconn AND datname !~ \
                          '^(env|ntf|ana)_[0-9a-f]{32}$' AND (datacl IS NULL OR EXISTS (SELECT 1 FROM \
                          aclexplode(d.datacl) AS acl WHERE acl.grantee = 0 AND \
                          acl.privilege_type IN ('CONNECT', 'TEMPORARY'))) ORDER BY datname";

/// The cluster's Postgres server, reached as an administrator.
pub struct Postgres {
	config: tokio_postgres::Config,
	tls: bool,
	/// Certificates trusted besides the webpki roots, for a server with a
	/// private authority.
	authorities: Vec<CertificateDer<'static>>,
	/// Optional path to the private CA PEM file, forwarded via `PGSSLROOTCERT`
	/// to `pg_dump` / `pg_restore` when TLS is enabled.
	ca_path: Option<PathBuf>,
	/// Executable used to dump databases (`pg_dump` by default).
	pg_dump_bin: PathBuf,
	/// Executable used to restore databases (`pg_restore` by default).
	pg_restore_bin: PathBuf,
	/// How many connections each environment's role may hold at once.
	connection_limit: u32,
	/// Whether to tolerate system databases (`postgres`, `template1`, etc.)
	/// that the administrator role does not own (for example on external
	/// managed Postgres providers without superuser access). Tenant
	/// databases (`env_*`, `ntf_*` and `ana_*`) are still strictly locked down.
	allow_unowned_system_databases: bool,
	/// Whether the server's other databases are closed to everyone yet:
	/// once per worker is enough, and doing it again is harmless.
	prepared: Arc<Mutex<bool>>,
}

impl std::fmt::Debug for Postgres {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter
			.debug_struct("Postgres")
			.field("tls", &self.tls)
			.field("authorities", &self.authorities.len())
			.field("connection_limit", &self.connection_limit)
			.field(
				"allow_unowned_system_databases",
				&self.allow_unowned_system_databases,
			)
			.finish_non_exhaustive()
	}
}

/// Why the administrator's address can't be used.
#[derive(Debug, thiserror::Error)]
#[error(
	"the Postgres administrator's address isn't one: it must be `postgres://…`, with `sslmode` \
	 `disable`, `prefer`, or `require` if at all"
)]
pub struct AddressError;

/// Why the certificates given for the server can't be used.
#[derive(Debug, thiserror::Error)]
#[error("the Postgres server's certificate authority isn't a PEM file of certificates")]
pub struct AuthorityError;

impl Postgres {
	/// The server at `address`, a `postgres://` URL with an administrator's
	/// name and password.
	///
	/// `sslmode=disable` connects without TLS, which is for a server on the
	/// same machine only. Any other mode, or none, requires TLS with a
	/// certificate the webpki roots, or an authority given to
	/// [`trust`](Self::trust), vouch for: `prefer` never falls back to
	/// plain text here.
	///
	/// # Errors
	///
	/// [`AddressError`] when `address` isn't a Postgres URL.
	pub fn new(address: &str) -> Result<Self, AddressError> {
		let mut config: tokio_postgres::Config = address.parse().map_err(|_| AddressError)?;
		let tls = config.get_ssl_mode() != tokio_postgres::config::SslMode::Disable;

		if tls {
			config.ssl_mode(tokio_postgres::config::SslMode::Require);
		} else if !all_hosts_loopback(&config) {
			return Err(AddressError);
		}

		config.connect_timeout(TIMEOUT);
		Ok(Self {
			config,
			tls,
			authorities: Vec::new(),
			ca_path: None,
			pg_dump_bin: PathBuf::from("pg_dump"),
			pg_restore_bin: PathBuf::from("pg_restore"),
			connection_limit: CONNECTION_LIMIT,
			allow_unowned_system_databases: false,
			prepared: Arc::default(),
		})
	}

	/// Sets how many concurrent connections each environment's role may open
	/// (clamped to `1..=1000`; defaults to [`CONNECTION_LIMIT`]).
	#[must_use]
	pub fn connection_limit(mut self, limit: u32) -> Self {
		self.connection_limit = limit.clamp(1, 1000);
		self
	}

	/// Allows startup preparation to warn instead of failing when the
	/// administrator role does not own pre-existing system databases such as
	/// `postgres` or `template1`. Tenant databases remain strictly closed to
	/// `PUBLIC`.
	#[must_use]
	pub fn allow_unowned_system_databases(mut self, allow: bool) -> Self {
		self.allow_unowned_system_databases = allow;
		self
	}

	/// Records the path to the private CA PEM file for `pg_dump` /
	/// `pg_restore` (`PGSSLROOTCERT`).
	#[must_use]
	pub fn ca_path(mut self, path: PathBuf) -> Self {
		self.ca_path = Some(path);
		self
	}

	/// Overrides the `pg_dump` binary path used for database backups.
	#[must_use]
	pub fn pg_dump_bin(mut self, path: PathBuf) -> Self {
		self.pg_dump_bin = path;
		self
	}

	/// Overrides the `pg_restore` binary path used for database restores.
	#[must_use]
	pub fn pg_restore_bin(mut self, path: PathBuf) -> Self {
		self.pg_restore_bin = path;
		self
	}

	/// Also trusts the certificates in `pem` for the server's: for a server
	/// whose certificate a private authority signed.
	///
	/// # Errors
	///
	/// [`AuthorityError`] when `pem` holds no certificate, or one that
	/// can't be read.
	pub fn trust(mut self, pem: &[u8]) -> Result<Self, AuthorityError> {
		let certificates = CertificateDer::pem_slice_iter(pem)
			.collect::<Result<Vec<_>, _>>()
			.map_err(|_| AuthorityError)?;

		if certificates.is_empty() {
			return Err(AuthorityError);
		}

		self.authorities.extend(certificates);
		Ok(self)
	}

	async fn connect(&self) -> Result<tokio_postgres::Client, String> {
		self.connect_to(None).await
	}

	/// Connects to `database`, or to the one the operator's address names.
	async fn connect_to(&self, database: Option<&str>) -> Result<tokio_postgres::Client, String> {
		let mut config = self.config.clone();

		if let Some(database) = database {
			config.dbname(database);
		}

		let client = if self.tls {
			let (client, connection) = config
				.connect(tls(&self.authorities)?)
				.await
				.map_err(|error| describe_connect_error(&error, true))?;
			tokio::spawn(connection);
			client
		} else {
			let (client, connection) = config
				.connect(tokio_postgres::NoTls)
				.await
				.map_err(|error| describe_connect_error(&error, false))?;
			tokio::spawn(connection);
			client
		};

		// No statement waits for ever on a lock a tenant's session holds.
		client
			.batch_execute(&format!(
				"SET statement_timeout = {}; SET lock_timeout = {}",
				TIMEOUT.as_millis(),
				TIMEOUT.as_millis()
			))
			.await
			.map_err(|error| said(&error))?;
		Ok(client)
	}

	/// Closes every database that isn't an environment's, `template1` and
	/// `postgres` among them, to everyone the administrator didn't let in
	/// by name, and checks that it took.
	async fn prepare(&self, client: &tokio_postgres::Client) -> Result<(), String> {
		let mut prepared = self.prepared.lock().await;

		if *prepared {
			return Ok(());
		}

		for row in client
			.query(STILL_OPEN, &[])
			.await
			.map_err(|error| said(&error))?
		{
			let name: String = row.get(0);
			let result = client
				.batch_execute(&format!(
					"REVOKE CONNECT, TEMPORARY ON DATABASE {} FROM PUBLIC",
					escape_identifier(&name)
				))
				.await;

			if let Err(error) = result {
				let insufficient_privilege =
					error.code().is_some_and(|code| code.code() == "42501");

				if self.allow_unowned_system_databases
					&& insufficient_privilege
					&& is_allowed_unowned_system_db(&name)
				{
					eprintln!(
						"leptoskit-cloud-worker: warning: administrator cannot revoke PUBLIC on \
						 unowned system database `{name}` (42501); continuing because \
						 --postgres-allow-unowned-system-dbs is enabled"
					);
					continue;
				}

				return Err(said(&error));
			}
		}

		let open: Vec<String> = client
			.query(STILL_OPEN, &[])
			.await
			.map_err(|error| said(&error))?
			.iter()
			.map(|row| row.get(0))
			.collect();

		if !open.is_empty() {
			let disallowed: Vec<&str> = open
				.iter()
				.map(String::as_str)
				.filter(|name| !is_allowed_unowned_system_db(name))
				.collect();

			if self.allow_unowned_system_databases && disallowed.is_empty() {
				eprintln!(
					"leptoskit-cloud-worker: warning: system database(s) {} remain open to PUBLIC \
					 because the administrator does not own them; enable superuser access (e.g. \
					 CNPG enableSuperuserAccess: true) to harden them",
					open.join(", ")
				);
			} else {
				let blocked = if self.allow_unowned_system_databases {
					disallowed.join(", ")
				} else {
					open.join(", ")
				};
				return Err(format!(
					"the server's {blocked} database is still open to every role, and the \
					 administrator couldn't close it (grant superuser access, e.g. CNPG \
					 enableSuperuserAccess: true, or pass --postgres-allow-unowned-system-dbs for \
					 unowned postgres/template1 on managed Postgres)"
				));
			}
		}

		*prepared = true;
		Ok(())
	}

	/// Provisions the collector's private database for a verified environment.
	/// Reapplying the password closes previous sessions, including on rotation.
	///
	/// # Errors
	///
	/// Fails on an unexpected owner or role, or if Postgres cannot secure the database.
	pub async fn ensure_analytics(
		&self,
		environment: &EnvironmentRef,
		password: &str,
	) -> Result<(), String> {
		self.ensure_database(
			&analytics_database_name(environment),
			password,
			None,
			&BTreeSet::new(),
		)
		.await
	}

	/// Removes only the collector database and login derived from a verified environment.
	///
	/// # Errors
	///
	/// Fails on an unexpected owner or role, or if Postgres refuses removal.
	pub async fn remove_analytics(&self, environment: &EnvironmentRef) -> Result<(), String> {
		self.remove_database(&analytics_database_name(environment))
			.await
	}

	async fn ensure_step(&self, step: &DatabaseStep, password: &str) -> Result<(), String> {
		ours(&step.name)?;

		if step.role != step.name {
			return Err("its role isn't named as its database is".to_owned());
		}

		self.ensure_database(
			&step.name,
			password,
			step.storage_limit_bytes,
			&step.extensions,
		)
		.await
	}

	async fn ensure_database(
		&self,
		name: &str,
		password: &str,
		storage_limit_bytes: Option<u64>,
		extensions: &BTreeSet<DatabaseExtension>,
	) -> Result<(), String> {
		let client = self.connect().await?;
		let exists = check_target(&client, name).await?;
		self.prepare(&client).await?;
		let database = escape_identifier(name);
		let role = &database;
		let verifier = escape_literal(&postgres_protocol::password::scram_sha_256(
			password.as_bytes(),
		));
		let connection_limit = self.connection_limit;
		let attributes = format!(
			"LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS NOINHERIT \
			 CONNECTION LIMIT {connection_limit} VALID UNTIL 'infinity' PASSWORD {verifier}"
		);

		let has_role = client
			.query_opt("SELECT 1 FROM pg_roles WHERE rolname = $1", &[&name])
			.await
			.map_err(|error| said(&error))?
			.is_some();

		if has_role {
			// Whatever it was, it is this again: no settings of its own and
			// no memberships either way.
			client
				.batch_execute(&format!("ALTER ROLE {role} WITH {attributes}"))
				.await
				.map_err(|error| format!("its role couldn't be updated: {}", said(&error)))?;
			reset_role(&client, name).await?;

			// Hosted services reconnect with the new password. A session
			// opened with the old one must not outlive its revocation.
			if name.starts_with("ntf_") || name.starts_with("ana_") {
				end_sessions(&client, name).await?;
			}
		} else {
			client
				.batch_execute(&format!("CREATE ROLE {role} WITH {attributes}"))
				.await
				.map_err(|error| format!("its role couldn't be made: {}", said(&error)))?;
		}

		if !exists {
			client
				.batch_execute(&format!(
					"CREATE DATABASE {database} OWNER {role} TEMPLATE template0 ALLOW_CONNECTIONS false"
				))
				.await
				.map_err(|error| said(&error))?;
		}

		let mut settings = vec![
			format!("ALTER DATABASE {database} RESET ALL"),
			extensions::search_path(name),
			format!("REVOKE ALL ON DATABASE {database} FROM PUBLIC"),
		];

		// `RESET ALL` clears what makes a database over its storage quota
		// read-only, so that is set again in the same transaction: whatever
		// fails after it, the quota holds.
		if let Some(limit) = storage_limit_bytes.filter(|limit| *limit > 0)
			&& measure_bytes_on(&client, name).await? > limit
		{
			settings.push(read_only_setting(name, true));
		}

		client
			.batch_execute(&settings.join("; "))
			.await
			.map_err(|error| said(&error))?;

		if database_open_to_public(&client, name).await? {
			return Err("its database is still open to every role".to_owned());
		}

		// Made closed to connections, so no role reached it before `PUBLIC`
		// was shut out; a step that failed before this leaves it closed.
		client
			.batch_execute(&format!(
				"ALTER DATABASE {database} WITH ALLOW_CONNECTIONS true"
			))
			.await
			.map_err(|error| said(&error))?;

		// A session opened before finds the extension's names only once it
		// connects again.
		if self.create_extensions(name, extensions).await? {
			end_sessions(&client, name).await?;
		}

		Ok(())
	}

	async fn remove_named(&self, name: &str) -> Result<(), String> {
		ours(name)?;
		self.remove_database(name).await
	}

	async fn remove_database(&self, name: &str) -> Result<(), String> {
		let client = self.connect().await?;
		let quoted = escape_identifier(name);

		if check_target(&client, name).await? {
			client
				.batch_execute(&format!("DROP DATABASE IF EXISTS {quoted} WITH (FORCE)"))
				.await
				.map_err(|error| said(&error))?;
		}

		client
			.batch_execute(&format!("DROP ROLE IF EXISTS {quoted}"))
			.await
			.map_err(|error| said(&error))
	}

	/// Measures the on-disk size in bytes of a single managed database via
	/// `pg_database_size($1)`.
	///
	/// # Errors
	///
	/// Returns an error if `name` is not an environment/notifications database
	/// name, or if the query fails.
	pub async fn measure_database_bytes(&self, name: &str) -> Result<u64, String> {
		ours(name)?;
		let client = self.connect().await?;
		measure_bytes_on(&client, name).await
	}

	/// Measures the on-disk size in bytes of every managed environment database
	/// (`env_<32hex>`) on the server in a single SQL query (zero N+1 overhead).
	///
	/// # Errors
	///
	/// Returns an error if the server cannot be reached or the query fails.
	pub async fn measure_all_database_bytes(&self) -> Result<BTreeMap<String, u64>, String> {
		let client = self.connect().await?;
		let rows = client
			.query(
				"SELECT datname, pg_database_size(datname) FROM pg_database WHERE datname ~ \
				 '^env_[0-9a-f]{32}$'",
				&[],
			)
			.await
			.map_err(|error| said(&error))?;
		let mut sizes = BTreeMap::new();

		for row in rows {
			let name: String = row.get(0);
			let bytes: i64 = row.get(1);
			sizes.insert(name, u64::try_from(bytes.max(0)).unwrap_or(0));
		}

		Ok(sizes)
	}

	/// Lists managed environment databases (`env_<32hex>`) currently marked
	/// `default_transaction_read_only = on`.
	///
	/// # Errors
	///
	/// Returns an error if the server cannot be reached or the query fails.
	pub async fn read_only_databases(&self) -> Result<BTreeSet<String>, String> {
		let client = self.connect().await?;
		let rows = client
			.query(
				"SELECT d.datname FROM pg_db_role_setting AS s JOIN pg_database AS d ON d.oid = \
				 s.setdatabase WHERE s.setrole = 0 AND d.datname ~ '^env_[0-9a-f]{32}$' AND \
				 'default_transaction_read_only=on' = ANY(s.setconfig)",
				&[],
			)
			.await
			.map_err(|error| said(&error))?;
		Ok(rows.into_iter().map(|row| row.get(0)).collect())
	}

	/// Toggles `default_transaction_read_only` on the named managed database.
	///
	/// # Errors
	///
	/// Returns an error if `name` is not a managed database name or the
	/// `ALTER DATABASE` statement fails.
	pub async fn set_read_only(&self, name: &str, read_only: bool) -> Result<(), String> {
		ours(name)?;
		let client = self.connect().await?;
		set_read_only_on(&client, name, read_only).await
	}

	/// Measures `name`'s disk usage via `pg_database_size`, toggles
	/// `default_transaction_read_only = on` when `bytes > limit_bytes`
	/// (returning `(bytes, true)`), and restores `off` when
	/// `bytes <= limit_bytes` (returning `(bytes, false)`).
	///
	/// # Errors
	///
	/// Returns an error if `name` is not a managed database name or either
	/// Postgres statement fails.
	pub async fn enforce_storage_quota(
		&self,
		name: &str,
		limit_bytes: u64,
	) -> Result<(u64, bool), String> {
		ours(name)?;
		let client = self.connect().await?;
		let bytes = measure_bytes_on(&client, name).await?;
		let read_only = bytes > limit_bytes;
		set_read_only_on(&client, name, read_only).await?;
		Ok((bytes, read_only))
	}

	/// Configures connection flags and environment on a `pg_dump` /
	/// `pg_restore` child process. The administrator password is passed
	/// exclusively via `PGPASSWORD` in the child environment, never in
	/// argv.
	fn configure_pg_command(
		&self,
		program: &Path,
		database: &str,
		login: &ArchiveLogin,
		owner: &str,
	) -> Result<tokio::process::Command, String> {
		let host = match self.config.get_hosts().first() {
			Some(tokio_postgres::config::Host::Tcp(h)) => h.clone(),
			#[cfg(unix)]
			Some(tokio_postgres::config::Host::Unix(path)) => path.to_string_lossy().into_owned(),
			None => return Err("Postgres configuration has no host".to_owned()),
		};

		let port = self.config.get_ports().first().copied().unwrap_or(5432);
		let mut cmd = tokio::process::Command::new(program);
		cmd.kill_on_drop(true)
			.arg("--host")
			.arg(host)
			.arg("--port")
			.arg(port.to_string())
			.arg("--username")
			.arg(&login.name)
			.arg("--role")
			.arg(owner)
			.env("PGPASSWORD", &login.password)
			.arg("--dbname")
			.arg(database)
			.env("PGCONNECT_TIMEOUT", TIMEOUT.as_secs().to_string())
			.stdin(Stdio::null());

		if self.tls {
			cmd.env("PGSSLMODE", "verify-full");

			if let Some(ca_path) = &self.ca_path {
				cmd.env("PGSSLROOTCERT", ca_path);
			} else {
				cmd.env("PGSSLROOTCERT", "system");
			}
		} else {
			cmd.env("PGSSLMODE", "disable");
		}

		Ok(cmd)
	}

	/// Runs `pg_dump --format=custom --no-owner --no-privileges` against
	/// `database`, streaming stdout to `dest` while hashing SHA-256 and
	/// enforcing `max_bytes`. Aborts and deletes `dest` immediately if
	/// `max_bytes` is exceeded or `pg_dump` exits non-zero.
	///
	/// # Errors
	///
	/// Returns a sanitized error message (never including credentials).
	pub async fn dump_database(
		&self,
		database: &str,
		max_bytes: Option<u64>,
		dest: &Path,
	) -> Result<(u64, String), String> {
		ours(database)?;

		let client = self.connect().await?;
		let login = ArchiveLogin::create(&client, database).await?;
		let result = self.dump_as(database, max_bytes, dest, &login).await;
		login.remove(&client).await?;
		result
	}

	async fn dump_as(
		&self,
		database: &str,
		max_bytes: Option<u64>,
		dest: &Path,
		login: &ArchiveLogin,
	) -> Result<(u64, String), String> {
		let mut cmd = self.configure_pg_command(&self.pg_dump_bin, database, login, database)?;
		cmd.arg("--format=custom")
			.arg("--no-owner")
			.arg("--no-privileges")
			.stdout(Stdio::piped())
			.stderr(Stdio::piped());

		let mut child = cmd
			.spawn()
			.map_err(|error| format!("couldn't start pg_dump: {error}"))?;
		let mut stdout = child
			.stdout
			.take()
			.ok_or_else(|| "pg_dump did not expose stdout".to_owned())?;
		let mut stderr = child
			.stderr
			.take()
			.ok_or_else(|| "pg_dump did not expose stderr".to_owned())?;

		let stderr_task = tokio::spawn(async move {
			let mut captured = Vec::new();
			let mut buf = [0_u8; 1024];
			while let Ok(read) = stderr.read(&mut buf).await {
				if read == 0 {
					break;
				}

				let remaining = MAX_TOOL_STDERR.saturating_sub(captured.len());
				if remaining > 0 {
					captured.extend_from_slice(&buf[..read.min(remaining)]);
				}
			}

			captured
		});

		let mut file = match tokio::fs::File::create(dest).await {
			Ok(file) => file,
			Err(error) => {
				let _ = child.kill().await;
				let _ = child.wait().await;
				return Err(format!("couldn't create temporary dump file: {error}"));
			}
		};

		let mut hasher = sha2::Sha256::new();
		let mut total_bytes = 0_u64;
		let mut buf = vec![0_u8; 64 * 1024];

		loop {
			let read = match stdout.read(&mut buf).await {
				Ok(read) => read,
				Err(error) => {
					drop(file);
					let _ = child.kill().await;
					let _ = child.wait().await;
					let _ = tokio::fs::remove_file(dest).await;
					return Err(format!("couldn't read pg_dump output: {error}"));
				}
			};

			if read == 0 {
				break;
			}

			total_bytes = total_bytes.saturating_add(read as u64);

			if let Some(limit) = max_bytes
				&& total_bytes > limit
			{
				drop(file);
				let _ = child.kill().await;

				let _ = child.wait().await;
				let _ = tokio::fs::remove_file(dest).await;
				return Err(format!(
					"database backup exceeded maximum allowed size of {limit} bytes"
				));
			}
			hasher.update(&buf[..read]);

			if let Err(error) = file.write_all(&buf[..read]).await {
				drop(file);
				let _ = child.kill().await;
				let _ = child.wait().await;
				let _ = tokio::fs::remove_file(dest).await;

				return Err(format!("couldn't write dump output: {error}"));
			}
		}

		if let Err(error) = file.sync_all().await {
			drop(file);
			let _ = tokio::fs::remove_file(dest).await;

			return Err(format!("couldn't sync dump file: {error}"));
		}

		drop(file);

		let status = child
			.wait()
			.await
			.map_err(|error| format!("couldn't wait for pg_dump: {error}"))?;
		let stderr_bytes = stderr_task.await.unwrap_or_default();

		if !status.success() {
			let _ = tokio::fs::remove_file(dest).await;
			let detail = sanitize_tool_stderr(&stderr_bytes, Some(login.password.as_bytes()));
			return Err(if detail.is_empty() {
				format!("pg_dump exited with {status}")
			} else {
				format!("pg_dump failed: {detail}")
			});
		}

		let sha256 = hex::encode(hasher.finalize());
		Ok((total_bytes, sha256))
	}

	/// Restores a verified custom-format dump at `dump_path` into `database`
	/// by restoring into a fresh staging database (`<db>_restore_<short_id>`)
	/// owned by the same role with `PUBLIC` revoked, then terminating active
	/// connections and atomically swapping names. Any failure rolls back so
	/// the original database remains intact.
	///
	/// # Errors
	///
	/// Returns a sanitized error message if staging, `pg_restore`, or swap
	/// fails.
	pub async fn restore_database(&self, database: &str, dump_path: &Path) -> Result<(), String> {
		ours(database)?;
		let mut client = self.connect().await?;
		let cleanup = self.connect().await?;

		let owner: String = client
			.query_opt(
				"SELECT pg_get_userbyid(datdba) FROM pg_database WHERE datname = $1",
				&[&database],
			)
			.await
			.map_err(|error| said(&error))?
			.map(|row| row.get(0))
			.ok_or_else(|| "the target database does not exist".to_owned())?;

		if owner != database {
			return Err("the target database belongs to another role".to_owned());
		}

		let short_id = &uuid::Uuid::new_v4().simple().to_string()[..8];
		let staging_name = format!("{database}_restore_{short_id}");
		let old_name = format!("{database}_old_{short_id}");
		// The live database's too, where the dump has none: the app that runs
		// on it now may need them.
		let mut extensions = self.extensions_in(database).await?;
		extensions.extend(self.extensions_of(dump_path).await?);

		self.restore_into_staging(&client, &staging_name, &owner, dump_path, &extensions)
			.await?;
		swap_restored_database(
			&mut client,
			&cleanup,
			database,
			&staging_name,
			&old_name,
			&owner,
		)
		.await
	}

	async fn restore_into_staging(
		&self,
		client: &tokio_postgres::Client,
		staging_name: &str,
		owner: &str,
		dump_path: &Path,
		extensions: &BTreeMap<DatabaseExtension, String>,
	) -> Result<(), String> {
		let staging_ident = escape_identifier(staging_name);
		let owner_ident = escape_identifier(owner);

		// The administrator's until its extensions are in, so the tenant
		// can't reach it before them.
		client
			.batch_execute(&format!(
				"CREATE DATABASE {staging_ident} TEMPLATE template0 ALLOW_CONNECTIONS false"
			))
			.await
			.map_err(|error| format!("couldn't create staging database: {}", said(&error)))?;

		let result = async {
			client
				.batch_execute(&format!(
					"REVOKE ALL ON DATABASE {staging_ident} FROM PUBLIC"
				))
				.await
				.map_err(|error| said(&error))?;

			if database_open_to_public(client, staging_name).await? {
				return Err("staging database remained open to PUBLIC".to_owned());
			}

			client
				.batch_execute(&format!(
					"ALTER DATABASE {staging_ident} WITH ALLOW_CONNECTIONS true; {}",
					extensions::search_path(staging_name)
				))
				.await
				.map_err(|error| said(&error))?;
			self.copy_extensions(staging_name, extensions).await?;
			client
				.batch_execute(&format!(
					"ALTER DATABASE {staging_ident} OWNER TO {owner_ident}"
				))
				.await
				.map_err(|error| said(&error))?;

			let login = ArchiveLogin::create(client, owner).await?;
			let result = self
				.restore_as(staging_name, owner, dump_path, &login, extensions)
				.await;
			login.remove(client).await?;
			result
		}
		.await;

		if result.is_err() {
			client
				.batch_execute(&format!(
					"DROP DATABASE IF EXISTS {staging_ident} WITH (FORCE)"
				))
				.await
				.map_err(|error| format!("couldn't remove staging database: {}", said(&error)))?;
		}

		result
	}

	async fn restore_as(
		&self,
		staging_name: &str,
		owner: &str,
		dump_path: &Path,
		login: &ArchiveLogin,
		extensions: &BTreeMap<DatabaseExtension, String>,
	) -> Result<(), String> {
		let contents = if extensions.is_empty() {
			None
		} else {
			Some(self.contents_without(dump_path, extensions).await?)
		};
		let mut cmd =
			self.configure_pg_command(&self.pg_restore_bin, staging_name, login, owner)?;

		if let Some(contents) = &contents {
			cmd.arg("--use-list").arg(contents.path());
		}

		cmd.arg("--no-owner")
			.arg("--no-privileges")
			.arg("--exit-on-error")
			.arg(dump_path)
			.stdout(Stdio::null())
			.stderr(Stdio::piped());

		let output = cmd
			.output()
			.await
			.map_err(|error| format!("couldn't run pg_restore: {error}"))?;

		if !output.status.success() {
			let detail = sanitize_tool_stderr(&output.stderr, Some(login.password.as_bytes()));
			return Err(if detail.is_empty() {
				format!("pg_restore exited with {}", output.status)
			} else {
				format!("pg_restore failed: {detail}")
			});
		}

		Ok(())
	}

	/// `dump_path`'s table of contents without `extensions`, in a file for
	/// `pg_restore --use-list`.
	async fn contents_without(
		&self,
		dump_path: &Path,
		extensions: &BTreeMap<DatabaseExtension, String>,
	) -> Result<tempfile::NamedTempFile, String> {
		let contents = self.read_dump(dump_path, &["--list"]).await?;
		list_file(extensions::without_extensions(&contents, extensions)).await
	}

	/// The extensions `dump_path` creates that the tenant's role may not, and
	/// the schema each goes in.
	async fn extensions_of(
		&self,
		dump_path: &Path,
	) -> Result<BTreeMap<DatabaseExtension, String>, String> {
		let contents = self.read_dump(dump_path, &["--list"]).await?;
		let creating = extensions::creating_extensions(&contents);

		if creating.is_empty() {
			return Ok(BTreeMap::new());
		}

		// The table of contents doesn't say which schema.
		let list = list_file(creating).await?;
		let path = list
			.path()
			.to_str()
			.ok_or("the file for pg_restore has a name it can't be given")?;
		let script = self
			.read_dump(dump_path, &["--file=-", "--use-list", path])
			.await?;
		Ok(extensions::created_by(&script))
	}

	/// What `pg_restore` prints about `dump_path` with `arguments`, without a
	/// database.
	async fn read_dump(&self, dump_path: &Path, arguments: &[&str]) -> Result<String, String> {
		let output = tokio::process::Command::new(&self.pg_restore_bin)
			.kill_on_drop(true)
			.args(arguments)
			.arg(dump_path)
			.stdin(Stdio::null())
			.output()
			.await
			.map_err(|error| format!("couldn't run pg_restore: {error}"))?;

		if !output.status.success() {
			return Err(format!(
				"pg_restore couldn't read the dump: {}",
				sanitize_tool_stderr(&output.stderr, None)
			));
		}

		Ok(String::from_utf8_lossy(&output.stdout).into_owned())
	}
}

/// A file `pg_restore --use-list` reads `contents` from.
async fn list_file(contents: String) -> Result<tempfile::NamedTempFile, String> {
	let file = tempfile::NamedTempFile::new()
		.map_err(|error| format!("couldn't make a file for pg_restore: {error}"))?;
	tokio::fs::write(file.path(), contents)
		.await
		.map_err(|error| format!("couldn't write a file for pg_restore: {error}"))?;
	Ok(file)
}

async fn swap_restored_database(
	client: &mut tokio_postgres::Client,
	cleanup: &tokio_postgres::Client,
	database: &str,
	staging_name: &str,
	old_name: &str,
	owner: &str,
) -> Result<(), String> {
	let live = escape_identifier(database);
	let staging = escape_identifier(staging_name);
	let old = escape_identifier(old_name);

	let swap = async {
		// Commit the connection fence before terminating sessions so neither
		// database can acquire a new one between termination and rename.
		client
			.batch_execute(&format!(
				"ALTER DATABASE {live} ALLOW_CONNECTIONS false; ALTER DATABASE {staging} \
				 ALLOW_CONNECTIONS false"
			))
			.await
			.map_err(|error| said(&error))?;
		terminate_db_sessions(client, &[database, staging_name]).await?;

		if database_open_to_public(client, staging_name).await? {
			return Err("staging database is open to PUBLIC".to_owned());
		}

		let row = client
			.query_one(
				"SELECT pg_get_userbyid(datdba) FROM pg_database WHERE datname = $1",
				&[&staging_name],
			)
			.await
			.map_err(|error| said(&error))?;

		if row.get::<_, String>(0) != owner {
			return Err("staging database owner changed".to_owned());
		}

		let read_only: bool = client
			.query_one(
				"SELECT EXISTS (SELECT FROM pg_db_role_setting s JOIN pg_database d ON d.oid = \
				 s.setdatabase WHERE d.datname = $1 AND s.setrole = 0 AND \
				 'default_transaction_read_only=on' = ANY(s.setconfig))",
				&[&database],
			)
			.await
			.map_err(|error| said(&error))?
			.get(0);

		if read_only {
			set_read_only_on(client, staging_name, true).await?;
		}

		// One simple-query message is a single implicit transaction. A failure
		// of either rename leaves both names at their original locations.
		client
			.batch_execute(&format!(
				"ALTER DATABASE {live} RENAME TO {old}; ALTER DATABASE {staging} RENAME TO {live}"
			))
			.await
			.map_err(|error| said(&error))
	}
	.await;

	if let Err(error) = swap {
		client
			.batch_execute(&format!("ALTER DATABASE {live} ALLOW_CONNECTIONS true"))
			.await
			.map_err(|recovery| {
				format!("{error}; reopening original database: {}", said(&recovery))
			})?;
		client
			.batch_execute(&format!("DROP DATABASE {staging} WITH (FORCE)"))
			.await
			.map_err(|cleanup| format!("{error}; removing staging database: {}", said(&cleanup)))?;

		return Err(error);
	}

	// Keep the replacement closed until the old database has been removed.
	// No application write can be lost if deletion fails and we undo the swap.
	let finish = async {
		let reopen = client.transaction().await?;
		reopen
			.batch_execute(&format!("ALTER DATABASE {live} ALLOW_CONNECTIONS true"))
			.await?;
		cleanup
			.batch_execute(&format!("DROP DATABASE {old}"))
			.await?;
		// If the acknowledgement is lost after old was dropped, reapplying the
		// already-validated connection setting through the other session is
		// safe.
		if reopen.commit().await.is_err() {
			cleanup
				.batch_execute(&format!("ALTER DATABASE {live} ALLOW_CONNECTIONS true"))
				.await?;
		}

		Ok::<(), tokio_postgres::Error>(())
	}
	.await;

	if let Err(error) = finish {
		client
			.batch_execute(&format!(
				"ALTER DATABASE {live} RENAME TO {staging}; ALTER DATABASE {old} RENAME TO \
				 {live}; ALTER DATABASE {live} ALLOW_CONNECTIONS true"
			))
			.await
			.map_err(|recovery| {
				format!(
					"old database cleanup: {}; reversing swap: {}",
					said(&error),
					said(&recovery)
				)
			})?;
		client
			.batch_execute(&format!("DROP DATABASE {staging} WITH (FORCE)"))
			.await
			.map_err(|cleanup| said(&cleanup))?;

		return Err(format!("couldn't drop replaced database: {}", said(&error)));
	}

	Ok(())
}

/// Checks ownership before even preparing the server or changing a password.
/// A missing database is normal after a partial provision or removal.
async fn check_target(client: &tokio_postgres::Client, name: &str) -> Result<bool, String> {
	let database = client
		.query_opt(
			"SELECT pg_get_userbyid(datdba) FROM pg_database WHERE datname = $1",
			&[&name],
		)
		.await
		.map_err(|error| said(&error))?;

	if let Some(row) = &database
		&& row.get::<_, String>(0) != name
	{
		return Err("its database is there already, owned by another role".to_owned());
	}

	// Never reset or drop a privileged or shared login on the collector's behalf.
	// Check direct grants in both directions. Provisioning closes PUBLIC access,
	// but only the administrator can decide to undo a grant to another role.
	if name.starts_with("ana_")
		&& client
			.query_opt(
				"SELECT 1 FROM pg_roles r WHERE rolname = $1 AND (NOT rolcanlogin OR rolsuper OR \
				 rolcreatedb OR rolcreaterole OR rolreplication OR rolbypassrls OR rolinherit OR \
				 EXISTS (SELECT FROM pg_auth_members WHERE member = r.oid OR roleid = r.oid) OR \
				 EXISTS (SELECT FROM pg_database WHERE datdba = r.oid AND datname <> $1) OR \
				 EXISTS (SELECT FROM pg_database d, aclexplode(d.datacl) acl WHERE \
				 (d.datname = $1 AND acl.grantee NOT IN (0, r.oid)) OR \
				 (d.datname <> $1 AND acl.grantee = r.oid)))",
				&[&name],
			)
			.await
			.map_err(|error| said(&error))?
			.is_some()
	{
		return Err("its analytics role isn't a restricted login".to_owned());
	}

	Ok(database.is_some())
}

async fn database_open_to_public(
	client: &tokio_postgres::Client,
	database: &str,
) -> Result<bool, String> {
	let open = client
		.query_one(
			"SELECT EXISTS (SELECT 1 FROM pg_database AS d, aclexplode(d.datacl) AS acl WHERE \
			 d.datname = $1 AND acl.grantee = 0) OR (SELECT datacl IS NULL FROM pg_database WHERE \
			 datname = $1)",
			&[&database],
		)
		.await
		.map_err(|error| said(&error))?
		.get::<_, bool>(0);
	Ok(open)
}

async fn terminate_db_sessions(
	client: &tokio_postgres::Client,
	databases: &[&str],
) -> Result<(), String> {
	for &db in databases {
		client
			.execute(
				"SELECT pg_terminate_backend(pid, 5000) FROM pg_stat_activity WHERE datname = $1 \
				 AND pid <> pg_backend_pid()",
				&[&db],
			)
			.await
			.map_err(|error| {
				format!(
					"couldn't terminate active sessions on database: {}",
					said(&error)
				)
			})?;
	}

	Ok(())
}

fn sanitize_tool_stderr(raw: &[u8], password: Option<&[u8]>) -> String {
	let mut text = String::from_utf8_lossy(&raw[..raw.len().min(MAX_TOOL_STDERR)]).into_owned();

	if let Some(pw_bytes) = password
		&& let Ok(pw) = std::str::from_utf8(pw_bytes)
		&& !pw.is_empty()
	{
		text = text.replace(pw, "[redacted]");
	}
	text.trim().replace('\n', "; ")
}

async fn measure_bytes_on(client: &tokio_postgres::Client, name: &str) -> Result<u64, String> {
	let bytes: i64 = client
		.query_one("SELECT pg_database_size($1)", &[&name])
		.await
		.map_err(|error| said(&error))?
		.get(0);
	Ok(u64::try_from(bytes.max(0)).unwrap_or(0))
}

async fn set_read_only_on(
	client: &tokio_postgres::Client,
	name: &str,
	read_only: bool,
) -> Result<(), String> {
	client
		.batch_execute(&read_only_setting(name, read_only))
		.await
		.map_err(|error| said(&error))
}

/// The statement that makes the database `name` read-only for every new
/// session, or no longer so.
fn read_only_setting(name: &str, read_only: bool) -> String {
	format!(
		"ALTER DATABASE {} SET default_transaction_read_only = {}",
		escape_identifier(name),
		if read_only { "on" } else { "off" }
	)
}

/// Clears `role`'s settings, everywhere, and every membership it has or
/// gives, then checks that none is left.
async fn reset_role(client: &tokio_postgres::Client, name: &str) -> Result<(), String> {
	let role = escape_identifier(name);
	let mut statements = vec![format!("ALTER ROLE {role} RESET ALL")];

	for row in client
		.query(
			"SELECT datname FROM pg_db_role_setting JOIN pg_roles ON pg_roles.oid = setrole JOIN \
			 pg_database ON pg_database.oid = setdatabase WHERE rolname = $1",
			&[&name],
		)
		.await
		.map_err(|error| said(&error))?
	{
		let database: String = row.get(0);
		statements.push(format!(
			"ALTER ROLE {role} IN DATABASE {} RESET ALL",
			escape_identifier(&database)
		));
	}

	for row in client
		.query(MEMBERSHIPS, &[&name])
		.await
		.map_err(|error| said(&error))?
	{
		let (parent, child): (String, String) = (row.get(0), row.get(1));
		statements.push(format!(
			"REVOKE {} FROM {}",
			escape_identifier(&parent),
			escape_identifier(&child)
		));
	}

	for statement in statements {
		client
			.batch_execute(&statement)
			.await
			.map_err(|error| said(&error))?;
	}

	let left = client
		.query_one(
			&format!(
				"SELECT (SELECT count(*) FROM ({MEMBERSHIPS}) AS m) + (SELECT count(*) FROM \
				 pg_db_role_setting JOIN pg_roles ON pg_roles.oid = setrole WHERE rolname = $1)"
			),
			&[&name],
		)
		.await
		.map_err(|error| said(&error))?
		.get::<_, i64>(0);

	if left == 0 {
		Ok(())
	} else {
		Err(
			"its role still has settings or memberships the administrator couldn't remove"
				.to_owned(),
		)
	}
}

/// The memberships `$1` has in other roles, and other roles have in it, as
/// (parent, member).
const MEMBERSHIPS: &str = "SELECT parent.rolname, child.rolname FROM pg_auth_members AS member \
                           JOIN pg_roles AS parent ON parent.oid = member.roleid JOIN pg_roles AS \
                           child ON child.oid = member.member WHERE child.rolname = $1 OR \
                           parent.rolname = $1";

impl Databases for Postgres {
	fn ensure<'a>(
		&'a self,
		step: &'a DatabaseStep,
		password: &'a str,
	) -> Pending<'a, Result<(), String>> {
		Box::pin(self.ensure_step(step, password))
	}

	fn remove<'a>(&'a self, name: &'a str) -> Pending<'a, Result<(), String>> {
		Box::pin(self.remove_named(name))
	}

	fn measure_all_database_bytes(&self) -> Pending<'_, Result<BTreeMap<String, u64>, String>> {
		Box::pin(self.measure_all_database_bytes())
	}

	fn read_only_databases(&self) -> Pending<'_, Result<BTreeSet<String>, String>> {
		Box::pin(self.read_only_databases())
	}

	fn set_read_only<'a>(
		&'a self,
		name: &'a str,
		read_only: bool,
	) -> Pending<'a, Result<(), String>> {
		Box::pin(self.set_read_only(name, read_only))
	}

	fn dump_database<'a>(
		&'a self,
		database: &'a str,
		max_bytes: Option<u64>,
		dest: &'a Path,
	) -> Pending<'a, Result<(u64, String), String>> {
		Box::pin(self.dump_database(database, max_bytes, dest))
	}

	fn restore_database<'a>(
		&'a self,
		database: &'a str,
		dump_path: &'a Path,
	) -> Pending<'a, Result<(), String>> {
		Box::pin(self.restore_database(database, dump_path))
	}
}

/// System databases that an unprivileged administrator on a managed Postgres
/// provider may legitimately be unable to `REVOKE ... FROM PUBLIC` on. Any
/// other open database (such as an operator's `app` or `cloud` database) is
/// still treated as a hard error.
const ALLOWED_UNOWNED_SYSTEM_DBS: &[&str] = &["postgres", "template1"];

fn is_allowed_unowned_system_db(name: &str) -> bool {
	ALLOWED_UNOWNED_SYSTEM_DBS.contains(&name)
}

/// Returns true only when every configured host is loopback (or a local Unix
/// domain socket), enforcing the contract that `sslmode=disable` is accepted
/// for same-machine servers only.
fn all_hosts_loopback(config: &tokio_postgres::Config) -> bool {
	let hosts = config.get_hosts();

	if hosts.is_empty() {
		return false;
	}
	hosts.iter().all(|host| match host {
		tokio_postgres::config::Host::Tcp(name) => {
			let trimmed = name.trim_matches(['[', ']']);
			trimmed.eq_ignore_ascii_case("localhost")
				|| trimmed
					.parse::<std::net::IpAddr>()
					.is_ok_and(|ip| ip.is_loopback())
		}
		#[cfg(unix)]
		tokio_postgres::config::Host::Unix(_) => true,
	})
}

/// Refuses a name that isn't an environment's, `env_` or, for its hosted
/// notifications, `ntf_`, and 32 lower-case hex digits: whatever the
/// control plane says, the worker never alters, or drops, the
/// administrator or anything else on the server that isn't an
/// environment's.
fn ours(name: &str) -> Result<(), String> {
	let hex = name
		.strip_prefix("env_")
		.or_else(|| name.strip_prefix("ntf_"))
		.unwrap_or_default();

	if hex.len() == 32
		&& hex
			.bytes()
			.all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
	{
		Ok(())
	} else {
		Err("its name isn't an environment's".to_owned())
	}
}

/// What the server said, by its SQLSTATE: a statement's text is never
/// repeated.
fn said(error: &tokio_postgres::Error) -> String {
	match error.code() {
		Some(code) => format!("the server refused a statement ({})", code.code()),
		None => "the server couldn't be reached".to_owned(),
	}
}

/// Classifies a Postgres connection error without ever printing connection
/// URLs or passwords: separates TLS certificate/handshake failures, auth
/// rejections, and network reachability failures by walking the full error
/// source chain.
fn describe_connect_error(error: &tokio_postgres::Error, tls_enabled: bool) -> String {
	if let Some(code) = error.code() {
		return match code.code() {
			"28P01" | "28000" => {
				format!(
					"the Postgres administrator failed authentication ({})",
					code.code()
				)
			}
			other => format!("the Postgres server rejected the connection ({other})"),
		};
	}

	let mut chain = String::new();
	let mut current: Option<&(dyn std::error::Error + 'static)> = Some(error);

	while let Some(err) = current {
		if !chain.is_empty() {
			chain.push(' ');
		}

		chain.push_str(&err.to_string().to_ascii_lowercase());
		current = err.source();
	}

	if tls_enabled
		&& (chain.contains("tls")
			|| chain.contains("certificate")
			|| chain.contains("cert")
			|| chain.contains("handshake")
			|| chain.contains("invalid peer")
			|| chain.contains("unknown issuer"))
	{
		return "TLS verification with the Postgres server failed (mount the cluster CA with \
		        --postgres-ca / LEPTOSKIT_CLOUD_WORKER_POSTGRES_CA)"
			.to_owned();
	}

	if chain.contains("timed out") || chain.contains("timeout") {
		return "connecting to the Postgres server timed out".to_owned();
	}

	"the Postgres server couldn't be reached".to_owned()
}

/// TLS with the webpki roots and `authorities`.
fn tls(
	authorities: &[CertificateDer<'static>],
) -> Result<tokio_postgres_rustls::MakeRustlsConnect, String> {
	let mut roots = rustls::RootCertStore::empty();
	roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());

	for authority in authorities {
		roots
			.add(authority.clone())
			.map_err(|_| "the server's certificate authority couldn't be trusted".to_owned())?;
	}

	let config = rustls::ClientConfig::builder_with_provider(Arc::new(
		rustls::crypto::ring::default_provider(),
	))
	.with_safe_default_protocol_versions()
	.map_err(|_| "TLS couldn't be set up".to_owned())?
	.with_root_certificates(roots)
	.with_no_client_auth();

	Ok(tokio_postgres_rustls::MakeRustlsConnect::new(config))
}

/// Ends every session `role` has open but this one's.
///
/// Each termination waits up to five seconds for the session to exit:
/// without a timeout `pg_terminate_backend` only signals it, so a session
/// could still be open when the step reports the old password's sessions
/// ended.
async fn end_sessions(client: &tokio_postgres::Client, role: &str) -> Result<(), String> {
	let refused = client
		.query(
			"SELECT pid, pg_terminate_backend(pid, 5000) FROM pg_stat_activity WHERE usename = $1 \
			 AND pid <> pg_backend_pid()",
			&[&role],
		)
		.await
		.map_err(|error| {
			format!(
				"its role's open sessions couldn't be ended (the administrator needs superuser \
				 access or the pg_signal_backend role): {}",
				said(&error)
			)
		})?
		.iter()
		.filter(|row| !row.get::<_, bool>(1))
		.map(|row| row.get(0))
		.collect::<Vec<i32>>();

	if refused.is_empty() {
		return Ok(());
	}

	// Postgres also answers `false` for a session that closed by itself
	// before its turn, as a service's others do once one of them is ended.
	// Only one that is still there kept the old password's access.
	let open = client
		.query_one(
			"SELECT EXISTS (SELECT FROM pg_stat_activity WHERE usename = $1 AND pid = ANY($2))",
			&[&role, &refused],
		)
		.await
		.map_err(|error| said(&error))?
		.get::<_, bool>(0);

	if open {
		return Err("a session with the old password couldn't be ended".to_owned());
	}

	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn tls_is_required_unless_it_is_turned_off() {
		use tokio_postgres::config::SslMode;

		for (address, mode, tls) in [
			(
				"postgres://admin:pw@db.internal/postgres",
				SslMode::Require,
				true,
			),
			(
				"postgres://admin:pw@db.internal/postgres?sslmode=prefer",
				SslMode::Require,
				true,
			),
			(
				"postgres://admin:pw@db.internal/postgres?sslmode=require",
				SslMode::Require,
				true,
			),
			(
				"postgres://admin:pw@localhost/postgres?sslmode=disable",
				SslMode::Disable,
				false,
			),
			(
				"postgres://admin:pw@127.0.0.1/postgres?sslmode=disable",
				SslMode::Disable,
				false,
			),
			(
				"postgres://admin:pw@[::1]/postgres?sslmode=disable",
				SslMode::Disable,
				false,
			),
		] {
			let postgres = Postgres::new(address).expect("an address");
			assert_eq!(postgres.config.get_ssl_mode(), mode, "{address}");
			assert_eq!(postgres.tls, tls, "{address}");
		}
	}

	#[test]
	fn sslmode_disable_rejects_remote_hosts() {
		for address in [
			"postgres://admin:pw@db.internal/postgres?sslmode=disable",
			"postgres://admin:pw@10.0.0.5/postgres?sslmode=disable",
			"postgres://admin:pw@localhost,db.internal/postgres?sslmode=disable",
		] {
			assert!(
				Postgres::new(address).is_err(),
				"expected {address} to be rejected when sslmode=disable"
			);
		}
	}

	#[test]
	fn an_authority_must_be_certificates() {
		let postgres =
			Postgres::new("postgres://admin:pw@db.internal/postgres").expect("an address");
		assert!(postgres.trust(b"not a certificate").is_err());
	}

	#[test]
	fn connection_limit_and_unowned_system_dbs_are_configurable() {
		let postgres = Postgres::new("postgres://admin:pw@db.internal/postgres")
			.expect("an address")
			.connection_limit(0)
			.allow_unowned_system_databases(true);
		assert_eq!(postgres.connection_limit, 1);
		assert!(postgres.allow_unowned_system_databases);

		let postgres = postgres.connection_limit(40);
		assert_eq!(postgres.connection_limit, 40);

		let postgres = postgres.connection_limit(9_999);
		assert_eq!(postgres.connection_limit, 1_000);
	}

	#[test]
	fn only_an_environments_databases_are_its_own() {
		let hex = "0193a5b07c1d7e2f8a9b0c1d2e3f4a5b";
		assert_eq!(ours(&format!("env_{hex}")), Ok(()));
		assert_eq!(ours(&format!("ntf_{hex}")), Ok(()));

		for name in [
			"postgres".to_owned(),
			"template1".to_owned(),
			format!("ntf_{}", hex.to_uppercase()),
			format!("ntf_{hex}0"),
			format!("ana_{hex}"),
			format!("abc_{hex}"),
			format!("ntf{hex}"),
			"ntf_".to_owned(),
		] {
			assert!(ours(&name).is_err(), "{name}");
		}
	}

	#[test]
	fn only_known_system_databases_are_exempt_when_unowned() {
		assert!(is_allowed_unowned_system_db("postgres"));
		assert!(is_allowed_unowned_system_db("template1"));
		assert!(!is_allowed_unowned_system_db("app"));
		assert!(!is_allowed_unowned_system_db("cloud"));
		assert!(!is_allowed_unowned_system_db(
			"env_0123456789abcdef0123456789abcdef"
		));
	}
}
