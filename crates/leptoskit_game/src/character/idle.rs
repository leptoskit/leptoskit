//! What a body does by itself while it stands: it shifts its weight from one
//! leg to the other, breathes, and looks about.
//!
//! All of it is worked out from the character's seed and age, like its blinks,
//! and goes on top of the pose the motion gives. It is no part of that pose, so
//! a change of motion never picks it up. The hips move and the knees give way,
//! but each foot stays exactly where the motion has it.
//!
//! It leaves alone what the motion moves itself, and it is gone by the time
//! someone walks.

use std::f32::consts::TAU;

use glam::Quat;
use glam::Vec2;
use glam::Vec3;

use super::blend::Spring;
use super::blend::rotation;
use super::blend::settle;
use super::body::Body;
use super::body::Leg;
use super::chance::Rhythm;
use super::leg::Limb;
use super::pose::Pose;
use super::stand::level;
use super::stand::smooth;

/// How quickly it comes and goes: most of the way in three seconds divided by
/// this.
const PULL: f32 = 8.0;
/// Less than this share of it cannot be seen.
const GONE: f32 = 1.0e-3;
/// The most a game can ask for.
const STRONGEST: f32 = 2.0;

/// Someone shifts their weight about nine times a minute.
const SHIFTS: Rhythm = Rhythm {
	every: 6.5,
	takes: 1.9,
	stream: 1,
};
/// The least of a whole shift that one is.
const LEAST_SHIFT: f32 = 0.5;
/// How far the hips go to the side in one, in legs, and what share of the way
/// to that foot that is at most.
const ASIDE: (f32, f32) = (0.05, 0.55);
/// How much higher the hip is on the side the weight is on, and how much
/// further back, in radians.
const HIP_UP: f32 = 0.085;
const HIP_BACK: f32 = 0.05;
/// How far the leg the weight is on straightens, if it can, in legs.
const RISE: f32 = 0.012;
/// How far the chest tips the other way, as a share of the hips.
const CHEST_BACK: f32 = 0.4;
/// How far the body sways all the while, in legs: to the side, and forwards.
/// Each is two waves of so many seconds.
const SWAY: Vec2 = Vec2::new(0.004, 0.005);
const SWAY_WAVES: [[f64; 2]; 2] = [[9.1, 3.7], [7.3, 2.9]];
/// How far a leg reaches, as a share of its length, unless the motion has it
/// straighter.
const REACH: f32 = 0.99;
/// A hip this high over its ankle, as a share of the leg, belongs to someone
/// who stands. Below the first they sit or lie, and have no weight to shift.
const UPRIGHT: (f32, f32) = (0.8, 0.92);

/// Someone breathes about fourteen times a minute.
const BREATHS: Rhythm = Rhythm {
	every: 4.2,
	takes: 4.2,
	stream: 2,
};
/// How much slower or faster someone else does, and how much deeper or
/// shallower one breath is than another.
const BREATH_VARIES: f32 = 0.15;
const DEPTH_VARIES: f32 = 0.3;
/// The share of a breath that goes in, and the share after which it is out.
const BREATH_IN: (f32, f32) = (0.4, 0.88);
/// How far the chest leans back and the shoulders come up in one, in radians.
const CHEST_OPENS: f32 = 0.022;
const SHOULDERS_RISE: f32 = 0.035;

/// Someone looks somewhere else about eighteen times a minute.
const LOOKS: Rhythm = Rhythm {
	every: 3.4,
	takes: 1.2,
	stream: 3,
};
/// The furthest they look to the side, and up or down, in radians.
const LOOK: Vec2 = Vec2::new(0.2, 0.07);
/// Seconds the eyes take to get there, and the head.
const EYES_TAKE: f32 = 0.07;
const HEAD_TAKES: f32 = 1.1;
/// How much of the way the head goes. The eyes do the rest.
const HEAD_SHARE: f32 = 0.5;
/// How far eyes turn at a weight of 1, for a face that turns them by shapes.
const EYE_SHAPE_TURNS: f32 = 0.6;

/// How far a motion moves something itself before it is left alone: up to the
/// first it is not, and from the second on it is. The hips and the feet, in
/// legs, and any turn, in radians.
const OWN_WAY: (f32, f32) = (0.05, 0.1);
const OWN_TURN: (f32, f32) = (0.06, 0.15);

/// How much of each movement something allows, from 0 to 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Room {
	pub weight: f32,
	pub breath: f32,
	pub head: f32,
	pub eyes: f32,
}

