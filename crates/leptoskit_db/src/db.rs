//! The connection pool, and transactions within it. Needs a driver: the
//! `postgres` or `sqlite` feature.

use std::sync::Arc;
#[cfg(feature = "sqlite")]
use std::sync::Mutex;

use leptoskit_db_schema::Dialect;

use crate::Connection;
use crate::DbError;
use crate::Migration;
use crate::MigrationError;
use crate::PoolOptions;
use crate::Read;
use crate::Result;
use crate::Value;
use crate::live::Hub;
use crate::policy::Access;
use crate::policy::Context;
use crate::sql::Statement;

/// The app's database: a cheap-to-clone handle to a connection pool.
#[derive(Clone)]
pub struct Db {
	pool: Arc<Pool>,
	pub(crate) live: Arc<Hub>,
	access: Access,
	/// Whether every statement runs in a transaction that tells Postgres
	/// who is asking, for its row-level security policies.
	row_security: bool,
	/// How big each pool is, which read replicas' pools copy.
	#[cfg(feature = "postgres")]
	options: PoolOptions,
	/// The read replicas, shared by every handle.
	pub(crate) replicas: Arc<crate::replicas::Replicas>,
	/// The replica this handle reads from, if it reads from one.
	pub(crate) replica: Option<Arc<crate::replicas::Replica>>,
}

enum Pool {
	#[cfg(feature = "postgres")]
	Postgres(crate::postgres::Pool),
	#[cfg(feature = "sqlite")]
	Sqlite(crate::sqlite::Pool),
}

impl Db {
	/// Connects to `postgres://…`, `sqlite://path`, or `sqlite::memory:`.
	pub async fn connect(url: &str) -> Result<Self> {
		Self::connect_with(url, PoolOptions::default()).await
	}

