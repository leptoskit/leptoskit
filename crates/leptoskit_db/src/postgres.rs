//! Postgres, through `tokio-postgres` and a `deadpool` pool.

use std::error::Error;
use std::sync::Arc;

use bytes::BytesMut;
use deadpool_postgres::Manager;
use deadpool_postgres::Object;
use tokio_postgres::Row;
use tokio_postgres::config::SslMode;
use tokio_postgres::error::SqlState;
use tokio_postgres::types::IsNull;
use tokio_postgres::types::ToSql;
use tokio_postgres::types::Type;
use tokio_postgres::types::to_sql_checked;

use crate::DbError;
use crate::DecodeError;
use crate::Migration;
use crate::MigrationError;
use crate::PoolOptions;
use crate::Result;
use crate::Value;
use crate::migrate::CREATE_MIGRATIONS_TABLE;
use crate::migrate::CREATE_PUSH_TABLE;
use crate::migrate::Record;
use crate::migrate::pending;
use crate::sql::Statement;

pub(crate) struct Pool {
	pool: deadpool_postgres::Pool,
	/// Where to open the connection that listens for live changes.
	url: String,
}

impl Pool {
	/// Builds the pool; connections open lazily, on first use.
	pub(crate) fn connect(url: &str, options: PoolOptions) -> Result<Self> {
		let mut parsed = parse_url(url)?;
		configure_keepalives(&mut parsed.config);
		let manager = if parsed.config.get_ssl_mode() == SslMode::Disable {
			Manager::new(parsed.config, tokio_postgres::NoTls)
		} else {
			Manager::new(parsed.config, tls(parsed.root_cert.as_deref())?)
		};

		let pool = deadpool_postgres::Pool::builder(manager)
			.max_size(options.max_connections.max(1))
			.build()
			.map_err(DbError::connection)?;

		Ok(Self {
			pool,
			url: url.to_string(),
		})
	}

	pub(crate) fn url(&self) -> &str {
		&self.url
	}

	async fn client(&self) -> Result<Object> {
		self.pool.get().await.map_err(DbError::connection)
	}

	pub(crate) async fn fetch(&self, statement: Statement) -> Result<Vec<Vec<Value>>> {
		fetch(&self.client().await?, statement).await
	}

	pub(crate) async fn execute(&self, statement: Statement) -> Result<u64> {
		execute(&self.client().await?, statement).await
	}

	pub(crate) async fn script(&self, sql: &str) -> Result<()> {
		self.client().await?.batch_execute(sql).await.map_err(error)
	}

	pub(crate) async fn notify_channel(&self, channel: &str, payload: &str) -> Result<()> {
		let client = self.client().await?;
		let prepared = client
			.prepare_cached("SELECT pg_notify($1, $2)")
			.await
			.map_err(error)?;
		client
			.execute(&prepared, &[&channel, &payload])
			.await
			.map_err(error)?;
		Ok(())
	}

	/// Runs a statement in a transaction that first makes `settings`, so
	/// row-level security policies read them.
	pub(crate) async fn fetch_secured(
		&self,
		settings: &[(String, String)],
		statement: Statement,
	) -> Result<Vec<Vec<Value>>> {
		let tx = self.begin().await?;
		tx.apply_settings(settings).await?;

		match tx.fetch(statement).await {
			Ok(rows) => {
				tx.finish("COMMIT").await?;
				Ok(rows)
			}
			Err(error) => {
				tx.finish("ROLLBACK").await?;
				Err(error)
			}
		}
	}

	/// [`Pool::fetch_secured`], counting the rows the statement changed.
	pub(crate) async fn execute_secured(
		&self,
		settings: &[(String, String)],
		statement: Statement,
	) -> Result<u64> {
		let tx = self.begin().await?;
		tx.apply_settings(settings).await?;

		match tx.execute(statement).await {
			Ok(changed) => {
				tx.finish("COMMIT").await?;
				Ok(changed)
			}
			Err(error) => {
				tx.finish("ROLLBACK").await?;
				Err(error)
			}
		}
	}

	pub(crate) async fn begin(&self) -> Result<Transaction> {
		self.begin_with("BEGIN").await
	}

	/// Starts a transaction with `command`, such as `BEGIN ISOLATION LEVEL
	/// SERIALIZABLE`.
	pub(crate) async fn begin_with(&self, command: &str) -> Result<Transaction> {
		// A transaction before `BEGIN` is sent, so that one given up while the
		// server answers closes its connection. Returned to the pool, it would
		// be inside a transaction nobody commits, and the next user's writes
		// with it.
		let tx = Transaction {
			client: Some(self.client().await?),
		};
		tx.client().batch_execute(command).await.map_err(error)?;
		Ok(tx)
	}
}

/// A transaction on one pooled connection.
pub(crate) struct Transaction {
	/// Taken when the transaction finishes, so that `Drop` knows.
	client: Option<Object>,
}

impl Transaction {
	fn client(&self) -> &Object {
		self.client
			.as_ref()
			.expect("an unfinished transaction has its connection")
	}

	pub(crate) async fn fetch(&self, statement: Statement) -> Result<Vec<Vec<Value>>> {
		fetch(self.client(), statement).await
	}

	pub(crate) async fn execute(&self, statement: Statement) -> Result<u64> {
		execute(self.client(), statement).await
	}

	/// Sets each `(name, value)` until the transaction ends, in one
	/// statement: `SELECT set_config($1, $2, true), …`.
	pub(crate) async fn apply_settings(&self, settings: &[(String, String)]) -> Result<()> {
		if settings.is_empty() {
			return Ok(());
		}

		let calls: Vec<String> = (0..settings.len())
			.map(|index| format!("set_config(${}, ${}, true)", index * 2 + 1, index * 2 + 2))
			.collect();
		let args = settings
			.iter()
			.flat_map(|(name, value)| [Value::Text(name.clone()), Value::Text(value.clone())])
			.collect();
		self.fetch(Statement {
			sql: format!("SELECT {}", calls.join(", ")),
			args,
		})
		.await?;
		Ok(())
	}

	pub(crate) async fn finish(mut self, command: &str) -> Result<()> {
		let client = self.client.take().expect("a transaction finishes once");
		client.batch_execute(command).await.map_err(error)
	}

