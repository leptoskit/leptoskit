//! The ingest queue and the batch writer.
//!
//! Every request's rows go into one bounded queue. One task drains it in
//! batches and writes each batch in one transaction, then answers every
//! request whose rows were in it. Many requests share each commit, so the
//! database sees a few large transactions rather than many small ones,
//! while every `200` still means the rows are stored ("group commit").
//!
//! The queue counts rows and estimated payload bytes through the end of
//! each write, including after a queued acknowledgement. When it's full,
//! [`Ingest::submit`] fails at once and the request answers `503`.

use std::collections::HashMap;
use std::collections::HashSet;
use std::fmt::Write as _;
use std::sync::Arc;
use std::sync::Weak;
use std::time::Duration;

use leptoskit_db::Connection as _;
use leptoskit_db::Db;
use leptoskit_db::Dialect;
use leptoskit_db::Read as _;
use leptoskit_db::Statement;
use leptoskit_db::Timestamp;
use leptoskit_db::Value;
use tokio::sync::OwnedSemaphorePermit;
use tokio::sync::Semaphore;
use tokio::sync::mpsc;
use tokio::sync::oneshot;
use tokio::time::Instant;
use uuid::Uuid;

use super::accept::Accepted;
use super::accept::ContextRow;
use super::accept::Row;
use super::crash_store;
use super::groups;
use super::limits::Limiter;
use super::limits::Rate;
use super::managed;
use super::managed::storage;
use super::managed::storage::Storage;
use super::managed::storage::Table;
use super::persons;
use super::sessions;
use super::tail::Tail;

/// How the queue and the writer are sized.
#[derive(Clone, Copy, Debug)]
pub struct IngestConfig {
	/// Logical bytes for one managed project's usage data (default 256 MiB).
	/// Zero refuses all usage writes. Self-hosted services ignore this field.
	pub managed_usage_storage_bytes: u64,
	/// The most rows waiting to be written.
	pub queue_rows: usize,
	/// The most bytes waiting to be written, roughly.
	pub queue_bytes: usize,
	/// The most rows the writer puts in one transaction.
	pub batch_rows: usize,
	/// How long the writer waits for more rows before writing what it has.
	pub batch_wait: Duration,
	/// Each `distinct_id`'s rate limit, or `None` for none.
	pub per_distinct_id: Option<Rate>,
	/// When a request is answered.
	pub ack: Ack,
	/// Who gets a person profile: identified ids and person-property
	/// entries by default, as `PostHog`'s `person_profiles` is (§8).
	pub person_profiles: persons::PersonProfiles,
	/// The least time between two bumps of `ingest_ticks`, in seconds,
	/// which is how often live insights re-run (§10). Default 10.
	pub refresh_seconds: u64,
	/// Which crash reports are taken, and how long they're kept.
	pub crashes: crash_store::Config,
}

/// When a request that sent events is answered.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Ack {
	/// Once its events are committed: every answer means they're stored.
	#[default]
	Committed,
	/// Self-hosted writers reply immediately with the number queued.
	/// Managed writers first stage the batch to check storage. Policy changes
	/// and commit failures can still discard it after the acknowledgement.
	Queued,
}

impl Ack {
	/// `"queued"` or `"committed"`, as `LEPTOSKIT_ANALYTICS_ACK` holds it.
	pub fn parse(value: &str) -> Option<Self> {
		match value.trim() {
			"committed" => Some(Self::Committed),
			"queued" => Some(Self::Queued),
			_ => None,
		}
	}
}

impl Default for IngestConfig {
	fn default() -> Self {
		Self {
			managed_usage_storage_bytes: 256 << 20,
			queue_rows: 50_000,
			queue_bytes: 64 << 20,
			batch_rows: 2_000,
			batch_wait: Duration::from_millis(50),
			per_distinct_id: Some(Rate::PER_DISTINCT_ID),
			ack: Ack::Committed,
			person_profiles: persons::PersonProfiles::IdentifiedOnly,
			refresh_seconds: 10,
			crashes: crash_store::Config::default(),
		}
	}
}

