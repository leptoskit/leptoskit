//! Deterministic seated-figure body proxy (`16,000` triangles) and chair collider
//! (`4,000` triangles) totalling exactly `20,000` collider triangles, plus parametric
//! shoulder guide curves and `tucks` pin weights matching Worked Recipe 2.
use crate::kernel::{self, Mesh};
use anyhow::Result;
use glam::{DVec3, Vec3};
use std::f64::consts::PI;

/// Body proxy ring topology: `2 * 100 * (81 - 1) = 16,000` triangles.
pub const BODY_COLUMNS: usize = 100;
pub const BODY_SECTIONS: usize = 81;
/// Chair collider ring topology: `2 * 50 * (41 - 1) = 4,000` triangles.
pub const CHAIR_COLUMNS: usize = 50;
pub const CHAIR_SECTIONS: usize = 41;
/// Combined collider triangle count required by Task J (`16,000 + 4,000 = 20,000`).
pub const TASK_J_COLLIDER_TRIANGLES: usize = 20_000;

/// Worked Recipe 2 panel dimensions in metres (`[width, length]`).
pub const SASH_SIZE_M: [f32; 2] = [0.465, 1.21];
/// Worked Recipe 2 simulation panel vertex grid (`53 × 49 = 2,597` vertices).
pub const SASH_ROWS: usize = 53;
pub const SASH_COLS: usize = 49;

/// Soft pin weight assigned to interior rows in the `tucks` mask.
pub const INTERIOR_PIN_WEIGHT: f32 = 0.58;
/// Full hard-pin weight for tucked rows (`0, 1, 25..=27, 51, 52`) and locked ends.
pub const HARD_PIN_WEIGHT: f32 = 1.0;

const BODY_BASE_Y: f64 = 0.45;
const BODY_HEIGHT_M: f64 = 0.93;
const SHOULDER_LEVEL: f64 = 0.58;
const WAIST_LEVEL: f64 = 0.34;
const NECK_LEVEL: f64 = 0.74;
const HEAD_LEVEL: f64 = 0.86;
const HIP_LEVEL: f64 = 0.14;

const LAP_LEAN_M: f64 = 0.055;
const LAP_LEAN_SIGMA: f64 = 0.11;
const CHEST_LEAN_M: f64 = 0.022;
const CHEST_LEAN_LEVEL: f64 = 0.58;
const CHEST_LEAN_SIGMA: f64 = 0.16;
const HEAD_LEAN_M: f64 = 0.015;
const HEAD_LEAN_START: f64 = 0.76;
const HEAD_LEAN_END: f64 = 0.94;

const TORSO_BASE_X: f64 = 0.175;
const HIP_BULGE_X: f64 = 0.036;
const HIP_SIGMA_X: f64 = 0.13;
const WAIST_PINCH_X: f64 = 0.018;
const WAIST_SIGMA: f64 = 0.10;

const SHOULDER_BULGE_X: f64 = 0.092;
const SHOULDER_SIGMA_X: f64 = 0.10;
const NECK_DROP_X: f64 = 0.115;
const NECK_TAPER_START: f64 = 0.65;
const HEAD_BULGE: f64 = 0.030;
const HEAD_SIGMA: f64 = 0.07;

const TORSO_BASE_Z: f64 = 0.112;
const HIP_BULGE_Z: f64 = 0.048;
const WAIST_PINCH_Z: f64 = 0.014;
const CHEST_BULGE_Z: f64 = 0.022;
const CHEST_BULGE_LEVEL: f64 = 0.54;
const CHEST_BULGE_SIGMA: f64 = 0.12;
const NECK_DROP_Z: f64 = 0.056;

const DELTOID_GAIN: f64 = 0.06;
const DELTOID_SIGMA: f64 = 0.08;
const LAP_SHELF_M: f64 = 0.055;
const LAP_SHELF_SIGMA: f64 = 0.09;

const SPINE_GROOVE_M: f64 = 0.008;
const SPINE_GROOVE_LEVEL: f64 = 0.56;
const SPINE_GROOVE_SIGMA: f64 = 0.18;
const MIN_TORSO_RADIUS_M: f64 = 0.045;
const NECK_TUCK_GAIN: f64 = 0.12;
const NECK_TUCK_SIGMA: f64 = 0.035;