	/// Commits, and reads back the version the change log gave the commit.
	///
	/// With capture triggers, the capture trigger's transaction-local
	/// setting says whether this transaction wrote a live table, and
	/// `live.seal()` recorded the version as it committed. With replication
	/// capture, a transaction that wrote anything waits, for up to
	/// [`COMMIT_VERSION_WAIT`], until the capturing server has read past
	/// its commit, then finds the version capture gave its transaction ID;
	/// none means it wrote no live table, or nothing captured in time.
	/// `described` adds the message replication capture reads the actor
	/// and origin from.
	pub(crate) async fn commit_version(mut self, described: bool) -> Result<Option<i64>> {
		let rows = self
			.fetch(Statement {
				sql: format!(
					"SELECT CASE WHEN current_setting('{registered}', true) = 'on' OR \
					 (replicating AND pg_current_xact_id_if_assigned() IS NOT NULL) THEN \
					 pg_current_xact_id()::text::bigint END, replicating, current_database() FROM \
					 (SELECT EXISTS (SELECT FROM pg_catalog.pg_publication WHERE pubname = \
					 '{publication}') AS replicating) AS mode",
					registered = leptoskit_db_schema::live::REGISTERED_SETTING,
					publication = leptoskit_db_schema::live::PUBLICATION,
				),
				args: Vec::new(),
			})
			.await;

		let (txid, replicating, database) = match rows {
			Ok(rows) => {
				let mut row = rows.into_iter().next().unwrap_or_default().into_iter();
				match (row.next(), row.next(), row.next()) {
					(Some(txid), Some(Value::Bool(replicating)), Some(Value::Text(database))) => {
						let txid = match txid {
							Value::Int(txid) => Some(txid),
							_ => None,
						};

						(txid, replicating, database)
					}
					_ => (None, false, String::new()),
				}
			}
			Err(error) => {
				self.finish("ROLLBACK").await?;
				return Err(error);
			}
		};

		let client = self.client.take().expect("a transaction finishes once");
		let commit = if described {
			format!("{}; COMMIT", crate::live::describe_commit())
		} else {
			"COMMIT".to_string()
		};

		client.batch_execute(&commit).await.map_err(error)?;
		let Some(txid) = txid else {
			return Ok(None);
		};

		// The commit has happened: failing to read its version back must not
		// look like a failed commit, which a caller might run again.
		if replicating && !captured(&client, &leptoskit_db_schema::live::slot_name(&database)).await
		{
			return Ok(None);
		}

		let Ok(rows) = fetch(
			&client,
			Statement {
				sql: format!(
					"SELECT \"version\" FROM {}.{} WHERE \"txid\" = $1",
					leptoskit_db_schema::quote_identifier(leptoskit_db_schema::live::NAMESPACE),
					leptoskit_db_schema::quote_identifier(leptoskit_db_schema::live::COMMITS)
				),
				args: vec![Value::Int(txid)],
			},
		)
		.await
		else {
			return Ok(None);
		};

		Ok(match rows.first().and_then(|row| row.first()) {
			Some(Value::Int(version)) => Some(*version),
			_ => None,
		})
	}
}

/// How long [`Transaction::commit_version`] waits for replication capture
/// to record a commit before giving up on its version.
pub(crate) const COMMIT_VERSION_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// Whether replication capture has read past everything this connection
/// has committed, so the change log holds it: waits until the slot's
/// confirmed position passes where the write-ahead log is now, for up to
/// [`COMMIT_VERSION_WAIT`].
async fn captured(client: &Object, slot: &str) -> bool {
	let Ok(rows) = fetch(
		client,
		Statement {
			sql: "SELECT (pg_current_wal_insert_lsn() - '0/0'::pg_lsn)::bigint".into(),
			args: Vec::new(),
		},
	)
	.await
	else {
		return false;
	};
	let Some(Value::Int(target)) = rows.first().and_then(|row| row.first()).cloned() else {
		return false;
	};
	let deadline = tokio::time::Instant::now() + COMMIT_VERSION_WAIT;

	while tokio::time::Instant::now() < deadline {
		let rows = fetch(
			client,
			Statement {
				sql: "SELECT (confirmed_flush_lsn - '0/0'::pg_lsn)::bigint >= $1 FROM \
				      pg_catalog.pg_replication_slots WHERE slot_name = $2"
					.into(),
				args: vec![Value::Int(target), Value::Text(slot.to_string())],
			},
		)
		.await;

		if let Ok(rows) = rows
			&& matches!(
				rows.first().and_then(|row| row.first()),
				Some(Value::Bool(true))
			) {
			return true;
		}

		tokio::time::sleep(std::time::Duration::from_millis(5)).await;
	}

	false
}

impl Drop for Transaction {
	/// A transaction dropped part-way closes its connection instead of
	/// returning it to the pool: closing rolls back, and the next user never
	/// inherits half a transaction.
	fn drop(&mut self) {
		if let Some(client) = self.client.take() {
			drop(Object::take(client));
		}
	}
}

async fn fetch(client: &Object, statement: Statement) -> Result<Vec<Vec<Value>>> {
	let prepared = client.prepare_cached(&statement.sql).await.map_err(error)?;
	let params: Vec<Param> = statement.args.into_iter().map(Param).collect();
	let refs: Vec<&(dyn ToSql + Sync)> = params
		.iter()
		.map(|param| param as &(dyn ToSql + Sync))
		.collect();
	let rows = client.query(&prepared, &refs).await.map_err(error)?;
	rows.iter().map(decode).collect()
}

async fn execute(client: &Object, statement: Statement) -> Result<u64> {
	let prepared = client.prepare_cached(&statement.sql).await.map_err(error)?;
	let params: Vec<Param> = statement.args.into_iter().map(Param).collect();
	let refs: Vec<&(dyn ToSql + Sync)> = params
		.iter()
		.map(|param| param as &(dyn ToSql + Sync))
		.collect();
	client.execute(&prepared, &refs).await.map_err(error)
}

