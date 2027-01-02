//! How a foot stands, and how it lies on the ground.

use std::ops::Add;
use std::ops::Mul;
use std::ops::Sub;

use glam::Quat;
use glam::Vec3;

use super::blend::Fade;
use super::blend::rotation;
use super::blend::turn_between;
use super::ground::Spot;
use super::leg::Limb;
use super::sole::Sole;
use super::tread::Tread;

/// The furthest toes bend against the foot, in radians.
const TOE_BEND: f32 = 1.0;

/// How a foot stands: the ankle's place, and the turns of foot and toes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Stand {
	pub ankle: Vec3,
	pub foot: Quat,
	pub toes: Quat,
}

impl Stand {
	/// The foot of `limb` in the world, on a body carried `lift` higher.
	pub fn of(limb: &Limb, tread: &Tread, lift: f32) -> Self {
		Self {
			ankle: tread.to_world(limb.ankle) + Vec3::Y * lift,
			foot: tread.place.rotation * limb.foot,
			toes: tread.place.rotation * limb.toes,
		}
	}

	/// Where the parts of `sole` are, on a character of `size`.
	pub fn heel(&self, sole: &Sole, size: f32) -> Vec3 {
		self.ankle + self.foot * (sole.heel * size)
	}

	pub fn joint(&self, sole: &Sole, size: f32) -> Vec3 {
		self.ankle + self.foot * (sole.joint * size)
	}

	pub fn ball(&self, sole: &Sole, size: f32) -> Vec3 {
		self.joint(sole, size) + self.toes * (sole.ball * size)
	}

	/// The same foot on `ground` instead of on the level its character is at,
	/// no part of its sole below it.
	pub fn laid_on(&self, ground: &Spot, tread: &Tread, sole: &Sole) -> Self {
		let tilt = ground.tilt();
		let over = self.ankle.y - tread.place.translation.y;
		let mut laid = Self {
			ankle: ground.at(self.ankle).at + tilt * (Vec3::Y * over),
			foot: tilt * self.foot,
			toes: tilt * self.toes,
		};
		laid.ankle.y += laid.depth(ground, sole, tread.size()).max(0.0);

		laid
	}

	/// How far the lowest part of the sole is under `ground`.
	pub fn depth(&self, ground: &Spot, sole: &Sole, size: f32) -> f32 {
		let depth = |point: Vec3| ground.height(point) - point.y;
		depth(self.heel(sole, size)).max(depth(self.ball(sole, size)))
	}

	/// Moved and turned the way `from` is to get to `to`.
	pub fn moved(&self, from: &Self, to: &Self) -> Self {
		Self {
			ankle: self.ankle + to.ankle - from.ankle,
			foot: to.foot * from.foot.conjugate() * self.foot,
			toes: to.toes * from.toes.conjugate() * self.toes,
		}
	}

	/// With toes bent no further against the foot than toes go.
	pub fn with_toes_in_reach(self, sole: &Sole) -> Self {
		let straight = self.foot * sole.flat.conjugate() * sole.toes_flat;
		let bend = turn_between(straight, self.toes);
		let angle = bend.length();

		if angle <= TOE_BEND {
			return self;
		}

		Self {
			toes: rotation(bend * (TOE_BEND / angle)) * straight,
			..self
		}
	}
}

/// An offset on its way to nothing.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Ease {
	fade: Fade,
	elapsed: f32,
	seconds: f32,
}

impl Ease {
	pub const fn new(fade: Fade, seconds: f32) -> Self {
		Self {
			fade,
			elapsed: 0.0,
			seconds,
		}
	}

	/// What is left after another `step` seconds.
	pub fn next(&mut self, step: f32) -> Vec3 {
		self.elapsed = (self.elapsed + step).min(self.seconds);

		if self.elapsed < self.seconds {
			self.fade.at(self.elapsed, self.seconds)
		} else {
			Vec3::ZERO
		}
	}
}

/// `way` without its rise.
pub(super) const fn level(way: Vec3) -> Vec3 {
	Vec3::new(way.x, 0.0, way.z)
}

/// Between `from` and `to`, `share` of the way.
pub(super) fn between<T>(from: T, to: T, share: f32) -> T
where
	T: Copy + Add<Output = T> + Sub<Output = T> + Mul<f32, Output = T>,
{
	from + (to - from) * share
}

/// The share of what is left that goes in a step of `step` seconds, when most
/// of it goes in `seconds`.
pub(super) fn share_in(seconds: f32, step: f32) -> f32 {
	1.0 - (-step / seconds).exp()
}

/// From 0 to 1, still at both ends.
pub(super) fn smooth(share: f32) -> f32 {
	let share = share.clamp(0.0, 1.0);
	share * share * (3.0 - 2.0 * share)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn toes_bend_no_further_than_toes_go() {
		let sole = Sole::default();
		let bent = |angle: f32| {
			let stand = Stand {
				foot: Quat::from_rotation_x(0.4),
				toes: Quat::from_rotation_x(0.4 + angle),
				..Stand::default()
			};
			let toes = stand.with_toes_in_reach(&sole).toes;
			turn_between(stand.foot, toes).x
		};
		assert!((bent(0.6) - 0.6).abs() < 1.0e-4);
		assert!((bent(1.7) - TOE_BEND).abs() < 1.0e-4, "{}", bent(1.7));
		assert!((bent(-1.7) + TOE_BEND).abs() < 1.0e-4);
	}
}
