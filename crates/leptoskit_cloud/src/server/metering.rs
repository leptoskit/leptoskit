//! Counting what organisations use.
//!
//! Usage is counted by the control plane, from what it sees itself, into
//! one row per organisation, project, calendar month (UTC), and meter:
//!
//! - **Build minutes.** When a build worker finishes an attempt at a build, the
//!   time from its claim to its finish, by the control plane's clock, rounded
//!   up to a whole minute (`build_minutes_linux` or `build_minutes_macos`).
//! - **Compute seconds.** When a cluster's worker reports what an environment
//!   runs, each process's ready replicas times the seconds since the report
//!   before, at the size the live deployment planned for it.
//! - **Database storage.** When a cluster's worker reports `database_bytes`,
//!   bytes times seconds since the last report prorated into megabyte-months
//!   (`10^6` bytes for 730 hours), with the sub-unit remainder carried across
//!   reports on `StatusReport`.
//! - **Egress.** When a cluster's worker reports delta `egress_bytes`, bytes
//!   accumulated into whole SI megabytes (`10^6` bytes) with sub-MB carry.
//! - **Dedicated database hours.** When the live deployment runs a dedicated
//!   Postgres instance (`s`, `m`, or `l`), elapsed seconds accumulated into
//!   whole hours with sub-hour carry.
//! - **Object storage.** During periodic sweeps, each organisation's source
//!   archive bytes plus build and runtime log bytes prorated into
//!   megabyte-months with sub-unit carry in `meter_states`.
//! - **Custom hostnames.** During periodic sweeps, the high-water mark of
//!   verified, non-removing custom domains per project in the current month.
//!
//! Every count is written in the transaction that records what it counts,
//! so a report or a finish that is retried is never counted twice.

use std::collections::BTreeMap;
use std::collections::HashMap;

use leptoskit_auth::Organization;
use leptoskit_cloud_runtime::Observed;
use leptoskit_db::Id;
use leptoskit_db::Timestamp;
use leptoskit_rpc as rpc;
use uuid::Uuid;

use super::Services;
use super::jobs;
use crate::pricing::Meter;
use crate::pricing::SECONDS_PER_MONTH;
use crate::pricing::Usage;
use crate::size::DatabaseInstance;
use crate::size::DatabaseSize;
use crate::tables::Deployment;
use crate::tables::Domain;
use crate::tables::Environment;
use crate::tables::Job;
use crate::tables::NewOrgMeteringState;
use crate::tables::NewUsageTotal;
use crate::tables::OrgMeteringState;
use crate::tables::Project;
use crate::tables::SourceArchive;
use crate::tables::UsageTotal;

/// The longest stretch one status report is counted for.
pub(crate) const MAX_SAMPLE: chrono::TimeDelta = chrono::TimeDelta::minutes(5);

/// Minimum elapsed time between persisted object-storage metering updates for
/// one organisation, preventing write churn on frequent sweeper ticks.
pub(crate) const STORAGE_TICK_MIN: chrono::TimeDelta = chrono::TimeDelta::seconds(60);

/// Maximum elapsed time prorated in one object-storage sweep tick (one average
/// month), bounding clock jumps while allowing monthly/daily proration tests.
const MAX_STORAGE_SAMPLE: chrono::TimeDelta =
	chrono::TimeDelta::seconds(SECONDS_PER_MONTH.cast_signed());

/// SI megabyte (`10^6` bytes), matching [`crate::pricing::Meter`].
const BYTES_PER_MB: u64 = 1_000_000;

/// Seconds per hour.
const SECONDS_PER_HOUR: u64 = 3_600;

/// Byte-seconds in one megabyte-month (`10^6 * 730 * 3600`).
const BYTE_SECONDS_PER_MB_MONTH: u128 = (BYTES_PER_MB as u128) * (SECONDS_PER_MONTH as u128);

/// Batch size for `IN (...)` queries, safely under SQLite's 999 parameter cap.
const ID_CHUNK: usize = 500;

/// The most replicas of one process a report is counted for: far more than
/// any size's `max`, so a report's arithmetic can't run away.
const MAX_REPLICAS: u64 = 1_000;