/// A connection of its own, outside the pool, for work that holds a
/// session, such as replication capture's advisory lock. It closes when the
/// client is dropped. Keepalives notice a dead peer within a minute or so,
/// rather than the operating system's two hours.
pub(crate) async fn session_client(url: &str) -> Result<tokio_postgres::Client> {
	let mut parsed = parse_url(url)?;
	configure_keepalives(&mut parsed.config);

	if parsed.config.get_ssl_mode() == SslMode::Disable {
		let (client, connection) = parsed
			.config
			.connect(tokio_postgres::NoTls)
			.await
			.map_err(error)?;
		tokio::spawn(connection);
		Ok(client)
	} else {
		let connector = tls(parsed.root_cert.as_deref())?;
		let (client, connection) = parsed.config.connect(connector).await.map_err(error)?;
		tokio::spawn(connection);

		Ok(client)
	}
}

/// Acquires a non-blocking session-scoped Postgres advisory lock for `key` on
/// a dedicated connection outside the pool. Returns `Ok(Some(client))` when
/// acquired (releasing the lock when `client` is dropped) or `Ok(None)` when
/// another session already holds `key`.
pub(crate) async fn try_advisory_lock(
	url: &str,
	key: i64,
) -> Result<Option<tokio_postgres::Client>> {
	let client = session_client(url).await?;
	let row = client
		.query_one("SELECT pg_try_advisory_lock($1)", &[&key])
		.await
		.map_err(error)?;
	let acquired: bool = row.get(0);

	if acquired { Ok(Some(client)) } else { Ok(None) }
}

/// A driver error as the database layer reports it.
pub(crate) fn driver_error(failure: tokio_postgres::Error) -> DbError {
	error(failure)
}

/// Parsed Postgres connection parameters plus an optional custom CA PEM file
/// (`sslrootcert` query parameter or `PGSSLROOTCERT` environment variable).
struct ParsedUrl {
	config: tokio_postgres::Config,
	root_cert: Option<std::path::PathBuf>,
}

fn parse_url(url: &str) -> Result<ParsedUrl> {
	let (clean_url, from_url) = extract_sslrootcert(url);
	let config: tokio_postgres::Config = clean_url.parse().map_err(DbError::connection)?;
	let root_cert = from_url.or_else(|| {
		std::env::var_os("PGSSLROOTCERT")
			.filter(|value| !value.is_empty())
			.map(std::path::PathBuf::from)
	});
	Ok(ParsedUrl { config, root_cert })
}

/// Strips `sslrootcert=...` from a Postgres URI query string (which
/// `tokio-postgres` does not parse itself) and returns the cleaned URI plus
/// the decoded certificate path if present.
fn extract_sslrootcert(url: &str) -> (String, Option<std::path::PathBuf>) {
	let Some((prefix, rest)) = url.split_once('?') else {
		return (url.to_owned(), None);
	};

	let (query, fragment) = match rest.split_once('#') {
		Some((q, f)) => (q, Some(f)),
		None => (rest, None),
	};

	let mut kept = Vec::new();
	let mut root_cert = None;

	for pair in query.split('&') {
		if pair.is_empty() {
			continue;
		}

		if let Some(raw_value) = pair.strip_prefix("sslrootcert=") {
			let decoded = percent_decode(raw_value);

			if !decoded.is_empty() {
				root_cert = Some(std::path::PathBuf::from(decoded));
			}
		} else {
			kept.push(pair);
		}
	}

	let mut rebuilt = prefix.to_owned();

	if !kept.is_empty() {
		rebuilt.push('?');
		rebuilt.push_str(&kept.join("&"));
	}

	if let Some(fragment) = fragment {
		rebuilt.push('#');
		rebuilt.push_str(fragment);
	}

	(rebuilt, root_cert)
}

fn percent_decode(input: &str) -> String {
	let bytes = input.as_bytes();
	let mut out = Vec::with_capacity(bytes.len());
	let mut idx = 0;

	while idx < bytes.len() {
		if bytes[idx] == b'%'
			&& idx + 2 < bytes.len()
			&& let (Some(hi), Some(lo)) = (hex_nibble(bytes[idx + 1]), hex_nibble(bytes[idx + 2]))
		{
			out.push((hi << 4) | lo);
			idx += 3;

			continue;
		}
		out.push(bytes[idx]);
		idx += 1;
	}

	String::from_utf8_lossy(&out).into_owned()
}

const fn hex_nibble(byte: u8) -> Option<u8> {
	match byte {
		b'0'..=b'9' => Some(byte - b'0'),
		b'a'..=b'f' => Some(byte - b'a' + 10),
		b'A'..=b'F' => Some(byte - b'A' + 10),
		_ => None,
	}
}

/// TLS with the webpki roots plus any custom CA PEM bundle from `sslrootcert`
/// or `PGSSLROOTCERT` (such as a cluster's private `CloudNativePG` CA).
fn tls(root_cert: Option<&std::path::Path>) -> Result<tokio_postgres_rustls::MakeRustlsConnect> {
	let mut roots = rustls::RootCertStore::empty();
	roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());

	if let Some(path) = root_cert {
		add_pem_roots(&mut roots, path)?;
	}

	let config = rustls::ClientConfig::builder_with_provider(Arc::new(
		rustls::crypto::ring::default_provider(),
	))
	.with_safe_default_protocol_versions()
	.map_err(DbError::connection)?
	.with_root_certificates(roots)
	.with_no_client_auth();

	Ok(tokio_postgres_rustls::MakeRustlsConnect::new(config))
}

fn add_pem_roots(roots: &mut rustls::RootCertStore, path: &std::path::Path) -> Result<()> {
	use rustls::pki_types::CertificateDer;
	use rustls::pki_types::pem::PemObject as _;

	let bytes = std::fs::read(path).map_err(|failure| {
		DbError::connection(std::io::Error::new(
			failure.kind(),
			format!(
				"couldn't read Postgres CA bundle `{}`: {failure}",
				path.display()
			),
		))
	})?;
	let mut added = 0usize;

	for item in CertificateDer::pem_slice_iter(&bytes) {
		let cert = item.map_err(|failure| {
			DbError::connection(std::io::Error::new(
				std::io::ErrorKind::InvalidData,
				format!(
					"invalid PEM certificate in Postgres CA bundle `{}`: {failure}",
					path.display()
				),
			))
		})?;
		roots.add(cert).map_err(DbError::connection)?;
		added += 1;
	}

	if added == 0 {
		return Err(DbError::connection(std::io::Error::new(
			std::io::ErrorKind::InvalidData,
			format!(
				"Postgres CA bundle `{}` contained no PEM certificates",
				path.display()
			),
		)));
	}

	Ok(())
}

