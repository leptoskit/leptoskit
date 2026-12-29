//! Running background jobs in tests, on a clock the test moves, and live
//! clients connected to a real server in the same process.
//!
//! ```ignore
//! let db = leptoskit::db::testing::sqlite().await;
//! let jobs = rpc::testing::TestJobs::new(&db);
//!
//! rpc::call(&db.with_context(ada), SendPayment { … }).await?;
//! jobs.run_jobs_until_idle().await;          // runs what is due now
//! jobs.advance(Duration::from_secs(60));     // a minute later: retries, `.after(…)`, cron
//! jobs.run_jobs_until_idle().await;
//! ```
//!
//! Jobs run one at a time, on the test's own task, so a test sees each
//! one's effects as soon as `run_jobs_until_idle` returns.
//! [`kill_in_step`](TestJobs::kill_in_step) stops a job inside a step, as a
//! crashed worker would, so a test can check the step runs again with the
//! same key once the lease runs out.

use std::sync::Arc;
use std::sync::Mutex;
use std::sync::PoisonError;
use std::time::Duration;

use leptoskit_db::Db;
use leptoskit_db::Timestamp;

use crate::server::jobs::Clock;
use crate::server::jobs::Faults;
use crate::server::jobs::JobRow;
use crate::server::jobs::Settings;

/// Background jobs for a test: a clock that moves only when the test says,
/// and workers that run only when it asks.
pub struct TestJobs {
	db: Db,
	settings: Settings,
	faults: Arc<Faults>,
	cron_from: Mutex<Timestamp>,
}

impl TestJobs {
	/// Jobs on `db`, starting at the present, with a one-minute lease.
	pub fn new(db: &Db) -> Self {
		let clock = Clock::manual();
		let faults = Arc::new(Faults::default());
		let mut settings = Settings::new(clock.clone());
		settings.faults = Some(Arc::clone(&faults));
		Self {
			db: db.clone(),
			cron_from: Mutex::new(clock.now()),
			settings,
			faults,
		}
	}

	/// How long a claimed job is held before another worker may take it
	/// over.
	#[must_use]
	pub fn lease(mut self, lease: Duration) -> Self {
		self.settings.lease = lease;
		self
	}

	/// Runs at most `concurrency` jobs of `queue` at once.
	#[must_use]
	pub fn queue(mut self, queue: impl Into<String>, concurrency: usize) -> Self {
		Arc::make_mut(&mut self.settings.queues).insert(queue.into(), concurrency.max(1));
		self
	}

	/// Runs the jobs and cron schedules of the service `name` (`None`, the
	/// default, for the app's own), as [`Jobs::service`] does.
	///
	/// [`Jobs::service`]: crate::server::Jobs::service
	#[must_use]
	pub fn service(mut self, name: Option<&'static str>) -> Self {
		self.settings.service = name;
		self
	}

	/// The test's time now.
	pub fn now(&self) -> Timestamp {
		self.settings.clock.now()
	}

	/// Moves the clock forward by `by`, and enqueues the `#[rpc::cron]`
	/// jobs whose ticks it passed.
	///
	/// # Panics
	///
	/// If enqueuing a cron job fails.
	pub async fn advance(&self, by: Duration) {
		self.settings.clock.advance(by);
		let until = self.now();
		let from = *self
			.cron_from
			.lock()
			.unwrap_or_else(PoisonError::into_inner);
		crate::server::jobs::enqueue_cron(&self.db, self.settings.service, from, until)
			.await
			.expect("cron jobs enqueue");
		*self
			.cron_from
			.lock()
			.unwrap_or_else(PoisonError::into_inner) = until;
	}

