//! Deterministic XPBD cloth solver with anisotropic woven cotton stretch, bias shear,
//! singularity-free Bridson dihedral bending, soft & hard pin masks, body/chair collision
//! with Coulomb friction, and spatial-hash self-contact (`selfGapMm = 5 mm`).
//!
//! All parallel loops write to disjoint per-vertex slots, ensuring bit-for-bit identical
//! output across 1, 2, 4, 10 host threads and `wasm32-unknown-unknown`.
pub use super::constraints::dihedral_angle_and_gradients;

use super::{
	collider::{ColliderScene, ColliderTree},
	constraints::{
		ConstraintSet, build_constraints, build_vertex_masses, solve_bend_group, solve_dist_group,
		solve_soft_pins,
	},
	panel::ClothPanel,
	self_contact::{SelfContactScratch, resolve_self_contacts},
};
use glam::Vec3;
#[cfg(feature = "host")]
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

/// Worked Recipe 2 default frame count (`13`).
pub const DEFAULT_FRAMES: usize = 13;
/// Worked Recipe 2 default frame rate (`30 Hz`).
pub const DEFAULT_HZ: f32 = 30.0;
/// Worked Recipe 2 default substeps per frame (`6`, total `78` substeps).
pub const DEFAULT_SUBSTEPS: usize = 6;
/// XPBD constraint sweep iterations per substep.
pub const DEFAULT_ITERATIONS: usize = 4;
/// Worked Recipe 2 body & chair collision gap (`5 mm`).
pub const DEFAULT_GAP_MM: f32 = 5.0;
/// Worked Recipe 2 self-contact minimum separation (`5 mm`).
pub const DEFAULT_SELF_GAP_MM: f32 = 5.0;

const GRAVITY_Y: f32 = -9.81;
const MIN_LEN_EPS: f32 = 1e-7;
const MAX_SPEED_M_S: f32 = 4.0;
const FINAL_POLISH_PASSES: usize = 3;
const INTERIOR_CLEARANCE_MM: f32 = 1.5;
const MM_TO_M: f32 = 0.001;
#[cfg(feature = "host")]
const PARALLEL_CHUNK: usize = 64;

/// Calibrated physical parameters for a woven textile (defaults: medium woven cotton).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MaterialConfig {
	pub name: String,
	/// Fabric areal density in `kg / m^2` (woven cotton: `0.22 kg/m^2`).
	pub areal_density_kg_m2: f32,
	/// Warp-direction stretch compliance (`m / N`).
	pub warp_compliance: f32,
	/// Weft-direction stretch compliance (`m / N`, slightly softer than warp).
	pub weft_compliance: f32,
	/// Bias shear compliance (`m / N`).
	pub shear_compliance: f32,
	/// Dihedral bending compliance (`1 / (N * m)`).
	pub bend_compliance: f32,
	/// Soft pin base compliance (`m / N`) scaled by `1 / weight^2` for `0 < weight < 1`.
	pub soft_pin_compliance: f32,
	/// Velocity air damping rate (`1 / s`).
	pub damping: f32,
	/// Coulomb friction coefficient against body and chair colliders.
	pub friction: f32,
}

impl MaterialConfig {
	/// Calibrated woven cotton (`220 gsm`, anisotropic warp/weft, supple shear and drape).
	pub fn cotton() -> Self {
		Self {
			name: "cotton".to_owned(),
			areal_density_kg_m2: 0.22,
			warp_compliance: 5.0e-5,
			weft_compliance: 2.0e-4,
			shear_compliance: 2.0e-2,
			bend_compliance: 2.5e5,
			soft_pin_compliance: 3.6,
			damping: 3.5,
			friction: 0.45,
		}
	}
}

impl Default for MaterialConfig {
	fn default() -> Self {
		Self::cotton()
	}
}

/// Parameters controlling the XPBD `settle` stage.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettleConfig {
	pub frames: usize,
	pub hz: f32,
	pub substeps: usize,
	pub iterations: usize,
	pub gap_mm: f32,
	pub self_gap_mm: f32,
	pub gravity: [f32; 3],
	pub material: MaterialConfig,
}

impl Default for SettleConfig {
	fn default() -> Self {
		Self {
			frames: DEFAULT_FRAMES,
			hz: DEFAULT_HZ,
			substeps: DEFAULT_SUBSTEPS,
			iterations: DEFAULT_ITERATIONS,
			gap_mm: DEFAULT_GAP_MM,
			self_gap_mm: DEFAULT_SELF_GAP_MM,
			gravity: [0., GRAVITY_Y, 0.],
			material: MaterialConfig::cotton(),
		}
	}
}

impl SettleConfig {
	/// Total number of XPBD substeps (`frames * substeps`).
	pub const fn total_substeps(&self) -> usize {
		self.frames * self.substeps
	}

	/// Substep time increment in seconds.
	pub fn substep_dt(&self) -> f32 {
		1. / (self.hz * self.substeps as f32)
	}
}

