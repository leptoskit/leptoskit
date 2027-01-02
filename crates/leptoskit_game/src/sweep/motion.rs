//! Continuous pose and segment trajectories, adaptive rotational arc
//! subdivision, swept world bounds, and exact contact-point velocities.

use glam::Quat;
use glam::Vec3;

use super::SweepQuery;
use super::ToolShape;
use crate::hierarchy::Transform3d;

/// Maximum linear sub-sweeps used to approximate a fast rotational arc.
pub(crate) const MAX_ARC_SUBSTEPS: usize = 24;

/// Squared length below which a segment is treated as a point.
const POINT_LEN_SQ: f32 = 1.0e-12;

/// Squared quaternion norm below which a rotation defaults to identity.
const QUAT_NORM_SQ_MIN: f32 = 1.0e-12;

/// Rotation angle below which a rigid sweep is treated as pure translation.
const LINEAR_ANGLE_EPS: f32 = 1.0e-4;

/// Smallest half-angle sine accepted as a non-zero rotation axis.
const AXIS_SIN_MIN: f32 = 1.0e-6;

/// Minimum capsule half-length treated as distinct from a spherical head.
const HEAD_HALF_MIN: f32 = 1.0e-6;

/// Minimum lever arm considered when subdividing a rotational arc.
const LEVER_MIN: f32 = 1.0e-5;

/// Maximum angular step (radians) per rotational sub-sweep.
const MAX_STEP_ANGLE: f32 = 0.35;

/// Fraction of tool radius used as radial sagitta tolerance for arc steps.
const SAGITTA_RADIUS_FRACTION: f32 = 0.25;

/// Tightest radial sagitta tolerance (metres) for thin blades and points.
const SAGITTA_TOL_MIN: f32 = 0.002;

/// Loosest radial sagitta tolerance (metres) for thick heads.
const SAGITTA_TOL_MAX: f32 = 0.008;

/// Chordal sagitta denominator (`L * dtheta^2 / 8`).
const SAGITTA_DIVISOR: f32 = 8.0;

/// Half factor used for half-angle and midpoint calculations.
const HALF: f32 = 0.5;

/// Angle doubling factor from quaternion half-angle to full rotation angle.
const DOUBLE: f32 = 2.0;

/// One linear continuous sub-interval `[start_t, end_t]` of a swept segment or point.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SubSweep {
	pub start_a: Vec3,
	pub start_b: Vec3,
	pub end_a: Vec3,
	pub end_b: Vec3,
	pub start_t: f32,
	pub end_t: f32,
	pub aabb_min: Vec3,
	pub aabb_max: Vec3,
}

impl SubSweep {
	fn new(start: [Vec3; 2], end: [Vec3; 2], interval: [f32; 2], radius: f32) -> Self {
		let pad = Vec3::splat(radius);
		let aabb_min = start[0].min(start[1]).min(end[0]).min(end[1]) - pad;
		let aabb_max = start[0].max(start[1]).max(end[0]).max(end[1]) + pad;

		Self {
			start_a: start[0],
			start_b: start[1],
			end_a: end[0],
			end_b: end[1],
			start_t: interval[0],
			end_t: interval[1],
			aabb_min,
			aabb_max,
		}
	}

	/// Maps a sub-interval parameter `frac` in `[0, 1]` to global sweep time `t`.
	#[inline]
	pub(crate) fn global_t(&self, frac: f32) -> f32 {
		(self.start_t + (self.end_t - self.start_t) * frac).clamp(0.0, 1.0)
	}

	/// Maps a global `max_t` upper bound into this sub-interval's `[0, 1]` range.
	#[inline]
	pub(crate) fn local_limit(&self, max_t: f32) -> f32 {
		let span = self.end_t - self.start_t;

		if span <= 0.0 {
			return 0.0;
		}

		((max_t - self.start_t) / span).clamp(0.0, 1.0)
	}

	/// Whether this sub-interval's swept AABB overlaps `[low, high]`.
	#[inline]
	pub(crate) fn overlaps_aabb(&self, low: Vec3, high: Vec3) -> bool {
		self.aabb_min.cmple(high).all() && self.aabb_max.cmpge(low).all()
	}
}