	/// Connects with explicit pool options.
	// `unused_async_trait_impl` also fires on this inherent method, which is
	// not a trait impl; drop it from the list once clippy stops.
	#[expect(
		clippy::unused_async,
		clippy::unused_async_trait_impl,
		reason = "pools open lazily today; the signature stays async so a driver that connects \
		          eagerly isn't a breaking change"
	)]
	pub async fn connect_with(url: &str, options: PoolOptions) -> Result<Self> {
		let live = Arc::new(Hub::new());
		let pool = Pool::open(url, options, &live)?;
		Ok(Self {
			pool: Arc::new(pool),
			live,
			access: Access::default(),
			row_security: false,
			#[cfg(feature = "postgres")]
			options,
			replicas: Arc::default(),
			replica: None,
		})
	}

	/// The same pool, telling Postgres who each statement acts for, so the
	/// row-level security policies that `[db] policies = "rls"` migrations
	/// create filter every statement, raw SQL included. Call it once, right
	/// after connecting, when the migrations were made that way.
	///
	/// Each transaction then begins by setting every registered
	/// [`Setting`](crate::Setting) from the request's context, empty when it
	/// has none, and whether the handle bypasses policies
	/// ([`Db::system`]). Statements outside a transaction each get one.
	///
	/// # Errors
	///
	/// On SQLite, which has no row-level security: there the database layer
	/// alone enforces policies.
	pub fn with_row_security(&self) -> Result<Self> {
		if self.dialect() != Dialect::Postgres {
			return Err(DbError::connection(NoRowSecurity));
		}

		Ok(Self {
			row_security: true,
			..self.clone()
		})
	}

	/// Whether statements tell Postgres who they act for.
	pub fn has_row_security(&self) -> bool {
		self.row_security
	}

	/// The settings each transaction makes, under row-level security.
	#[cfg(feature = "postgres")]
	fn row_settings(&self) -> Result<Option<Vec<(String, String)>>> {
		if !self.row_security {
			return Ok(None);
		}

		Ok(Some(crate::settings::for_access(&self.access)?))
	}

	/// The same pool, acting for a request: policies read `cx`. Build one
	/// per request once its session is known.
	#[must_use]
	pub fn with_context(&self, cx: Context) -> Self {
		Self {
			access: Access::Context(cx),
			..self.clone()
		}
	}

	/// The same pool, bypassing every policy: for migrations, jobs, and
	/// other work no request asked for. Say why: the reason goes into the
	/// audit log with every change the handle makes, and so does the
	/// [`Actor`](crate::Actor) of the request this handle acted for, if any.
	#[must_use]
	pub fn system(&self, reason: &'static str) -> Self {
		Self {
			access: Access::System {
				reason,
				actor: self.access.actor(),
			},
			..self.clone()
		}
	}

	/// The context policies read, unless this handle bypasses them.
	pub fn context(&self) -> Option<&Context> {
		match &self.access {
			Access::Context(cx) => Some(cx),
			Access::System { .. } => None,
		}
	}

	/// Who this handle's changes are recorded as made by.
	pub fn actor(&self) -> Option<crate::Actor> {
		self.access.actor()
	}

	/// The connected database's dialect.
	pub fn dialect(&self) -> Dialect {
		Read::dialect(self)
	}

	/// Runs `work` in a transaction: it commits when `work` returns `Ok`, and
	/// rolls back when it returns `Err` or is dropped part-way, such as when
	/// the request is cancelled.
	///
	/// ```ignore
	/// let post = db.transaction(async |tx| {
	/// 	let post = NewPost { /* … */ }.insert(tx).await?;
	/// 	NewTagging { post_id: post.id, /* … */ }.insert(tx).await?;
	/// 	Ok::<_, DbError>(post)
	/// }).await?;
	/// ```
	pub async fn transaction<T, E>(
		&self,
		work: impl AsyncFnOnce(&Tx) -> std::result::Result<T, E>,
	) -> std::result::Result<T, E>
	where
		E: From<DbError>,
	{
		let tx = self.begin().await?;

		match work(&tx).await {
			Ok(value) => {
				tx.commit().await?;
				Ok(value)
			}
			Err(error) => {
				tx.rollback().await?;
				Err(error)
			}
		}
	}

	/// Starts a transaction to commit or roll back yourself. Prefer
	/// [`Db::transaction`], which can't forget either.
	pub async fn begin(&self) -> Result<Tx> {
		let inner = match &*self.pool {
			#[cfg(feature = "postgres")]
			Pool::Postgres(pool) => {
				let tx = pool.begin().await?;

				if let Some(settings) = self.row_settings()? {
					tx.apply_settings(&settings).await?;
				}

				TxInner::Postgres(tx)
			}
			#[cfg(feature = "sqlite")]
			Pool::Sqlite(pool) => TxInner::Sqlite(pool.begin().await?),
		};

		self.started(inner).await
	}

	/// A transaction that has begun, telling Postgres who acts in it, so
	/// that the change log records the commit's actor.
	async fn started(&self, inner: TxInner) -> Result<Tx> {
		let tx = Tx {
			inner,
			access: self.access.clone(),
			row_security: self.row_security,
			#[cfg(feature = "sqlite")]
			origin: Mutex::new(None),
			#[cfg(feature = "postgres")]
			described: std::sync::atomic::AtomicBool::new(false),
		};

		#[cfg(feature = "postgres")]
		if matches!(tx.inner, TxInner::Postgres(_))
			&& let Some(actor) = tx.access.actor()
		{
			tx.execute(Statement {
				sql: format!(
					"SELECT set_config('{}', $1, true)",
					leptoskit_db_schema::live::ACTOR_SETTING
				),
				args: vec![Value::Text(actor.uuid().to_string())],
			})
			.await?;
			tx.described
				.store(true, std::sync::atomic::Ordering::Relaxed);
		}

		Ok(tx)
	}

	/// Starts a transaction at the strictest isolation level, `SERIALIZABLE`:
	/// it commits only if running it alone, before or after every other
	/// transaction, would have had the same effect. When another transaction
	/// gets in its way, a statement or the commit fails with an error whose
	/// [`DbError::is_contended`] is true, and the whole transaction can run
	/// again. SQLite runs one writer at a time, so its transactions are
	/// serializable already.
	pub async fn begin_serializable(&self) -> Result<Tx> {
		let inner = match &*self.pool {
			#[cfg(feature = "postgres")]
			Pool::Postgres(pool) => TxInner::Postgres(
				pool.begin_with("BEGIN ISOLATION LEVEL SERIALIZABLE")
					.await?,
			),
			#[cfg(feature = "sqlite")]
			Pool::Sqlite(pool) => TxInner::Sqlite(pool.begin().await?),
		};

		self.started(inner).await
	}

	/// Applies every migration this database hasn't had yet, in registry
	/// order, each in its own transaction, and returns their names.
	///
	/// Call it at startup with the migrations the server embedded:
	///
	/// ```ignore
	/// static MIGRATIONS: &[Migration] = leptoskit::db::migrations!("../migrations");
	/// db.migrate(MIGRATIONS).await?;
	/// ```
	///
	/// It stops, changing nothing, if an applied migration's SQL has changed or
	/// the database has one this build doesn't know. On Postgres an advisory
	/// lock keeps servers starting together from migrating twice.
	pub async fn migrate(
		&self,
		migrations: &[Migration],
	) -> std::result::Result<Vec<String>, MigrationError> {
		match &*self.pool {
			#[cfg(feature = "postgres")]
			Pool::Postgres(pool) => pool.migrate(migrations).await,
			#[cfg(feature = "sqlite")]
			Pool::Sqlite(pool) => pool.migrate(migrations.to_vec()).await,
		}
	}

	/// Start from this build's own embedded migrations and schema checkpoint.
	///
	/// With no window configured, this uses ordinary strict migrations. When
	/// the operator sets both `LEPTOSKIT_MIGRATION_WINDOW` (a file path) and
	/// `LEPTOSKIT_MIGRATION_WINDOW_SHA256` (an independent digest), it
	/// validates that window and uses [`Db::migrate_in_window`]. A missing
	/// half, invalid pin, unsupported checkpoint, or out-of-window history
	/// fails startup. It never falls back to ordinary migration after a
	/// window error.
	pub async fn migrate_startup(
		&self,
		migrations: &[Migration],
		snapshot: Option<&str>,
	) -> std::result::Result<Vec<String>, MigrationError> {
		match crate::migration_window::startup_window(migrations, snapshot)? {
			None => self.migrate(migrations).await,
			Some(window) => {
				let snapshot = snapshot.expect("a validated window has this build's schema");
				self.migrate_in_window(migrations, snapshot, &window).await
			}
		}
	}

	/// Apply this build's pending expansions inside an explicit compatibility
	/// window.
	///
	/// Both builds must embed their own schema and opt into this method before
	/// an online rollout. The window must come from the operator's approved
	/// release inputs. An older build can then restart against a newer history
	/// covered by the window without reversing its schema or rewriting
	/// checksums. The baseline must already be installed using
	/// [`Db::migrate`].
	///
	/// PostgreSQL applies all pending steps and their history in one
	/// transaction. Lock waits are limited to five seconds, statements to
	/// thirty seconds, and the whole attempt to sixty seconds. On a timeout
	/// or lost connection, inspect history before retrying: a commit may
	/// have reached the server. SQLite is not supported by this online
	/// protocol. Ordinary migrations and rollback retain their strict
	/// history checks.
	pub async fn migrate_in_window(
		&self,
		migrations: &[Migration],
		snapshot: &str,
		window: &crate::MigrationWindow,
	) -> std::result::Result<Vec<String>, MigrationError> {
		let checked = window.checked(migrations, snapshot)?;

		match &*self.pool {
			#[cfg(feature = "postgres")]
			Pool::Postgres(pool) => pool.migrate_in_window(migrations, &checked).await,
			#[cfg(feature = "sqlite")]
			Pool::Sqlite(_) => {
				let _ = checked;
				Err(crate::MigrationWindowError::UnsupportedDialect.into())
			}
		}
	}

	/// Reverts the newest `steps` migrations, in reverse registry order.
	///
	/// Stop application writers and take a verified backup first. Reverse SQL
	/// can delete data. Every selected migration is preflighted before work
	/// starts; each reverse and its history deletion commit together. A later
	/// failure leaves earlier successful reversals committed.
	pub async fn rollback(
		&self,
		migrations: &[Migration],
		steps: usize,
	) -> std::result::Result<Vec<String>, MigrationError> {
		match &*self.pool {
			#[cfg(feature = "postgres")]
			Pool::Postgres(pool) => pool.rollback(migrations, steps).await,
			#[cfg(feature = "sqlite")]
			Pool::Sqlite(pool) => pool.rollback(migrations.to_vec(), steps).await,
		}
	}

	/// Applies `migration` to a development database without recording it as
	/// a migration, and records `schema`, a `schema.json` snapshot, as the
	/// schema the database now has. For `leptoskit dev`'s push mode: once a
	/// database has pushes, [`Db::migrate`] refuses to apply a migration on
	/// top of them until [`Db::adopt`] turns them into one.
	#[doc(hidden)]
	pub async fn push(
		&self,
		migration: &Migration,
		schema: &str,
	) -> std::result::Result<(), MigrationError> {
		match &*self.pool {
			#[cfg(feature = "postgres")]
			Pool::Postgres(pool) => pool.push(migration, schema).await,
			#[cfg(feature = "sqlite")]
			Pool::Sqlite(pool) => pool.push(migration.clone(), schema.to_string()).await,
		}
	}

	/// Records `migration` as applied without running it, since the
	/// database's pushes already made its changes, and forgets the pushes,
	/// in one transaction. Fails, changing nothing, when there are none.
	#[doc(hidden)]
	pub async fn adopt(&self, migration: &Migration) -> std::result::Result<(), MigrationError> {
		match &*self.pool {
			#[cfg(feature = "postgres")]
			Pool::Postgres(pool) => pool.adopt(migration).await,
			#[cfg(feature = "sqlite")]
			Pool::Sqlite(pool) => pool.adopt(migration.clone()).await,
		}
	}

	/// The `schema.json` snapshot of what pushes left this database with,
	/// when it has pushes no migration records yet.
	#[doc(hidden)]
	pub async fn pushed_schema(&self) -> Result<Option<String>> {
		if !self.has_table(crate::migrate::PUSH_TABLE).await? {
			return Ok(None);
		}

		let rows = self
			.fetch(Statement {
				sql: "SELECT \"schema\" FROM \"_leptoskit_push\"".to_owned(),
				args: Vec::new(),
			})
			.await?;

		Ok(rows
			.into_iter()
			.find_map(|row| match row.into_iter().next() {
				Some(Value::Text(schema)) => Some(schema),
				_ => None,
			}))
	}

	/// Whether the database has a table named `name`, outside any
	/// namespace.
	async fn has_table(&self, name: &str) -> Result<bool> {
		let exists = match self.dialect() {
			Dialect::Postgres => {
				"SELECT count(*) FROM pg_catalog.pg_tables WHERE schemaname = current_schema() AND \
				 tablename = $1"
			}
			Dialect::Sqlite => {
				"SELECT count(*) FROM sqlite_schema WHERE type = 'table' AND name = ?1"
			}
		};

		let rows = self
			.fetch(Statement {
				sql: exists.to_owned(),
				args: vec![Value::Text(name.to_owned())],
			})
			.await?;
		Ok(
			matches!(rows.first().and_then(|row| row.first()), Some(Value::Int(count)) if *count > 0),
		)
	}

	/// The migrations this database has had, in the order they were applied.
	/// Reads only: a database that has never migrated has none.
	pub async fn applied_migrations(&self) -> Result<Vec<String>> {
		if !self.has_table(crate::MIGRATIONS_TABLE).await? {
			return Ok(Vec::new());
		}

		let rows = self
			.fetch(Statement {
				sql: "SELECT \"name\" FROM \"_leptoskit_migrations\" ORDER BY \"applied_at\", \
				      \"name\""
					.to_owned(),
				args: Vec::new(),
			})
			.await?;

		Ok(rows
			.into_iter()
			.filter_map(|row| match row.into_iter().next() {
				Some(Value::Text(name)) => Some(name),
				_ => None,
			})
			.collect())
	}

	/// How big the pool is.
	#[cfg(feature = "postgres")]
	pub(crate) fn pool_options(&self) -> PoolOptions {
		self.options
	}

	/// The primary's Postgres pool.
	#[cfg(feature = "postgres")]
	pub(crate) fn postgres_pool(&self) -> Option<&crate::postgres::Pool> {
		match &*self.pool {
			Pool::Postgres(pool) => Some(pool),
			#[cfg(feature = "sqlite")]
			Pool::Sqlite(_) => None,
		}
	}

	/// The Postgres URL the pool connects to, which the connection that
	/// listens for live changes uses too.
	#[cfg(feature = "postgres")]
	pub(crate) fn postgres_url(&self) -> Option<&str> {
		match &*self.pool {
			Pool::Postgres(pool) => Some(pool.url()),
			#[cfg(feature = "sqlite")]
			Pool::Sqlite(_) => None,
		}
	}

	/// On SQLite, starts watching the file for other processes' commits, so
	/// live readers hear of them too.
	#[cfg(feature = "sqlite")]
	pub(crate) fn watch_other_processes(&self) {
		match &*self.pool {
			#[cfg(feature = "postgres")]
			Pool::Postgres(_) => {}
			Pool::Sqlite(pool) => pool.watch_other_processes(),
		}
	}

	/// Runs SQL that may hold several statements, such as a migration, outside
	/// any transaction.
	#[doc(hidden)]
	pub async fn run_script(&self, sql: &str) -> Result<()> {
		match &*self.pool {
			#[cfg(feature = "postgres")]
			Pool::Postgres(pool) => pool.script(sql).await,
			#[cfg(feature = "sqlite")]
			Pool::Sqlite(pool) => pool.script(sql.to_string()).await,
		}
	}

	/// Attempts to acquire a non-blocking session-scoped advisory lock for
	/// `key`.
	///
	/// On Postgres this opens a dedicated connection outside the pool and calls
	/// `pg_try_advisory_lock($1)`; dropping the returned [`AdvisoryLock`]
	/// closes that session and releases the lock immediately (including if the
	/// process crashes). On SQLite, which is single-process, this always
	/// succeeds.
	#[cfg_attr(
		not(feature = "postgres"),
		allow(
			clippy::unused_async,
			reason = "only Postgres awaits a session connection"
		)
	)]
	pub async fn try_advisory_lock(&self, key: i64) -> Result<Option<AdvisoryLock>> {
		match &*self.pool {
			#[cfg(feature = "postgres")]
			Pool::Postgres(pool) => Ok(crate::postgres::try_advisory_lock(pool.url(), key)
				.await?
				.map(|client| AdvisoryLock {
					inner: AdvisoryLockInner::Postgres(client),
				})),
			#[cfg(feature = "sqlite")]
			Pool::Sqlite(_) => {
				let _ = key;
				Ok(Some(AdvisoryLock {
					inner: AdvisoryLockInner::Sqlite,
				}))
			}
		}
	}

	/// Sends a notification `payload` on Postgres channel `channel` via
	/// `SELECT pg_notify($1, $2)`. On SQLite this validates `channel` and
	/// returns `Ok(())` as a no-op.
	///
	/// # Errors
	///
	/// [`DbError::Query`] when `channel` is not 1..=63 ASCII alphanumeric or
	/// `_` characters, or when Postgres fails.
	#[cfg_attr(
		not(feature = "postgres"),
		allow(clippy::unused_async, reason = "only Postgres executes pg_notify")
	)]
	pub async fn notify_channel(&self, channel: &str, payload: &str) -> Result<()> {
		validate_channel(channel)?;

		match &*self.pool {
			#[cfg(feature = "postgres")]
			Pool::Postgres(pool) => pool.notify_channel(channel, payload).await,
			#[cfg(feature = "sqlite")]
			Pool::Sqlite(_) => {
				let _ = payload;
				Ok(())
			}
		}
	}

	/// Opens a dedicated Postgres connection listening on `channel` and invokes
	/// `on_notify` with each notification's payload. Reconnects with
	/// exponential backoff if the connection drops, and waits until the initial
	/// `LISTEN` has taken effect before returning `Ok(Some(ChannelListener))`
	/// so callers never miss notifications immediately after startup.
	///
	/// Dropping the returned [`ChannelListener`] stops the listener task and
	/// closes the dedicated connection. On SQLite this validates `channel` and
	/// returns `Ok(None)`.
	///
	/// # Errors
	///
	/// [`DbError::Query`] when `channel` is not 1..=63 ASCII alphanumeric or
	/// `_` characters, or [`DbError::Connection`] when the initial Postgres
	/// connection or `LISTEN` fails.
	#[cfg_attr(
		not(feature = "postgres"),
		allow(
			clippy::unused_async,
			reason = "only Postgres opens a listening connection"
		)
	)]
	pub async fn listen_channel(
		&self,
		channel: &str,
		on_notify: impl Fn(String) + Send + Sync + 'static,
	) -> Result<Option<ChannelListener>> {
		validate_channel(channel)?;

		match &*self.pool {
			#[cfg(feature = "postgres")]
			Pool::Postgres(pool) => {
				let inner = crate::postgres::ChannelListener::start(
					pool.url(),
					channel.to_owned(),
					Arc::new(on_notify),
				)
				.await?;
				Ok(Some(ChannelListener { _inner: inner }))
			}
			#[cfg(feature = "sqlite")]
			Pool::Sqlite(_) => {
				let _ = on_notify;
				Ok(None)
			}
		}
	}
}