/// Final settled state returned by [`settle`].
#[derive(Clone, Debug)]
pub struct SettledState {
	pub positions: Vec<Vec3>,
	pub velocities: Vec<Vec3>,
	pub substeps_executed: usize,
	pub collider_contacts: usize,
	pub self_contacts_resolved: usize,
}

fn project_vertex_collider(
	pos: &mut Vec3,
	prev: Vec3,
	collider: &ColliderTree,
	gap_m: f32,
	friction: f32,
) -> bool {
	let hit = collider.signed_distance(*pos);

	if hit.signed_dist >= gap_m {
		return false;
	}

	let normal = hit.push_normal;
	let pen = gap_m - hit.signed_dist;
	let projected = hit.closest_point + normal * gap_m;
	let delta = projected - prev;
	let tangent = delta - normal * delta.dot(normal);
	let tangent_len = tangent.length();

	let next = if tangent_len > MIN_LEN_EPS && friction > 0. {
		let cancel = ((friction * pen) / tangent_len).min(1.0);
		projected - tangent * cancel
	} else {
		projected
	};

	let recheck = collider.signed_distance(next);
	*pos = if recheck.signed_dist < gap_m {
		recheck.closest_point + recheck.push_normal * gap_m
	} else {
		next
	};

	true
}

fn max_push(current: Vec3, candidate: Vec3) -> Vec3 {
	if candidate.length_squared() > current.length_squared() {
		candidate
	} else {
		current
	}
}

fn sample_collider_push(sample: Vec3, collider: &ColliderTree, min_interior_m: f32) -> Vec3 {
	let hit = collider.signed_distance(sample);

	if hit.signed_dist < min_interior_m {
		hit.push_normal * (min_interior_m - hit.signed_dist)
	} else {
		Vec3::ZERO
	}
}

fn chord_face_push(pts: [Vec3; 3], scene: &ColliderScene, min_interior_m: f32) -> Vec3 {
	let samples = [
		(pts[0] + pts[1]) * 0.5,
		(pts[1] + pts[2]) * 0.5,
		(pts[2] + pts[0]) * 0.5,
		(pts[0] + pts[1] + pts[2]) / 3.0,
	];
	let mut best = Vec3::ZERO;

	for sample in samples {
		best = max_push(
			best,
			sample_collider_push(sample, &scene.body, min_interior_m),
		);
		best = max_push(
			best,
			sample_collider_push(sample, &scene.chair, min_interior_m),
		);
	}

	best
}

fn accumulate_face_lifts(
	faces: &[[usize; 3]],
	pushes: &[Vec3],
	inv_mass: &[f32],
	lift: &mut [Vec3],
) {
	for (&tri_ids, &push) in faces.iter().zip(pushes) {
		let push_sq = push.length_squared();

		if push_sq <= 0. {
			continue;
		}

		for vid in tri_ids {
			if inv_mass[vid] > 0. && push_sq > lift[vid].length_squared() {
				lift[vid] = push;
			}
		}
	}
}

struct SolverBuffers {
	pos: Vec<Vec3>,
	prev_pos: Vec<Vec3>,
	vel: Vec<Vec3>,
	inv_mass: Vec<f32>,
	pin_alpha: Vec<f32>,
	dist_lambdas: Vec<Vec<f32>>,
	bend_lambdas: Vec<Vec<f32>>,
	scratch: SelfContactScratch,
}

impl SolverBuffers {
	fn new(panel: &ClothPanel, config: &SettleConfig, constraints: &ConstraintSet) -> Self {
		let count = panel.vertex_count();
		let (inv_mass, pin_alpha) = build_vertex_masses(panel, &config.material);
		let dist_lambdas = constraints
			.dist_groups
			.iter()
			.map(|group| vec![0.; group.len()])
			.collect();
		let bend_lambdas = constraints
			.bend_groups
			.iter()
			.map(|group| vec![0.; group.len()])
			.collect();

		Self {
			pos: panel.positions.clone(),
			prev_pos: panel.positions.clone(),
			vel: vec![Vec3::ZERO; count],
			inv_mass,
			pin_alpha,
			dist_lambdas,
			bend_lambdas,
			scratch: SelfContactScratch::new(count, panel.faces.len()),
		}
	}

	fn predict(&mut self, gravity: Vec3, damp: f32, step_dt: f32) {
		for idx in 0..self.pos.len() {
			self.prev_pos[idx] = self.pos[idx];

			if self.inv_mass[idx] > 0. {
				self.vel[idx] = self.vel[idx] * damp + gravity * step_dt;
				self.pos[idx] += self.vel[idx] * step_dt;
			}
		}

		for bucket in &mut self.dist_lambdas {
			bucket.fill(0.);
		}

		for bucket in &mut self.bend_lambdas {
			bucket.fill(0.);
		}
	}