/// Underlying motion law used to evaluate exact instantaneous velocity.
#[derive(Clone, Copy, Debug)]
enum MotionLaw {
	Rigid {
		origin_start: Vec3,
		origin_end: Vec3,
		rot_start: Quat,
		axis: Vec3,
		angle: f32,
		scale_start: Vec3,
		scale_end: Vec3,
		omega: Vec3,
		local_a: Vec3,
		local_b: Vec3,
	},
	Endpoints {
		start_a: Vec3,
		start_b: Vec3,
		end_a: Vec3,
		end_b: Vec3,
	},
}

/// Validated, pre-subdivided continuous sweep trajectory stored on the stack.
#[derive(Clone, Debug)]
pub(crate) struct PreparedSweep {
	law: MotionLaw,
	pub radius: f32,
	pub step_dt: f32,
	pub is_point: bool,
	pub aabb_min: Vec3,
	pub aabb_max: Vec3,
	steps: [SubSweep; MAX_ARC_SUBSTEPS],
	step_count: usize,
}

impl PreparedSweep {
	/// Validates and prepares `query`, returning `None` for non-finite inputs.
	pub(crate) fn prepare(query: &SweepQuery) -> Option<Self> {
		if !query.dt.is_finite() {
			return None;
		}

		let step_dt = query.dt.max(0.0);

		match query.motion {
			super::SweepMotionInput::Poses { shape, from, to } => {
				Self::from_poses(shape, from, to, step_dt)
			}
			super::SweepMotionInput::Endpoints { from, to, radius } => {
				Self::from_endpoints(from, to, radius, step_dt)
			}
		}
	}

	fn from_poses(
		shape: ToolShape,
		from: Transform3d,
		to: Transform3d,
		step_dt: f32,
	) -> Option<Self> {
		if !valid_transform(&from) || !valid_transform(&to) {
			return None;
		}

		let (local_a, local_b, radius) = canonical_shape(shape)?;
		let rot_start = normalize_quat(from.rotation);
		let mut rot_end = normalize_quat(to.rotation);

		if rot_start.dot(rot_end) < 0.0 {
			rot_end = -rot_end;
		}

		let (axis, angle) = relative_axis_angle(rot_start, rot_end);
		let omega = if step_dt > 0.0 && angle > 0.0 {
			axis * (angle / step_dt)
		} else {
			Vec3::ZERO
		};

		let law = MotionLaw::Rigid {
			origin_start: from.translation,
			origin_end: to.translation,
			rot_start,
			axis,
			angle,
			scale_start: from.scale,
			scale_end: to.scale,
			omega,
			local_a,
			local_b,
		};

		let max_scale = from.scale.abs().max(to.scale.abs());
		let max_lever = (max_scale * local_a)
			.length()
			.max((max_scale * local_b).length())
			+ radius;
		let step_count = choose_substeps(angle, max_lever, radius);
		let sagitta = arc_sagitta(angle, step_count, max_lever);

		Some(Self::build(law, radius, step_dt, step_count, sagitta))
	}

	fn from_endpoints(from: [Vec3; 2], to: [Vec3; 2], radius: f32, step_dt: f32) -> Option<Self> {
		let finite = from[0].is_finite()
			&& from[1].is_finite()
			&& to[0].is_finite()
			&& to[1].is_finite()
			&& radius.is_finite();

		if !finite {
			return None;
		}

		let clean_radius = radius.max(0.0);
		let law = MotionLaw::Endpoints {
			start_a: from[0],
			start_b: from[1],
			end_a: to[0],
			end_b: to[1],
		};

		Some(Self::build(law, clean_radius, step_dt, 1, 0.0))
	}

