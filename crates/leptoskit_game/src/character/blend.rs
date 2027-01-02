//! Inertial blending: changing motion without mixing two of them.
//!
//! A crossfade samples the old motion and the new one until the fade is over,
//! and changing again half way needs a third. Here only the new motion is ever
//! sampled. At the moment of the change the body is somewhere, moving at some
//! speed; what separates that from the new motion is kept as an offset, and
//! the offset fades to nothing. Another change starts from wherever the body
//! is by then, offset and all, so changes can follow each other at any moment.
//!
//! The method is David Bollo's, from *Gears of War 4* (GDC 2018). The curve
//! here differs: position and speed fade apart, so a limb caught at full swing
//! follows through in an arc of its own, no wider than it is allowed.

use glam::Quat;
use glam::Vec3;

/// A length or an angle that follows a goal without a jolt, and without going
/// past it.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Spring {
	pub at: f32,
	pub speed: f32,
}

impl Spring {
	pub const fn still(at: f32) -> Self {
		Self { at, speed: 0.0 }
	}

	/// Moves on by `step` seconds. A higher `pull` gets it to `goal` sooner:
	/// most of the way in three seconds divided by it.
	pub fn follow(&mut self, goal: f32, pull: f32, step: f32) {
		let away = self.at - goal;
		let drift = (self.speed + pull * away) * step;
		let left = (-pull * step).exp();
		self.at = goal + (away + drift) * left;
		self.speed = (self.speed - pull * drift) * left;
	}
}

/// How far an offset may drift in the direction it was already moving, as a
/// share of its speed times the time it brakes over: the highest point of
/// [`coast`].
const COAST_PEAK: f32 = 0.2;

/// A difference on its way to nothing, along a curve that starts at the speed
/// it was given and ends still.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Fade {
	offset: Vec3,
	velocity: Vec3,
	/// Seconds the velocity takes to die away, at most the fade's own.
	brake: f32,
}

impl Fade {
	/// Fades `offset`, which is changing by `velocity` a second, over
	/// `seconds`. Its speed carries it no further than about `limit` past
	/// where it starts.
	pub fn new(offset: Vec3, velocity: Vec3, seconds: f32, limit: f32) -> Self {
		let speed = velocity.length();
		let brake = if speed * COAST_PEAK * seconds > limit {
			limit / (speed * COAST_PEAK)
		} else {
			seconds
		};

		Self {
			offset,
			velocity,
			brake,
		}
	}

	/// What is left after `elapsed` of the fade's `seconds`.
	pub fn at(&self, elapsed: f32, seconds: f32) -> Vec3 {
		let carried = if elapsed < self.brake {
			self.velocity * (self.brake * coast(elapsed / self.brake))
		} else {
			Vec3::ZERO
		};

		if elapsed < seconds {
			self.offset * settle(elapsed / seconds) + carried
		} else {
			carried
		}
	}
}

/// From 1 to 0 with no speed and no acceleration at either end.
pub(super) fn settle(t: f32) -> f32 {
	1.0 - t * t * t * (10.0 + t * (6.0 * t - 15.0))
}

/// From 0 back to 0, leaving at one unit a second and arriving still.
pub(super) fn coast(t: f32) -> f32 {
	t - t * t * t * (6.0 + t * (3.0 * t - 8.0))
}

/// The turn from `from` to `to` as an axis scaled by its angle, the short way.
pub(super) fn turn_between(from: Quat, to: Quat) -> Vec3 {
	let turn = to * from.conjugate();
	let turn = if turn.w < 0.0 { -turn } else { turn };
	let axis = Vec3::new(turn.x, turn.y, turn.z);
	let sine = axis.length();

	if sine < 1.0e-6 {
		axis * 2.0
	} else {
		axis * (2.0 * sine.atan2(turn.w) / sine)
	}
}

/// `turn`, an axis scaled by an angle, as a rotation.
pub(super) fn rotation(turn: Vec3) -> Quat {
	let angle = turn.length();

	if angle < 1.0e-4 {
		let half = turn * 0.5;
		Quat::from_xyzw(half.x, half.y, half.z, 1.0).normalize()
	} else {
		let (sine, cosine) = (angle * 0.5).sin_cos();
		let axis = turn * (sine / angle);
		Quat::from_xyzw(axis.x, axis.y, axis.z, cosine)
	}
}