	/// Runs every job that is due, one at a time, then the `on_failure`
	/// mutations of jobs that gave up, until nothing is left to do now. How
	/// many runs it made.
	///
	/// # Panics
	///
	/// If the database fails.
	pub async fn run_jobs_until_idle(&self) -> usize {
		let mut runs = 0;

		loop {
			if crate::server::jobs::run_one(&self.db, &self.settings, false)
				.await
				.expect("jobs claim and run")
			{
				runs += 1;
				continue;
			}
			let swept = crate::server::jobs::sweep_failures(&self.db, self.settings.service)
				.await
				.expect("on_failure runs");

			if swept == 0 {
				return runs;
			}

			runs += swept;
		}
	}

	/// Kills the worker that next runs step `name`, after the step's work
	/// and before its result is saved, as if the process died there. The
	/// job stays leased: [`advance`](Self::advance) past the lease and it
	/// runs again from that step.
	pub fn kill_in_step(&self, name: &str) {
		self.faults.kill_in(name);
	}

	/// Marks job `id`'s `on_failure` as not run yet, as a second instance
	/// sweeping at the same moment would find it, so the next
	/// [`run_jobs_until_idle`](Self::run_jobs_until_idle) runs it again: its
	/// receipt should keep its effects to once.
	///
	/// # Panics
	///
	/// If the database fails.
	pub async fn sweep_again(&self, id: leptoskit_db::Id<JobRow>) {
		JobRow::update()
			.filter(|job| job.id.eq(id) & job.state.eq(crate::server::jobs::JobState::Failed))
			.set(|job| job.failure_pending, true)
			.run(&self.db.system("sweep a job again in a test"))
			.await
			.expect("the job updates");
	}

	/// Deletes finished jobs older than `age`, by the test's clock.
	///
	/// # Panics
	///
	/// If the database fails.
	pub async fn prune(&self, age: Duration) -> u64 {
		crate::server::jobs::worker_prune_at(&self.db, self.now(), age)
			.await
			.expect("finished jobs prune")
	}

	/// Every job, oldest first.
	///
	/// # Panics
	///
	/// If the database fails.
	pub async fn all(&self) -> Vec<JobRow> {
		JobRow::query()
			.order_by(|job| job.created_at.asc())
			.all(&self.db.system("read jobs in a test"))
			.await
			.expect("jobs read")
	}
}

/// Live clients of a real [`Live`](crate::server::Live) in this process,
/// over in-memory connections, so a test drives the app's own client
/// against the server it serves.
///
/// ```ignore
/// let live = rpc::server::Live::new(db.clone()).identify(auth);
/// let clients = rpc::testing::LiveClients::new(&live);
/// clients.header("cookie", Some("session=…"));     // who every new connection is
/// let client = clients.client(&ClientConfig::new());
/// let (id, mut updates) = client.subscribe("messages", json!({ "limit": 50 }));
/// clients.outage(true);                             // the network goes away…
/// clients.outage(false);                            // …and comes back
/// ```
///
/// The client runs its tasks with `any_spawner`, so a test initializes it
/// for tokio and runs inside a `LocalSet`.
#[cfg(feature = "live")]
#[derive(Clone)]
pub struct LiveClients {
	pipe: crate::server::live::memory::Pipe,
}

#[cfg(feature = "live")]
impl LiveClients {
	/// Clients of `live` over JSON text frames (`leptoskit.live.v1.json`).
	#[must_use]
	pub fn new(live: &crate::server::Live) -> Self {
		Self {
			pipe: crate::server::live::memory::Pipe::new(live),
		}
	}

	/// Clients of `live` over LKW v1 binary wire frames
	/// (`leptoskit.live.v1.wire`) with automatic large-frame chunking.
	#[must_use]
	pub fn new_wire(live: &crate::server::Live) -> Self {
		Self {
			pipe: crate::server::live::memory::Pipe::new_wire(live),
		}
	}

	/// Sets `name` to `value` on every new connection's request, or
	/// removes it with `None`: a cookie, or whatever the server's
	/// `Identify` reads.
	pub fn header(&self, name: &str, value: Option<&str>) {
		self.pipe.header(name, value);
	}

