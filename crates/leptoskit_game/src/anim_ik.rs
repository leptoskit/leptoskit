//! Skeletal animation blending ([`BlendSpace1D`], [`BlendSpace2D`], additive
//! layers) and pure-Rust inverse kinematics ([`solve_two_bone_ik`],
//! [`FabrikSolver`]).

// The parts of the module still use each other.
#![allow(deprecated)]

use glam::Quat;
use glam::Vec2;
use glam::Vec3;

/// Single joint local TRS pose sample.
#[derive(Debug, Clone, Copy, PartialEq)]
#[deprecated(
	since = "0.6.0",
	note = "nothing in the engine plays these poses; `Character` blends captured motion on a model"
)]
pub struct PoseTransform {
	/// Joint local translation.
	pub translation: Vec3,
	/// Joint local unit rotation.
	pub rotation: Quat,
	/// Joint local scale.
	pub scale: Vec3,
}

impl Default for PoseTransform {
	fn default() -> Self {
		Self::IDENTITY
	}
}

impl PoseTransform {
	/// Identity pose transform.
	pub const IDENTITY: Self = Self {
		translation: Vec3::ZERO,
		rotation: Quat::IDENTITY,
		scale: Vec3::ONE,
	};

	/// Shortest-arc interpolation between `self` and `other`.
	#[must_use]
	pub fn lerp(&self, other: &Self, t: f32) -> Self {
		let weight = t.clamp(0.0, 1.0);
		let rot_a = self.rotation.normalize();
		let mut rot_b = other.rotation.normalize();

		if rot_a.dot(rot_b) < 0.0 {
			rot_b = -rot_b;
		}

		Self {
			translation: self.translation.lerp(other.translation, weight),
			rotation: rot_a.slerp(rot_b, weight).normalize(),
			scale: self.scale.lerp(other.scale, weight),
		}
	}
}

/// Complete pose for a skeleton's ordered joint array.
#[derive(Debug, Clone, Default, PartialEq)]
#[deprecated(
	since = "0.6.0",
	note = "nothing in the engine plays these poses; `Character` blends captured motion on a model"
)]
pub struct SkeletonPose {
	/// Local transforms per joint index.
	pub joints: Vec<PoseTransform>,
}

impl SkeletonPose {
	/// Creates an identity pose for `joint_count` joints.
	#[must_use]
	pub fn identity(joint_count: usize) -> Self {
		Self {
			joints: vec![PoseTransform::IDENTITY; joint_count],
		}
	}

	/// Blends two skeleton poses with weight `t ∈ [0, 1]`.
	#[must_use]
	pub fn blend(&self, other: &Self, t: f32) -> Self {
		let count = self.joints.len().min(other.joints.len());
		let mut joints = Vec::with_capacity(count);

		for idx in 0..count {
			joints.push(self.joints[idx].lerp(&other.joints[idx], t));
		}

		Self { joints }
	}

	/// Applies an additive pose delta (`additive - reference`) scaled by `weight`
	/// on top of `self` (ideal for upper-body aim offsets, recoil, breathing).
	#[must_use]
	pub fn apply_additive(&self, reference: &Self, additive: &Self, weight: f32) -> Self {
		let w = weight.clamp(0.0, 1.0);
		let count = self
			.joints
			.len()
			.min(reference.joints.len())
			.min(additive.joints.len());
		let mut joints = Vec::with_capacity(count);

		for idx in 0..count {
			let base = self.joints[idx];
			let ref_j = reference.joints[idx];
			let add_j = additive.joints[idx];
			let delta_t = add_j.translation - ref_j.translation;

			let delta_r =
				(add_j.rotation.normalize() * ref_j.rotation.normalize().conjugate()).normalize();
			let scaled_r = Quat::IDENTITY.slerp(delta_r, w).normalize();
			let delta_s = add_j.scale - ref_j.scale;
			joints.push(PoseTransform {
				translation: base.translation + delta_t * w,
				rotation: (scaled_r * base.rotation.normalize()).normalize(),
				scale: base.scale + delta_s * w,
			});
		}

		Self { joints }
	}
}