/// Sub-unit metering remainders carried across status reports on
/// [`crate::tables::StatusReport`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct MeterCarry {
	/// Remainder byte-seconds for `database_storage_mb_months`.
	pub(crate) db_storage: u64,
	/// Remainder bytes for `egress_mb`.
	pub(crate) egress: u64,
	/// Remainder seconds for `database_hours_{s,m,l}`.
	pub(crate) db_hours: u64,
}

impl MeterCarry {
	#[must_use]
	pub(crate) fn from_columns(
		db_storage: Option<i64>,
		egress: Option<i64>,
		db_hours: Option<i64>,
	) -> Self {
		let non_neg = |value: Option<i64>| {
			value
				.and_then(|v| u64::try_from(v.max(0)).ok())
				.unwrap_or(0)
		};
		Self {
			db_storage: non_neg(db_storage),
			egress: non_neg(egress),
			db_hours: non_neg(db_hours),
		}
	}

	#[must_use]
	pub(crate) fn into_columns(self) -> (Option<i64>, Option<i64>, Option<i64>) {
		let opt = |value: u64| (value > 0).then(|| i64::try_from(value).unwrap_or(i64::MAX));
		(opt(self.db_storage), opt(self.egress), opt(self.db_hours))
	}
}

/// The calendar month `at` is in, UTC, as `2026-11`.
pub(crate) fn period(at: Timestamp) -> String {
	at.format("%Y-%m").to_string()
}

/// Whether `text` is a month as [`period`] writes one.
pub(crate) fn is_period(text: &str) -> bool {
	let bytes = text.as_bytes();
	bytes.len() == 7
		&& bytes[4] == b'-'
		&& bytes[..4].iter().all(u8::is_ascii_digit)
		&& bytes[5..].iter().all(u8::is_ascii_digit)
		&& matches!(text[5..].parse::<u8>(), Ok(1..=12))
}

/// The project ID usage is kept under when its project was gone before it
/// was counted, or when usage is organisation-wide (such as archives and logs).
pub(crate) fn no_project() -> Id<Project> {
	Id::from_uuid(Uuid::nil())
}

/// Adds `quantity` of `meter` to what `project` used this month.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn record(
	tx: &impl leptoskit_db::Connection,
	organization: Id<Organization>,
	project: Id<Project>,
	meter: Meter,
	quantity: u64,
) -> leptoskit_db::Result<()> {
	if quantity == 0 {
		return Ok(());
	}

	let quantity = i64::try_from(quantity).unwrap_or(i64::MAX);
	let month = period(leptoskit_db::now());
	let code = meter.code();

	if let Some(mut row) = UsageTotal::query()
		.filter(|row| {
			row.organization_id.eq(organization)
				& row.project_id.eq(project)
				& row.period.eq(month.as_str())
				& row.meter.eq(code)
		})
		.first(tx)
		.await?
	{
		row.quantity = row.quantity.saturating_add(quantity);
		row.save(tx).await?;
	} else {
		NewUsageTotal {
			organization_id: organization,
			project_id: project,
			period: month,
			meter: code.to_owned(),
			quantity,
		}
		.insert(tx)
		.await?;
	}

	Ok(())
}

/// Records the high-water mark `quantity` of `meter` for `project` this month
/// (`existing.max(quantity)`), so repeated sweeps are idempotent.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn record_high_water(
	tx: &impl leptoskit_db::Connection,
	organization: Id<Organization>,
	project: Id<Project>,
	meter: Meter,
	quantity: u64,
) -> leptoskit_db::Result<()> {
	if quantity == 0 {
		return Ok(());
	}

	let quantity = i64::try_from(quantity).unwrap_or(i64::MAX);
	let month = period(leptoskit_db::now());
	let code = meter.code();

	if let Some(mut row) = UsageTotal::query()
		.filter(|row| {
			row.organization_id.eq(organization)
				& row.project_id.eq(project)
				& row.period.eq(month.as_str())
				& row.meter.eq(code)
		})
		.first(tx)
		.await?
	{
		if quantity > row.quantity {
			row.quantity = quantity;
			row.save(tx).await?;
		}
	} else {
		NewUsageTotal {
			organization_id: organization,
			project_id: project,
			period: month,
			meter: code.to_owned(),
			quantity,
		}
		.insert(tx)
		.await?;
	}

	Ok(())
}