const CHAIR_SEAT_Y: f64 = 0.405;
const CHAIR_BACK_Z: f64 = -0.212;
const CHAIR_TURN_R: f64 = 0.065;
const CHAIR_SEAT_LEN: f64 = 0.44;
const CHAIR_BACK_LEN: f64 = 0.56;

const CHAIR_THICK_M: f64 = 0.028;
const CHAIR_CAP_EXPONENT: f64 = 0.4;
const CHAIR_END_DOME_M: f64 = 0.022;
const CHAIR_BASE_HALF_X: f64 = 0.265;
const CHAIR_TAPER_X: f64 = 0.022;

const DRAPE_ACROSS_X: f64 = 0.92;
const DRAPE_ACROSS_Y: f64 = -0.39;
const ARCH_RADIUS_M: f64 = 0.160;
const ARCH_LEG_M: f64 = 0.354;
const ARCH_ORIGIN: [f64; 3] = [0.245, 0.943, 0.012];
const GUIDE_FD_EPS: f64 = 1e-4;

const MIN_PATCH_ROWS: usize = 16;
const FRONT_PATCH_START: usize = 8;
const FRONT_PATCH_END: usize = 12;
const BACK_PATCH_START_OFFSET: usize = 13;
const BACK_PATCH_END_OFFSET: usize = 9;
const LOCKED_END_ROWS: usize = 3;
const LOCKED_END_COLS: usize = 3;
const SIDE_PATCH_MAX_COL: usize = 4;

fn smoothstep(edge0: f64, edge1: f64, value: f64) -> f64 {
	let frac = ((value - edge0) / (edge1 - edge0)).clamp(0., 1.);
	frac * frac * (3. - 2. * frac)
}

fn gaussian(value: f64, center: f64, sigma: f64) -> f64 {
	let delta = (value - center) / sigma;
	libm::exp(-0.5 * delta * delta)
}

fn torso_radii(height_frac: f64) -> (f64, f64, f64) {
	let neck_step = smoothstep(NECK_TAPER_START, NECK_LEVEL, height_frac);
	let head_gauss = gaussian(height_frac, HEAD_LEVEL, HEAD_SIGMA);

	let torso_x = TORSO_BASE_X + HIP_BULGE_X * gaussian(height_frac, HIP_LEVEL, HIP_SIGMA_X)
		- WAIST_PINCH_X * gaussian(height_frac, WAIST_LEVEL, WAIST_SIGMA)
		+ SHOULDER_BULGE_X * gaussian(height_frac, SHOULDER_LEVEL, SHOULDER_SIGMA_X)
		- NECK_DROP_X * neck_step
		+ HEAD_BULGE * head_gauss;
	let torso_z = TORSO_BASE_Z + HIP_BULGE_Z * gaussian(height_frac, HIP_LEVEL, LAP_LEAN_SIGMA)
		- WAIST_PINCH_Z * gaussian(height_frac, WAIST_LEVEL, WAIST_SIGMA)
		+ CHEST_BULGE_Z * gaussian(height_frac, CHEST_BULGE_LEVEL, CHEST_BULGE_SIGMA)
		- NECK_DROP_Z * neck_step
		+ HEAD_BULGE * head_gauss;
	let spine_z = LAP_LEAN_M * gaussian(height_frac, HIP_LEVEL, LAP_LEAN_SIGMA)
		+ CHEST_LEAN_M * gaussian(height_frac, CHEST_LEAN_LEVEL, CHEST_LEAN_SIGMA)
		+ HEAD_LEAN_M * smoothstep(HEAD_LEAN_START, HEAD_LEAN_END, height_frac);

	(torso_x, torso_z, spine_z)
}