/// What a request's rows came to once written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Committed {
	/// Rows written now.
	pub stored: u32,
	/// Rows already written by an earlier attempt, so not written again.
	pub duplicates: u32,
	/// Rows dropped by a visitor or managed collector rate limit.
	pub rate_limited: u32,
}

/// Why rows weren't written.
#[derive(Clone, Debug)]
pub enum IngestError {
	/// The project has no room for this usage write.
	StorageFull,
	/// The queue is full: try again later.
	Full,
	/// The writer has stopped.
	Closed,
	/// The transaction failed: nothing in it was written.
	Database(String),
}

impl std::fmt::Display for IngestError {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		match self {
			Self::StorageFull => f.write_str(storage::FULL),
			Self::Full => f.write_str("the ingest queue is full"),
			Self::Closed => f.write_str("the batch writer has stopped"),
			Self::Database(error) => write!(f, "writing the batch failed: {error}"),
		}
	}
}

impl std::error::Error for IngestError {}

impl From<leptoskit_db::DbError> for IngestError {
	fn from(error: leptoskit_db::DbError) -> Self {
		if storage::is_full(&error) {
			Self::StorageFull
		} else {
			Self::Database(error.to_string())
		}
	}
}

impl From<String> for IngestError {
	fn from(message: String) -> Self {
		Self::Database(message)
	}
}

type Reply = oneshot::Sender<Result<Committed, IngestError>>;
type Pending = (Submission, Reply);

struct Submission {
	admission: Option<managed::Admission>,
	rows: Vec<Row>,
	contexts: Vec<ContextRow>,
	warnings: Vec<Warning>,
	received_at: Timestamp,
	_rows_permit: OwnedSemaphorePermit,
	_bytes_permit: OwnedSemaphorePermit,
	_process_permit: Option<OwnedSemaphorePermit>,
}

/// A warning row for `ingestion_warnings`.
#[derive(Clone, Debug)]
pub struct Warning {
	pub reason: String,
	pub count: u32,
	pub detail: String,
}

/// The handle requests submit rows through. Cloning it is cheap.
#[derive(Clone)]
pub struct Ingest {
	queue: mpsc::UnboundedSender<Pending>,
	rows: Arc<Semaphore>,
	bytes: Arc<Semaphore>,
	config: IngestConfig,
	managed_queue: Option<Arc<Semaphore>>,
	limiter: Option<Arc<Limiter>>,
	/// The last events stored, for the `live_events` stream.
	tail: Arc<Tail>,
}

/// The hourly task must not keep an ingest queue or its caches alive.
pub(super) struct ManagedCaches {
	tail: Weak<Tail>,
	pub(super) limiter: Weak<Limiter>,
}

impl ManagedCaches {
	/// Expire local buckets before any fallible policy or database work.
	pub(super) fn tick(&self, now: std::time::Instant) -> Option<Arc<Tail>> {
		let tail = self.tail.upgrade()?;
		if let Some(limiter) = self.limiter.upgrade() {
			limiter.expire_idle(now);
		}
		Some(tail)
	}
}

const MANAGED_QUEUE_BYTES: usize = 4 * 1024 * 1024;

/// The managed cap fits in a semaphore even on 32-bit hosts. Keep the
/// original KiB units for potentially much larger self-hosted queues.
fn byte_permits(bytes: usize, managed: bool) -> usize {
	if managed { bytes } else { bytes.div_ceil(1024) }
}

impl Ingest {
	/// Starts the batch writer on `db`, on the current Tokio runtime.
	pub fn start(db: Db, config: IngestConfig) -> Self {
		Self::start_writer(db, config, false)
	}

	pub(super) fn start_writer(db: Db, config: IngestConfig, managed: bool) -> Self {
		Self::with_budgets(db, config, managed.then(|| &*managed::PROCESS))
	}