/// What `organization` used in `month`: its rows.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn rows(
	db: &impl leptoskit_db::Read,
	organization: Id<Organization>,
	month: &str,
) -> leptoskit_db::Result<Vec<UsageTotal>> {
	UsageTotal::query()
		.filter(|row| row.organization_id.eq(organization) & row.period.eq(month))
		.order_by(|row| row.project_id.asc())
		.order_by(|row| row.meter.asc())
		.all(db)
		.await
}

/// `rows` added up per meter. A row whose meter this build doesn't know is
/// left out.
pub(crate) fn total(rows: &[UsageTotal]) -> Usage {
	let mut usage = Usage::default();

	for row in rows {
		if let Ok(meter) = row.meter.parse::<Meter>() {
			usage.add(meter, u64::try_from(row.quantity).unwrap_or_default());
		}
	}

	usage
}

/// The whole minutes a build attempt claimed at `claimed` and finished at
/// `finished` is counted as: at least one.
fn build_minutes(claimed: Timestamp, finished: Timestamp) -> u64 {
	let seconds = u64::try_from((finished - claimed).num_seconds()).unwrap_or_default();
	seconds.div_ceil(60).max(1)
}

/// Counts the attempt at the build `job` that ended at `ended`, however it
/// ended: its worker finished it, or the lease it held ran out.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn build_ended(
	tx: &impl leptoskit_db::Connection,
	job: &Job,
	ended: Timestamp,
) -> leptoskit_db::Result<()> {
	let Some(claimed) = job.claimed_at else {
		return Ok(());
	};

	let project = match (job.deployment_id, job.environment_id) {
		(Some(id), _) => Deployment::query()
			.filter(|row| row.id.eq(id))
			.first(tx)
			.await?
			.map(|row| row.project_id),
		// A publish has no deployment: its environment says whose it is.
		(None, Some(id)) => Environment::query()
			.filter(|row| row.id.eq(id))
			.first(tx)
			.await?
			.map(|row| row.project_id),
		(None, None) => None,
	};

	// A job that needs a Mac ran on one.
	let meter = if job
		.requirements
		.0
		.iter()
		.any(|requirement| requirement == crate::workers::MACOS_CAPABILITY)
	{
		Meter::MacosBuildMinutes
	} else {
		Meter::LinuxBuildMinutes
	};
	record(
		tx,
		job.organization_id,
		project.unwrap_or_else(no_project),
		meter,
		build_minutes(claimed, ended),
	)
	.await
}

/// The whole seconds a report at `now` is counted for, after everything up
/// to `metered` was counted, and where the count now stands: the part of a
/// second left over waits for the next report.
fn sample(metered: Timestamp, now: Timestamp) -> (u64, Timestamp) {
	let gap = now - metered;

	if gap >= MAX_SAMPLE {
		return (
			u64::try_from(MAX_SAMPLE.num_seconds()).unwrap_or_default(),
			now,
		);
	}

	let seconds = gap.num_seconds().max(0);
	(
		u64::try_from(seconds).unwrap_or_default(),
		metered + chrono::TimeDelta::seconds(seconds),
	)
}

/// Prorates `bytes` held for `seconds` plus `carry_byte_seconds` into whole
/// megabyte-months and the remaining byte-seconds (`<
/// BYTE_SECONDS_PER_MB_MONTH`).
fn prorate_mb_months(bytes: u64, seconds: u64, carry_byte_seconds: u64) -> (u64, u64) {
	let total = u128::from(carry_byte_seconds)
		.saturating_add(u128::from(bytes).saturating_mul(u128::from(seconds)));
	let whole = u64::try_from(total / BYTE_SECONDS_PER_MB_MONTH).unwrap_or(u64::MAX);
	let rem = u64::try_from(total % BYTE_SECONDS_PER_MB_MONTH).unwrap_or(0);
	(whole, rem)
}