	/// Precomputes the stack array of linear sub-sweeps and the conservative
	/// swept bounding box so inner collider and triangle loops avoid `slerp`.
	fn build(law: MotionLaw, radius: f32, step_dt: f32, step_count: usize, sagitta: f32) -> Self {
		let empty = SubSweep::new([Vec3::ZERO; 2], [Vec3::ZERO; 2], [0.0, 1.0], 0.0);
		let mut steps = [empty; MAX_ARC_SUBSTEPS];
		let mut aabb_min = Vec3::INFINITY;
		let mut aabb_max = Vec3::NEG_INFINITY;
		let mut is_point = true;

		let mut prev = endpoints_at(&law, 0.0);
		let inv_steps = 1.0 / step_count as f32;

		for (idx, slot) in steps.iter_mut().take(step_count).enumerate() {
			let start_t = idx as f32 * inv_steps;
			let end_t = step_end_t(idx, step_count, inv_steps);
			let next = endpoints_at(&law, end_t);

			if is_non_degenerate_segment(prev, next) {
				is_point = false;
			}

			let sub = SubSweep::new(prev, next, [start_t, end_t], radius);
			aabb_min = aabb_min.min(sub.aabb_min);
			aabb_max = aabb_max.max(sub.aabb_max);
			*slot = sub;
			prev = next;
		}

		let pad = Vec3::splat(sagitta);

		Self {
			law,
			radius,
			step_dt,
			is_point,
			aabb_min: aabb_min - pad,
			aabb_max: aabb_max + pad,
			steps,
			step_count,
		}
	}

	/// The chronological linear sub-sweeps approximating this trajectory.
	#[inline]
	pub(crate) fn steps(&self) -> &[SubSweep] {
		&self.steps[..self.step_count]
	}

	/// Exact instantaneous world-space velocity of the contacting tool point at
	/// normalized time `time_frac` and segment parameter `seg_u`.
	#[must_use]
	pub(crate) fn velocity_at(&self, time_frac: f32, contact_point: Vec3, seg_u: f32) -> Vec3 {
		if self.step_dt <= 0.0 {
			return Vec3::ZERO;
		}

		let inv_dt = 1.0 / self.step_dt;
		let clamped_t = time_frac.clamp(0.0, 1.0);
		let clamped_u = seg_u.clamp(0.0, 1.0);

		let velocity = match self.law {
			MotionLaw::Rigid {
				origin_start,
				origin_end,
				rot_start,
				axis,
				angle,
				scale_start,
				scale_end,
				omega,
				local_a,
				local_b,
			} => rigid_velocity(
				origin_start.lerp(origin_end, clamped_t),
				(origin_end - origin_start) * inv_dt,
				omega,
				contact_point,
				scale_rate_velocity(
					rotation_at(rot_start, axis, angle, clamped_t),
					(scale_end - scale_start) * inv_dt,
					local_a.lerp(local_b, clamped_u),
				),
			),
			MotionLaw::Endpoints {
				start_a,
				start_b,
				end_a,
				end_b,
			} => {
				let vel_a = (end_a - start_a) * inv_dt;
				let vel_b = (end_b - start_b) * inv_dt;
				vel_a.lerp(vel_b, clamped_u)
			}
		};

		if velocity.is_finite() {
			velocity
		} else {
			Vec3::ZERO
		}
	}
}

fn step_end_t(idx: usize, step_count: usize, inv_steps: f32) -> f32 {
	if idx + 1 == step_count {
		1.0
	} else {
		(idx + 1) as f32 * inv_steps
	}
}

fn rigid_velocity(
	origin: Vec3,
	linear: Vec3,
	omega: Vec3,
	contact_point: Vec3,
	scale_vel: Vec3,
) -> Vec3 {
	linear + omega.cross(contact_point - origin) + scale_vel
}

fn scale_rate_velocity(rotation: Quat, scale_rate: Vec3, local_point: Vec3) -> Vec3 {
	if scale_rate.length_squared() > 0.0 {
		rotation * (scale_rate * local_point)
	} else {
		Vec3::ZERO
	}
}

fn is_non_degenerate_segment(prev: [Vec3; 2], next: [Vec3; 2]) -> bool {
	(prev[1] - prev[0]).length_squared() > POINT_LEN_SQ
		|| (next[1] - next[0]).length_squared() > POINT_LEN_SQ
}

fn valid_transform(transform: &Transform3d) -> bool {
	transform.translation.is_finite()
		&& transform.rotation.is_finite()
		&& transform.scale.is_finite()
}

fn normalize_quat(rotation: Quat) -> Quat {
	if rotation.length_squared() > QUAT_NORM_SQ_MIN {
		rotation.normalize()
	} else {
		Quat::IDENTITY
	}
}