	pub(super) fn with_budgets(
		db: Db,
		mut config: IngestConfig,
		budgets: Option<&managed::Budgets>,
	) -> Self {
		let managed = budgets.is_some();
		let limiter = if managed {
			config.person_profiles = persons::PersonProfiles::Never;
			config.queue_bytes = config.queue_bytes.min(MANAGED_QUEUE_BYTES);
			Some(Limiter::managed(config.per_distinct_id))
		} else {
			config.per_distinct_id.map(Limiter::new)
		};

		let (queue, receiver) = mpsc::unbounded_channel();
		let tail = Arc::new(match budgets {
			Some(budgets) => Tail::managed(Arc::clone(&budgets.tail)),
			None => Tail::new(),
		});

		tokio::spawn(write_batches(
			db,
			receiver,
			config,
			Arc::clone(&tail),
			managed,
		));
		Self {
			queue,
			rows: Arc::new(Semaphore::new(config.queue_rows)),
			bytes: Arc::new(Semaphore::new(byte_permits(config.queue_bytes, managed))),
			config,
			managed_queue: budgets.map(|budgets| Arc::clone(&budgets.queue)),
			limiter: limiter.map(Arc::new),
			tail,
		}
	}

	/// The last events stored, for the `live_events` stream.
	#[must_use]
	pub fn tail(&self) -> Arc<Tail> {
		Arc::clone(&self.tail)
	}

	pub(super) fn managed_caches(&self) -> ManagedCaches {
		ManagedCaches {
			tail: Arc::downgrade(&self.tail),
			limiter: self.limiter.as_ref().map_or_else(Weak::new, Arc::downgrade),
		}
	}

	/// Queues `accepted` and waits until it's written. Refused entries and
	/// clamped clocks are written as warnings in the same transaction.
	///
	/// # Errors
	///
	/// [`IngestError::Full`] at once when the queue has no room, and the
	/// others when the write fails.
	pub async fn submit(
		&self,
		accepted: Accepted,
		received_at: Timestamp,
	) -> Result<Committed, IngestError> {
		self.submit_with(accepted, received_at, None).await
	}

	fn warnings(&self, accepted: &Accepted, rate_limited: u32) -> Vec<Warning> {
		let mut warnings = Vec::new();

		if rate_limited > 0 {
			let detail = if self.managed_queue.is_some() {
				"events exceeded a visitor or collector rate limit"
			} else {
				"a distinct id sent more than its rate limit"
			};

			warnings.push(Warning {
				reason: "rate_limited".into(),
				count: rate_limited,
				detail: detail.into(),
			});
		}

		if !accepted.refused.is_empty() {
			warnings.push(Warning {
				reason: "invalid".into(),
				count: accepted.refused.len() as u32,
				detail: accepted.refused[0].reason.clone(),
			});
		}

		if accepted.clamped > 0 {
			warnings.push(Warning {
				reason: "clock_clamped".into(),
				count: accepted.clamped,
				detail: "the client's clock was more than 23 hours ahead".into(),
			});
		}

		warnings
	}

