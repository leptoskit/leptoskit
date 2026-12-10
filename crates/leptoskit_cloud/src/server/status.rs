//! `environment_status`: what an environment's cluster last said it runs.

use leptoskit_cloud_runtime::ProcessState;
use leptoskit_rpc as rpc;

use super::authorize;
use super::projects::environment;
use crate::access::Permission;
use crate::deployment::DeploymentState;
use crate::deployments::EnvironmentStatus;
use crate::deployments::ProcessCondition;
use crate::deployments::ProcessStatus;
use crate::tables::Cluster;
use crate::tables::Deployment;
use crate::tables::Placement;
use crate::tables::StatusReport;
use crate::workers::SuspendReason;

/// How many of an environment's newest deployments are looked through for
/// one a rollback could return to.
const ROLLBACK_LOOKS_AT: u64 = 50;

pub(crate) async fn environment_status(
	cx: &rpc::QueryCx,
	organization: &str,
	project: &str,
	environment_name: &str,
) -> rpc::Result<EnvironmentStatus> {
	let (access, project) = authorize::project(
		cx.db(),
		cx.context(),
		organization,
		project,
		Permission::ViewProjects,
	)
	.await?;
	let environment = environment(cx.db(), &project, environment_name).await?;
	let environment_id = environment.id;
	let placement = Placement::query()
		.filter(|placement| placement.environment_id.eq(environment_id))
		.first(cx.db())
		.await?;
	let cluster = match &placement {
		Some(placement) => {
			let cluster_id = placement.cluster_id;
			Cluster::query()
				.filter(|cluster| cluster.id.eq(cluster_id))
				.first(cx.db())
				.await?
				.map(|cluster| cluster.name)
		}
		None => None,
	};
	let report = StatusReport::query()
		.filter(|report| report.environment_id.eq(environment_id))
		.first(cx.db())
		.await?;
	let processes = report
		.as_ref()
		.map(|report| {
			report
				.observed
				.0
				.processes
				.iter()
				.map(|process| ProcessStatus {
					name: process.name.clone(),
					ready: process.ready_replicas,
					desired: process.desired_replicas,
					image: process.image.clone(),
					restarts: process.observed_restarts,
					last_oom_kill_at: process.last_oom_kill,
					state: match &process.state {
						ProcessState::Sleeping => ProcessCondition::Sleeping,
						ProcessState::Pending => ProcessCondition::Pending,
						ProcessState::Ready => ProcessCondition::Ready,
						ProcessState::Failed { reason } => ProcessCondition::Failed {
							reason: reason.clone(),
						},
					},
				})
				.collect()
		})
		.unwrap_or_default();
	let suspended = placement
		.as_ref()
		.and_then(|placement| placement.suspended_reason.as_deref())
		.and_then(|reason| match reason {
			"spend_cap_reached" => Some(SuspendReason::SpendCapReached),
			"plan_limit_exceeded" => Some(SuspendReason::PlanLimitExceeded),
			"idle_hibernation" => Some(SuspendReason::IdleHibernation),
			_ => None,
		});
	let shipping = super::services(cx.context())?.shipping();
	let past_the_cap = match suspended {
		Some(SuspendReason::SpendCapReached) => Some(
			super::billing::past_the_cap(cx.db(), shipping, &access.organization).await?,
		),
		_ => None,
	};
	// Why the cloud stopped it and how it starts again, in the words of
	// the refusal a deployment to it gets, so the command line says what
	// the server does.
	let stopped = match suspended {
		Some(SuspendReason::SpendCapReached) => Some(
			super::billing::stopped_at_cap_for(
				cx.db(),
				shipping,
				&access.organization,
				access.role,
			)
			.await?,
		),
		// Said to the caller's role: the commands only to who may run them.
		Some(SuspendReason::PlanLimitExceeded) => Some(super::billing::stopped_over_limits_for(
			shipping,
			&access.organization,
			&environment,
			access.role,
		)),
		_ => None,
	}
	.map(|refusal| {
		let message = refusal.message();
		message
			.split_once(": ")
			.map_or(message, |(_, words)| words)
			.to_owned()
	});
	let plan = suspended
		.is_some()
		.then(|| super::billing::plan_called(shipping, &access.organization));
	// A saved scale waits for the next deployment when it changed after
	// the newest release it runs or is starting was made: the release a
	// scale change queues is made in the same transaction, after it.
	let scale_pending = environment.scale_differs && placement.is_some() && {
		let live = Deployment::query()
			.filter(|row| row.live_environment.eq(Some(environment_id)))
			.first(cx.db())
			.await?;
		let starting = Deployment::query()
			.filter(|row| row.in_flight_environment.eq(Some(environment_id)))
			.first(cx.db())
			.await?;
		live.iter()
			.chain(starting.iter())
			.map(|row| row.created_at)
			.max()
			.is_none_or(|newest| newest < environment.updated_at)
	};
	// Somewhere to roll back to: a deployment that went live, was replaced,
	// and kept its build. The newest few are enough to offer the way back.
	let can_roll_back = placement.is_some()
		&& Deployment::query()
			.filter(|row| row.environment_id.eq(environment_id))
			.order_by(|row| row.number.desc())
			.limit(ROLLBACK_LOOKS_AT)
			.all(cx.db())
			.await?
			.iter()
			.any(|row| {
				matches!(row.state.0, DeploymentState::Superseded) && row.build.0.is_some()
			});
	Ok(EnvironmentStatus {
		environment: environment.name.clone(),
		can_roll_back,
		cluster,
		suspended,
		past_the_cap,
		plan,
		stopped,
		scale_pending,
		hostname: placement.map(|placement| placement.hostname),
		reported_at: report.map(|report| report.reported_at),
		processes,
	})
}