impl Room {
	pub const ALL: Self = Self {
		weight: 1.0,
		breath: 1.0,
		head: 1.0,
		eyes: 1.0,
	};

	/// What a motion leaves of each. `way` is how far it moves the hips or a
	/// foot, in legs, `turns` how far it turns a bone, in radians, and `shapes`
	/// how far it moves a shape of the face.
	pub fn beside(
		body: &Body,
		way: f32,
		turns: impl Fn(usize) -> f32,
		shapes: impl Fn(usize) -> f32,
	) -> Self {
		let left = |own: f32, (from, to): (f32, f32)| 1.0 - smooth((own - from) / (to - from));
		let all = |bones: &[usize]| bones.iter().map(|bone| turns(*bone)).sum::<f32>();
		let upper = &body.upper;
		let gaze = upper.looks.iter().map(|(shape, _)| shapes(*shape));
		let gaze = gaze.fold(0.0, f32::max) * EYE_SHAPE_TURNS;

		Self {
			weight: left(way, OWN_WAY).min(left(turns(0), OWN_TURN)),
			breath: left(all(&upper.spine), OWN_TURN),
			head: left(all(&upper.neck), OWN_TURN),
			eyes: left(all(&upper.eyes).max(gaze), OWN_TURN),
		}
	}

	/// What is left while so much of the head and the eyes looks at something.
	pub fn while_looking(self, weight: f32) -> Self {
		Self {
			head: self.head * (1.0 - weight),
			eyes: self.eyes * (1.0 - weight),
			..self
		}
	}

	fn each(self) -> [f32; 4] {
		[self.weight, self.breath, self.head, self.eyes]
	}
}

/// What a character does by itself, from step to step.
#[derive(Clone, Copy, Debug)]
pub(super) struct Idle {
	/// How much of it the game wants.
	strength: f32,
	/// Seconds of its life so far.
	age: f64,
	/// How much there is of each movement now, in the order of [`Room`].
	shares: [Spring; 4],
}

impl Default for Idle {
	fn default() -> Self {
		Self {
			strength: 1.0,
			age: 0.0,
			shares: [Spring::default(); 4],
		}
	}
}

impl Idle {
	pub const fn set(&mut self, strength: f32) {
		self.strength = strength.clamp(0.0, STRONGEST);
	}

	/// Moves on by `step` seconds in which there is `room` for so much of it,
	/// and puts it on top of `pose`.
	pub fn step(&mut self, step: f32, seed: u64, room: Room, body: &Body, pose: &mut Pose) {
		self.age += f64::from(step);

		for (share, room) in self.shares.iter_mut().zip(room.each()) {
			share.follow(room * self.strength, PULL, step);
		}

		let [weight, breath, head, eyes] = self.shares.map(|share| share.at);

		if weight.max(breath).max(head).max(eyes) < GONE {
			return;
		}

		let frame = Frame::of(body, pose);

		let hips = match &body.legs {
			Some(legs) if weight >= GONE => {
				let limbs = [0, 1].map(|side| Limb::read(body, &legs[side], pose));
				let weight = weight * upright(&limbs);
				let sway = sway(seed, self.age) * weight;
				let weight = shift(seed, self.age) * weight;
				frame.shift(body.leg_length, (legs, &limbs), pose, weight, sway)
			}
			_ => Vec3::ZERO,
		};

		let air = breathe(seed, self.age) * breath;
		let chest = -frame.ahead * (hips.dot(frame.ahead) * (1.0 + CHEST_BACK))
			- Vec3::Y * hips.y
			- frame.left * (air * CHEST_OPENS);
		turn_along(body, pose, &body.upper.spine, chest);

		frame.raise_shoulders(body, pose, air * SHOULDERS_RISE);

		// The head stays level whatever the body under it does.
		let (gaze, turned) = look(seed, self.age);
		let turned = turned * head;
		let neck = frame.towards(turned) - hips - chest;
		turn_along(body, pose, &body.upper.neck, neck);
		frame.turn_eyes(body, pose, (gaze * head - turned) * eyes.min(1.0));
	}
}

/// The ways a body faces, level, in the space of the model.
#[derive(Clone, Copy, Debug)]
struct Frame {
	ahead: Vec3,
	left: Vec3,
}