	/// Managed submissions carry the original admission through queueing and batching.
	pub(super) async fn submit_with(
		&self,
		mut accepted: Accepted,
		received_at: Timestamp,
		admission: Option<&managed::Admission>,
	) -> Result<Committed, IngestError> {
		let rate_limited = self.limiter.as_ref().map_or(0, |limiter| {
			limiter.admit(&mut accepted.rows, std::time::Instant::now())
		});
		let finish = |committed: Committed| Committed {
			rate_limited,
			..committed
		};

		let managed = self.managed_queue.is_some();

		// Fully rejected managed batches must not create a stream of warning writes.
		if managed && accepted.rows.is_empty() {
			return Ok(finish(Committed::default()));
		}

		if managed && (rate_limited > 0 || !accepted.refused.is_empty()) {
			let used: HashSet<_> = accepted.rows.iter().map(|row| row.context_id).collect();
			accepted
				.contexts
				.retain(|context| used.contains(&context.id));
			// The queue accounts for retained rows, not the original batch.
			accepted.rows.shrink_to_fit();
			accepted.contexts.shrink_to_fit();
		}

		let warnings = self.warnings(&accepted, rate_limited);

		if accepted.rows.is_empty() && warnings.is_empty() {
			return Ok(Committed::default());
		}

		let rows = u32::try_from(accepted.rows.len().max(1)).unwrap_or(u32::MAX);
		let bytes =
			u32::try_from(byte_permits(accepted.bytes(), managed).max(1)).unwrap_or(u32::MAX);

		if rows as usize > self.config.queue_rows
			|| bytes as usize > byte_permits(self.config.queue_bytes, managed)
		{
			return Err(IngestError::Full);
		}

		let rows_permit = Arc::clone(&self.rows)
			.try_acquire_many_owned(rows)
			.map_err(|_| IngestError::Full)?;
		let bytes_permit = Arc::clone(&self.bytes)
			.try_acquire_many_owned(bytes)
			.map_err(|_| IngestError::Full)?;
		let process_permit = self
			.managed_queue
			.as_ref()
			.map(|queue| Arc::clone(queue).try_acquire_many_owned(bytes))
			.transpose()
			.map_err(|_| IngestError::Full)?;

		let (done, wait) = oneshot::channel();
		let queued = accepted.rows.len() as u32;
		let submission = Submission {
			admission: admission.cloned(),
			rows: accepted.rows,
			contexts: accepted.contexts,
			warnings,
			received_at,
			_rows_permit: rows_permit,
			_bytes_permit: bytes_permit,
			_process_permit: process_permit,
		};
		self.queue
			.send((submission, done))
			.map_err(|_| IngestError::Closed)?;

		if !managed && self.config.ack == Ack::Queued {
			// The writer still commits them; nobody waits to hear it.
			drop(wait);
			return Ok(finish(Committed {
				stored: queued,
				..Committed::default()
			}));
		}

		match wait.await {
			Ok(Ok(committed)) => Ok(finish(committed)),
			Ok(Err(error)) => Err(error),
			Err(_) => Err(IngestError::Closed),
		}
	}

	/// How many rows are waiting to be written.
	pub fn queued_rows(&self) -> usize {
		self.config.queue_rows - self.rows.available_permits()
	}
}

/// Keep adjacent generations in separate transactions. A refused batch
/// must not discard a fresh request admitted after reactivation.
async fn next_batch(
	receiver: &mut mpsc::UnboundedReceiver<Pending>,
	config: &IngestConfig,
	carry: &mut Option<Pending>,
) -> Option<(Vec<Submission>, Vec<Reply>)> {
	let (first, reply) = match carry.take() {
		Some(first) => first,
		None => receiver.recv().await?,
	};

	let policy = first.admission.as_ref().map(|a| a.policy);
	let mut rows = first.rows.len();
	let mut submissions = vec![first];
	let mut replies = vec![reply];
	let deadline = Instant::now() + config.batch_wait;

	while rows < config.batch_rows
		&& let Ok(Some((submission, reply))) =
			tokio::time::timeout_at(deadline, receiver.recv()).await
	{
		if submission.admission.as_ref().map(|a| a.policy) != policy {
			*carry = Some((submission, reply));
			break;
		}

		rows += submission.rows.len();
		submissions.push(submission);
		replies.push(reply);
	}

	Some((submissions, replies))
}

async fn write_batches(
	db: Db,
	mut receiver: mpsc::UnboundedReceiver<Pending>,
	config: IngestConfig,
	tail: Arc<Tail>,
	managed: bool,
) {
	// The last `ingest_ticks` bump: the writer is one task per process, so
	// its own memory is the clock the refresh window needs.
	let mut last_tick: Option<Timestamp> = None;

	let mut carry = None;

	while let Some((mut submissions, mut replies)) =
		next_batch(&mut receiver, &config, &mut carry).await
	{
		match write(&db, &mut submissions, &config, managed, &tail, &mut replies).await {
			Ok(stored) => {
				let stored_total: u32 = stored.iter().map(|committed| committed.stored).sum();

				if stored_total > 0 {
					let now = leptoskit_db::now();
					let due = last_tick.is_none_or(|last| {
						now - last
							>= chrono::TimeDelta::seconds(config.refresh_seconds.max(1) as i64)
					});

					if due {
						bump_tick(
							&db,
							now,
							i64::from(stored_total),
							submissions[0].admission.as_ref(),
						)
						.await;
						last_tick = Some(now);
					}
				}

				for (reply, committed) in replies.into_iter().zip(stored) {
					let _ = reply.send(Ok(committed));
				}
			}
			Err(error) => {
				for reply in replies {
					let _ = reply.send(Err(error.clone()));
				}
			}
		}
	}
}