/// Accumulates delta `egress_bytes` plus `carry_bytes` into whole SI megabytes
/// and the remaining bytes (`< BYTES_PER_MB`).
fn accumulate_egress_mb(delta_bytes: u64, carry_bytes: u64) -> (u64, u64) {
	let total = u128::from(carry_bytes).saturating_add(u128::from(delta_bytes));
	let divisor = u128::from(BYTES_PER_MB);
	let whole = u64::try_from(total / divisor).unwrap_or(u64::MAX);
	let rem = u64::try_from(total % divisor).unwrap_or(0);
	(whole, rem)
}

/// Accumulates `seconds` plus `carry_seconds` into whole hours and remaining
/// seconds (`< SECONDS_PER_HOUR`).
fn accumulate_hours(seconds: u64, carry_seconds: u64) -> (u64, u64) {
	let total = u128::from(carry_seconds).saturating_add(u128::from(seconds));
	let divisor = u128::from(SECONDS_PER_HOUR);
	let whole = u64::try_from(total / divisor).unwrap_or(u64::MAX);
	let rem = u64::try_from(total % divisor).unwrap_or(0);
	(whole, rem)
}

const fn database_instance(size: DatabaseSize) -> Option<DatabaseInstance> {
	match size {
		DatabaseSize::Shared => None,
		DatabaseSize::S => Some(DatabaseInstance::S),
		DatabaseSize::M => Some(DatabaseInstance::M),
		DatabaseSize::L => Some(DatabaseInstance::L),
	}
}

/// Counts delta egress bytes on an environment's very first status report,
/// returning the updated carry to persist on the newly inserted `StatusReport`.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn observed_initial_egress(
	tx: &impl leptoskit_db::Connection,
	project: &Project,
	observed: &Observed,
) -> leptoskit_db::Result<MeterCarry> {
	let mut carry = MeterCarry::default();

	if let Some(egress_bytes) = observed.egress_bytes
		&& egress_bytes > 0
	{
		let (mb, rem) = accumulate_egress_mb(egress_bytes, 0);
		carry.egress = rem;

		if mb > 0 {
			record(tx, project.organization_id, project.id, Meter::Egress, mb).await?;
		}
	}
	Ok(carry)
}

/// Counts what `observed` says `environment` ran since `metered`, the time
/// its usage was last counted up to, and answers the time it is counted up
/// to now plus updated sub-unit carry remainders.
///
/// Nothing is counted for a process the live deployment didn't plan, and a
/// process is never counted for more replicas than the release may run,
/// however many times the report names it.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn observed(
	tx: &impl leptoskit_db::Connection,
	project: &Project,
	environment: &Environment,
	metered: Timestamp,
	now: Timestamp,
	observed: &Observed,
	mut carry: MeterCarry,
) -> leptoskit_db::Result<(Timestamp, MeterCarry)> {
	let (seconds, counted_to) = sample(metered, now);
	let mut usage = Usage::default();

	if let Some(egress_bytes) = observed.egress_bytes
		&& egress_bytes > 0
	{
		let (mb, rem) = accumulate_egress_mb(egress_bytes, carry.egress);
		carry.egress = rem;
		usage.add(Meter::Egress, mb);
	}

	if seconds > 0 {
		let environment_id = environment.id;

		if let Some(live) = Deployment::query()
			.filter(|row| row.live_environment.eq(Some(environment_id)))
			.first(tx)
			.await?
		{
			for planned in &live.plan.0.processes {
				let ready = observed
					.processes
					.iter()
					.filter(|process| process.name == planned.name)
					.fold(0_u64, |sum, process| {
						sum.saturating_add(u64::from(process.ready_replicas))
					});
				let replicas = ready
					.min(u64::from(planned.max.max(planned.min)))
					.min(MAX_REPLICAS);
				usage.add(
					Meter::Compute(planned.size),
					replicas.saturating_mul(seconds),
				);
			}

			if let Some(db_bytes) = observed.database_bytes
				&& db_bytes > 0
			{
				let (mb_months, rem) = prorate_mb_months(db_bytes, seconds, carry.db_storage);
				carry.db_storage = rem;
				usage.add(Meter::DatabaseStorage, mb_months);
			}

			if let Some(pg) = live.plan.0.postgres
				&& let Some(instance) = database_instance(pg.size)
			{
				let (hours, rem) = accumulate_hours(seconds, carry.db_hours);
				carry.db_hours = rem;
				usage.add(Meter::DatabaseHours(instance), hours);
			}
		}
	}

	for (meter, quantity) in usage.iter() {
		record(tx, project.organization_id, project.id, meter, quantity).await?;
	}

	Ok((counted_to, carry))
}