/// 1D parametric animation blend space (e.g., idle -> walk -> run by speed).
#[derive(Debug, Clone, Default)]
#[deprecated(
	since = "0.6.0",
	note = "nothing in the engine plays these poses; `Character` blends captured motion on a model"
)]
pub struct BlendSpace1D {
	/// Sorted `(parameter_value, pose_index)` samples.
	samples: Vec<(f32, usize)>,
}

impl BlendSpace1D {
	/// Creates an empty 1D blend space.
	#[must_use]
	pub const fn new() -> Self {
		Self {
			samples: Vec::new(),
		}
	}

	/// Adds a sample at scalar parameter `param` referencing `pose_index`.
	pub fn add_sample(&mut self, param: f32, pose_index: usize) -> &mut Self {
		self.samples.push((param, pose_index));
		self.samples.sort_by(|a, b| a.0.total_cmp(&b.0));
		self
	}

	/// Evaluates the two bracketing samples and blend factor `(idx_a, idx_b, weight)`.
	#[must_use]
	pub fn sample_weights(&self, param: f32) -> Option<(usize, usize, f32)> {
		let first = *self.samples.first()?;

		if self.samples.len() == 1 || param <= first.0 {
			return Some((first.1, first.1, 0.0));
		}

		let last = *self.samples.last()?;

		if param >= last.0 {
			return Some((last.1, last.1, 0.0));
		}

		for pair in self.samples.windows(2) {
			let (p0, idx0) = pair[0];

			let (p1, idx1) = pair[1];

			if param >= p0 && param <= p1 {
				let span = (p1 - p0).max(1.0e-6);
				let t = ((param - p0) / span).clamp(0.0, 1.0);

				return Some((idx0, idx1, t));
			}
		}

		Some((last.1, last.1, 0.0))
	}

	/// Evaluates and blends a [`SkeletonPose`] from `poses` at `param`.
	#[must_use]
	pub fn evaluate(&self, param: f32, poses: &[SkeletonPose]) -> Option<SkeletonPose> {
		let (a, b, t) = self.sample_weights(param)?;
		let pose_a = poses.get(a)?;
		let pose_b = poses.get(b)?;
		Some(pose_a.blend(pose_b, t))
	}
}

/// 2D parametric animation blend space (e.g., locomotion velocity `(strafe, forward)`).
///
/// Computes normalized smooth polar/inverse-distance weights across arbitrary 2D
/// sample layouts with exact reproduction at every sample point.
#[derive(Debug, Clone, Default)]
#[deprecated(
	since = "0.6.0",
	note = "nothing in the engine plays these poses; `Character` blends captured motion on a model"
)]
pub struct BlendSpace2D {
	samples: Vec<(Vec2, usize)>,
}

impl BlendSpace2D {
	/// Creates an empty 2D blend space.
	#[must_use]
	pub const fn new() -> Self {
		Self {
			samples: Vec::new(),
		}
	}

	/// Adds a 2D sample coordinate referencing `pose_index`.
	pub fn add_sample(&mut self, coord: Vec2, pose_index: usize) -> &mut Self {
		self.samples.push((coord, pose_index));
		self
	}

	/// Computes normalized `(pose_index, weight)` pairs summing to `1.0`.
	#[must_use]
	pub fn sample_weights(&self, query: Vec2) -> Vec<(usize, f32)> {
		if self.samples.is_empty() {
			return Vec::new();
		}

		if self.samples.len() == 1 {
			return vec![(self.samples[0].1, 1.0)];
		}

		// Exact hit check.
		for &(coord, pose_idx) in &self.samples {
			if (query - coord).length_squared() < 1.0e-8 {
				return vec![(pose_idx, 1.0)];
			}
		}

		// Gradient-band (Johansen) style 2D polar influence weights: smooth C1
		// falloff that honors directional separation and sums to 1.0.
		let mut raw = Vec::with_capacity(self.samples.len());

		let mut sum = 0.0_f32;

		for (i, &(pi, pose_i)) in self.samples.iter().enumerate() {
			let mut min_w = 1.0_f32;

			for (j, &(pj, _)) in self.samples.iter().enumerate() {
				if i == j {
					continue;
				}

				let ij = pj - pi;
				let iq = query - pi;
				let denom = ij.length_squared();

				if denom > 1.0e-8 {
					let h = 1.0 - iq.dot(ij) / denom;
					min_w = min_w.min(h);
				}
			}

			let w = min_w.max(0.0);

			if w > 1.0e-5 {
				raw.push((pose_i, w));
				sum += w;
			}
		}

		// Fallback to Shepard inverse-distance squared if query lies outside hull.
		if sum <= 1.0e-5 {
			raw.clear();
			sum = 0.0;

			for &(coord, pose_idx) in &self.samples {
				let w = 1.0 / (query - coord).length_squared().max(1.0e-6);
				raw.push((pose_idx, w));
				sum += w;
			}
		}

		let inv = 1.0 / sum;

		for (_, w) in &mut raw {
			*w *= inv;
		}

		raw
	}

