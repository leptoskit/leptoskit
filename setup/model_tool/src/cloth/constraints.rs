//! Deterministic XPBD cloth constraint builders and Gauss-Seidel/red-black sweeps:
//! anisotropic warp/weft stretch, bias shear, Bridson dihedral bending, and soft pin tethers.
use super::{fixtures::HARD_PIN_WEIGHT, panel::ClothPanel, solver::MaterialConfig};
use glam::Vec3;

const MIN_LEN_EPS: f32 = 1e-7;
const MIN_AREA_EPS: f32 = 1e-10;
const MIN_MASS_KG: f32 = 1e-7;
const MIN_DENOM_EPS: f32 = 1e-12;
const HARD_PIN_EPS: f32 = 1e-3;
const SOFT_PIN_MIN_WEIGHT: f32 = 1e-4;

const BEND_GROUP_COUNT: usize = 8;
const BEND_ROW_OFFSET: usize = 4;
const BEND_COL_OFFSET: usize = 6;

#[derive(Clone, Copy)]
pub(super) struct DistConstraint {
	pub(super) first: u32,
	pub(super) second: u32,
	pub(super) rest: f32,
	pub(super) compliance: f32,
}

#[derive(Clone, Copy)]
pub(super) struct BendConstraint {
	pub(super) p0: u32,
	pub(super) p1: u32,
	pub(super) p2: u32,
	pub(super) p3: u32,
	pub(super) compliance: f32,
}

pub(super) struct ConstraintSet {
	pub(super) dist_groups: Vec<Vec<DistConstraint>>,
	pub(super) bend_groups: Vec<Vec<BendConstraint>>,
}

fn border_scale(index: usize, count: usize) -> f32 {
	if index == 0 || index + 1 == count {
		0.5
	} else {
		1.0
	}
}

fn vertex_mass_and_pin(weight: f32, mass: f32, soft_pin_compliance: f32) -> (f32, f32) {
	if weight >= HARD_PIN_WEIGHT - HARD_PIN_EPS {
		return (0.0, 0.0);
	}

	let alpha = if weight > SOFT_PIN_MIN_WEIGHT {
		soft_pin_compliance / (weight * weight)
	} else {
		f32::INFINITY
	};
	(1.0 / mass, alpha)
}

/// Assigns area-lumped inverse masses (`0.0` on hard pins) and soft-pin XPBD compliances.
pub(super) fn build_vertex_masses(
	panel: &ClothPanel,
	material: &MaterialConfig,
) -> (Vec<f32>, Vec<f32>) {
	let cell_area = panel.rest_warp_len * panel.rest_weft_len;
	let base_mass = (material.areal_density_kg_m2 * cell_area).max(MIN_MASS_KG);
	let mut inv_mass = Vec::with_capacity(panel.vertex_count());
	let mut pin_alpha = Vec::with_capacity(panel.vertex_count());

	for row in 0..panel.rows {
		let row_scale = border_scale(row, panel.rows);

		for col in 0..panel.cols {
			let idx = row * panel.cols + col;
			let mass = base_mass * row_scale * border_scale(col, panel.cols);
			let (inv_m, alpha) =
				vertex_mass_and_pin(panel.pin_weights[idx], mass, material.soft_pin_compliance);
			inv_mass.push(inv_m);
			pin_alpha.push(alpha);
		}
	}

	(inv_mass, pin_alpha)
}

fn build_warp_and_weft(panel: &ClothPanel, mat: &MaterialConfig) -> [Vec<DistConstraint>; 4] {
	let (rows, cols) = (panel.rows, panel.cols);
	let vid = |row: usize, col: usize| (row * cols + col) as u32;
	let mut groups: [Vec<DistConstraint>; 4] = Default::default();

	for row in 0..rows {
		for col in 0..cols {
			if row + 1 < rows {
				let edge = DistConstraint {
					first: vid(row, col),
					second: vid(row + 1, col),
					rest: panel.rest_warp_len,
					compliance: mat.warp_compliance,
				};
				groups[2 + (row % 2)].push(edge);
			}

			if col + 1 < cols {
				let edge = DistConstraint {
					first: vid(row, col),
					second: vid(row, col + 1),
					rest: panel.rest_weft_len,
					compliance: mat.weft_compliance,
				};
				groups[col % 2].push(edge);
			}
		}
	}

	groups
}