/// A value bound to whatever type the prepared statement says its
/// placeholder has, so integers narrow (checked) to `int2` or `int4`, and
/// `NULL` needs no type of its own.
#[derive(Debug)]
struct Param(Value);

impl ToSql for Param {
	to_sql_checked!();

	fn to_sql(
		&self,
		ty: &Type,
		out: &mut BytesMut,
	) -> std::result::Result<IsNull, Box<dyn Error + Sync + Send>> {
		match &self.0 {
			Value::Null => Ok(IsNull::Yes),
			Value::Bool(value) => value.to_sql_checked(ty, out),

			Value::Int(value) => match *ty {
				Type::INT2 => i16::try_from(*value)?.to_sql_checked(ty, out),
				Type::INT4 => i32::try_from(*value)?.to_sql_checked(ty, out),
				Type::FLOAT4 => (*value as f32).to_sql_checked(ty, out),
				Type::FLOAT8 => (*value as f64).to_sql_checked(ty, out),
				_ => value.to_sql_checked(ty, out),
			},

			Value::Float(value) if *ty == Type::FLOAT4 => (*value as f32).to_sql_checked(ty, out),
			Value::Float(value) => value.to_sql_checked(ty, out),
			Value::Text(value) => value.as_str().to_sql_checked(ty, out),
			Value::Bytes(value) => bytes_to_sql(value, ty, out),
			Value::Uuid(value) => value.to_sql_checked(ty, out),

			Value::Timestamp(value) if *ty == Type::TIMESTAMP => {
				value.naive_utc().to_sql_checked(ty, out)
			}

			Value::Timestamp(value) => value.to_sql_checked(ty, out),
			Value::Date(value) => value.to_sql_checked(ty, out),
			Value::LocalTimestamp(value) => value.to_sql_checked(ty, out),
			Value::LocalTime(value) => value.to_sql_checked(ty, out),
			Value::Duration(value) => {
				crate::value::write_iso_duration(value).to_sql_checked(ty, out)
			}
			Value::Json(value) => value.to_sql_checked(ty, out),
		}
	}

	fn accepts(_: &Type) -> bool {
		true
	}
}

/// A row's values, decoded by each column's reported type.
fn decode(row: &Row) -> Result<Vec<Value>> {
	(0..row.len())
		.map(|index| decode_column(row, index))
		.collect()
}

fn decode_column(row: &Row, index: usize) -> Result<Value> {
	let ty = row.columns()[index].type_();

	let value = match *ty {
		Type::BOOL => get::<bool>(row, index)?.map(Value::Bool),
		Type::INT2 => get::<i16>(row, index)?.map(|value| Value::Int(value.into())),
		Type::INT4 => get::<i32>(row, index)?.map(|value| Value::Int(value.into())),
		Type::INT8 => get::<i64>(row, index)?.map(Value::Int),
		Type::FLOAT4 => get::<f32>(row, index)?.map(|value| Value::Float(value.into())),
		Type::FLOAT8 => get::<f64>(row, index)?.map(Value::Float),
		Type::TEXT | Type::VARCHAR | Type::BPCHAR | Type::NAME => {
			get::<String>(row, index)?.map(Value::Text)
		}
		Type::BYTEA => get::<Vec<u8>>(row, index)?.map(Value::Bytes),
		Type::UUID => get::<uuid::Uuid>(row, index)?.map(Value::Uuid),
		Type::TIMESTAMPTZ => {
			get::<chrono::DateTime<chrono::Utc>>(row, index)?.map(Value::Timestamp)
		}
		// A `timestamp` holds no time zone, so it stays wall-clock; a
		// `Timestamp` column's values come back through `TIMESTAMPTZ`.
		Type::TIMESTAMP => get::<chrono::NaiveDateTime>(row, index)?.map(Value::LocalTimestamp),
		Type::TIME => get::<chrono::NaiveTime>(row, index)?.map(Value::LocalTime),
		Type::DATE => get::<chrono::NaiveDate>(row, index)?.map(Value::Date),
		Type::JSON | Type::JSONB => get::<serde_json::Value>(row, index)?.map(Value::Json),

		#[cfg(feature = "vector")]
		ref other if is_vector(other) => get::<Raw>(row, index)?
			.map(|raw| crate::vector::from_postgres(other.name(), &raw.0).unwrap_or(Ok(raw.0)))
			.transpose()
			.map_err(|error| {
				DbError::Decode(DecodeError::custom(format!(
					"column `{}`: {error}",
					row.columns()[index].name()
				)))
			})?
			.map(Value::Bytes),

		#[cfg(feature = "geo")]
		ref other if is_geospatial(other) => get::<Raw>(row, index)?
			.map(|raw| crate::geo::codec::ewkb_to_gpkg(&raw.0))
			.transpose()
			.map_err(|error| {
				DbError::Decode(DecodeError::custom(format!(
					"column `{}`: {error}",
					row.columns()[index].name()
				)))
			})?
			.map(Value::Bytes),

		ref other => {
			return Err(DbError::Decode(DecodeError::custom(format!(
				"column `{}` has Postgres type `{other}`, which leptoskit_db doesn't read yet",
				row.columns()[index].name()
			))));
		}
	};

	Ok(value.unwrap_or(Value::Null))
}

/// Bytes as a parameter of type `ty`: a shape, held as GeoPackage's
/// encoding, goes to PostGIS as the EWKB its binary input reads, and a
/// vector, held in sqlite-vec's layout, goes to pgvector in its binary
/// form.
fn bytes_to_sql(
	value: &[u8],
	ty: &Type,
	out: &mut BytesMut,
) -> std::result::Result<IsNull, Box<dyn Error + Sync + Send>> {
	#[cfg(feature = "geo")]
	if is_geospatial(ty) {
		out.extend_from_slice(&crate::geo::codec::to_ewkb(value)?);

		return Ok(IsNull::No);
	}

	#[cfg(feature = "vector")]
	if let Some(converted) = crate::vector::to_postgres(ty.name(), value) {
		out.extend_from_slice(&converted?);

		return Ok(IsNull::No);
	}

	value.to_sql_checked(ty, out)
}