/// Seated body proxy point as a closed outward-wound surface of lofted anatomical sections.
///
/// The spine rises smoothly from the seated pelvis (`y = 0.45 m`) through waist, chest,
/// shoulders, neck, and head crown (`y = 1.38 m`) with zero self-intersections.
fn seated_body_point(angle: f64, height_frac: f64) -> Vec3 {
	let pole_envelope = libm::sin(PI * height_frac);
	let pos_y = BODY_BASE_Y + BODY_HEIGHT_M * (0.5 - 0.5 * libm::cos(PI * height_frac));
	let (torso_x, torso_z, spine_z) = torso_radii(height_frac);

	let cos_angle = libm::cos(angle);
	let forward = -libm::sin(angle);
	let deltoid = 1.
		+ DELTOID_GAIN
			* cos_angle
			* cos_angle
			* gaussian(height_frac, SHOULDER_LEVEL, DELTOID_SIGMA);

	let lap_shelf = if forward > 0. {
		LAP_SHELF_M * forward * forward * gaussian(height_frac, HIP_LEVEL, LAP_SHELF_SIGMA)
	} else {
		0.
	};

	let spine_groove = if forward < 0. {
		let back = -forward;
		-SPINE_GROOVE_M
			* back * back
			* back * gaussian(height_frac, SPINE_GROOVE_LEVEL, SPINE_GROOVE_SIGMA)
	} else {
		0.
	};

	let radius_x = (torso_x * deltoid).max(MIN_TORSO_RADIUS_M) * pole_envelope;
	let radius_z = (torso_z + lap_shelf + spine_groove).max(MIN_TORSO_RADIUS_M) * pole_envelope;
	let neck_tuck = 1. - NECK_TUCK_GAIN * gaussian(height_frac, NECK_LEVEL, NECK_TUCK_SIGMA);

	DVec3::new(
		radius_x * neck_tuck * cos_angle,
		pos_y,
		spine_z + radius_z * neck_tuck * forward,
	)
	.as_vec3()
}

fn chair_spine_frame(arc_frac: f64) -> (DVec3, DVec3, DVec3) {
	let arc_len = 0.5 * PI * CHAIR_TURN_R;
	let total = CHAIR_SEAT_LEN + arc_len + CHAIR_BACK_LEN;
	let dist = arc_frac.clamp(0., 1.) * total;

	if dist <= CHAIR_SEAT_LEN {
		let seat_z = CHAIR_BACK_Z + CHAIR_TURN_R + (CHAIR_SEAT_LEN - dist);

		return (
			DVec3::new(0., CHAIR_SEAT_Y, seat_z),
			DVec3::new(0., 0., -1.),
			DVec3::new(0., 1., 0.),
		);
	}

	if dist <= CHAIR_SEAT_LEN + arc_len {
		let phi = (dist - CHAIR_SEAT_LEN) / CHAIR_TURN_R;
		let sin_phi = libm::sin(phi);
		let cos_phi = libm::cos(phi);
		let center_y = CHAIR_SEAT_Y + CHAIR_TURN_R;
		let center_z = CHAIR_BACK_Z + CHAIR_TURN_R;

		return (
			DVec3::new(
				0.,
				center_y - CHAIR_TURN_R * cos_phi,
				center_z - CHAIR_TURN_R * sin_phi,
			),
			DVec3::new(0., sin_phi, -cos_phi),
			DVec3::new(0., cos_phi, sin_phi),
		);
	}

	let up_dist = dist - CHAIR_SEAT_LEN - arc_len;
	let back_y = CHAIR_SEAT_Y + CHAIR_TURN_R + up_dist;

	(
		DVec3::new(0., back_y, CHAIR_BACK_Z),
		DVec3::new(0., 1., 0.),
		DVec3::new(0., 0., 1.),
	)
}

/// Seated chair collider point as a closed outward-wound contoured seat-and-back shell.
///
/// Swept along a C1 seat-plus-backrest centerline with corner bend radius `65 mm > 28 mm`
/// half-thickness so adjacent rings never fold or self-intersect.
fn chair_point(angle: f64, frac: f64) -> Vec3 {
	let arc_frac = 0.5 - 0.5 * libm::cos(PI * frac);
	let (center, tangent, normal) = chair_spine_frame(arc_frac);
	let cap = libm::sin(PI * frac);
	let profile = libm::pow(cap, CHAIR_CAP_EXPONENT);
	let end_dome = -CHAIR_END_DOME_M * libm::cos(PI * frac) * (1. - cap);

	let cos_angle = libm::cos(angle);
	let forward_norm = -libm::sin(angle);
	let half_x = (CHAIR_BASE_HALF_X - CHAIR_TAPER_X * arc_frac) * profile;
	let half_norm = CHAIR_THICK_M * profile;

	(center
		+ tangent * end_dome
		+ DVec3::X * (half_x * cos_angle)
		+ normal * (half_norm * forward_norm))
		.as_vec3()
}

/// Builds the posed `16,000`-triangle seated body proxy and `4,000`-triangle chair collider.
pub fn seated_colliders() -> Result<(Mesh, Mesh)> {
	let body = kernel::rings(BODY_COLUMNS, BODY_SECTIONS, seated_body_point)?;
	let chair = kernel::rings(CHAIR_COLUMNS, CHAIR_SECTIONS, chair_point)?;
	Ok((body, chair))
}