/// Validates a Postgres `LISTEN`/`NOTIFY` channel name: 1..=63 ASCII
/// alphanumeric or `_` characters.
fn validate_channel(channel: &str) -> Result<()> {
	let valid = (1..=63).contains(&channel.len())
		&& channel
			.bytes()
			.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');

	if valid {
		Ok(())
	} else {
		Err(DbError::query(InvalidChannel(channel.to_owned())))
	}
}

/// A dedicated Postgres `LISTEN` connection returned by [`Db::listen_channel`].
/// Dropping this value closes the listening connection and stops the
/// background listener task.
#[must_use = "dropping a ChannelListener stops listening immediately"]
pub struct ChannelListener {
	#[cfg(feature = "postgres")]
	_inner: crate::postgres::ChannelListener,
	#[cfg(not(feature = "postgres"))]
	_private: (),
}

impl std::fmt::Debug for ChannelListener {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter.write_str("ChannelListener(..)")
	}
}

/// A held session-scoped advisory lock returned by [`Db::try_advisory_lock`].
/// Dropping this value releases the lock.
#[must_use = "dropping an AdvisoryLock releases the lock immediately"]
pub struct AdvisoryLock {
	inner: AdvisoryLockInner,
}

enum AdvisoryLockInner {
	#[cfg(feature = "postgres")]
	Postgres(tokio_postgres::Client),
	#[cfg(feature = "sqlite")]
	Sqlite,
}

