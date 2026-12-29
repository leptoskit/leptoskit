//! Keeps feet where they are put down, and carries the body over them.
//!
//! A motion says where a foot should be, and its labels say when it stands.
//! While it stands, the foot is held where it came down, whatever the motion
//! and the character's own movement make of it. What separates it from the
//! motion fades once it lifts. The ground comes from the simulation, so the
//! same motion walks up a slope and over a step.
//!
//! All of it is worked out in the world's space and metres, because that is
//! where a foot stands still.

use glam::Vec3;

use super::blend::Spring;
use super::blend::rotation;
use super::blend::turn_between;
use super::body::Body;
use super::foot::Foot;
use super::leg::Limb;
use super::pose::Pose;
use super::stand::level;
use super::tread::Tread;

/// How quickly the body follows the ground under its feet.
const SPRING: f32 = 14.0;
/// The furthest the body is carried from its place, in legs.
const FURTHEST: f32 = 0.6;
/// The furthest hips come down so that a foot stays on the ground, in legs.
const LOWEST: f32 = 0.25;
/// How quickly they get up again.
const RISE: f32 = 12.0;
/// A leg is not asked to stretch further than this share of its reach, unless
/// the motion does.
const EASY_REACH: f32 = 0.975;

/// What a character's feet do, from step to step.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Feet {
	pair: [Foot; 2],
	/// Whether they have been put anywhere yet.
	placed: bool,
	/// Where the character was a step ago.
	from: Vec3,
	/// How much higher the body is carried than the character's place, in
	/// metres.
	lift: Spring,
	/// How far the hips are down for a leg that would not reach.
	sunk: Spring,
}

impl Feet {
	/// Forgets where the feet stand, after a teleport.
	pub const fn lift_off(&mut self) {
		self.placed = false;
	}

	pub const fn pair(&self) -> &[Foot; 2] {
		&self.pair
	}

	/// Puts the feet of `pose`, how the motion has the body stand, on the
	/// ground for one step.
	pub fn step(&mut self, tread: &Tread, pose: &mut Pose) {
		let mut limbs = [0, 1].map(|side| Limb::read(tread.body, &tread.legs[side], pose));
		let grounded = tread.is_grounded();
		let plans = tread.plans.filter(|_| tread.holds && grounded);

		if !self.placed {
			self.start(tread, &limbs);
		}

		let leaves = plans.and_then(|_| self.strays(tread));

		for (side, foot) in self.pair.iter_mut().enumerate() {
			let plan = plans.as_ref().map(|plans| &plans[side]);
			foot.step(
				tread,
				&tread.legs[side].sole,
				&limbs[side],
				plan,
				self.lift.at,
				leaves == Some(side),
			);
		}

		self.carry(tread, plans.is_some());

		if tread.holds {
			self.sink(tread, &limbs);
			self.bend(tread, &mut limbs, pose);
		}

		for (side, foot) in self.pair.iter_mut().enumerate() {
			let plan = tread.plans.as_ref().map(|plans| &plans[side]);
			foot.measure(tread, &tread.legs[side].sole, &limbs[side], plan);
		}

		self.from = tread.place.translation;
	}

	fn start(&mut self, tread: &Tread, limbs: &[Limb; 2]) {
		*self = Self {
			pair: [0, 1].map(|side| Foot::new(tread, &tread.legs[side].sole, &limbs[side])),
			placed: true,
			from: tread.place.translation,
			..Self::default()
		};

		if tread.holds && tread.plans.is_some() && tread.is_grounded() {
			self.lift.at = self.ground_level() - tread.place.translation.y;
		}
	}

	/// The height of the ground under the body: half way between its feet.
	fn ground_level(&self) -> f32 {
		f32::midpoint(self.pair[0].level(), self.pair[1].level())
	}

	/// The foot that has to step to where the motion wants it, because it is
	/// held too far from there. One at a time does.
	fn strays(&self, tread: &Tread) -> Option<usize> {
		let strays = self.pair.map(|foot| foot.stray(tread));
		let side = usize::from(strays[1] > strays[0]);
		let other = &self.pair[1 - side];
		let stands = other.is_held() || (tread.travels && !other.is_stepping());

		(strays[side] > 1.0 && stands).then_some(side)
	}