/// Orthonormal tilted drape plane `(across, plane_up, forward)` for the Worked Recipe 2
/// shoulder sash: runs diagonally from front waist up over the right shoulder cap and down
/// the back with zero geodesic lateral twist and full clearance from the neck and head.
pub fn shoulder_drape_axes() -> (DVec3, DVec3, DVec3) {
	let across = DVec3::new(DRAPE_ACROSS_X, DRAPE_ACROSS_Y, 0.0).normalize();
	let forward = DVec3::Z;
	let plane_up = forward.cross(across).normalize();
	(across, plane_up, forward)
}

/// Evaluates the C1 stadium-arch shoulder-sash centerline curve `curve_t in [0, 1]`.
///
/// Climbs diagonally up the front chest, wraps over the right shoulder cap along a broad
/// constant-radius semicircle (`R = 0.160 m`), and descends the back cleanly between the
/// seated torso and chair backrest.
pub fn shoulder_guide_center(curve_t: f64) -> DVec3 {
	let (_, plane_up, forward) = shoulder_drape_axes();
	let arc_len = PI * ARCH_RADIUS_M;
	let total = 2.0 * ARCH_LEG_M + arc_len;
	let dist = curve_t.clamp(0., 1.) * total;

	let (up_coord, fwd_coord) = if dist < ARCH_LEG_M {
		(dist - ARCH_LEG_M, ARCH_RADIUS_M)
	} else if dist <= ARCH_LEG_M + arc_len {
		let angle = (dist - ARCH_LEG_M) / ARCH_RADIUS_M;
		(
			ARCH_RADIUS_M * libm::sin(angle),
			ARCH_RADIUS_M * libm::cos(angle),
		)
	} else {
		(-(dist - ARCH_LEG_M - arc_len), -ARCH_RADIUS_M)
	};

	DVec3::from_array(ARCH_ORIGIN) + plane_up * up_coord + forward * fwd_coord
}

/// Outward normal along the planar shoulder guide curve (`across × tangent`).
pub fn shoulder_guide_outward(curve_t: f64, _pos: DVec3) -> DVec3 {
	let (across, _, _) = shoulder_drape_axes();
	let prev = shoulder_guide_center((curve_t - GUIDE_FD_EPS).max(0.));
	let next = shoulder_guide_center((curve_t + GUIDE_FD_EPS).min(1.));
	let tangent = (next - prev).normalize();
	across.cross(tangent).normalize()
}

fn is_hard_pin_row(row: usize, rows: usize) -> bool {
	let mid = rows / 2;
	row <= 1 || row + 2 >= rows || (row + 1 >= mid && row <= mid + 1)
}

fn is_side_patch_row(row: usize, rows: usize) -> bool {
	let in_front = (FRONT_PATCH_START..=FRONT_PATCH_END).contains(&row);
	let in_back = row + BACK_PATCH_START_OFFSET >= rows && row + BACK_PATCH_END_OFFSET <= rows;
	rows >= MIN_PATCH_ROWS && (in_front || in_back)
}

fn is_locked_end_corner(row: usize, col: usize, rows: usize, cols: usize) -> bool {
	let end_row = row < LOCKED_END_ROWS || row + LOCKED_END_ROWS >= rows;
	let end_col = col < LOCKED_END_COLS || col + LOCKED_END_COLS >= cols;
	end_row && end_col
}

/// Builds the Worked Recipe 2 `tucks` pin-weight mask for a `rows × cols` panel.
///
/// - Zero-based rows `0, 1, 25..=27, 51, 52` carry full weight `1.0` (hard pins: `0.0 mm` drift).
/// - Side tuck patch near the outer seam and locked hem corners carry full weight `1.0`.
/// - All remaining interior vertices carry weight `0.58` (soft guide tether).
pub fn tucks_pin_mask(rows: usize, cols: usize) -> Vec<f32> {
	let mut weights = vec![INTERIOR_PIN_WEIGHT; rows * cols];

	for row in 0..rows {
		let hard_row = is_hard_pin_row(row, rows);
		let side_row = is_side_patch_row(row, rows);

		for col in 0..cols {
			let pinned = hard_row
				|| (side_row && col <= SIDE_PATCH_MAX_COL)
				|| is_locked_end_corner(row, col, rows, cols);

			if pinned {
				weights[row * cols + col] = HARD_PIN_WEIGHT;
			}
		}
	}

	weights
}