impl std::fmt::Debug for AdvisoryLock {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter.write_str("AdvisoryLock(..)")
	}
}

impl AdvisoryLock {
	/// Whether the underlying database session holding this lock has closed.
	#[must_use]
	pub fn is_closed(&self) -> bool {
		match &self.inner {
			#[cfg(feature = "postgres")]
			AdvisoryLockInner::Postgres(client) => client.is_closed(),
			#[cfg(feature = "sqlite")]
			AdvisoryLockInner::Sqlite => false,
		}
	}
}

impl Pool {
	#[cfg_attr(
		not(feature = "sqlite"),
		expect(unused_variables, reason = "SQLite's pool wakes live readers itself")
	)]
	fn open(url: &str, options: PoolOptions, live: &Arc<Hub>) -> Result<Self> {
		#[cfg(feature = "postgres")]
		if url.starts_with("postgres://") || url.starts_with("postgresql://") {
			return crate::postgres::Pool::connect(url, options).map(Self::Postgres);
		}

		#[cfg(feature = "sqlite")]
		if url.starts_with("sqlite:") {
			return crate::sqlite::Pool::open(url, options, Arc::clone(live)).map(Self::Sqlite);
		}

		let scheme = url.split(':').next().unwrap_or_default().to_string();
		Err(DbError::connection(UnsupportedUrl(scheme)))
	}
}