/// Bumps the one `ingest_ticks` row, in its own transaction, so the live
/// layer re-runs the insight queries that read it (§10). A failed bump
/// costs the next batch's watchers one window, nothing more, so it's
/// logged and dropped rather than fail the commit that already happened.
async fn bump_tick(db: &Db, at: Timestamp, events: i64, admission: Option<&managed::Admission>) {
	let dialect = db.dialect();

	let statement = match dialect {
		Dialect::Postgres => Statement::new(
			"INSERT INTO \"ingest_ticks\" (\"id\", \"at\", \"events\") VALUES ($1, $2, $3) ON \
				 CONFLICT (\"id\") DO UPDATE SET \"at\" = excluded.\"at\", \"events\" = \
				 excluded.\"events\"",
			vec![Value::Int(1), Value::Timestamp(at), Value::Int(events)],
		),
		Dialect::Sqlite => Statement::new(
			"INSERT INTO \"ingest_ticks\" (\"id\", \"at\", \"events\") VALUES (?1, ?2, ?3) ON \
				 CONFLICT (\"id\") DO UPDATE SET \"at\" = excluded.\"at\", \"events\" = \
				 excluded.\"events\"",
			vec![Value::Int(1), Value::Timestamp(at), Value::Int(events)],
		),
	};

	let result = async {
		if admission.is_some() {
			let tx = db.begin().await?;
			tx.execute(statement).await?;
			managed::commit(tx, admission).await
		} else {
			db.execute(statement).await.map(|_| ())
		}
	}
	.await;

	if let Err(error) = result {
		eprintln!("bumping ingest_ticks failed: {error}");
	}
}

/// Rows per `INSERT`, which keeps every statement well under SQLite's and
/// Postgres's limits on bound values.
pub(super) const ROWS_PER_STATEMENT: usize = 500;

/// Preserve request order and one result per submission, even for a batch
/// spanning a sweep. Use the first surviving receipt for shared metadata.
fn discard_expired(submissions: &mut [Submission], cutoff: Timestamp) -> Timestamp {
	let mut now = submissions[0].received_at;
	for submission in submissions {
		if submission.received_at <= cutoff {
			submission.rows.clear();
			submission.contexts.clear();
			submission.warnings.clear();
		} else if now <= cutoff {
			now = submission.received_at;
		}
	}
	now
}

// Snapshot each affected key before the first insert. Sessions and names
// can be shared by multiple events and can already exist on this replica.
async fn track_batch(
	storage: &mut Storage,
	tx: &leptoskit_db::Tx,
	submissions: &[Submission],
) -> leptoskit_db::Result<()> {
	let rows = || submissions.iter().flat_map(|s| &s.rows);
	storage
		.track(tx, Table::Events, rows().map(|r| r.uuid), Value::Uuid)
		.await?;
	storage
		.track(
			tx,
			Table::Contexts,
			submissions.iter().flat_map(|s| &s.contexts).map(|c| c.id),
			Value::Int,
		)
		.await?;
	storage
		.track(
			tx,
			Table::Sessions,
			rows().filter_map(|r| r.session_id),
			Value::Uuid,
		)
		.await?;
	storage
		.track(tx, Table::Definitions, rows().map(|r| &r.name), |name| {
			Value::Text(name.clone())
		})
		.await?;
	Ok(())
}

async fn insert_contexts<'a>(
	tx: &leptoskit_db::Tx,
	submissions: &'a [Submission],
	now: Timestamp,
) -> leptoskit_db::Result<Vec<&'a ContextRow>> {
	let dialect = tx.dialect();
	let mut contexts: Vec<&ContextRow> = Vec::new();

	for context in submissions
		.iter()
		.flat_map(|submission| &submission.contexts)
	{
		if !contexts.iter().any(|known| known.id == context.id) {
			contexts.push(context);
		}
	}

	for chunk in contexts.chunks(ROWS_PER_STATEMENT) {
		let mut statement = Insert::new(dialect, "contexts", &["id", "properties", "first_seen"]);

		for context in chunk {
			statement.row(vec![
				Value::Int(context.id),
				Value::Text(context.properties.clone()),
				Value::Timestamp(now),
			]);
		}

		tx.execute(statement.on_conflict_do_nothing("id")).await?;
	}

	Ok(contexts)
}