/// Whether a type is PostGIS's: its binary form is EWKB.
#[cfg(feature = "geo")]
fn is_geospatial(ty: &Type) -> bool {
	matches!(ty.name(), "geometry" | "geography")
}

/// Whether a type is one a vector column is stored as: pgvector's, or
/// Postgres's own bit strings.
#[cfg(feature = "vector")]
fn is_vector(ty: &Type) -> bool {
	matches!(ty.name(), "vector" | "halfvec" | "sparsevec")
		|| *ty == Type::BIT
		|| *ty == Type::VARBIT
}

/// A value's binary form, whatever its type, for the extensions' types
/// whose formats the database layer reads itself.
#[cfg(any(feature = "geo", feature = "vector"))]
struct Raw(Vec<u8>);

#[cfg(any(feature = "geo", feature = "vector"))]
impl<'a> tokio_postgres::types::FromSql<'a> for Raw {
	fn from_sql(
		_: &Type,
		raw: &'a [u8],
	) -> std::result::Result<Self, Box<dyn Error + Sync + Send>> {
		Ok(Self(raw.to_vec()))
	}

	fn accepts(ty: &Type) -> bool {
		#[cfg(feature = "geo")]
		if is_geospatial(ty) {
			return true;
		}

		#[cfg(feature = "vector")]
		if is_vector(ty) {
			return true;
		}

		let _ = ty;
		false
	}
}

fn get<'a, T: tokio_postgres::types::FromSql<'a>>(row: &'a Row, index: usize) -> Result<Option<T>> {
	row.try_get(index).map_err(DbError::query)
}

/// Maps Postgres's error codes for broken constraints to their own variants.
fn error(error: tokio_postgres::Error) -> DbError {
	let Some(database) = error.as_db_error() else {
		return if error.is_closed() {
			DbError::connection(error)
		} else {
			DbError::query(error)
		};
	};
	let table = database.table().unwrap_or_default().to_string();
	let constraint = database.constraint().map(ToString::to_string);
	let code = database.code().clone();

	if code == SqlState::UNIQUE_VIOLATION {
		DbError::Conflict {
			table,
			constraint,
			source: Box::new(error),
		}
	} else if code == SqlState::FOREIGN_KEY_VIOLATION {
		DbError::ForeignKey {
			table,
			constraint,
			source: Box::new(error),
		}
	} else if code == SqlState::INSUFFICIENT_PRIVILEGE
		&& database.message().contains("row-level security")
	{
		// Postgres's own policies refused a write the database layer let
		// through; its message names the table.
		let message = database.message().to_string();
		DbError::Forbidden {
			table: table_from_message(&message).unwrap_or(table),
			message,
		}
	} else if code == SqlState::CHECK_VIOLATION {
		DbError::Check {
			table,
			constraint,
			source: Box::new(error),
		}
	} else {
		DbError::query(error)
	}
}

/// The table a row-level security refusal names: `… for table "posts"`.
fn table_from_message(message: &str) -> Option<String> {
	let (_, rest) = message.rsplit_once("for table \"")?;
	rest.split('"').next().map(ToString::to_string)
}

/// The advisory lock that keeps two servers from migrating at once
/// (`lkdbmigr` in ASCII).
const MIGRATION_LOCK: i64 = 0x6c6b_6462_6d69_6772;

mod expansion;

/// Raw migration transactions and session locks must not return to the pool
/// after a cancelled future. Detaching and cancelling disposes of the client;
/// only a completed unlock makes the connection reusable.
struct MigrationSession {
	client: Option<Object>,
	ssl_disabled: bool,
	root_cert: Option<std::path::PathBuf>,
}

impl MigrationSession {
	fn client(&self) -> &Object {
		self.client
			.as_ref()
			.expect("migration session owns its client")
	}

	fn client_mut(&mut self) -> &mut Object {
		self.client
			.as_mut()
			.expect("migration session owns its client")
	}

	fn release(mut self) {
		drop(self.client.take());
	}
}

impl Drop for MigrationSession {
	fn drop(&mut self) {
		if let Some(client) = self.client.take() {
			let client = Object::take(client);
			let token = client.cancel_token();
			let ssl_disabled = self.ssl_disabled;
			let root_cert = self.root_cert.take();
			// Closing a socket alone does not interrupt a backend blocked on
			// a lock. Cancel explicitly while this detached client cannot be
			// reused, then close it even if cancellation fails or times out.
			let Ok(runtime) = tokio::runtime::Handle::try_current() else {
				return;
			};
			runtime.spawn(async move {
				let _ = tokio::time::timeout(std::time::Duration::from_secs(5), async {
					if ssl_disabled {
						let _ = token.cancel_query(tokio_postgres::NoTls).await;
					} else if let Ok(tls) = tls(root_cert.as_deref()) {
						let _ = token.cancel_query(tls).await;
					}
				})
				.await;
				drop(client);
			});
		}
	}
}

impl Pool {
	async fn migration_session(&self) -> Result<MigrationSession> {
		let parsed = parse_url(&self.url)?;
		Ok(MigrationSession {
			client: Some(self.client().await?),
			ssl_disabled: parsed.config.get_ssl_mode() == SslMode::Disable,
			root_cert: parsed.root_cert,
		})
	}

	/// Applies the pending migrations while holding the advisory lock, each in
	/// its own transaction, and returns their names.
	pub(crate) async fn migrate(
		&self,
		migrations: &[Migration],
	) -> std::result::Result<Vec<String>, MigrationError> {
		self.locked(async |client| apply_migrations(client, migrations).await)
			.await
	}

	pub(crate) async fn rollback(
		&self,
		migrations: &[Migration],
		steps: usize,
	) -> std::result::Result<Vec<String>, MigrationError> {
		self.locked(async |client| {
			prepare(client).await?;
			let rows = client
				.query("SELECT name, checksum FROM _leptoskit_migrations", &[])
				.await
				.map_err(error)?;
			let applied = rows
				.iter()
				.map(|row| (row.get(0), row.get(1)))
				.collect::<Vec<_>>();
			let reverse = crate::migrate::reversing(&applied, migrations, steps)?;
			if has_pushes(client).await? {
				return Err(MigrationError::RollbackHistory);
			}

			let mut names = Vec::new();
			for migration in reverse {
				apply_one(client, &migration, &Record::Reverted).await?;
				names.push(migration.name.to_string());
			}

			Ok(names)
		})
		.await
	}

