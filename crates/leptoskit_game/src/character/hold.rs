//! Holding a foot to the ground by the part it stands on.

use glam::Quat;
use glam::Vec3;

use super::blend::Spring;
use super::ground::Spot;
use super::motion::wrap_angle;
use super::sole::Sole;
use super::stand::Stand;
use super::stand::share_in;
use super::steps::Contact;
use super::tread::Tread;

/// How quickly a held foot sinks to the ground it came down over.
const SETTLE: f32 = 50.0;
/// Seconds in which the other end of a foot comes out of the ground.
const COMES_OUT: f32 = 0.04;
/// How far a foot turns over its toes, in radians, before they turn with it.
const SWIVEL: f32 = 0.15;

/// The part of a foot it stands on, which does not move.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pivot {
	Heel,
	/// Where the toes bend.
	Joint,
}

impl Pivot {
	/// What a foot with this contact stands on. A flat one can do either.
	pub const fn of(contact: Contact) -> Option<Self> {
		match (contact.heel, contact.ball) {
			(true, false) => Some(Self::Heel),
			(false, true) => Some(Self::Joint),
			_ => None,
		}
	}

	/// Where it is in the foot.
	const fn part(self, sole: &Sole) -> Vec3 {
		match self {
			Self::Heel => sole.heel,
			Self::Joint => sole.joint,
		}
	}
}

/// A foot held to the ground.
#[derive(Clone, Copy, Debug)]
pub(super) struct Hold {
	pub pivot: Pivot,
	/// Where the pivot is, and how fast it goes up.
	pub at: Vec3,
	rises: f32,
	pub ground: Spot,
	/// Which way the foot points when it is flat, in radians about `+Y` from
	/// where it points on a model at rest.
	heading: f32,
	/// The height of what is under the pivot, which may move.
	under: Option<f32>,
	/// How far the other end of the foot may still be in the ground: as far as
	/// it was when the foot came down on it, and less and less.
	dips: f32,
}

impl Hold {
	/// Holds a foot by `pivot` where `stand` has it, which comes down at
	/// `rises` metres a second.
	pub fn new(tread: &Tread, sole: &Sole, pivot: Pivot, stand: &Stand, rises: f32) -> Self {
		let at = stand.ankle + stand.foot * (pivot.part(sole) * tread.size());
		let ground = tread.ground_of(sole, stand);

		Self {
			pivot,
			at,
			rises,
			ground,
			heading: heading(sole, stand.foot),
			under: tread.height_under(at),
			dips: stand.depth(&ground, sole, tread.size()).max(0.0),
		}
	}

	/// Goes on to hold the foot by `pivot`, where `stand` has that.
	pub fn shift(&mut self, tread: &Tread, sole: &Sole, pivot: Pivot, stand: &Stand) {
		self.pivot = pivot;
		self.at = stand.ankle + stand.foot * (pivot.part(sole) * tread.size());
		self.under = tread.height_under(self.at);
		self.dips = stand.depth(&self.ground, sole, tread.size()).max(0.0);
	}

	/// Lays the foot flat the way it points, on what is under all of it.
	pub fn lie_down(&mut self, tread: &Tread, sole: &Sole, stand: &Stand) {
		self.heading = heading(sole, stand.foot);
		self.ground = tread.ground_of(sole, stand);
		self.dips = stand.depth(&self.ground, sole, tread.size()).max(0.0);
	}

	/// The turn that lays the model's own foot flat here.
	pub fn lying(&self) -> Quat {
		self.ground.tilt() * Quat::from_rotation_y(self.heading)
	}

	/// A foot turned like `turned` that stands on the pivot. Where that would
	/// put its other end into the ground, it turns until it does not.
	pub fn stand(&self, sole: &Sole, size: f32, turned: Stand) -> Stand {
		let on_pivot = |foot: Quat| self.at - foot * (self.pivot.part(sole) * size);
		let mut stand = Stand {
			ankle: on_pivot(turned.foot),
			..turned
		};

		let other = match self.pivot {
			Pivot::Heel => stand.ball(sole, size),
			Pivot::Joint => stand.heel(sole, size),
		};

		let depth = self.ground.height(other) - other.y - self.dips;

		if depth > 0.0 {
			let (from, to) = (other - self.at, other + Vec3::Y * depth - self.at);
			let up = Quat::from_rotation_arc(from.normalize_or(Vec3::Z), to.normalize_or(Vec3::Z));
			stand.foot = up * stand.foot;
			stand.ankle = on_pivot(stand.foot);
		}

		stand.with_toes_in_reach(sole)
	}

	/// Goes up and down with what the foot stands on. How far that went.
	pub fn ride(&mut self, tread: &Tread) -> f32 {
		let under = tread.height_under(self.at);
		let rise = under
			.zip(self.under)
			.map_or(0.0, |(now, before)| now - before);
		self.under = under;
		self.ground.at.y += rise;
		self.at.y += rise;

		rise
	}