async fn insert_warnings(
	tx: &leptoskit_db::Tx,
	warnings: &[Warning],
	now: Timestamp,
	managed: bool,
) -> leptoskit_db::Result<Vec<Value>> {
	let dialect = tx.dialect();
	let mut warning_ids = Vec::new();

	for chunk in warnings.chunks(ROWS_PER_STATEMENT) {
		let mut statement = Insert::new(
			dialect,
			"ingestion_warnings",
			&["id", "at", "reason", "count", "detail"],
		);

		for warning in chunk {
			let mut detail = warning.detail.clone();
			truncate(&mut detail, 400);
			let id = Value::Uuid(Uuid::new_v4());

			if managed {
				warning_ids.push(id.clone());
			}

			statement.row(vec![
				id,
				Value::Timestamp(now),
				Value::Text(warning.reason.clone()),
				Value::Int(i64::from(warning.count)),
				Value::Text(detail),
			]);
		}

		tx.execute(statement.finish()).await?;
	}

	Ok(warning_ids)
}

/// Writes one batch and appends only the committed events to the tail.
async fn write(
	db: &Db,
	submissions: &mut [Submission],
	config: &IngestConfig,
	managed: bool,
	tail: &Tail,
	replies: &mut Vec<Reply>,
) -> Result<Vec<Committed>, IngestError> {
	let dialect = db.dialect();

	if managed && submissions[0].admission.is_none() {
		return Err(IngestError::Database("missing collection admission".into()));
	}

	let tx = db.begin().await?;
	let mut storage = if managed {
		Some(Storage::begin(&tx, config.managed_usage_storage_bytes).await?)
	} else {
		None
	};
	let now = if let Some(cutoff) = storage.as_ref().and_then(|s| s.cutoff) {
		discard_expired(submissions, cutoff)
	} else {
		submissions[0].received_at
	};

	let admission = submissions[0].admission.as_ref();

	if let Some(storage) = &mut storage {
		track_batch(storage, &tx, submissions).await?;
	}

	let contexts = insert_contexts(&tx, submissions, now).await?;

	let (committed, inserted, volumes) = insert_events(&tx, dialect, submissions).await?;

	// The contexts, by id, for the sessions' device and browser.
	let context_map: HashMap<i64, &ContextRow> = contexts
		.iter()
		.map(|context| (context.id, *context))
		.collect();

	// Persons first: the events' person_id, the sessions' person, and the
	// sessions' device all come from this pass.
	let processed = persons::process(&tx, dialect, &inserted, config.person_profiles, now).await?;
	let mut warnings: Vec<Warning> = submissions
		.iter()
		.flat_map(|submission| &submission.warnings)
		.cloned()
		.collect();
	warnings.extend(processed.warnings);

	if !managed {
		warnings.extend(groups::process(&tx, dialect, &inserted, now).await?);
	}

	fill_person_ids(&tx, dialect, &inserted, &processed.person_ids).await?;
	sessions::upsert(&tx, dialect, &inserted, &processed.person_ids, &context_map).await?;

	let greatest = match dialect {
		Dialect::Postgres => "GREATEST",
		Dialect::Sqlite => "MAX",
	};

	let least = match dialect {
		Dialect::Postgres => "LEAST",
		Dialect::Sqlite => "MIN",
	};

	for chunk in volumes.chunks(ROWS_PER_STATEMENT) {
		let mut statement = Insert::new(
			dialect,
			"event_definitions",
			&["name", "first_seen", "last_seen", "volume"],
		);

		for (name, volume, first, last) in chunk {
			statement.row(vec![
				Value::Text(name.clone()),
				Value::Timestamp(*first),
				Value::Timestamp(*last),
				Value::Int(*volume),
			]);
		}

		let mut statement = statement.finish();
		let _ = write!(
			statement.sql,
			" ON CONFLICT (\"name\") DO UPDATE SET \"first_seen\" = \
			 {least}(\"event_definitions\".\"first_seen\", excluded.\"first_seen\"), \
			 \"last_seen\" = {greatest}(\"event_definitions\".\"last_seen\", \
			 excluded.\"last_seen\"), \"volume\" = \"event_definitions\".\"volume\" + \
			 excluded.\"volume\""
		);
		tx.execute(statement).await?;
	}

	let warning_ids = insert_warnings(&tx, &warnings, now, managed).await?;

	if let Some(mut storage) = storage {
		storage.warnings(warning_ids);
		storage.finish(&tx).await?;
		// An over-budget batch must never get a successful queued response.
		if config.ack == Ack::Queued {
			for (reply, result) in replies.drain(..).zip(&committed) {
				let _ = reply.send(Ok(*result));
			}
		}
	}

	managed::commit(tx, admission).await?;
	// insert_events returns only new rows, in submission order. A
	// retry contributes zero rows and cannot refresh a receipt.
	let receipts = submissions
		.iter()
		.zip(&committed)
		.flat_map(|(request, result)| {
			std::iter::repeat_n(request.received_at, result.stored as usize)
		});
	tail.append_received(inserted.into_iter().zip(receipts));
	Ok(committed)
}

