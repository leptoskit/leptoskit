//! What a fixed step tells a character's feet.

use glam::Vec3;

use super::body::Body;
use super::body::Leg;
use super::ground::Ground;
use super::ground::Obstacle;
use super::ground::Spot;
use super::sole::Sole;
use super::stand::Stand;
use super::stand::level;
use super::steps::Contact;
use crate::hierarchy::Transform3d;

/// How far up and down from the character ground is looked for, in legs.
const PROBE: (f32, f32) = (0.5, 0.7);
/// Ground this near a character that has no controller holds it up, in legs.
const STANDING: f32 = 0.35;
/// The steepest a foot lies between its heel and its ball, as a rise for each
/// metre. Past it, one of them is on the edge of something.
const STEEPEST: f32 = 0.6;
/// Half-width of a swinging foot's obstacle corridor, in leg lengths.
const FOOT_HALF_WIDTH: f32 = 0.06;

/// What a motion has a foot do.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Plan {
	pub contact: Contact,
	/// Where the ball of the foot comes down next, and how many of the motion's
	/// own seconds from now.
	pub landing: Option<(Vec3, f32)>,
}

/// One step of a character, for its feet.
pub(super) struct Tread<'a> {
	pub body: &'a Body,
	pub legs: &'a [Leg; 2],
	pub place: &'a Transform3d,
	/// What the motion has each foot do, `None` when it does not say.
	pub plans: Option<[Plan; 2]>,
	/// How many of the motion's own seconds passed.
	pub passed: f32,
	/// Seconds left of a change of motion.
	pub changing: f32,
	/// Whether the motion goes somewhere.
	pub travels: bool,
	pub seconds: f32,
	/// Whether the character is on the ground, when something knows.
	pub grounded: Option<bool>,
	pub ground: &'a Ground,
	/// Whether the world has any ground. Without it, characters stand on the
	/// level they are at.
	pub has_ground: bool,
	/// Whether feet are held at all. Otherwise they are only measured.
	pub holds: bool,
}

impl Tread<'_> {
	/// How large the character is against its model.
	pub const fn size(&self) -> f32 {
		self.place.scale.y.abs()
	}

	pub fn leg_length(&self) -> f32 {
		self.body.leg_length * self.size()
	}

	pub fn to_world(&self, point: Vec3) -> Vec3 {
		self.place.translation + self.place.rotation * (point * self.place.scale)
	}

	pub fn to_model(&self, point: Vec3) -> Vec3 {
		let scale = self.place.scale.abs().max(Vec3::splat(1.0e-6)) * self.place.scale.signum();
		self.place.rotation.conjugate() * (point - self.place.translation) / scale
	}

	/// The ground under `point`, looked for around the character's own height.
	pub fn ground_under(&self, point: Vec3) -> Option<Spot> {
		let floor = self.place.translation.y;

		if !self.has_ground {
			return Some(Spot::level(point.with_y(floor)));
		}

		let leg = self.leg_length();
		let from = point.with_y(floor + PROBE.0 * leg);
		self.ground.under(from, (PROBE.0 + PROBE.1) * leg)
	}

	/// The ground under a foot that stands like this, seen from its ankle, or
	/// the level the character is at when there is none.
	pub fn ground_of(&self, sole: &Sole, stand: &Stand) -> Spot {
		let size = self.size();
		let level = stand.ankle.with_y(self.place.translation.y);

		self.ground_of_foot(stand.heel(sole, size), stand.joint(sole, size))
			.map_or(Spot::level(level), |ground| ground.at(level))
	}

	/// The ground a foot will lie on when it comes down with its toes at
	/// `joint`, pointing where the character does.
	pub fn landing_ground(&self, sole: &Sole, joint: Vec3) -> Option<Spot> {
		let behind = |part: Vec3| {
			let ahead = level(sole.flat * (sole.joint - part));
			joint - self.place.rotation * ahead * self.size()
		};
		let ground = self.ground_of_foot(behind(sole.heel), joint)?;

		Some(ground.at(behind(Vec3::ZERO)))
	}

	/// How high the ground is under `point`.
	pub fn height_under(&self, point: Vec3) -> Option<f32> {
		self.ground_under(point).map(|ground| ground.at.y)
	}

	/// The highest low obstacle along the swing corridor between `from` and
	/// `to`, or `None` when the corridor is clear.
	pub fn obstacle_along(&self, from: &Spot, to: &Spot) -> Option<Obstacle> {
		if !self.has_ground {
			return None;
		}

		let leg = self.leg_length();
		self.ground
			.obstacle_along(from, to, FOOT_HALF_WIDTH * leg, leg)
	}

	/// The ground a whole foot stands on, from its heel to its ball. Over an
	/// edge it stands level, on the higher side.
	fn ground_of_foot(&self, heel: Vec3, ball: Vec3) -> Option<Spot> {
		let (heel, ball) = match (self.ground_under(heel), self.ground_under(ball)) {
			(Some(heel), Some(ball)) => (heel, ball),
			(one, other) => return one.or(other),
		};

		let along = ball.at - heel.at;
		let length = level(along).length();

		if along.y.abs() > STEEPEST * length {
			return Some(if along.y > 0.0 { ball } else { heel });
		}

		// A narrow obstacle straddled between heel and ball lifts the sole onto
		// its top rather than letting the arch sink through it.
		if let Some(obstacle) = self.obstacle_along(&heel, &ball) {
			let mid = heel.at.midpoint(ball.at);
			return Some(Spot::level(mid.with_y(obstacle.top)));
		}

		let faces = (heel.normal + ball.normal).normalize();

		Some(Spot {
			at: ball.at,
			normal: faces.reject_from(along).normalize_or(faces),
			whose: (heel.whose == ball.whose).then_some(ball.whose).flatten(),
		})
	}

	pub fn is_grounded(&self) -> bool {
		self.grounded.unwrap_or_else(|| {
			let under = self.ground_under(self.place.translation);
			under.is_some_and(|under| {
				(under.at.y - self.place.translation.y).abs() < STANDING * self.leg_length()
			})
		})
	}
}