	fn solve_constraints(
		&mut self,
		panel: &ClothPanel,
		constraints: &ConstraintSet,
		iterations: usize,
		inv_dt2: f32,
	) {
		for _ in 0..iterations {
			for (group, lambdas) in constraints.dist_groups.iter().zip(&mut self.dist_lambdas) {
				solve_dist_group(group, lambdas, &mut self.pos, &self.inv_mass, inv_dt2);
			}

			for (group, lambdas) in constraints.bend_groups.iter().zip(&mut self.bend_lambdas) {
				solve_bend_group(group, lambdas, &mut self.pos, &self.inv_mass, inv_dt2);
			}

			solve_soft_pins(
				&mut self.pos,
				&panel.positions,
				&self.inv_mass,
				&self.pin_alpha,
				inv_dt2,
			);
		}
	}

	fn resolve_colliders(&mut self, scene: &ColliderScene, gap_m: f32, friction: f32) -> usize {
		let prev = &self.prev_pos;
		let inv_mass = &self.inv_mass;
		let resolve_one = |idx: usize, point: &mut Vec3| -> usize {
			if inv_mass[idx] == 0. {
				return 0;
			}

			let body_hit = usize::from(project_vertex_collider(
				point,
				prev[idx],
				&scene.body,
				gap_m,
				friction,
			));
			let chair_hit = usize::from(project_vertex_collider(
				point,
				prev[idx],
				&scene.chair,
				gap_m,
				friction,
			));
			body_hit + chair_hit
		};

		#[cfg(feature = "host")]
		{
			self.pos
				.par_iter_mut()
				.enumerate()
				.with_min_len(PARALLEL_CHUNK)
				.map(|(idx, point)| resolve_one(idx, point))
				.sum()
		}

		#[cfg(not(feature = "host"))]
		{
			self.pos
				.iter_mut()
				.enumerate()
				.map(|(idx, point)| resolve_one(idx, point))
				.sum()
		}
	}

	fn enforce_chord_clearance(
		&mut self,
		faces: &[[usize; 3]],
		scene: &ColliderScene,
		min_interior_m: f32,
	) {
		let eval_face = |tri_ids: &[usize; 3]| {
			let pts = tri_ids.map(|id| self.pos[id]);
			chord_face_push(pts, scene, min_interior_m)
		};

		#[cfg(feature = "host")]
		let pushes: Vec<Vec3> = faces.par_iter().map(eval_face).collect();
		#[cfg(not(feature = "host"))]
		let pushes: Vec<Vec3> = faces.iter().map(eval_face).collect();

		let mut lift = vec![Vec3::ZERO; self.pos.len()];
		accumulate_face_lifts(faces, &pushes, &self.inv_mass, &mut lift);

		for (point, delta) in self.pos.iter_mut().zip(lift) {
			*point += delta;
		}
	}

	fn update_velocities(&mut self, inv_dt: f32) {
		for idx in 0..self.pos.len() {
			if self.inv_mass[idx] == 0. {
				continue;
			}

			let next_vel = (self.pos[idx] - self.prev_pos[idx]) * inv_dt;
			self.vel[idx] = next_vel.clamp_length_max(MAX_SPEED_M_S);
		}
	}
}

/// Runs deterministic XPBD cloth settling (`frames * substeps`) with body/chair/self contact.
pub fn settle(panel: &ClothPanel, scene: &ColliderScene, config: &SettleConfig) -> SettledState {
	let constraints = build_constraints(panel, &config.material);
	let mut state = SolverBuffers::new(panel, config, &constraints);

	let total_substeps = config.total_substeps();
	let step_dt = config.substep_dt();
	let inv_dt = 1. / step_dt;
	let inv_dt2 = inv_dt * inv_dt;
	let gravity = Vec3::from_array(config.gravity);
	let damp = libm::expf(-config.material.damping * step_dt);
	let gap_m = config.gap_mm * MM_TO_M;
	let self_gap_m = config.self_gap_mm * MM_TO_M;

	let mut collider_contacts = 0_usize;
	let mut self_contacts_resolved = 0_usize;

	for _ in 0..total_substeps {
		state.predict(gravity, damp, step_dt);
		state.solve_constraints(panel, &constraints, config.iterations, inv_dt2);
		collider_contacts += state.resolve_colliders(scene, gap_m, config.material.friction);

		let self_hits = resolve_self_contacts(
			&mut state.pos,
			&state.inv_mass,
			panel,
			self_gap_m,
			&mut state.scratch,
		);
		self_contacts_resolved += self_hits;

		if self_hits > 0 {
			collider_contacts += state.resolve_colliders(scene, gap_m, 0.0);
		}

		state.update_velocities(inv_dt);
	}

	let interior_clear_m = INTERIOR_CLEARANCE_MM * MM_TO_M;

	for _ in 0..FINAL_POLISH_PASSES {
		self_contacts_resolved += resolve_self_contacts(
			&mut state.pos,
			&state.inv_mass,
			panel,
			self_gap_m,
			&mut state.scratch,
		);
		state.enforce_chord_clearance(&panel.faces, scene, interior_clear_m);
		state.prev_pos.copy_from_slice(&state.pos);
		collider_contacts += state.resolve_colliders(scene, gap_m, 0.0);
	}

	SettledState {
		positions: state.pos,
		velocities: state.vel,
		substeps_executed: total_substeps,
		collider_contacts,
		self_contacts_resolved,
	}
}
