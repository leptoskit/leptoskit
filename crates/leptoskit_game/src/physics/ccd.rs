//! Continuous collision detection (swept sub-marching with binary TOI
//! refinement) so fast bodies cannot tunnel through thin walls or meshes.

use glam::Quat;
use glam::Vec3;

use super::geometry::aabb_overlaps;
use super::manifold::ContactManifold;
use super::manifold::collide_shapes;
use super::mesh_contact::collide_mesh_shape;
use super::sleep::PhysicsState;
use super::solver::LocalShape;
use super::solver::MeshSnap;
use super::solver::SimBody;
use super::solver::resolve_ccd_impacts;
use super::types::Collider;
use super::types::CollisionEvent;

/// Fraction of directional half-extent above which CCD sweeps engage.
const CCD_TRIGGER_RATIO: f32 = 0.45;
/// Absolute displacement ceiling (meters) above which CCD always engages.
const CCD_TRIGGER_MAX: f32 = 0.04;
/// Maximum step size along the sweep path relative to `min_extent` (guarantees
/// consecutive samples overlap by at least 60% of the body's thickness).
const CCD_STEP_RATIO: f32 = 0.75;
/// Floor on linear CCD march spacing (meters).
const CCD_MIN_STEP: f32 = 0.005;
/// Maximum linear march intervals per CCD sweep.
const CCD_MAX_STEPS: u32 = 128;
/// Binary-search refinement iterations once a hit bracket is located.
const CCD_BISECT_ITERS: u32 = 6;
/// Minimum approaching displacement ratio along obstacle normal for CCD hits.
const CCD_APPROACH_RATIO: f32 = 0.2;
/// Absolute cap on the normal approach threshold (meters).
const CCD_APPROACH_MAX: f32 = 0.015;
/// Maximum successive CCD bounces handled in a single substep.
const CCD_MAX_BOUNCES: u32 = 2;
/// Small skin padding added to swept AABBs.
const SWEPT_PAD: f32 = 2.0e-3;
/// Remaining time threshold below which bounce iteration terminates.
const MIN_REMAINING_DT: f32 = 1.0e-6;
/// Minimum displacement below which linear sweep is skipped.
const MIN_SWEEP_DIST: f32 = 1.0e-5;
/// Minimum displacement squared for computing a unit motion direction.
const MIN_DIR_SQ: f32 = 1.0e-10;

/// Linear and angular sweep interval for one CCD sub-step.
#[derive(Clone, Copy)]
struct SweepMotion {
	start_pos: Vec3,
	start_rot: Quat,
	disp: Vec3,
	total_ang: Vec3,
	duration: f32,
}

impl SweepMotion {
	fn pose_at(&self, template: &SimBody, frac: f32) -> SimBody {
		let mut probe = *template;
		probe.com_pos = self.start_pos + self.disp * frac;
		probe.rot = self.start_rot;
		probe.integrate_rotation(self.total_ang, self.duration * frac);
		probe
	}
}

#[derive(Clone, Copy)]
struct CcdHit {
	obstacle_idx: usize,
	toi: f32,
	hit_frac: f32,
	manifold: ContactManifold,
}

/// Integrates all awake dynamic bodies for one substep, applying swept CCD
/// whenever a body's displacement risks tunneling through a thin obstacle.
pub(crate) fn integrate_bodies_with_ccd(state: &mut PhysicsState, sub_dt: f32) {
	let body_count = state.bodies.len();

	for body_idx in 0..body_count {
		if state.bodies[body_idx].inv_mass <= 0.0 || state.bodies[body_idx].sleeping() {
			continue;
		}

		let total_lin = state.bodies[body_idx].lin_vel + state.bodies[body_idx].pseudo_lin;
		let total_ang = state.bodies[body_idx].ang_vel + state.bodies[body_idx].pseudo_ang;
		let disp = total_lin * sub_dt;
		let disp_len_sq = disp.length_squared();
		let dir_extent = directional_half_extent(&state.bodies[body_idx], disp, disp_len_sq);
		let trigger = (dir_extent * CCD_TRIGGER_RATIO).min(CCD_TRIGGER_MAX);

		if disp_len_sq <= trigger * trigger || state.bodies[body_idx].is_sensor() {
			advance_discrete(
				&mut state.bodies[body_idx],
				&state.shapes,
				disp,
				total_ang,
				sub_dt,
			);
			continue;
		}

		advance_body_ccd(state, body_idx, sub_dt);
	}
}