fn build_shear_edges(panel: &ClothPanel, mat: &MaterialConfig) -> [Vec<DistConstraint>; 4] {
	let (rows, cols) = (panel.rows, panel.cols);
	let vid = |row: usize, col: usize| (row * cols + col) as u32;
	let mut groups: [Vec<DistConstraint>; 4] = Default::default();

	for row in 0..rows - 1 {
		let parity = row % 2;

		for col in 0..cols - 1 {
			groups[parity].push(DistConstraint {
				first: vid(row, col),
				second: vid(row + 1, col + 1),
				rest: panel.rest_diag_len,
				compliance: mat.shear_compliance,
			});
			groups[2 + parity].push(DistConstraint {
				first: vid(row + 1, col),
				second: vid(row, col + 1),
				rest: panel.rest_diag_len,
				compliance: mat.shear_compliance,
			});
		}
	}

	groups
}

fn build_bend_groups(rows: usize, cols: usize, compliance: f32) -> Vec<Vec<BendConstraint>> {
	let vid = |row: usize, col: usize| (row * cols + col) as u32;
	let mut groups = vec![Vec::new(); BEND_GROUP_COUNT];

	for row in 0..rows - 1 {
		for col in 0..cols - 1 {
			let slot = (row % 2) * 2 + (col % 2);
			groups[slot].push(BendConstraint {
				p0: vid(row, col),
				p1: vid(row + 1, col + 1),
				p2: vid(row + 1, col),
				p3: vid(row, col + 1),
				compliance,
			});
		}
	}

	for row in 1..rows - 1 {
		for col in 0..cols - 1 {
			groups[BEND_ROW_OFFSET + (row % 2)].push(BendConstraint {
				p0: vid(row, col),
				p1: vid(row, col + 1),
				p2: vid(row + 1, col + 1),
				p3: vid(row - 1, col),
				compliance,
			});
		}
	}

	for row in 0..rows - 1 {
		for col in 1..cols - 1 {
			groups[BEND_COL_OFFSET + (col % 2)].push(BendConstraint {
				p0: vid(row, col),
				p1: vid(row + 1, col),
				p2: vid(row, col - 1),
				p3: vid(row + 1, col + 1),
				compliance,
			});
		}
	}

	groups
}

/// Builds red-black colored weft, shear, warp, and dihedral bending constraint groups so
/// weft/shear resolve first and stiff warp constraints finish each sweep.
pub(super) fn build_constraints(panel: &ClothPanel, mat: &MaterialConfig) -> ConstraintSet {
	let [weft_even, weft_odd, warp_even, warp_odd] = build_warp_and_weft(panel, mat);
	let [diag_pos_even, diag_pos_odd, diag_neg_even, diag_neg_odd] = build_shear_edges(panel, mat);
	let bend_groups = build_bend_groups(panel.rows, panel.cols, mat.bend_compliance);

	ConstraintSet {
		dist_groups: vec![
			weft_even,
			weft_odd,
			diag_pos_even,
			diag_pos_odd,
			diag_neg_even,
			diag_neg_odd,
			warp_even,
			warp_odd,
		],
		bend_groups,
	}
}

/// Computes Bridson singularity-free signed dihedral fold angle `theta` and its exact
/// momentum-conserving gradients `[g0, g1, g2, g3]` for triangles `(p0, p1, p2)` and `(p1, p0, p3)`.
pub fn dihedral_angle_and_gradients(
	p0: Vec3,
	p1: Vec3,
	p2: Vec3,
	p3: Vec3,
) -> Option<(f32, [Vec3; 4])> {
	let edge = p1 - p0;
	let edge_len = edge.length();

	if edge_len <= MIN_LEN_EPS {
		return None;
	}

	let norm1_raw = edge.cross(p2 - p0);
	let norm2_raw = (p3 - p0).cross(edge);
	let area1 = norm1_raw.length();
	let area2 = norm2_raw.length();

	if area1 <= MIN_AREA_EPS || area2 <= MIN_AREA_EPS {
		return None;
	}

	let norm1 = norm1_raw / area1;
	let norm2 = norm2_raw / area2;
	let edge_hat = edge / edge_len;
	let cos_t = norm1.dot(norm2).clamp(-1., 1.);
	let sin_t = norm1.cross(norm2).dot(edge_hat);
	let theta = libm::atan2f(sin_t, cos_t);

	let grad2 = -norm1 * (edge_len / area1);
	let grad3 = -norm2 * (edge_len / area2);
	let proj2 = (p2 - p0).dot(edge_hat) / edge_len;
	let proj3 = (p3 - p0).dot(edge_hat) / edge_len;
	let grad1 = -(grad2 * proj2 + grad3 * proj3);
	let grad0 = -(grad2 * (1. - proj2) + grad3 * (1. - proj3));
	Some((theta, [grad0, grad1, grad2, grad3]))
}