	/// Applies a change without a migration, and records the schema it
	/// leaves.
	pub(crate) async fn push(
		&self,
		migration: &Migration,
		schema: &str,
	) -> std::result::Result<(), MigrationError> {
		self.locked(async |client| {
			prepare(client).await?;
			apply_one(client, migration, &Record::Pushed(schema)).await
		})
		.await
	}

	/// Records a migration as applied, without running it, and forgets the
	/// pushes that made its changes.
	pub(crate) async fn adopt(
		&self,
		migration: &Migration,
	) -> std::result::Result<(), MigrationError> {
		self.locked(async |client| {
			prepare(client).await?;
			apply_one(client, migration, &Record::Adopted).await
		})
		.await
	}

	/// Runs `work` holding the migration lock, which keeps servers starting
	/// together from migrating twice.
	async fn locked<T>(
		&self,
		work: impl AsyncFnOnce(&Object) -> std::result::Result<T, MigrationError>,
	) -> std::result::Result<T, MigrationError> {
		let session = self.migration_session().await?;
		let client = session.client();
		client
			.execute("SELECT pg_advisory_lock($1)", &[&MIGRATION_LOCK])
			.await
			.map_err(error)?;
		let result = work(client).await;
		let unlocked = client
			.query_one("SELECT pg_advisory_unlock($1)", &[&MIGRATION_LOCK])
			.await
			.is_ok_and(|row| row.get::<_, bool>(0));

		if unlocked {
			session.release();
		}

		result
	}
}

/// Creates the bookkeeping tables a migration needs.
async fn prepare(client: &Object) -> std::result::Result<(), MigrationError> {
	client
		.batch_execute(&format!("{CREATE_MIGRATIONS_TABLE}; {CREATE_PUSH_TABLE}"))
		.await
		.map_err(error)?;
	Ok(())
}

async fn apply_migrations(
	client: &Object,
	migrations: &[Migration],
) -> std::result::Result<Vec<String>, MigrationError> {
	client
		.batch_execute(CREATE_MIGRATIONS_TABLE)
		.await
		.map_err(error)?;
	let rows = client
		.query(
			"SELECT \"name\", \"checksum\" FROM \"_leptoskit_migrations\"",
			&[],
		)
		.await
		.map_err(error)?;
	let applied: Vec<(String, String)> = rows.iter().map(|row| (row.get(0), row.get(1))).collect();
	let pending = pending(&applied, migrations)?;

	if let Some(first) = pending.first()
		&& has_pushes(client).await?
	{
		return Err(MigrationError::Pushed {
			name: first.migration.name.to_string(),
		});
	}

	let mut names = Vec::new();

	for still in pending {
		let record = if still.adopted {
			&Record::Consolidated
		} else {
			&Record::Applied
		};

		apply_one(client, still.migration, record).await?;
		names.push(still.migration.name.to_string());
	}

	Ok(names)
}

/// Whether the database holds pushed changes no migration records.
async fn has_pushes(
	client: &impl deadpool_postgres::GenericClient,
) -> std::result::Result<bool, MigrationError> {
	let exists: bool = client
		.query_one("SELECT to_regclass('\"_leptoskit_push\"') IS NOT NULL", &[])
		.await
		.map_err(error)?
		.get(0);

	if !exists {
		return Ok(false);
	}

	let count: i64 = client
		.query_one("SELECT count(*) FROM \"_leptoskit_push\"", &[])
		.await
		.map_err(error)?
		.get(0);
	Ok(count > 0)
}

/// Runs one migration in its own transaction, and records it as `record`
/// says.
async fn apply_one(
	client: &Object,
	migration: &Migration,
	record: &Record<'_>,
) -> std::result::Result<(), MigrationError> {
	let failed = |source| MigrationError::Failed {
		name: migration.name.to_string(),
		source,
	};
	let now = crate::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
	// Migrations change every row they mean to, whatever row-level
	// security policies say.
	client
		.batch_execute(&format!(
			"BEGIN; SELECT set_config('{}', 'on', true)",
			leptoskit_db_schema::BYPASS_SETTING
		))
		.await
		.map_err(error)?;
	let result = async {
		match record {
			Record::Reverted => {
				client.batch_execute(&migration.sql).await.map_err(error)?;
				let removed = client
					.execute(
						"DELETE FROM _leptoskit_migrations WHERE name = $1",
						&[&migration.name.as_ref()],
					)
					.await
					.map_err(error)?;
				if removed != 1 {
					return Err(DbError::query(std::io::Error::other(
						"migration history changed during rollback",
					)));
				}

				client.batch_execute("COMMIT").await.map_err(error)?;
				return Ok(false);
			}
			Record::Applied => {
				client.batch_execute(&migration.sql).await.map_err(error)?;
			}
			Record::Consolidated => {}
			Record::Pushed(schema) => {
				client.batch_execute(&migration.sql).await.map_err(error)?;
				client
					.execute(
						"INSERT INTO \"_leptoskit_push\" (\"id\", \"schema\", \"pushed_at\") \
						 VALUES (1, $1, $2) ON CONFLICT (\"id\") DO UPDATE SET \"schema\" = \
						 EXCLUDED.\"schema\", \"pushed_at\" = EXCLUDED.\"pushed_at\"",
						&[schema, &now],
					)
					.await
					.map_err(error)?;
				client.batch_execute("COMMIT").await.map_err(error)?;
				return Ok(false);
			}
			Record::Adopted => {
				let forgotten = client
					.execute("DELETE FROM \"_leptoskit_push\"", &[])
					.await
					.map_err(error)?;

				if forgotten == 0 {
					return Ok(true);
				}
			}
		}

		client
			.execute(
				"INSERT INTO \"_leptoskit_migrations\" (\"name\", \"checksum\", \"applied_at\") \
				 VALUES ($1, $2, $3)",
				&[&migration.name.as_ref(), &migration.checksum.as_ref(), &now],
			)
			.await
			.map_err(error)?;
		client.batch_execute("COMMIT").await.map_err(error)?;
		Ok(false)
	}
	.await;

	match result {
		Ok(false) => Ok(()),
		Ok(true) => {
			let _ = client.batch_execute("ROLLBACK").await;
			Err(MigrationError::NothingPushed {
				name: migration.name.to_string(),
			})
		}
		Err(source) => {
			let _ = client.batch_execute("ROLLBACK").await;
			Err(failed(source))
		}
	}
}