#[inline]
fn advance_discrete(
	body: &mut SimBody,
	shapes: &[LocalShape],
	disp: Vec3,
	total_ang: Vec3,
	sub_dt: f32,
) {
	body.com_pos += disp;
	body.integrate_rotation(total_ang, sub_dt);
	body.pseudo_lin = Vec3::ZERO;
	body.pseudo_ang = Vec3::ZERO;
	body.refresh_world_inertia();
	body.refresh_aabb(shapes);
}

/// Characteristic half-extent of `body` along its displacement direction,
/// preventing tall multi-part shapes with thin legs from triggering CCD during
/// slow vertical drops while still catching thin objects moving across their
/// thin axis.
#[inline]
fn directional_half_extent(body: &SimBody, disp: Vec3, disp_len_sq: f32) -> f32 {
	if disp_len_sq <= MIN_DIR_SQ {
		return body.min_extent;
	}

	let half_aabb = (body.aabb_max - body.aabb_min) * 0.5;
	let dir = disp * disp_len_sq.sqrt().recip();
	half_aabb.dot(dir.abs()).max(body.min_extent)
}

fn advance_body_ccd(state: &mut PhysicsState, body_idx: usize, sub_dt: f32) {
	let mut remaining = sub_dt;

	for _ in 0..CCD_MAX_BOUNCES {
		if remaining <= MIN_REMAINING_DT {
			break;
		}

		let body = state.bodies[body_idx];
		let total_lin = body.lin_vel + body.pseudo_lin;
		let total_ang = body.ang_vel + body.pseudo_ang;
		let disp = total_lin * remaining;

		if disp.length() <= MIN_SWEEP_DIST {
			state.bodies[body_idx].integrate_rotation(total_ang, remaining);
			break;
		}

		let motion = SweepMotion {
			start_pos: body.com_pos,
			start_rot: body.rot,
			disp,
			total_ang,
			duration: remaining,
		};
		collect_swept_candidates(&state.bodies, body_idx, disp, &mut state.ccd_candidates);

		if state.ccd_candidates.is_empty() {
			state.bodies[body_idx].com_pos = motion.start_pos + disp;
			state.bodies[body_idx].integrate_rotation(total_ang, remaining);
			break;
		}

		let Some(hit) = sweep_for_toi(
			&state.bodies,
			body_idx,
			&motion,
			&state.shapes,
			&state.meshes,
			&state.ccd_candidates,
			&mut state.mesh_buf,
		) else {
			state.bodies[body_idx].com_pos = motion.start_pos + disp;
			state.bodies[body_idx].integrate_rotation(total_ang, remaining);
			break;
		};

		apply_ccd_hit(state, body_idx, &motion, hit);
		remaining *= (1.0 - hit.toi).clamp(0.0, 1.0);
	}

	state.bodies[body_idx].pseudo_lin = Vec3::ZERO;
	state.bodies[body_idx].pseudo_ang = Vec3::ZERO;
	state.bodies[body_idx].refresh_world_inertia();
	state.bodies[body_idx].refresh_aabb(&state.shapes);
}

fn apply_ccd_hit(state: &mut PhysicsState, body_idx: usize, motion: &SweepMotion, hit: CcdHit) {
	let impact_probe = motion.pose_at(&state.bodies[body_idx], hit.hit_frac);
	state.ccd_impacts.clear();
	collect_approaching_contacts(
		&state.bodies[hit.obstacle_idx],
		&impact_probe,
		motion.disp,
		&state.shapes,
		&state.meshes,
		&mut state.mesh_buf,
		&mut state.ccd_impacts,
	);

	if state.ccd_impacts.is_empty() {
		state.ccd_impacts.push(hit.manifold);
	}

	let body = &mut state.bodies[body_idx];
	body.com_pos = motion.start_pos + motion.disp * hit.toi;
	body.rot = motion.start_rot;
	body.integrate_rotation(motion.total_ang, motion.duration * hit.toi);
	body.pseudo_lin = Vec3::ZERO;
	body.pseudo_ang = Vec3::ZERO;
	body.refresh_world_inertia();
	body.set_had_contact(true);

	if state.bodies[hit.obstacle_idx].inv_mass > 0.0 {
		state.bodies[hit.obstacle_idx].set_sleeping(false);
		state.bodies[hit.obstacle_idx].set_had_contact(true);
	}

	resolve_ccd_impacts(
		&mut state.bodies,
		hit.obstacle_idx,
		body_idx,
		&state.ccd_impacts,
	);

	let deepest = hit.manifold.deepest();
	state.events.push(CollisionEvent {
		entity_a: state.bodies[hit.obstacle_idx].entity,
		entity_b: state.bodies[body_idx].entity,
		point: deepest.point,
		normal: hit.manifold.normal,
		penetration: deepest.depth,
		is_sensor: false,
	});
}