/// Inserts every submission's events, and answers what each submission
/// stored, the rows newly stored in arrival order — the only ones person
/// and session processing applies to, so a duplicate never runs them
/// twice — and the event catalogue's volumes.
async fn insert_events<'a>(
	tx: &leptoskit_db::Tx,
	dialect: Dialect,
	submissions: &'a [Submission],
) -> Result<
	(
		Vec<Committed>,
		Vec<&'a Row>,
		Vec<(String, i64, Timestamp, Timestamp)>,
	),
	String,
> {
	let mut committed = vec![Committed::default(); submissions.len()];
	let mut volumes: Vec<(String, i64, Timestamp, Timestamp)> = Vec::new();
	// Where a uuid sits, so the rows `RETURNING` confirms map back to the
	// batch's own rows.
	let mut row_by_uuid: HashMap<Uuid, (usize, usize)> = HashMap::new();

	for (index, submission) in submissions.iter().enumerate() {
		for (row_index, row) in submission.rows.iter().enumerate() {
			row_by_uuid.entry(row.uuid).or_insert((index, row_index));
		}
	}

	let mut inserted: Vec<&Row> = Vec::new();

	for (index, submission) in submissions.iter().enumerate() {
		for chunk in submission.rows.chunks(ROWS_PER_STATEMENT) {
			let mut statement = Insert::new(
				dialect,
				"events",
				&[
					"uuid",
					"name",
					"distinct_id",
					"person_id",
					"timestamp",
					"received_at",
					"session_id",
					"context_id",
					"properties",
					"source",
				],
			);

			for row in chunk {
				statement.row(vec![
					Value::Uuid(row.uuid),
					Value::Text(row.name.clone()),
					Value::Text(row.distinct_id.clone()),
					Value::Null,
					Value::Timestamp(row.timestamp),
					Value::Timestamp(submission.received_at),
					row.session_id.map_or(Value::Null, Value::Uuid),
					Value::Int(row.context_id),
					Value::Text(row.properties.clone()),
					Value::Int(row.source as i64),
				]);
			}

			let mut statement = statement.on_conflict_do_nothing("uuid");
			statement.sql.push_str(" RETURNING \"uuid\"");
			let written = tx
				.fetch(statement)
				.await
				.map_err(|error| error.to_string())?;
			let stored = written.len();
			committed[index].stored += stored as u32;
			committed[index].duplicates += (chunk.len() - stored) as u32;

			for row in written {
				let Some(uuid) = row.first().and_then(uuid_of) else {
					continue;
				};
				let Some((submission_index, row_index)) = row_by_uuid.get(&uuid) else {
					continue;
				};
				let row = &submissions[*submission_index].rows[*row_index];
				inserted.push(row);

				match volumes.iter_mut().find(|volume| volume.0 == row.name) {
					Some(volume) => {
						volume.1 += 1;
						volume.2 = volume.2.min(row.timestamp);
						volume.3 = volume.3.max(row.timestamp);
					}
					None => volumes.push((row.name.clone(), 1, row.timestamp, row.timestamp)),
				}
			}
		}
	}

	Ok((committed, inserted, volumes))
}