/// Periodic storage and custom-hostname metering run from `jobs::sweep`.
///
/// - **Object storage** (`object_storage_mb_months`): sums each organisation's
///   `SourceArchive.size`, `OrgMeteringState.log_bytes`, and
///   `OrgMeteringState.runtime_log_bytes`, prorated by elapsed time since its
///   last tick (throttled to at least [`STORAGE_TICK_MIN`], carrying
///   sub-MB-month remainders in `org_metering_state`).
/// - **Custom hostnames** (`custom_hostname_months`): updates each project's
///   current-month high-water mark of verified, non-removing `Domain` rows.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn sweep_storage_and_domains(services: &Services) -> rpc::Result<()> {
	sweep_object_storage(services).await?;
	sweep_custom_hostnames(services).await?;
	Ok(())
}

async fn sweep_object_storage(services: &Services) -> rpc::Result<()> {
	let db = services.db();
	let mut bytes_by_org: BTreeMap<Id<Organization>, u64> = BTreeMap::new();

	// Sum source archives per organisation in bounded pages.
	let mut cursor: Option<Id<SourceArchive>> = None;

	loop {
		let batch = SourceArchive::query()
			.filter(|row| match cursor {
				Some(after) => row.id.gt(after),
				None => row.id.is_not_null(),
			})
			.order_by(|row| row.id.asc())
			.limit(ID_CHUNK as u64)
			.all(db)
			.await?;
		let count = batch.len();

		for row in &batch {
			if let Ok(size) = u64::try_from(row.size)
				&& size > 0
			{
				let entry = bytes_by_org.entry(row.organization_id).or_default();
				*entry = entry.saturating_add(size);
			}
		}

		cursor = batch.last().map(|row| row.id);

		if count < ID_CHUNK {
			break;
		}
	}

	// Add build + runtime log bytes per organisation in bounded pages, and
	// collect zero-byte organisations whose object-storage cursor is stale so
	// we can advance them without a second scan of `OrgMeteringState`.
	let now = leptoskit_db::now();
	let mut advance_zero: Vec<Id<Organization>> = Vec::new();
	let mut state_cursor: Option<Id<OrgMeteringState>> = None;

	loop {
		let batch = OrgMeteringState::query()
			.filter(|row| match state_cursor {
				Some(after) => row.id.gt(after),
				None => row.id.is_not_null(),
			})
			.order_by(|row| row.id.asc())
			.limit(ID_CHUNK as u64)
			.all(db)
			.await?;
		let count = batch.len();

		for row in &batch {
			let build = u64::try_from(row.log_bytes.max(0)).unwrap_or(0);

			let runtime = u64::try_from(row.runtime_log_bytes.max(0)).unwrap_or(0);
			let sum = build.saturating_add(runtime);

			if sum > 0 {
				let entry = bytes_by_org.entry(row.organization_id).or_default();
				*entry = entry.saturating_add(sum);
			} else if !bytes_by_org.contains_key(&row.organization_id)
				&& let Some(metered_at) = row.object_storage_metered_at
				&& now - metered_at >= STORAGE_TICK_MIN
			{
				// As often as the billed path writes: a sweep that comes sooner
				// than the tick leaves the cursor where it is.
				advance_zero.push(row.organization_id);
			}
		}

		state_cursor = batch.last().map(|row| row.id);

		if count < ID_CHUNK {
			break;
		}
	}

	for (org_id, total_bytes) in bytes_by_org {
		jobs::serializable(db, move |tx| {
			Box::pin(async move {
				let now = leptoskit_db::now();
				let Some(mut state) = OrgMeteringState::query()
					.filter(|row| row.organization_id.eq(org_id))
					.first(tx)
					.await?
				else {
					NewOrgMeteringState {
						organization_id: org_id,
						log_bytes: 0,
						runtime_log_bytes: 0,
						object_storage_metered_at: Some(now),
						object_storage_carry: 0,
					}
					.insert(tx)
					.await?;
					return Ok(());
				};
				let Some(metered_at) = state.object_storage_metered_at else {
					// First storage sweep establishes the baseline timestamp
					// without back-billing unknown elapsed time.
					state.object_storage_metered_at = Some(now);
					state.save(tx).await?;
					return Ok(());
				};
				let gap = now - metered_at;
				if gap < STORAGE_TICK_MIN {
					return Ok(());
				}

				let elapsed =
					u64::try_from(gap.min(MAX_STORAGE_SAMPLE).num_seconds().max(0)).unwrap_or(0);
				let carry = u64::try_from(state.object_storage_carry.max(0)).unwrap_or(0);
				let (mb_months, rem) = prorate_mb_months(total_bytes, elapsed, carry);
				state.object_storage_metered_at = Some(now);
				state.object_storage_carry = i64::try_from(rem).unwrap_or(0);
				state.save(tx).await?;
				if mb_months > 0 {
					record(tx, org_id, no_project(), Meter::ObjectStorage, mb_months).await?;
				}

				Ok(())
			})
		})
		.await?;
	}

	// Advance the cursor for organisations this sweep billed nothing for, so a
	// zero-byte period never freezes it and bytes that reappear are billable
	// only from the moment they reappeared.
	for org_id in advance_zero {
		jobs::serializable(db, move |tx| {
			Box::pin(async move {
				OrgMeteringState::update()
					.filter(|row| row.organization_id.eq(org_id))
					.set(
						|row| row.object_storage_metered_at,
						Some(leptoskit_db::now()),
					)
					.run(tx)
					.await?;
				Ok(())
			})
		})
		.await?;
	}

	Ok(())
}