fn collect_swept_candidates(
	bodies: &[SimBody],
	body_idx: usize,
	disp: Vec3,
	candidates: &mut Vec<usize>,
) {
	candidates.clear();
	let mover = &bodies[body_idx];
	let pad = Vec3::splat(SWEPT_PAD);
	let swept_min = mover.aabb_min.min(mover.aabb_min + disp) - pad;
	let swept_max = mover.aabb_max.max(mover.aabb_max + disp) + pad;

	for (idx, other) in bodies.iter().enumerate() {
		if idx == body_idx || other.is_sensor() {
			continue;
		}

		if !Collider::layers_interact(mover.layer, mover.mask, other.layer, other.mask) {
			continue;
		}

		if other.is_plane() || aabb_overlaps(swept_min, swept_max, other.aabb_min, other.aabb_max) {
			candidates.push(idx);
		}
	}
}

fn sweep_for_toi(
	bodies: &[SimBody],
	body_idx: usize,
	motion: &SweepMotion,
	shapes: &[LocalShape],
	meshes: &[MeshSnap],
	candidates: &[usize],
	mesh_buf: &mut Vec<ContactManifold>,
) -> Option<CcdHit> {
	let step_size = (bodies[body_idx].min_extent * CCD_STEP_RATIO).max(CCD_MIN_STEP);
	let steps = (motion.disp.length() / step_size)
		.ceil()
		.clamp(2.0, CCD_MAX_STEPS as f32) as u32;
	let inv_steps = 1.0 / steps as f32;

	let mut bracket: Option<(f32, f32, usize, ContactManifold)> = None;

	for step in 1..=steps {
		let frac = step as f32 * inv_steps;
		let probe = motion.pose_at(&bodies[body_idx], frac);

		if let Some((obs_idx, manifold)) = first_approaching_hit(
			&probe,
			motion.disp,
			bodies,
			shapes,
			meshes,
			candidates,
			mesh_buf,
		) {
			bracket = Some(((step - 1) as f32 * inv_steps, frac, obs_idx, manifold));
			break;
		}
	}

	let (mut low_frac, mut high_frac, mut hit_obs, mut hit_manifold) = bracket?;

	for _ in 0..CCD_BISECT_ITERS {
		let mid_frac = f32::midpoint(low_frac, high_frac);
		let probe = motion.pose_at(&bodies[body_idx], mid_frac);

		if let Some((obs_idx, manifold)) = first_approaching_hit(
			&probe,
			motion.disp,
			bodies,
			shapes,
			meshes,
			candidates,
			mesh_buf,
		) {
			high_frac = mid_frac;
			hit_obs = obs_idx;
			hit_manifold = manifold;
		} else {
			low_frac = mid_frac;
		}
	}

	Some(CcdHit {
		obstacle_idx: hit_obs,
		toi: low_frac,
		hit_frac: high_frac,
		manifold: hit_manifold,
	})
}

fn first_approaching_hit(
	probe: &SimBody,
	disp: Vec3,
	bodies: &[SimBody],
	shapes: &[LocalShape],
	meshes: &[MeshSnap],
	candidates: &[usize],
	mesh_buf: &mut Vec<ContactManifold>,
) -> Option<(usize, ContactManifold)> {
	let mut best: Option<(usize, ContactManifold, f32)> = None;

	for &obs_idx in candidates {
		let obstacle = &bodies[obs_idx];

		if let Some(manifold) =
			deepest_approaching_contact(obstacle, probe, disp, shapes, meshes, mesh_buf)
		{
			let depth = manifold.deepest().depth;

			if best.is_none_or(|(_, _, best_depth)| depth > best_depth) {
				best = Some((obs_idx, manifold, depth));
			}
		}
	}

	best.map(|(obs_idx, manifold, _)| (obs_idx, manifold))
}