/// Between two rotations, the short way. It is exact enough for turns between
/// neighbouring frames, and costs far less than a slerp.
pub(super) fn between(from: Quat, to: Quat, t: f32) -> Quat {
	let to = if from.dot(to) < 0.0 { -to } else { to };
	(from * (1.0 - t) + to * t).normalize()
}

/// Between two turns of a joint, by way of how it was `bound`. That is the way
/// round a joint goes. The other may be shorter, for a hand that is turned over,
/// and a joint that moves would change from one to the other all at once.
pub(super) fn between_by_way_of(bound: Quat, from: Quat, to: Quat, t: f32) -> Quat {
	let near = |turn: Quat| if turn.dot(bound) < 0.0 { -turn } else { turn };
	(near(from) * (1.0 - t) + near(to) * t).normalize()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_spring_gets_to_its_goal_the_same_way_in_any_steps() {
		let run = |steps: u16| {
			let mut spring = Spring {
				at: 1.0,
				speed: -2.0,
			};

			for _ in 0..steps {
				spring.follow(0.5, 10.0, 0.3 / f32::from(steps));
			}

			spring
		};
		let (once, often) = (run(1), run(30));
		assert!((once.at - often.at).abs() < 1.0e-4, "{once:?} {often:?}");
		assert!((once.speed - often.speed).abs() < 1.0e-3);
		// 0.5 + (0.5 + (-2 + 10 * 0.5) * 0.3) * e^-3
		assert!((once.at - 0.569_70).abs() < 1.0e-4, "{once:?}");
	}

	#[test]
	fn a_fade_starts_where_it_is_told_and_ends_still() {
		let offset = Vec3::new(1.0, 0.0, -0.5);
		let velocity = Vec3::new(-2.0, 1.0, 0.0);
		let fade = Fade::new(offset, velocity, 0.4, 10.0);
		assert!((fade.at(0.0, 0.4) - offset).length() < 1.0e-6);

		let step = 1.0e-3;
		let speed = |at: f32| (fade.at(at + step, 0.4) - fade.at(at, 0.4)) / step;
		assert!((speed(0.0) - velocity).length() < 0.05);
		assert!(speed(0.4 - step).length() < 1.0e-3);
		assert_eq!(fade.at(0.4, 0.4), Vec3::ZERO);
	}

	#[test]
	fn a_fast_limb_brakes_within_its_limit_however_long_the_fade() {
		let velocity = Vec3::X * 9.0;
		let fade = Fade::new(Vec3::ZERO, velocity, 2.0, 0.1);
		let furthest = (0..2000)
			.map(|step| fade.at(step as f32 * 1.0e-3, 2.0).length())
			.fold(0.0, f32::max);
		assert!((0.09..=0.1).contains(&furthest), "{furthest}");
	}

	#[test]
	fn a_joint_is_turned_over_the_way_it_goes() {
		let bound = Quat::from_rotation_z(1.0);
		let turned = |angle: f32| bound * Quat::from_rotation_x(angle);
		let over = |angle: f32, t: f32| between_by_way_of(bound, turned(angle), turned(-1.9), t);
		assert!(over(1.9, 0.5).angle_between(bound) < 1.0e-3);
		assert!(over(-1.7, 0.5).angle_between(turned(-1.8)) < 1.0e-3);

		// From 1.24 on, the other way is the shorter one.
		let mut last = over(0.8, 0.5);

		for step in 1..=40_u8 {
			let angle = 0.8 + f32::from(step) * 0.03;
			let next = over(angle, 0.5);
			assert!(last.angle_between(next) < 0.03, "at {angle}");
			assert!(over(angle, 0.0).angle_between(turned(angle)) < 1.0e-3);
			assert!(over(angle, 1.0).angle_between(turned(-1.9)) < 1.0e-3);
			last = next;
		}
	}

	#[test]
	fn turns_go_the_short_way_and_back_again() {
		let from = Quat::from_rotation_y(0.4);
		let to = Quat::from_rotation_y(0.4 + 6.0);
		let turn = turn_between(from, to);
		assert!(
			(turn.y - (6.0 - std::f32::consts::TAU)).abs() < 1.0e-4,
			"{turn}"
		);
		assert!((rotation(turn) * from).dot(to).abs() > 0.999_99);
		assert!(turn_between(from, from).length() < 1.0e-5);
	}
}