	/// Evaluates and blends a [`SkeletonPose`] from `poses` at 2D coordinate `query`.
	#[must_use]
	pub fn evaluate(&self, query: Vec2, poses: &[SkeletonPose]) -> Option<SkeletonPose> {
		let weights = self.sample_weights(query);
		let first_pose = poses.get(weights.first()?.0)?;
		let joint_count = first_pose.joints.len();
		let mut joints = Vec::with_capacity(joint_count);

		for j in 0..joint_count {
			let mut trans = Vec3::ZERO;
			let mut scale = Vec3::ZERO;
			let mut rot_acc = glam::Vec4::ZERO;
			let ref_rot = first_pose.joints[j].rotation.normalize();

			for &(pose_idx, w) in &weights {
				let pose = poses.get(pose_idx)?;
				let jt = pose.joints[j];

				trans += jt.translation * w;
				scale += jt.scale * w;
				let mut q = jt.rotation.normalize();

				if q.dot(ref_rot) < 0.0 {
					q = -q;
				}

				rot_acc += glam::Vec4::from_array(q.to_array()) * w;
			}

			let rotation = Quat::from_array(rot_acc.to_array()).normalize();
			joints.push(PoseTransform {
				translation: trans,
				rotation,
				scale,
			});
		}

		Some(SkeletonPose { joints })
	}
}

/// Output of the analytical 2-bone limb IK solver.
#[derive(Debug, Clone, Copy, PartialEq)]
#[deprecated(
	since = "0.6.0",
	note = "nothing in the engine plays these poses; `Character` blends captured motion on a model"
)]
pub struct TwoBoneIkResult {
	/// Solved world-space mid-joint (elbow / knee) position.
	pub mid_position: Vec3,
	/// Solved world-space end-effector (wrist / ankle) position.
	pub tip_position: Vec3,
	/// World-space rotation delta applied to the upper limb bone.
	pub upper_delta: Quat,
	/// World-space rotation delta applied to the lower limb bone.
	pub lower_delta: Quat,
}

/// Analytical Law-of-Cosines 2-bone IK solver with pole-vector bend control
/// (for arms, legs, and terrain foot-placement).
#[must_use]
#[deprecated(
	since = "0.6.0",
	note = "nothing in the engine plays these poses; `Character` blends captured motion on a model"
)]
pub fn solve_two_bone_ik(
	root: Vec3,
	mid: Vec3,
	tip: Vec3,
	target: Vec3,
	pole: Vec3,
	max_stretch: f32,
) -> TwoBoneIkResult {
	let len1 = (mid - root).length().max(1.0e-5);
	let len2 = (tip - mid).length().max(1.0e-5);
	let to_target = target - root;
	let raw_dist = to_target.length();
	let min_reach = (len1 - len2).abs() + 1.0e-4;
	let max_reach = (len1 + len2) * max_stretch.clamp(0.95, 1.0) - 1.0e-4;
	let clamped_dist = raw_dist.clamp(min_reach, max_reach.max(min_reach));

	let dir = if raw_dist > 1.0e-6 {
		to_target / raw_dist
	} else {
		(tip - root).normalize_or(Vec3::NEG_Y)
	};

	// Law of cosines for angle at root between dir and upper bone.
	let cos_root = ((len1 * len1 + clamped_dist * clamped_dist - len2 * len2)
		/ (2.0 * len1 * clamped_dist))
		.clamp(-1.0, 1.0);
	let sin_root = (1.0 - cos_root * cos_root).max(0.0).sqrt();

	// Bend plane orthogonal to `dir`, steered toward `pole`.
	let to_pole = pole - root;
	let bend_dir = (to_pole - dir * to_pole.dot(dir))
		.try_normalize()
		.unwrap_or_else(|| {
			let fallback = if dir.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
			dir.cross(fallback).normalize_or(Vec3::Z)
		});

	let solved_mid = root + (dir * cos_root + bend_dir * sin_root) * len1;
	let solved_tip = root + dir * clamped_dist;

	let orig_upper = (mid - root).normalize_or(Vec3::Y);
	let new_upper = (solved_mid - root).normalize_or(Vec3::Y);
	let upper_delta = Quat::from_rotation_arc(orig_upper, new_upper);

	let orig_lower = (upper_delta * (tip - mid)).normalize_or(Vec3::Y);
	let new_lower = (solved_tip - solved_mid).normalize_or(Vec3::Y);
	let lower_delta = Quat::from_rotation_arc(orig_lower, new_lower);

	TwoBoneIkResult {
		mid_position: solved_mid,
		tip_position: solved_tip,
		upper_delta,
		lower_delta,
	}
}