	/// A new client, configured by `config`: its credentials and its
	/// offline queue.
	#[must_use]
	pub fn client(&self, config: &crate::client::ClientConfig) -> crate::client::LiveClient {
		crate::client::LiveClient::new(config, Arc::new(self.pipe.clone()))
	}

	/// Makes a new client the app's own, which the hooks use, as
	/// `configure` does on a platform with a socket. Returns `false` when
	/// one is already installed: a process holds one.
	pub fn install(&self, config: &crate::client::ClientConfig) -> bool {
		crate::client::live::install_client(self.client(config))
	}

	/// Drops every open connection, as a lost network would, and with
	/// `offline`, refuses new ones until it is called again without.
	pub fn outage(&self, offline: bool) {
		self.pipe.outage(offline);
	}

	/// Silently drops frames on every currently open connection without closing
	/// the socket, while allowing newly dialed connections to pass traffic.
	pub fn silence_existing(&self) {
		self.pipe.silence_existing();
	}

	/// When `silent` is `true`, silently blackholes frames on every open and
	/// newly dialed connection without closing them.
	pub fn silent(&self, silent: bool) {
		self.pipe.silent(silent);
	}

	/// Cumulative connect attempts, frame counts, and wire bytes observed so
	/// far on this pipe.
	#[must_use]
	pub fn traffic(&self) -> LiveTraffic {
		self.pipe.traffic()
	}
}

/// Multi-route in-memory harness combining ranked [`RouteEndpoint`]s with
/// per-route [`LiveClients`] fault pipes for deterministic failover,
/// make-before-break upgrade, and virtual-clock ceiling tests.
#[cfg(feature = "live")]
#[derive(Clone)]
pub struct MultiRouteClients {
	transport: crate::client::routes::MultiRouteTransport,
}

#[cfg(feature = "live")]
impl MultiRouteClients {
	/// Builds a multi-route harness where each `(endpoint, clients)` pair dials
	/// through its dedicated in-memory [`LiveClients`] pipe.
	#[must_use]
	pub fn new(
		routes: Vec<(crate::client::RouteEndpoint, LiveClients)>,
		policy: crate::client::RoutePolicy,
		preflight: impl crate::client::RoutePreflight,
	) -> Self {
		let mut pipes = std::collections::HashMap::with_capacity(routes.len());
		let mut endpoints = Vec::with_capacity(routes.len());
		for (endpoint, clients) in routes {
			pipes.insert(endpoint.id.clone(), clients.pipe);
			endpoints.push(endpoint);
		}
		let pipes = Arc::new(pipes);
		let dialer: crate::client::routes::RouteDialFn = Arc::new(move |endpoint| {
			let route_id = endpoint.id.clone();
			let pipe = pipes.get(&route_id).cloned();
			Box::pin(async move {
				let Some(pipe) = pipe else {
					return Err(format!("unknown route {route_id}"));
				};
				crate::client::live::Transport::connect(&pipe).await
			})
		});
		Self {
			transport: crate::client::routes::MultiRouteTransport::new(
				endpoints,
				policy,
				Arc::new(preflight),
				dialer,
			),
		}
	}

	/// Seeds the preferred last-working route ID before the first connect.
	#[must_use]
	pub fn with_initial_preferred(self, route_id: Option<String>) -> Self {
		Self {
			transport: self.transport.with_initial_preferred(route_id),
		}
	}

	/// Creates a [`LiveClient`](crate::client::LiveClient) wired to this
	/// multi-route transport.
	#[must_use]
	pub fn client(&self, config: &crate::client::ClientConfig) -> crate::client::LiveClient {
		crate::client::LiveClient::new(config, Arc::new(self.transport.clone()))
	}

	/// Current route selection metrics (`active_route_id`, `failovers`,
	/// `upgrades`, `last_working_route_id`).
	#[must_use]
	pub fn metrics(&self) -> crate::client::RouteMetrics {
		self.transport.metrics()
	}
}

#[cfg(feature = "live")]
pub use crate::server::live::memory::LiveTraffic;