pub(super) fn solve_dist_group(
	group: &[DistConstraint],
	lambdas: &mut [f32],
	pos: &mut [Vec3],
	inv_mass: &[f32],
	inv_dt2: f32,
) {
	for (edge, lambda) in group.iter().zip(lambdas.iter_mut()) {
		let first = edge.first as usize;
		let second = edge.second as usize;
		let w_first = inv_mass[first];
		let w_second = inv_mass[second];
		let w_sum = w_first + w_second;

		if w_sum == 0. {
			continue;
		}

		let diff = pos[first] - pos[second];
		let len = diff.length();

		if len <= MIN_LEN_EPS {
			continue;
		}

		let alpha_tilde = edge.compliance * inv_dt2;
		let dlambda = (-(len - edge.rest) - alpha_tilde * *lambda) / (w_sum + alpha_tilde);
		*lambda += dlambda;
		let corr = diff * (dlambda / len);

		if w_first > 0. {
			pos[first] += corr * w_first;
		}

		if w_second > 0. {
			pos[second] -= corr * w_second;
		}
	}
}

/// Applies XPBD dihedral angle updates across one color group of cloth hinges.
pub(super) fn solve_bend_group(
	group: &[BendConstraint],
	lambdas: &mut [f32],
	pos: &mut [Vec3],
	inv_mass: &[f32],
	inv_dt2: f32,
) {
	for (hinge, lambda) in group.iter().zip(lambdas.iter_mut()) {
		let ids = [
			hinge.p0 as usize,
			hinge.p1 as usize,
			hinge.p2 as usize,
			hinge.p3 as usize,
		];
		let weights = ids.map(|id| inv_mass[id]);

		if weights.iter().all(|&weight| weight == 0.) {
			continue;
		}

		let Some((theta, grads)) =
			dihedral_angle_and_gradients(pos[ids[0]], pos[ids[1]], pos[ids[2]], pos[ids[3]])
		else {
			continue;
		};

		let denom: f32 = weights
			.iter()
			.zip(&grads)
			.map(|(&weight, grad)| weight * grad.length_squared())
			.sum();
		let alpha_tilde = hinge.compliance * inv_dt2;
		let total_denom = denom + alpha_tilde;

		if total_denom <= MIN_DENOM_EPS {
			continue;
		}

		let dlambda = (-theta - alpha_tilde * *lambda) / total_denom;
		*lambda += dlambda;

		for slot in 0..4 {
			if weights[slot] > 0. {
				pos[ids[slot]] += grads[slot] * (weights[slot] * dlambda);
			}
		}
	}
}

pub(super) fn solve_soft_pins(
	pos: &mut [Vec3],
	rest_pos: &[Vec3],
	inv_mass: &[f32],
	pin_alpha: &[f32],
	inv_dt2: f32,
) {
	for idx in 0..pos.len() {
		let weight = inv_mass[idx];
		let alpha = pin_alpha[idx];

		if weight == 0. || !alpha.is_finite() {
			continue;
		}

		let diff = pos[idx] - rest_pos[idx];

		if diff.length_squared() <= MIN_LEN_EPS * MIN_LEN_EPS {
			continue;
		}

		let alpha_tilde = alpha * inv_dt2;
		let scale = -(weight / (weight + alpha_tilde));
		pos[idx] += diff * scale;
	}
}