/// Writes each event's person onto the row, in chunks of one `CASE`
/// statement, for the rows person processing found a person for.
async fn fill_person_ids(
	tx: &leptoskit_db::Tx,
	dialect: Dialect,
	rows: &[&Row],
	person_ids: &[Option<Uuid>],
) -> Result<(), String> {
	let known: Vec<(Uuid, Uuid)> = rows
		.iter()
		.zip(person_ids)
		.filter_map(|(row, person)| person.map(|person| (row.uuid, person)))
		.collect();

	for chunk in known.chunks(100) {
		let mut sql = String::from("UPDATE \"events\" SET \"person_id\" = CASE ");
		let mut args = Vec::with_capacity(chunk.len() * 2);
		let mut uuids = Vec::with_capacity(chunk.len());

		for (uuid, person) in chunk {
			let _ = write!(
				sql,
				"WHEN \"uuid\" = {} THEN {} ",
				persons::placeholder(dialect, args.len() + 1),
				persons::placeholder(dialect, args.len() + 2)
			);
			args.push(Value::Uuid(*uuid));
			args.push(Value::Uuid(*person));
			uuids.push(persons::placeholder(dialect, args.len() - 1));
		}

		let _ = write!(
			sql,
			"ELSE \"person_id\" END WHERE \"uuid\" IN ({})",
			uuids.join(", ")
		);
		tx.execute(Statement { sql, args })
			.await
			.map_err(|error| error.to_string())?;
	}

	Ok(())
}

/// A `Value` that holds a UUID, as either dialect returns one.
fn uuid_of(value: &Value) -> Option<Uuid> {
	match value {
		Value::Uuid(uuid) => Some(*uuid),
		Value::Bytes(bytes) => Uuid::from_slice(bytes).ok(),
		_ => None,
	}
}

fn truncate(text: &mut String, max: usize) {
	if text.len() > max {
		let mut end = max;

		while !text.is_char_boundary(end) {
			end -= 1;
		}

		text.truncate(end);
	}
}

/// A multi-row `INSERT`, numbering placeholders for the dialect.
pub(super) struct Insert {
	dialect: Dialect,
	sql: String,
	args: Vec<Value>,
	rows: usize,
}

impl Insert {
	pub(super) fn new(dialect: Dialect, table: &str, columns: &[&str]) -> Self {
		let columns = columns
			.iter()
			.map(|column| format!("\"{column}\""))
			.collect::<Vec<_>>()
			.join(", ");
		Self {
			dialect,
			sql: format!("INSERT INTO \"{table}\" ({columns}) VALUES "),
			args: Vec::new(),
			rows: 0,
		}
	}

	pub(super) fn row(&mut self, values: Vec<Value>) {
		if self.rows > 0 {
			self.sql.push_str(", ");
		}

		self.sql.push('(');

		for (index, value) in values.into_iter().enumerate() {
			if index > 0 {
				self.sql.push_str(", ");
			}

			self.args.push(value);
			let number = self.args.len();

			let _ = match self.dialect {
				Dialect::Postgres => write!(self.sql, "${number}"),
				Dialect::Sqlite => write!(self.sql, "?{number}"),
			};
		}

		self.sql.push(')');
		self.rows += 1;
	}

	pub(super) fn finish(self) -> Statement {
		Statement {
			sql: self.sql,
			args: self.args,
		}
	}

	pub(super) fn on_conflict_do_nothing(self, key: &str) -> Statement {
		let mut statement = self.finish();
		let _ = write!(statement.sql, " ON CONFLICT (\"{key}\") DO NOTHING");
		statement
	}
}