/// The connection that listens for commits to live tables, from every
/// server sharing the database, and wakes the hub's readers, which read the
/// change log themselves. It reconnects when the connection drops, waking
/// them again so they catch up on whatever committed meanwhile, and stops
/// when the database's last handle is dropped.
pub(crate) struct Listener {
	_stop: tokio::sync::oneshot::Sender<()>,
}

impl Listener {
	/// Connects and listens, and returns once `LISTEN` has taken effect, so
	/// that a subscriber made after it hears every change committed after it.
	pub(crate) async fn start(url: &str, hub: std::sync::Weak<crate::live::Hub>) -> Result<Self> {
		let mut parsed = parse_url(url)?;
		configure_keepalives(&mut parsed.config);
		let (ready, listening) = tokio::sync::oneshot::channel();
		let (stop, stopped) = tokio::sync::oneshot::channel();
		tokio::spawn(listen(parsed, hub, ready, stopped));

		match listening.await {
			Ok(Ok(())) => Ok(Self { _stop: stop }),
			Ok(Err(error)) => Err(error),
			Err(_) => Err(DbError::connection(ListenerEnded)),
		}
	}
}

/// A dedicated Postgres `LISTEN` connection on an arbitrary validated channel.
/// Reconnects with exponential backoff when the connection drops and stops
/// cleanly when dropped.
pub(crate) struct ChannelListener {
	_stop: tokio::sync::oneshot::Sender<()>,
}

impl ChannelListener {
	/// Connects with TLS and TCP keepalives, executes `LISTEN "<channel>"`,
	/// and returns once `LISTEN` has taken effect so callers never miss
	/// notifications immediately after startup.
	pub(crate) async fn start(
		url: &str,
		channel: String,
		on_notify: Arc<dyn Fn(String) + Send + Sync>,
	) -> Result<Self> {
		let mut parsed = parse_url(url)?;
		configure_keepalives(&mut parsed.config);
		let (ready, listening) = tokio::sync::oneshot::channel();
		let (stop, stopped) = tokio::sync::oneshot::channel();
		tokio::spawn(listen_channel(parsed, channel, on_notify, ready, stopped));

		match listening.await {
			Ok(Ok(())) => Ok(Self { _stop: stop }),
			Ok(Err(error)) => Err(error),
			Err(_) => Err(DbError::connection(ListenerEnded)),
		}
	}
}

fn configure_keepalives(config: &mut tokio_postgres::Config) {
	config
		.keepalives_idle(std::time::Duration::from_secs(30))
		.keepalives_interval(std::time::Duration::from_secs(10))
		.keepalives_retries(3);
}

/// The listening connection ended.
#[derive(Debug, thiserror::Error)]
#[error("the connection listening for live changes ended")]
struct ListenerEnded;

/// What happened on a listening connection.
enum Heard {
	/// `LISTEN` took effect.
	Listening,
	/// A notification arrived on the listened channel, with its payload.
	Notification(String),
}

/// Why a listening connection stopped.
enum Outcome {
	/// The caller dropped the listener (or the hub is gone).
	Stopped,
	/// The connection failed or ended.
	Failed(DbError),
}

/// Listens until the hub is gone, reconnecting with a growing delay.
async fn listen(
	parsed: ParsedUrl,
	hub: std::sync::Weak<crate::live::Hub>,
	ready: tokio::sync::oneshot::Sender<Result<()>>,
	mut stop: tokio::sync::oneshot::Receiver<()>,
) {
	let mut ready = Some(ready);
	let mut delay = std::time::Duration::from_millis(100);

	loop {
		let mut heard = |heard: Heard| -> bool {
			let Some(hub) = hub.upgrade() else {
				return false;
			};

			match heard {
				Heard::Listening => {
					delay = std::time::Duration::from_millis(100);

					match ready.take() {
						Some(ready) => {
							let _ = ready.send(Ok(()));
						}
						// Whatever committed while reconnecting is in the
						// log: readers catch up.
						None => hub.wake(),
					}
				}
				Heard::Notification(_) => hub.wake(),
			}

			true
		};

		let error = match session(&parsed, crate::live::CHANNEL, &mut stop, &mut heard).await {
			Outcome::Stopped => return,
			Outcome::Failed(error) => error,
		};

		// The first connection's failure is the caller's to see; a later
		// one is retried.
		if let Some(ready) = ready.take() {
			let _ = ready.send(Err(error));

			return;
		}

		if hub.upgrade().is_none() {
			return;
		}

		if wait_for_backoff(&mut stop, delay).await {
			return;
		}

		delay = (delay * 2).min(std::time::Duration::from_secs(30));
	}
}

/// Listens on `channel` until `stop` fires, reconnecting with exponential
/// backoff if the connection drops.
async fn listen_channel(
	parsed: ParsedUrl,
	channel: String,
	on_notify: Arc<dyn Fn(String) + Send + Sync>,
	ready: tokio::sync::oneshot::Sender<Result<()>>,
	mut stop: tokio::sync::oneshot::Receiver<()>,
) {
	let mut ready = Some(ready);
	let mut delay = std::time::Duration::from_millis(100);

	loop {
		let mut heard = |heard: Heard| -> bool {
			match heard {
				Heard::Listening => {
					delay = std::time::Duration::from_millis(100);

					if let Some(ready) = ready.take() {
						let _ = ready.send(Ok(()));
					}
				}
				Heard::Notification(payload) => on_notify(payload),
			}

			true
		};

		let error = match session(&parsed, &channel, &mut stop, &mut heard).await {
			Outcome::Stopped => return,
			Outcome::Failed(error) => error,
		};

		// The first connection's failure is the caller's to see; a later
		// one is retried.
		if let Some(ready) = ready.take() {
			let _ = ready.send(Err(error));

			return;
		}

		if wait_for_backoff(&mut stop, delay).await {
			return;
		}

		delay = (delay * 2).min(std::time::Duration::from_secs(30));
	}
}