impl Frame {
	fn of(body: &Body, pose: &Pose) -> Self {
		let ahead = pose.turns[0] * body.hips_turn.conjugate() * Vec3::Z;
		let ahead = level(ahead).normalize_or(Vec3::Z);

		Self {
			ahead,
			left: Vec3::Y.cross(ahead),
		}
	}

	/// The turn that looks so far to the left and down.
	fn towards(&self, look: Vec2) -> Vec3 {
		Vec3::Y * look.x + self.left * look.y
	}

	/// Turns the shoulders up by `angle`. The arms hang as before, a little
	/// higher.
	fn raise_shoulders(&self, body: &Body, pose: &mut Pose, angle: f32) {
		let shoulders = body.upper.shoulders.iter().flatten();

		for (shoulder, side) in shoulders.zip([1.0, -1.0]) {
			let up = self.ahead * (side * angle);
			turn_by(body, pose, shoulder.bone, up);

			for arm in &shoulder.carries {
				turn_by(body, pose, *arm, -up);
			}
		}
	}

	/// Turns the eyes by their bones, or by the shapes of the face.
	fn turn_eyes(&self, body: &Body, pose: &mut Pose, look: Vec2) {
		for eye in &body.upper.eyes {
			turn_by(body, pose, *eye, self.towards(look));
		}

		turn_eye_shapes(&body.upper.looks, pose, look);
	}

	/// Puts `weight` on the left leg, or less than 0 on the right one, and
	/// moves the hips by `sway`, in legs, which are `leg` long. The feet stay
	/// where they are. Returns how far it turned the hips.
	fn shift(
		&self,
		leg: f32,
		(legs, limbs): (&[Leg; 2], &[Limb; 2]),
		pose: &mut Pose,
		weight: f32,
		sway: Vec2,
	) -> Vec3 {
		// Solving the legs again can move a seated knee even at zero shift.
		if weight == 0.0 && sway == Vec2::ZERO {
			return Vec3::ZERO;
		}

		let to_foot = level(limbs[0].ankle - limbs[1].ankle) * 0.5;
		// Feet that are together leave nowhere to go.
		let room = ASIDE.1 * to_foot.dot(self.left).max(0.0) / (ASIDE.0 * leg);
		let weight = weight * room.min(1.0);
		let aside = to_foot.normalize_or_zero() * (weight * ASIDE.0 * leg);
		let by = aside + (self.left * sway.x + self.ahead * sway.y) * leg;
		let turn = self.ahead * (weight * HIP_UP) + Vec3::Y * (weight * HIP_BACK);

		let mut moved = limbs.map(|limb| limb.carried(pose.hips, rotation(turn), by));
		let depth = moved
			.iter()
			.zip(limbs)
			.map(|(moved, limb)| moved.too_high(limb.ankle, limb.stretch().max(REACH)))
			.fold(-RISE * leg * weight * weight, f32::max);
		let down = Vec3::NEG_Y * depth;

		pose.hips += by + down;
		pose.turns[0] = (rotation(turn) * pose.turns[0]).normalize();

		for ((moved, limb), leg) in moved.iter_mut().zip(limbs).zip(legs) {
			moved.place(leg, down, limb.ankle, limb.foot, limb.toes);
			moved.write(leg, pose);
		}

		turn
	}
}

/// How much someone stands, from 0 when they sit or lie to 1.
fn upright(limbs: &[Limb; 2]) -> f32 {
	let [left, right] = limbs.map(|limb| (limb.hip.y - limb.ankle.y) / limb.reach());
	let least = left.min(right);

	smooth((least - UPRIGHT.0) / (UPRIGHT.1 - UPRIGHT.0))
}

/// Which leg the weight is on: 1 for all of it on the left one, and -1 on the
/// right one.
fn shift(seed: u64, age: f64) -> f32 {
	let (count, passed) = SHIFTS.at(seed, age);
	let first = SHIFTS.chance(seed, 0, 1) < 0.5;
	let side = |count: u64| {
		let much = LEAST_SHIFT + (1.0 - LEAST_SHIFT) * SHIFTS.chance(seed, count, 2);

		if count.is_multiple_of(2) == first {
			much
		} else {
			-much
		}
	};
	let (from, to) = (side(count), side(count + 1));

	from + (to - from) * arrive(passed, SHIFTS.takes as f32)
}