/// Iterative FABRIK (Forward And Backward Reaching Inverse Kinematics) solver
/// for arbitrary N-joint chains with optional per-joint angular cone limits.
#[derive(Debug, Clone)]
#[deprecated(
	since = "0.6.0",
	note = "nothing in the engine plays these poses; `Character` blends captured motion on a model"
)]
pub struct FabrikSolver {
	/// Distance tolerance at which iteration terminates early.
	pub tolerance: f32,
	/// Maximum forward+backward passes per solve.
	pub max_iterations: u32,
	/// Optional maximum bend half-angle (radians) per interior joint.
	pub max_bend_angle: Option<f32>,
}

impl Default for FabrikSolver {
	fn default() -> Self {
		Self {
			tolerance: 1.0e-3,
			max_iterations: 16,
			max_bend_angle: None,
		}
	}
}

impl FabrikSolver {
	/// Solves `positions` in place so the final joint reaches `target` while
	/// keeping `positions[0]` pinned and preserving all bone lengths.
	///
	/// Returns the final distance from the tip to `target`.
	pub fn solve(&self, positions: &mut [Vec3], target: Vec3) -> f32 {
		let count = positions.len();

		if count < 2 {
			return 0.0;
		}

		let origin = positions[0];
		let mut lengths = Vec::with_capacity(count - 1);
		let mut total_len = 0.0_f32;

		for idx in 0..count - 1 {
			let seg = (positions[idx + 1] - positions[idx]).length().max(1.0e-5);

			lengths.push(seg);
			total_len += seg;
		}

		// Target unreachable: stretch straight toward target.
		let to_target = target - origin;
		let target_dist = to_target.length();

		if target_dist >= total_len {
			let dir = to_target.normalize_or(Vec3::Y);

			for idx in 0..count - 1 {
				positions[idx + 1] = positions[idx] + dir * lengths[idx];
			}

			return (positions[count - 1] - target).length();
		}

		let tol = self.tolerance.max(1.0e-5);

		for _ in 0..self.max_iterations.max(1) {
			if (positions[count - 1] - target).length() <= tol {
				break;
			}

			// Forward pass: pull tip to target.
			positions[count - 1] = target;

			for idx in (0..count - 1).rev() {
				let dir = (positions[idx] - positions[idx + 1]).normalize_or(Vec3::NEG_Y);
				positions[idx] = positions[idx + 1] + dir * lengths[idx];
			}

			// Backward pass: pin root and re-apply bone lengths + optional cone clamp.
			positions[0] = origin;

			for idx in 0..count - 1 {
				let mut dir = (positions[idx + 1] - positions[idx]).normalize_or(Vec3::Y);

				if let Some(max_angle) = self.max_bend_angle
					&& idx > 0
				{
					let prev_dir = (positions[idx] - positions[idx - 1]).normalize_or(Vec3::Y);
					dir = clamp_cone(dir, prev_dir, max_angle);
				}
				positions[idx + 1] = positions[idx] + dir * lengths[idx];
			}
		}

		(positions[count - 1] - target).length()
	}
}