/// Sleeps for `delay`, returning `true` immediately if `stop` fires first.
async fn wait_for_backoff(
	stop: &mut tokio::sync::oneshot::Receiver<()>,
	delay: std::time::Duration,
) -> bool {
	let mut sleep = std::pin::pin!(tokio::time::sleep(delay));
	std::future::poll_fn(|cx| {
		if std::pin::Pin::new(&mut *stop).poll(cx).is_ready() {
			return std::task::Poll::Ready(true);
		}

		sleep.as_mut().poll(cx).map(|()| false)
	})
	.await
}

/// One listening connection, until it fails or `stop` fires.
async fn session(
	parsed: &ParsedUrl,
	channel: &str,
	stop: &mut tokio::sync::oneshot::Receiver<()>,
	heard: &mut (dyn FnMut(Heard) -> bool + Send),
) -> Outcome {
	if parsed.config.get_ssl_mode() == SslMode::Disable {
		match parsed.config.connect(tokio_postgres::NoTls).await {
			Ok((client, connection)) => drive(client, connection, channel, stop, heard).await,
			Err(failure) => Outcome::Failed(error(failure)),
		}
	} else {
		let tls = match tls(parsed.root_cert.as_deref()) {
			Ok(tls) => tls,
			Err(error) => return Outcome::Failed(error),
		};

		match parsed.config.connect(tls).await {
			Ok((client, connection)) => drive(client, connection, channel, stop, heard).await,
			Err(failure) => Outcome::Failed(error(failure)),
		}
	}
}

/// Runs `LISTEN` and hands over notifications, polling the connection
/// itself, which is where notifications arrive.
async fn drive<S, T>(
	client: tokio_postgres::Client,
	mut connection: tokio_postgres::Connection<S, T>,
	channel: &str,
	stop: &mut tokio::sync::oneshot::Receiver<()>,
	heard: &mut (dyn FnMut(Heard) -> bool + Send),
) -> Outcome
where
	S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
	T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
	use std::task::Poll;

	let command = format!("LISTEN \"{channel}\"");
	let mut listen = std::pin::pin!(client.batch_execute(&command));
	let mut listening = false;

	std::future::poll_fn(|cx| {
		if std::pin::Pin::new(&mut *stop).poll(cx).is_ready() {
			return Poll::Ready(Outcome::Stopped);
		}

		loop {
			match connection.poll_message(cx) {
				Poll::Ready(Some(Ok(tokio_postgres::AsyncMessage::Notification(notification)))) => {
					if notification.channel() == channel
						&& !heard(Heard::Notification(notification.payload().to_owned()))
					{
						return Poll::Ready(Outcome::Stopped);
					}
				}
				Poll::Ready(Some(Ok(_))) => {}
				Poll::Ready(Some(Err(failure))) => {
					return Poll::Ready(Outcome::Failed(error(failure)));
				}
				Poll::Ready(None) => {
					return Poll::Ready(Outcome::Failed(DbError::connection(ListenerEnded)));
				}
				Poll::Pending => break,
			}
		}

		if !listening && let Poll::Ready(result) = listen.as_mut().poll(cx) {
			if let Err(failure) = result {
				return Poll::Ready(Outcome::Failed(error(failure)));
			}

			listening = true;

			if !heard(Heard::Listening) {
				return Poll::Ready(Outcome::Stopped);
			}
		}

		Poll::Pending
	})
	.await
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn extract_sslrootcert_strips_only_sslrootcert_param() {
		let (clean, cert) = extract_sslrootcert(
			"postgres://user:pw@db.internal:5432/cloud?sslmode=require&sslrootcert=%2Fetc%2Fca.\
			 crt&application_name=control",
		);
		assert_eq!(
			clean,
			"postgres://user:pw@db.internal:5432/cloud?sslmode=require&application_name=control"
		);
		assert_eq!(cert, Some(std::path::PathBuf::from("/etc/ca.crt")));

		let (clean_only, cert_only) =
			extract_sslrootcert("postgres://user@db:5432/app?sslrootcert=/var/run/ca.pem");
		assert_eq!(clean_only, "postgres://user@db:5432/app");
		assert_eq!(cert_only, Some(std::path::PathBuf::from("/var/run/ca.pem")));

		let (unchanged, none) = extract_sslrootcert("postgres://user@db:5432/app?sslmode=require");
		assert_eq!(unchanged, "postgres://user@db:5432/app?sslmode=require");
		assert_eq!(none, None);
	}

	#[test]
	fn tls_rejects_missing_or_empty_custom_ca_bundle() {
		let missing = tls(Some(std::path::Path::new(
			"/nonexistent/leptoskit-db-ca.pem",
		)));
		assert!(missing.is_err());

		let dir = tempfile::tempdir().expect("tempdir");
		let empty = dir.path().join("empty.pem");
		std::fs::write(&empty, b"not a certificate\n").expect("write");
		assert!(tls(Some(&empty)).is_err());
	}

	#[test]
	fn parse_url_accepts_sslrootcert_query_param() {
		let parsed = parse_url(
			"postgres://app:secret@control-rw.leptoskit-cloud.svc:5432/app?sslmode=require&\
			 sslrootcert=/etc/leptoskit/db-ca/ca.crt",
		)
		.expect("parse_url succeeds");
		assert_eq!(parsed.config.get_ssl_mode(), SslMode::Require);
		assert_eq!(
			parsed.root_cert,
			Some(std::path::PathBuf::from("/etc/leptoskit/db-ca/ca.crt"))
		);
	}

	#[test]
	fn configure_keepalives_sets_expected_tcp_timeouts() {
		let mut parsed =
			parse_url("postgres://app:secret@localhost:5432/app").expect("parse_url succeeds");
		configure_keepalives(&mut parsed.config);
		assert_eq!(
			parsed.config.get_keepalives_idle(),
			std::time::Duration::from_secs(30)
		);
		assert_eq!(
			parsed.config.get_keepalives_interval(),
			Some(std::time::Duration::from_secs(10))
		);
		assert_eq!(parsed.config.get_keepalives_retries(), Some(3));
	}
}