async fn sweep_custom_hostnames(services: &Services) -> rpc::Result<()> {
	let db = services.db();
	let mut domain_counts_by_env: BTreeMap<Id<Environment>, u64> = BTreeMap::new();
	let mut cursor: Option<Id<Domain>> = None;

	loop {
		let batch = Domain::query()
			.filter(|row| {
				let base = row.verified_at.is_not_null() & row.removing.eq(false);
				match cursor {
					Some(after) => base & row.id.gt(after),
					None => base,
				}
			})
			.order_by(|row| row.id.asc())
			.limit(ID_CHUNK as u64)
			.all(db)
			.await?;
		let count = batch.len();

		for row in &batch {
			let entry = domain_counts_by_env.entry(row.environment_id).or_default();
			*entry = entry.saturating_add(1);
		}

		cursor = batch.last().map(|row| row.id);

		if count < ID_CHUNK {
			break;
		}
	}

	if domain_counts_by_env.is_empty() {
		return Ok(());
	}

	let env_ids: Vec<Id<Environment>> = domain_counts_by_env.keys().copied().collect();
	let mut env_to_project: HashMap<Id<Environment>, Id<Project>> = HashMap::new();

	for chunk in env_ids.chunks(ID_CHUNK) {
		let rows = Environment::query()
			.filter(|row| row.id.in_list(chunk.to_vec()))
			.all(db)
			.await?;

		for env in rows {
			env_to_project.insert(env.id, env.project_id);
		}
	}

	let mut project_ids: Vec<Id<Project>> = env_to_project.values().copied().collect();
	project_ids.sort_unstable();
	project_ids.dedup();
	let mut project_to_org: HashMap<Id<Project>, Id<Organization>> = HashMap::new();

	for chunk in project_ids.chunks(ID_CHUNK) {
		let rows = Project::query()
			.filter(|row| row.id.in_list(chunk.to_vec()))
			.all(db)
			.await?;

		for project in rows {
			project_to_org.insert(project.id, project.organization_id);
		}
	}

	let mut by_project: BTreeMap<(Id<Organization>, Id<Project>), u64> = BTreeMap::new();

	for (env_id, count) in domain_counts_by_env {
		let Some(&project_id) = env_to_project.get(&env_id) else {
			continue;
		};
		let Some(&org_id) = project_to_org.get(&project_id) else {
			continue;
		};
		let entry = by_project.entry((org_id, project_id)).or_default();
		*entry = entry.saturating_add(count);
	}

	for ((org_id, project_id), count) in by_project {
		jobs::serializable(db, move |tx| {
			Box::pin(async move {
				record_high_water(tx, org_id, project_id, Meter::CustomHostnames, count).await?;
				Ok(())
			})
		})
		.await?;
	}

	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;

	fn at(text: &str) -> Timestamp {
		text.parse().expect("a time")
	}

	#[test]
	fn a_period_is_a_utc_month() {
		assert_eq!(period(at("2026-11-30T23:59:59Z")), "2026-11");
		assert_eq!(period(at("2026-12-01T00:00:00Z")), "2026-12");
		assert!(is_period("2026-11"));
		assert!(is_period("2026-01"));

		for wrong in [
			"2026-13",
			"2026-00",
			"2026-1",
			"26-11",
			"2026/11",
			"2026-11-01",
			"",
		] {
			assert!(!is_period(wrong), "{wrong}");
		}
	}

	#[test]
	fn a_build_is_counted_in_whole_minutes_from_one() {
		let claimed = at("2026-11-18T10:00:00Z");
		assert_eq!(build_minutes(claimed, claimed), 1);
		assert_eq!(build_minutes(claimed, at("2026-11-18T10:00:59Z")), 1);
		assert_eq!(build_minutes(claimed, at("2026-11-18T10:01:00Z")), 1);
		assert_eq!(build_minutes(claimed, at("2026-11-18T10:01:01Z")), 2);
		assert_eq!(build_minutes(claimed, at("2026-11-18T12:00:00Z")), 120);
		// A clock that went backwards counts the least there is.
		assert_eq!(build_minutes(claimed, at("2026-11-18T09:00:00Z")), 1);
	}

	#[test]
	fn a_report_is_counted_for_at_most_five_minutes() {
		let previous = at("2026-11-18T10:00:00Z");
		let later = at("2026-11-18T10:00:30Z");
		assert_eq!(sample(previous, later), (30, later));
		let capped = at("2026-11-18T18:00:00Z");
		assert_eq!(sample(previous, capped), (300, capped));
		assert_eq!(sample(previous, at("2026-11-18T09:00:00Z")), (0, previous));
	}

	#[test]
	fn the_part_of_a_second_left_over_is_carried() {
		let start = at("2026-11-18T10:00:00Z");
		let mut metered = start;
		let mut counted = 0;

		// Ten reports 600 ms apart are six seconds, not none and not ten.
		for report in 1..=10 {
			let now = start + chrono::TimeDelta::milliseconds(600 * report);
			let (seconds, to) = sample(metered, now);
			counted += seconds;
			metered = to;
		}

		assert_eq!(counted, 6);
		assert_eq!(metered, at("2026-11-18T10:00:06Z"));
	}

	#[test]
	fn sub_unit_carries_preserve_exact_storage_egress_and_hours() {
		// 100 MB held across 730 hours in 1-hour increments = exact 100
		// MB-months.
		let mut carry = 0;
		let mut total_mb_months = 0;

		for _ in 0..730 {
			let (whole, rem) = prorate_mb_months(100_000_000, 3_600, carry);
			total_mb_months += whole;
			carry = rem;
		}

		assert_eq!(total_mb_months, 100);
		assert_eq!(carry, 0);

		// Three 400 KB egress reports = 1 MB + 200 KB carried.
		let (mb1, r1) = accumulate_egress_mb(400_000, 0);
		let (mb2, r2) = accumulate_egress_mb(400_000, r1);
		let (mb3, r3) = accumulate_egress_mb(400_000, r2);
		assert_eq!((mb1, mb2, mb3, r3), (0, 0, 1, 200_000));

		// Twelve 5-minute intervals = 1 exact hour + 0 carried.
		let mut h_carry = 0;
		let mut hours = 0;

		for _ in 0..12 {
			let (whole, rem) = accumulate_hours(300, h_carry);
			hours += whole;
			h_carry = rem;
		}

		assert_eq!((hours, h_carry), (1, 0));
	}
}