	/// Brings the pivot nearer to where it is when the foot stands. A foot that
	/// comes down stops at the ground, and one below it only comes up.
	pub fn sink(&mut self, sole: &Sole, size: f32, seconds: f32) {
		let over = match self.pivot {
			Pivot::Heel => 0.0,
			Pivot::Joint => sole.height * size / self.ground.normal.y,
		};

		let level = self.ground.height(self.at) + over;
		let above = self.at.y >= level;
		let mut height = Spring {
			at: self.at.y,

			speed: if above {
				self.rises
			} else {
				self.rises.max(0.0)
			},
		};
		height.follow(level, SETTLE, seconds);

		if above && height.at < level {
			height = Spring::still(level);
		}

		self.at.y = height.at;
		self.rises = height.speed;
		self.dips -= self.dips * share_in(COMES_OUT, seconds);
	}

	/// Turns a foot that stands on its ball the way `foot` points, about the
	/// middle of what it stands on. A little of that is left to the ankle.
	pub fn swivel(&mut self, tread: &Tread, sole: &Sole, foot: Quat) {
		let turned = wrap_angle(heading(sole, foot) - self.heading);
		let over = turned - turned.clamp(-SWIVEL, SWIVEL);

		if over == 0.0 {
			return;
		}

		let ball = |hold: &Self| hold.lying() * sole.toes_flat * (sole.ball * tread.size());
		let middle = self.at + ball(self);
		self.heading += over;
		self.at = middle - ball(self);
		self.under = tread.height_under(self.at);
	}
}

/// Which way `foot` points, in radians about `+Y` from where it does at rest.
fn heading(sole: &Sole, foot: Quat) -> f32 {
	let points = foot * sole.flat.conjugate() * sole.ahead;
	points.x.atan2(points.z) - sole.ahead.x.atan2(sole.ahead.z)
}

#[cfg(test)]
mod tests {
	use super::*;

	const STEP: f32 = 1.0 / 60.0;
	/// A foot 20 cm long whose ankle is 6 cm up.
	const SOLE: Sole = Sole {
		heel: Vec3::new(0.0, -0.06, -0.05),
		joint: Vec3::new(0.0, -0.04, 0.12),
		ball: Vec3::new(0.0, -0.02, 0.0),
		height: 0.02,
		flat: Quat::IDENTITY,
		toes_flat: Quat::IDENTITY,
		ahead: Vec3::Z,
	};

	/// A hold on ground that rises by a quarter along `Z`, its pivot where the
	/// origin is.
	fn uphill(pivot: Pivot, dips: f32) -> Hold {
		Hold {
			pivot,
			at: Vec3::ZERO,
			rises: 0.0,
			ground: Spot {
				at: Vec3::ZERO,
				normal: Vec3::new(0.0, 4.0, -1.0).normalize(),
				whose: None,
			},
			heading: 0.0,
			under: None,
			dips,
		}
	}

	/// How far the ball of a foot turned down by `pitch` is under the ground.
	fn depth(hold: &Hold, pitch: f32) -> f32 {
		let turn = Quat::from_rotation_x(pitch);
		let turned = Stand {
			ankle: Vec3::ZERO,
			foot: turn,
			toes: turn,
		};
		let stand = hold.stand(&SOLE, 1.0, turned);
		assert!(stand.heel(&SOLE, 1.0).length() < 1.0e-6, "the heel stays");
		let ball = stand.ball(&SOLE, 1.0);
		hold.ground.height(ball) - ball.y
	}

	#[test]
	fn a_foot_on_its_heel_does_not_go_into_the_ground() {
		let hold = uphill(Pivot::Heel, 0.0);

		for pitch in [0.0, 0.1, 0.4] {
			let depth = depth(&hold, pitch);
			assert!((-0.005..0.001).contains(&depth), "{pitch}: {depth}");
		}

		assert!(depth(&hold, -0.6) < -0.02, "one that is up stays up");
	}

	#[test]
	fn what_is_in_the_ground_comes_out_step_by_step() {
		let mut hold = uphill(Pivot::Heel, 0.03);
		let mut last = depth(&hold, 0.4);
		assert!((last - 0.03).abs() < 0.005, "{last}");

		for _ in 0..20 {
			hold.sink(&SOLE, 1.0, STEP);
			let now = depth(&hold, 0.4);
			assert!(
				now <= last + 1.0e-6 && last - now < 0.012,
				"{last} to {now}"
			);
			last = now;
		}

		assert!((-0.005..0.001).contains(&last), "{last}");
	}

	#[test]
	fn a_pivot_stops_at_the_ground_from_both_sides() {
		for (height, rises) in [(0.03, -0.8), (-0.03, -0.8), (0.03, 0.0), (-0.03, 0.4)] {
			let mut hold = uphill(Pivot::Heel, 0.0);
			hold.at.y = height;
			hold.rises = rises;

			for _ in 0..30 {
				let before = hold.at.y;
				hold.sink(&SOLE, 1.0, STEP);
				let nearer = hold.at.y.abs() <= before.abs() + 1.0e-6;
				assert!(nearer, "{height} {rises}: {before} to {}", hold.at.y);
			}

			assert!(hold.at.y.abs() < 1.0e-4, "{height} {rises}: {}", hold.at.y);
		}
	}
}