/// Row-level security asked of a database without it.
#[derive(Debug, thiserror::Error)]
#[error(
	"only Postgres has row-level security; on SQLite the database layer alone enforces policies"
)]
struct NoRowSecurity;

/// A request's transaction under row-level security asked to act as the
/// system.
#[derive(Debug, thiserror::Error)]
#[error(
	"under row-level security, Postgres filters a request's transaction as the request; do the \
	 system's part in a transaction of `Db::system`'s"
)]
struct RowSecurityTransaction;

/// A URL for a database this build can't reach.
#[derive(Debug, thiserror::Error)]
#[error(
	"`{0}:` isn't a database this build can connect to; enable the `postgres` or `sqlite` \
	 feature, and use a `postgres://`, `sqlite://`, or `sqlite::memory:` URL"
)]
struct UnsupportedUrl(String);

/// A Postgres `LISTEN`/`NOTIFY` channel name wasn't a valid identifier.
#[derive(Debug, thiserror::Error)]
#[error("`{0}` isn't a valid channel name: expected 1..=63 ASCII alphanumeric or `_` characters")]
struct InvalidChannel(String);

impl Read for Db {
	fn access(&self) -> &Access {
		&self.access
	}

	fn row_security(&self) -> bool {
		self.row_security
	}

	fn dialect(&self) -> Dialect {
		match &*self.pool {
			#[cfg(feature = "postgres")]
			Pool::Postgres(_) => Dialect::Postgres,
			#[cfg(feature = "sqlite")]
			Pool::Sqlite(_) => Dialect::Sqlite,
		}
	}