/// Reduces every [`ToolShape`] variant to a canonical local capsule `(a, b, r)`.
fn canonical_shape(shape: ToolShape) -> Option<(Vec3, Vec3, f32)> {
	match shape {
		ToolShape::Point { offset, radius } => {
			if !offset.is_finite() || !radius.is_finite() {
				return None;
			}

			Some((offset, offset, radius.max(0.0)))
		}
		ToolShape::Segment { start, end, radius } => {
			if !start.is_finite() || !end.is_finite() || !radius.is_finite() {
				return None;
			}

			Some((start, end, radius.max(0.0)))
		}
		ToolShape::Head {
			offset,
			radius,
			axis,
			half_length,
		} => canonical_head(offset, radius, axis, half_length),
	}
}

fn canonical_head(
	offset: Vec3,
	radius: f32,
	axis: Vec3,
	half_length: f32,
) -> Option<(Vec3, Vec3, f32)> {
	let finite =
		offset.is_finite() && radius.is_finite() && axis.is_finite() && half_length.is_finite();

	if !finite {
		return None;
	}

	let half = half_length.max(0.0);
	let clean_radius = radius.max(0.0);

	if half <= HEAD_HALF_MIN {
		return Some((offset, offset, clean_radius));
	}

	let dir = axis.normalize_or(Vec3::Y);
	Some((offset - dir * half, offset + dir * half, clean_radius))
}

/// World-space shortest-arc `(axis, angle)` taking `rot_start` to `rot_end`.
fn relative_axis_angle(rot_start: Quat, rot_end: Quat) -> (Vec3, f32) {
	let delta_q = (rot_end * rot_start.conjugate()).normalize();
	let sin_half = delta_q.xyz().length();

	if sin_half <= AXIS_SIN_MIN {
		return (Vec3::Y, 0.0);
	}

	let angle = DOUBLE * sin_half.atan2(delta_q.w.max(0.0));
	(delta_q.xyz() / sin_half, angle)
}

fn rotation_at(rot_start: Quat, axis: Vec3, angle: f32, time_frac: f32) -> Quat {
	if angle <= LINEAR_ANGLE_EPS {
		rot_start
	} else {
		(Quat::from_axis_angle(axis, angle * time_frac) * rot_start).normalize()
	}
}

fn endpoints_at(law: &MotionLaw, time_frac: f32) -> [Vec3; 2] {
	match *law {
		MotionLaw::Rigid {
			origin_start,
			origin_end,
			rot_start,
			axis,
			angle,
			scale_start,
			scale_end,
			local_a,
			local_b,
			..
		} => {
			let origin = origin_start.lerp(origin_end, time_frac);
			let rotation = rotation_at(rot_start, axis, angle, time_frac);
			let scale = scale_start.lerp(scale_end, time_frac);
			[
				origin + rotation * (scale * local_a),
				origin + rotation * (scale * local_b),
			]
		}
		MotionLaw::Endpoints {
			start_a,
			start_b,
			end_a,
			end_b,
		} => [
			start_a.lerp(end_a, time_frac),
			start_b.lerp(end_b, time_frac),
		],
	}
}

fn choose_substeps(angle: f32, max_lever: f32, radius: f32) -> usize {
	if angle <= LINEAR_ANGLE_EPS || max_lever <= LEVER_MIN {
		return 1;
	}

	let by_angle = (angle / MAX_STEP_ANGLE).ceil();
	let tolerance = (radius * SAGITTA_RADIUS_FRACTION).clamp(SAGITTA_TOL_MIN, SAGITTA_TOL_MAX);
	let by_sagitta = (angle * (max_lever / (SAGITTA_DIVISOR * tolerance)).sqrt()).ceil();

	(by_angle.max(by_sagitta) as usize).clamp(1, MAX_ARC_SUBSTEPS)
}

fn arc_sagitta(angle: f32, steps: usize, max_lever: f32) -> f32 {
	if angle <= LINEAR_ANGLE_EPS || steps == 0 {
		return 0.0;
	}

	let half = HALF * (angle / steps as f32);
	max_lever * (1.0 - half.cos()).max(0.0)
}