fn clamp_cone(dir: Vec3, axis: Vec3, max_angle: f32) -> Vec3 {
	let cos_max = max_angle.clamp(0.01, std::f32::consts::PI).cos();
	let cos_a = dir.dot(axis).clamp(-1.0, 1.0);

	if cos_a >= cos_max {
		return dir;
	}

	let perp = (dir - axis * cos_a).normalize_or(Vec3::X);
	let sin_max = (1.0 - cos_max * cos_max).max(0.0).sqrt();
	(axis * cos_max + perp * sin_max).normalize()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn blend_spaces_and_additive_layers_interpolate_smoothly() {
		let idle = SkeletonPose {
			joints: vec![PoseTransform {
				translation: Vec3::ZERO,
				rotation: Quat::IDENTITY,
				scale: Vec3::ONE,
			}],
		};
		let run = SkeletonPose {
			joints: vec![PoseTransform {
				translation: Vec3::new(0.0, 0.0, 4.0),
				rotation: Quat::from_rotation_y(1.0),
				scale: Vec3::ONE,
			}],
		};
		let strafe = SkeletonPose {
			joints: vec![PoseTransform {
				translation: Vec3::new(4.0, 0.0, 0.0),
				rotation: Quat::IDENTITY,
				scale: Vec3::ONE,
			}],
		};
		let poses = [idle.clone(), run, strafe];

		let mut bs1 = BlendSpace1D::new();
		bs1.add_sample(0.0, 0).add_sample(1.0, 1);
		let mid = bs1.evaluate(0.5, &poses).unwrap();
		assert!((mid.joints[0].translation.z - 2.0).abs() < 1.0e-4);

		let mut bs2 = BlendSpace2D::new();
		bs2.add_sample(Vec2::ZERO, 0)
			.add_sample(Vec2::new(0.0, 1.0), 1)
			.add_sample(Vec2::new(1.0, 0.0), 2);
		let diag = bs2.evaluate(Vec2::new(0.5, 0.5), &poses).unwrap();
		assert!(diag.joints[0].translation.x > 0.5 && diag.joints[0].translation.z > 0.5);

		// Additive aim layer lifts joint Y by +1.0 at full weight, +0.5 at half weight.
		let aim_up = SkeletonPose {
			joints: vec![PoseTransform {
				translation: Vec3::new(0.0, 1.0, 0.0),
				rotation: Quat::IDENTITY,
				scale: Vec3::ONE,
			}],
		};
		let layered = mid.apply_additive(&idle, &aim_up, 0.5);
		assert!((layered.joints[0].translation.y - 0.5).abs() < 1.0e-4);
		assert!((layered.joints[0].translation.z - 2.0).abs() < 1.0e-4);
	}

	#[test]
	fn two_bone_ik_and_fabrik_reach_targets_preserving_bone_lengths() {
		let root = Vec3::ZERO;
		let mid = Vec3::new(0.0, 1.0, 0.0);
		let tip = Vec3::new(0.0, 2.0, 0.0);
		let target = Vec3::new(1.2, 0.8, 0.0);
		let pole = Vec3::new(0.0, 1.0, 1.0);

		let solved = solve_two_bone_ik(root, mid, tip, target, pole, 0.999);
		assert!((solved.tip_position - target).length() < 1.0e-3);
		assert!(((solved.mid_position - root).length() - 1.0).abs() < 1.0e-3);
		assert!(((solved.tip_position - solved.mid_position).length() - 1.0).abs() < 1.0e-3);
		assert!(
			solved.mid_position.z > 0.0,
			"elbow must bend toward +Z pole"
		);

		let mut chain = vec![
			Vec3::new(0.0, 0.0, 0.0),
			Vec3::new(0.0, 1.0, 0.0),
			Vec3::new(0.0, 2.0, 0.0),
			Vec3::new(0.0, 3.0, 0.0),
			Vec3::new(0.0, 4.0, 0.0),
		];
		let fabrik_target = Vec3::new(2.0, 1.5, 1.0);
		let err = FabrikSolver::default().solve(&mut chain, fabrik_target);
		assert!(err < 1.0e-2, "FABRIK error too large: {err}");
		assert_eq!(chain[0], Vec3::ZERO);

		for pair in chain.windows(2) {
			assert!(((pair[1] - pair[0]).length() - 1.0).abs() < 1.0e-3);
		}
	}
}