	async fn fetch(&self, statement: Statement) -> Result<Vec<Vec<Value>>> {
		// Only a `SELECT` goes to a replica: an insert that returns its row
		// reads too, and a standby refuses it.
		if let Some(replica) = &self.replica
			&& crate::replicas::reads_only(&statement.sql)
		{
			#[cfg(feature = "postgres")]
			let settings = self.row_settings()?;
			#[cfg(not(feature = "postgres"))]
			let settings = None;

			return replica.fetch(settings, statement).await;
		}

		match &*self.pool {
			#[cfg(feature = "postgres")]
			Pool::Postgres(pool) => match self.row_settings()? {
				Some(settings) => pool.fetch_secured(&settings, statement).await,
				None => pool.fetch(statement).await,
			},

			#[cfg(feature = "sqlite")]
			Pool::Sqlite(pool) => pool.fetch(statement).await,
		}
	}
}

impl Connection for Db {
	async fn execute(&self, statement: Statement) -> Result<u64> {
		match &*self.pool {
			#[cfg(feature = "postgres")]
			Pool::Postgres(pool) => match self.row_settings()? {
				Some(settings) => pool.execute_secured(&settings, statement).await,
				None => pool.execute(statement).await,
			},

			#[cfg(feature = "sqlite")]
			Pool::Sqlite(pool) => pool.execute(statement).await,
		}
	}