/// Where the body sways to, to its left and ahead, in legs.
fn sway(seed: u64, age: f64) -> Vec2 {
	let wave = |way: usize| {
		let [long, short] = [0, 1].map(|index| {
			let start = SHIFTS.chance(seed, (way * 2 + index) as u64, 3);
			let turns = (age / SWAY_WAVES[way][index]).fract() as f32;
			((turns + start) * TAU).sin()
		});
		0.65 * long + 0.35 * short
	};

	SWAY * Vec2::new(wave(0), wave(1))
}

/// How much air is in the chest, from 0 to a little over 1.
fn breathe(seed: u64, age: f64) -> f32 {
	let varies = |chance: f32, by: f32| 1.0 + (chance * 2.0 - 1.0) * by;
	let pace = varies(BREATHS.chance(seed, 0, 1), BREATH_VARIES);
	// Not everyone breathes in at the start.
	let age = age * f64::from(pace) + f64::from(BREATHS.chance(seed, 0, 2)) * BREATHS.every;
	let (count, passed) = BREATHS.at(seed, age);
	let depth = varies(BREATHS.chance(seed, count, 3), DEPTH_VARIES);
	let share = (passed / BREATHS.every) as f32;
	let (full, empty) = BREATH_IN;

	depth
		* if share < full {
			1.0 - settle(share / full)
		} else {
			settle(((share - full) / (empty - full)).min(1.0))
		}
}

/// Where someone looks, to their left and down, in radians, and how much of
/// that their head has turned.
fn look(seed: u64, age: f64) -> (Vec2, Vec2) {
	let (count, passed) = LOOKS.at(seed, age);
	let spot = |count: u64| {
		let [aside, down] = [1, 2].map(|of| LOOKS.chance(seed, count, of) * 2.0 - 1.0);
		LOOK * Vec2::new(aside, down)
	};
	let (from, to) = (spot(count), spot(count + 1));

	(
		from.lerp(to, arrive(passed, EYES_TAKE)),
		from.lerp(to, arrive(passed, HEAD_TAKES)) * HEAD_SHARE,
	)
}

/// How far along something is that takes `takes` seconds and began `passed`
/// seconds ago, from 0 to 1.
fn arrive(passed: f64, takes: f32) -> f32 {
	1.0 - settle((passed as f32 / takes).clamp(0.0, 1.0))
}

/// Turns the eyes of a face by its shapes: so far to its left, and down.
pub(super) fn turn_eye_shapes(looks: &[(usize, Vec2)], pose: &mut Pose, look: Vec2) {
	for (shape, way) in looks {
		let weight = &mut pose.face[*shape];
		let more = way.dot(look).max(0.0) / EYE_SHAPE_TURNS;
		*weight = (*weight + more).min(weight.max(1.0));
	}
}

/// How far the shapes of a face turn its eyes, to its left and down.
pub(super) fn turned_by_shapes(looks: &[(usize, Vec2)], pose: &Pose) -> Vec2 {
	let turns = looks.iter().map(|(shape, way)| *way * pose.face[*shape]);
	// Each eye has shapes of its own.
	turns.sum::<Vec2>() * (EYE_SHAPE_TURNS / 2.0)
}

/// Turns the bone at `index`, and all that hangs from it, by `turn`, an axis in
/// the space of the model scaled by an angle.
pub(super) fn turn_by(body: &Body, pose: &mut Pose, index: usize, turn: Vec3) {
	let above = body.bones[index]
		.parent
		.map_or(Quat::IDENTITY, |parent| pose.turn_of(body, parent));
	let turn = rotation(above.conjugate() * turn);
	pose.turns[index] = (turn * pose.turns[index]).normalize();
}

/// Turns `bones`, each of which hangs from the one before, by `turn` between
/// them.
pub(super) fn turn_along(body: &Body, pose: &mut Pose, bones: &[usize], turn: Vec3) {
	for bone in bones {
		turn_by(body, pose, *bone, turn / bones.len() as f32);
	}
}

/// The bones over the hips of a [`Body`] that it moves by itself.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Upper {
	/// From the hips up.
	pub spine: Vec<usize>,
	/// The left one, then the right.
	pub shoulders: Option<[Shoulder; 2]>,
	/// The neck, and the head last.
	pub neck: Vec<usize>,
	pub eyes: Vec<usize>,
	/// For a face without bones for its eyes, the shapes that turn them, and
	/// which way: to its left, and down.
	pub looks: Vec<(usize, Vec2)>,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Shoulder {
	pub bone: usize,
	/// What hangs from it: the arm.
	pub carries: Vec<usize>,
}