	/// Moves the body towards the level its feet stand on. A character is on
	/// top of a step, or down in a print, at once. Its body is not.
	fn carry(&mut self, tread: &Tread, on_ground: bool) {
		let moved = tread.place.translation - self.from;
		let leg = tread.leg_length();

		if on_ground {
			let way = level(moved);
			let slope = tread.ground_under(tread.place.translation);
			let slope = slope.map_or(0.0, |ground| ground.grade(way));
			let carried = f32::midpoint(self.pair[0].carried(), self.pair[1].carried());
			self.lift.at -= moved.y - slope - carried;
		}

		let goal = if on_ground {
			self.ground_level() - tread.place.translation.y
		} else {
			0.0
		};

		self.lift.follow(goal, SPRING, tread.seconds);
		self.lift.at = self.lift.at.clamp(-FURTHEST * leg, FURTHEST * leg);
	}

	/// Brings the hips down as far as it takes for both legs to reach their
	/// feet. They get up again slowly.
	fn sink(&mut self, tread: &Tread, limbs: &[Limb; 2]) {
		let mut depth = 0.0_f32;

		for (foot, limb) in self.pair.iter_mut().zip(limbs) {
			let hip = tread.to_world(limb.hip) + Vec3::Y * self.lift.at;
			let reach = easy_reach(limb) * tread.size();
			foot.raise_heel(tread, hip, reach, tread.place.rotation * limb.across());
			let away = hip - foot.stand().ankle;
			let across = away.x * away.x + away.z * away.z;
			let up = (reach * reach - across).max(0.0).sqrt();
			depth = depth.max((away.y - up) * foot.weight());
		}

		let depth = depth.min(LOWEST * tread.leg_length());

		self.sunk.follow(depth, RISE, tread.seconds);

		if depth > self.sunk.at {
			self.sunk = Spring::still(depth);
		}
	}

	/// Moves the hips and bends the legs of `pose` so that the feet are where
	/// they stand.
	fn bend(&self, tread: &Tread, limbs: &mut [Limb; 2], pose: &mut Pose) {
		let place = tread.place;
		let up = (self.lift.at - self.sunk.at) / tread.size().max(1.0e-6);
		let by = place.rotation.conjugate() * Vec3::Y * up;
		pose.hips += by;

		for ((foot, leg), limb) in self.pair.iter().zip(tread.legs).zip(limbs) {
			let stand = foot.stand();
			let within = |turn| place.rotation.conjugate() * turn;
			let hip = limb.hip + by;
			let mut ankle = tread.to_model(stand.ankle);

			if !foot.is_held() {
				let way = ankle - hip;
				let far = way.length();
				let near = ease_reach(limb, far);
				let far = near + (far.min(easy_reach(limb)) - near) * foot.weight();
				ankle = hip + way.normalize_or(Vec3::NEG_Y) * far;
			}

			limb.place(leg, by, ankle, within(stand.foot), within(stand.toes));
			limb.write(leg, pose);
		}
	}
}

/// How far a leg reaches without its knee going straight, unless the motion
/// has it do that.
fn easy_reach(limb: &Limb) -> f32 {
	let own = limb.hip.distance(limb.ankle);
	own.clamp(EASY_REACH * limb.reach(), limb.reach())
}

/// How far a leg in the air reaches when its foot should be `far` from its
/// hip. The more that is beyond what the motion has, the less of it the leg
/// goes, so that it never stops short.
fn ease_reach(limb: &Limb, far: f32) -> f32 {
	let own = limb.hip.distance(limb.ankle);
	let room = easy_reach(limb) - own;

	if far <= own {
		far
	} else if room > 0.0 {
		own + room * (1.0 - (-(far - own) / room).exp())
	} else {
		own
	}
}

/// Turns the bones that keep a limb's skin from wringing, once everything they
/// follow is where it will be.
pub(super) fn twist(body: &Body, pose: &mut Pose) {
	for twist in &body.twists {
		let rest = body.bones[twist.follows].rest.rotation;
		let moved = if body.bones[twist.bone].parent == Some(twist.follows) {
			rest.conjugate() * pose.turns[twist.follows]
		} else {
			pose.turns[twist.follows] * rest.conjugate()
		};

		let roll = roll_about(moved, twist.axis);
		pose.turns[twist.bone] =
			rotation(twist.axis * (roll * twist.share)) * body.bones[twist.bone].rest.rotation;
	}
}

/// How far `turn` goes round `axis`, leaving out how it swings it.
fn roll_about(turn: glam::Quat, axis: Vec3) -> f32 {
	let along = Vec3::new(turn.x, turn.y, turn.z).dot(axis);
	let roll = glam::Quat::from_xyzw(axis.x * along, axis.y * along, axis.z * along, turn.w);

	if roll.length_squared() < 1.0e-6 {
		return 0.0;
	}

	turn_between(glam::Quat::IDENTITY, roll.normalize()).dot(axis)
}