	async fn begin_unless_in_transaction(&self) -> Result<Option<Tx>> {
		self.begin().await.map(Some)
	}
}

/// A transaction. Queries through it see each other's writes, and nothing
/// is visible to anyone else until it commits.
pub struct Tx {
	inner: TxInner,
	access: Access,
	row_security: bool,
	/// SQLite: what the change log records the commit as made by, which
	/// Postgres keeps as a setting.
	#[cfg(feature = "sqlite")]
	origin: Mutex<Option<String>>,
	/// Postgres: whether the transaction said who acts in it or what made
	/// it, which replication capture learns from a message at commit.
	#[cfg(feature = "postgres")]
	described: std::sync::atomic::AtomicBool,
}

enum TxInner {
	#[cfg(feature = "postgres")]
	Postgres(crate::postgres::Transaction),
	#[cfg(feature = "sqlite")]
	Sqlite(crate::sqlite::Transaction),
}

impl Tx {
	/// Makes every write permanent. When it wrote a live table, the commit
	/// takes the next version of the change log, and live subscribers hear
	/// of it.
	pub async fn commit(self) -> Result<()> {
		match self.inner {
			#[cfg(feature = "postgres")]
			// Replication capture can't read the transaction's settings, so
			// a transaction that made them says them again in the log.
			TxInner::Postgres(tx) if self.described.load(std::sync::atomic::Ordering::Relaxed) => {
				tx.finish(&format!("{}; COMMIT", crate::live::describe_commit()))
					.await
			}

			#[cfg(feature = "postgres")]
			TxInner::Postgres(tx) => tx.finish("COMMIT").await,
			#[cfg(feature = "sqlite")]
			TxInner::Sqlite(tx) => {
				let origin = self
					.origin
					.into_inner()
					.unwrap_or_else(std::sync::PoisonError::into_inner);
				tx.commit(self.access.actor().map(|actor| actor.uuid()), origin)
					.await
					.map(drop)
			}
		}
	}

	/// [`Tx::commit`], returning the change log version the commit took:
	/// the version a live subscriber has to reach to see this
	/// transaction's writes. `None` when it wrote no live table.
	///
	/// With replication capture (`[db] live_capture = "replication"`), a
	/// commit gets its version a moment after it happens, so this waits for
	/// the capturing server to record it, for up to five seconds; `None`
	/// then also means nothing captured it in time.
	///
	/// ```ignore
	/// let tx = db.begin().await?;
	/// NewMessage { body }.insert(&tx).await?;
	/// let version = tx.commit_version().await?; // Some(42)
	/// ```
	pub async fn commit_version(self) -> Result<Option<i64>> {
		match self.inner {
			#[cfg(feature = "postgres")]
			TxInner::Postgres(tx) => {
				tx.commit_version(self.described.load(std::sync::atomic::Ordering::Relaxed))
					.await
			}
			#[cfg(feature = "sqlite")]
			TxInner::Sqlite(tx) => {
				let origin = self
					.origin
					.into_inner()
					.unwrap_or_else(std::sync::PoisonError::into_inner);
				tx.commit(self.access.actor().map(|actor| actor.uuid()), origin)
					.await
			}
		}
	}