/// Collects all approaching contact manifolds between `obstacle` (A) and
/// `probe` (B) across every sub-shape of both bodies.
fn collect_approaching_contacts(
	obstacle: &SimBody,
	probe: &SimBody,
	disp: Vec3,
	shapes: &[LocalShape],
	meshes: &[MeshSnap],
	mesh_buf: &mut Vec<ContactManifold>,
	out: &mut Vec<ContactManifold>,
) {
	let approach_limit = -(probe.min_extent * CCD_APPROACH_RATIO).min(CCD_APPROACH_MAX);
	let probe_parts = &shapes[probe.shape_start..probe.shape_start + probe.shape_count];

	if let Some(mesh_idx) = obstacle.mesh_index {
		collect_mesh_approaching(
			&meshes[mesh_idx].mesh,
			obstacle,
			probe,
			probe_parts,
			disp,
			approach_limit,
			mesh_buf,
			out,
		);
		return;
	}

	let obs_parts = &shapes[obstacle.shape_start..obstacle.shape_start + obstacle.shape_count];

	for obs_part in obs_parts {
		let posed_obs = obstacle.posed_part(obs_part);

		for probe_part in probe_parts {
			let posed_probe = probe.posed_part(probe_part);

			if let Some(manifold) = collide_shapes(&posed_obs, &posed_probe)
				&& disp.dot(manifold.normal) < approach_limit
			{
				out.push(manifold);
			}
		}
	}
}

#[allow(clippy::too_many_arguments)]
fn collect_mesh_approaching(
	mesh: &crate::triangle_mesh::TriangleMesh,
	obstacle: &SimBody,
	probe: &SimBody,
	probe_parts: &[LocalShape],
	disp: Vec3,
	approach_limit: f32,
	mesh_buf: &mut Vec<ContactManifold>,
	out: &mut Vec<ContactManifold>,
) {
	for part in probe_parts {
		let posed = probe.posed_part(part);
		mesh_buf.clear();
		collide_mesh_shape(mesh, obstacle.com_pos, obstacle.rot, &posed, 0.0, mesh_buf);

		for &manifold in mesh_buf.iter() {
			if disp.dot(manifold.normal) < approach_limit {
				out.push(manifold);
			}
		}
	}
}

/// Tests obstacle A vs moving probe B and returns the deepest manifold whose
/// normal opposes `disp` (meaning the probe is genuinely moving into A).
fn deepest_approaching_contact(
	obstacle: &SimBody,
	probe: &SimBody,
	disp: Vec3,
	shapes: &[LocalShape],
	meshes: &[MeshSnap],
	mesh_buf: &mut Vec<ContactManifold>,
) -> Option<ContactManifold> {
	let mut best: Option<(ContactManifold, f32)> = None;
	let probe_parts = &shapes[probe.shape_start..probe.shape_start + probe.shape_count];

	if let Some(mesh_idx) = obstacle.mesh_index {
		let mesh = &meshes[mesh_idx].mesh;

		for part in probe_parts {
			let posed = probe.posed_part(part);
			mesh_buf.clear();
			collide_mesh_shape(mesh, obstacle.com_pos, obstacle.rot, &posed, 0.0, mesh_buf);

			for &manifold in mesh_buf.iter() {
				consider_approaching(manifold, disp, probe.min_extent, &mut best);
			}
		}

		return best.map(|(manifold, _)| manifold);
	}

	let obs_parts = &shapes[obstacle.shape_start..obstacle.shape_start + obstacle.shape_count];

	for obs_part in obs_parts {
		let posed_obs = obstacle.posed_part(obs_part);

		for probe_part in probe_parts {
			let posed_probe = probe.posed_part(probe_part);

			if let Some(manifold) = collide_shapes(&posed_obs, &posed_probe) {
				consider_approaching(manifold, disp, probe.min_extent, &mut best);
			}
		}
	}

	best.map(|(manifold, _)| manifold)
}

#[inline]
fn consider_approaching(
	manifold: ContactManifold,
	disp: Vec3,
	min_extent: f32,
	best: &mut Option<(ContactManifold, f32)>,
) {
	let approach_limit = -(min_extent * CCD_APPROACH_RATIO).min(CCD_APPROACH_MAX);

	if disp.dot(manifold.normal) >= approach_limit {
		return;
	}

	let depth = manifold.deepest().depth;

	if best.is_none_or(|(_, best_depth)| depth > best_depth) {
		*best = Some((manifold, depth));
	}
}