	/// Records what made this transaction's writes in the change log, such
	/// as the name of the operation that runs it. Without one, the commit's
	/// origin is `sql`.
	pub async fn set_origin(&self, origin: &str) -> Result<()> {
		match &self.inner {
			#[cfg(feature = "postgres")]
			TxInner::Postgres(tx) => {
				tx.execute(Statement {
					sql: format!(
						"SELECT set_config('{}', $1, true)",
						leptoskit_db_schema::live::ORIGIN_SETTING
					),
					args: vec![Value::Text(origin.to_string())],
				})
				.await?;
				self.described
					.store(true, std::sync::atomic::Ordering::Relaxed);
				Ok(())
			}
			#[cfg(feature = "sqlite")]
			TxInner::Sqlite(_) => {
				*self
					.origin
					.lock()
					.unwrap_or_else(std::sync::PoisonError::into_inner) = Some(origin.to_string());
				Ok(())
			}
		}
	}

	/// Discards every write.
	pub async fn rollback(self) -> Result<()> {
		match self.inner {
			#[cfg(feature = "postgres")]
			TxInner::Postgres(tx) => tx.finish("ROLLBACK").await,
			#[cfg(feature = "sqlite")]
			TxInner::Sqlite(tx) => tx.rollback().await,
		}
	}
}

impl Tx {
	/// The connected database's dialect.
	pub fn dialect(&self) -> Dialect {
		Read::dialect(self)
	}

	/// The same transaction, bypassing every policy for what runs through
	/// the handle this returns, as [`Db::system`] does for the pool: for the
	/// part of a request's work its caller may not do directly, such as
	/// reading or changing another pack's rows that the app's own checks
	/// have already allowed. What runs through it commits or rolls back
	/// with the rest of the transaction. Say why: the reason goes into the
	/// audit log with every change it makes, and so does the request's
	/// [`Actor`](crate::Actor).
	///
	/// # Errors
	///
	/// Under [row-level security](Db::with_row_security), where Postgres
	/// itself filters the transaction's statements as the request: use a
	/// transaction of [`Db::system`]'s instead.
	pub fn system(&self, reason: &'static str) -> Result<SystemTx<'_>> {
		if self.row_security {
			return Err(DbError::connection(RowSecurityTransaction));
		}

		Ok(SystemTx {
			tx: self,
			access: Access::System {
				reason,
				actor: self.access.actor(),
			},
		})
	}
}

/// A transaction acting as the system for part of a request's work, from
/// [`Tx::system`]. Reads and writes take it as they take the [`Tx`].
pub struct SystemTx<'a> {
	tx: &'a Tx,
	access: Access,
}

impl std::fmt::Debug for SystemTx<'_> {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("SystemTx")
			.field("access", &self.access)
			.finish_non_exhaustive()
	}
}

impl Read for SystemTx<'_> {
	fn access(&self) -> &Access {
		&self.access
	}

	fn dialect(&self) -> Dialect {
		Read::dialect(self.tx)
	}

	fn fetch(&self, statement: Statement) -> impl Future<Output = Result<Vec<Vec<Value>>>> + Send {
		Read::fetch(self.tx, statement)
	}
}

impl Connection for SystemTx<'_> {
	fn execute(&self, statement: Statement) -> impl Future<Output = Result<u64>> + Send {
		Connection::execute(self.tx, statement)
	}

	fn begin_unless_in_transaction(&self) -> impl Future<Output = Result<Option<Tx>>> + Send {
		std::future::ready(Ok(None))
	}
}

impl Read for Tx {
	fn access(&self) -> &Access {
		&self.access
	}

	fn row_security(&self) -> bool {
		self.row_security
	}

	fn dialect(&self) -> Dialect {
		match &self.inner {
			#[cfg(feature = "postgres")]
			TxInner::Postgres(_) => Dialect::Postgres,
			#[cfg(feature = "sqlite")]
			TxInner::Sqlite(_) => Dialect::Sqlite,
		}
	}

	async fn fetch(&self, statement: Statement) -> Result<Vec<Vec<Value>>> {
		match &self.inner {
			#[cfg(feature = "postgres")]
			TxInner::Postgres(tx) => tx.fetch(statement).await,
			#[cfg(feature = "sqlite")]
			TxInner::Sqlite(tx) => tx.fetch(statement).await,
		}
	}
}

impl Connection for Tx {
	async fn execute(&self, statement: Statement) -> Result<u64> {
		match &self.inner {
			#[cfg(feature = "postgres")]
			TxInner::Postgres(tx) => tx.execute(statement).await,
			#[cfg(feature = "sqlite")]
			TxInner::Sqlite(tx) => tx.execute(statement).await,
		}
	}

	fn begin_unless_in_transaction(&self) -> impl Future<Output = Result<Option<Tx>>> + Send {
		std::future::ready(Ok(None))
	}
}
