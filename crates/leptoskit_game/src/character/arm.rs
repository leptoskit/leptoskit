//! Bends an arm so that its hand gets where it has to be, as a person would.
//!
//! A hand in a given place still leaves the elbow free to swing around the line
//! from the shoulder to the wrist. It starts out where the motion has it, or
//! where an elbow hangs when the arm has to go far from there, and gives way to
//! what is easiest for the wrist.

use glam::FloatExt;
use glam::Quat;
use glam::Vec3;

use super::blend::rotation;
use super::blend::turn_between;
use super::body::ArmNames;
use super::body::Body;
use super::body::BodyNames;
use super::grasp::Palm;
use super::grasp::lie;
use super::pose::Pose;
use super::stand::smooth;

/// The most of its length an arm stretches to, how much of that it sets out for,
/// and how much people use before their shoulder and their chest help.
pub(super) const STRETCH: f32 = 0.985;
pub(super) const SURE: f32 = 0.955;
pub(super) const AT_EASE: f32 = 0.92;
/// How far an elbow bends, in radians.
const FOLDS: f32 = 150.0_f32.to_radians();

/// How far a wrist bends towards the back of the hand, towards the palm, and to
/// either side, and how far a forearm rolls from where the palm faces the body.
const FLEX: (f32, f32) = (-75.0_f32.to_radians(), 70.0_f32.to_radians());
const ASIDE: f32 = 25.0_f32.to_radians();
const ROLL: f32 = 80.0_f32.to_radians();
/// How far it bends back without an effort. The elbow swings to spare it more.
const BACK_AT_EASE: f32 = 60.0_f32.to_radians();

/// Where an arm that reaches ahead goes, for one on the left, and where its
/// elbow hangs: aside, up, and ahead of the chest.
const AHEAD: Vec3 = Vec3::new(0.3, -0.45, 0.84);
const ELBOW: Vec3 = Vec3::new(0.45, -0.75, -0.48);
/// Between these two swings of an arm, in radians, its elbow goes from where the
/// motion has it to where it hangs.
const SWINGS: (f32, f32) = (0.35, 1.3);
/// Between these two bends, in radians, an elbow shows which way it bends, and
/// between the next two it shows it at all.
const SHOWS: (f32, f32) = (0.1, 0.35);
const HINTS: (f32, f32) = (0.004, 0.02);

/// How far the elbow may swing for the sake of the wrist, in radians, in how
/// many steps either way, and how much it would rather not.
const SWIVEL: f32 = 1.2;
const TRIES: i8 = 6;
const RELUCTANT: f32 = 0.35;
/// How much worse a joint that takes an effort is than one that is near it.
const TOO_FAR: f32 = 30.0;

/// The arms of a [`Body`].
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Arms {
	/// Left, then right. `None` for one that the model has no such bones for.
	pub pair: [Option<Arm>; 2],
	/// The last bone of the back, and the turn from there to a model that stands
	/// upright.
	chest: usize,
	upright: Quat,
}

impl Arms {
	pub fn measure(body: &Body, names: &BodyNames) -> Self {
		let poses = [Pose::upright(body), Pose::rest(body)];
		let chest = body.upper.spine.last().copied().unwrap_or(0);
		let sides = [(0, 1.0), (1, -1.0)];

		Self {
			pair: sides.map(|(index, side)| Arm::measure(body, &names.arms[index], &poses, side)),
			chest,
			upright: poses[0].turn_of(body, chest).conjugate(),
		}
	}

	/// How far the chest of `pose` is turned from upright.
	pub fn chest(&self, body: &Body, pose: &Pose) -> Quat {
		pose.turn_of(body, self.chest) * self.upright
	}
}

/// An arm, as the model has it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Arm {
	/// 1 for the left one, and -1 for the right one.
	side: f32,
	/// The collarbone it hangs from, if it does.
	pub shoulder: Option<usize>,
	pub(super) upper: usize,
	pub(super) fore: usize,
	hand: usize,
	/// The axis the elbow bends about, in the space of the upper arm.
	hinge: Vec3,
	/// The upper arm's length and the forearm's, in metres.
	lengths: [f32; 2],
	pub palm: Palm,
}

impl Arm {
	/// Measures an arm in a model that is upright, and at rest.
	fn measure(
		body: &Body,
		names: &ArmNames,
		[upright, rest]: &[Pose; 2],
		side: f32,
	) -> Option<Self> {
		let [upper, fore, hand] =
			[&names.upper, &names.fore, &names.hand].map(|name| body.bone_named(name));
		let (upper, fore, hand) = (upper?, fore?, hand?);
		let parent = |bone: usize| body.bones[bone].parent;

		if parent(fore) != Some(upper) || parent(hand) != Some(fore) {
			return None;
		}

		let [from, elbow, wrist] = [upper, fore, hand].map(|bone| upright.place_of(body, bone));
		let (down, on) = (elbow - from, wrist - elbow);
		let lengths = [down, on].map(Vec3::length);

		if lengths[0].min(lengths[1]) < 1.0e-4 {
			return None;
		}

		// An elbow that is straight in the model bends forwards.
		let straight = down.cross(Vec3::Z).normalize_or(Vec3::NEG_X);
		let bent = down.cross(on) / (lengths[0] * lengths[1]);
		let hinge = straight
			.lerp(bent.normalize_or(straight), between(SHOWS, bent.length()))
			.normalize_or(straight);
		let shoulders = body.upper.shoulders.as_ref();
		let shoulder = shoulders.and_then(|pair| {
			let mut bones = pair.iter().map(|shoulder| shoulder.bone);
			bones.find(|bone| parent(upper) == Some(*bone))
		});

		Some(Self {
			side,
			shoulder,
			upper,
			fore,
			hand,
			hinge: upright.turn_of(body, upper).conjugate() * hinge,
			lengths,
			palm: Palm::measure(
				body,
				(upright, rest),
				(names, hand),
				(side, hinge * side, on),
			),
		})
	}

	/// How far its wrist is from its shoulder with so much of the arm's length.
	pub fn reach(&self, share: f32) -> f32 {
		(self.lengths[0] + self.lengths[1]) * share
	}

	/// How far its wrist gets for something so far `away`. The last bit before it is
	/// straight is slow, or its elbow would snap.
	fn stretched(&self, away: f32) -> f32 {
		let (soft, last) = (self.reach(STRETCH), self.reach(1.0 - STRETCH));
		let over = (away - soft).max(0.0);

		away.min(soft) + last * (1.0 - (-over / last).exp())
	}

	/// How near its shoulder its wrist gets.
	pub fn least_reach(&self) -> f32 {
		let [upper, fore] = self.lengths;
		(upper * upper + fore * fore + 2.0 * upper * fore * FOLDS.cos()).sqrt()
	}
}

/// How far a value is between two others, from 0 to 1 and softly.
fn between((least, most): (f32, f32), value: f32) -> f32 {
	smooth((value - least) / (most - least))
}

/// Where a hand is: its wrist, and its turn.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Held {
	pub wrist: Vec3,
	pub turn: Quat,
}

impl Held {
	/// How fast it moved and turned from `before` to here in one `step`.
	pub fn speed_from(self, before: Self, step: f32) -> [Vec3; 2] {
		[
			(self.wrist - before.wrist) / step,
			turn_between(before.turn, self.turn) / step,
		]
	}
}

/// Where the joints of an arm are and how its bones are turned, in the model's
/// space and metres.
#[derive(Clone, Copy, Debug)]
pub(super) struct Limb {
	/// The turn of what the upper arm hangs from.
	above: Quat,
	pub shoulder: Vec3,
	upper: Quat,
	elbow: Vec3,
	fore: Quat,
	pub hand: Held,
}

impl Limb {
	/// The arm as `pose` has it.
	pub fn read(body: &Body, arm: &Arm, pose: &Pose) -> Self {
		let (scale, upper, shoulder) = pose
			.bone_to_model(body, arm.upper)
			.to_scale_rotation_translation();
		let size = scale.abs().element_sum() / 3.0;
		let next = |from: Vec3, turn: Quat, bone: usize| {
			from + turn * (body.bones[bone].rest.translation * size)
		};
		let elbow = next(shoulder, upper, arm.fore);
		let fore = upper * pose.turns[arm.fore];

		Self {
			above: upper * pose.turns[arm.upper].conjugate(),
			shoulder,
			upper,
			elbow,
			fore,
			hand: Held {
				wrist: next(elbow, fore, arm.hand),
				turn: fore * pose.turns[arm.hand],
			},
		}
	}

	/// The same arm, turned about `about` with all that it hangs from.
	pub fn carried(&self, about: Vec3, turn: Quat) -> Self {
		let point = |at: Vec3| about + turn * (at - about);

		Self {
			above: turn * self.above,
			shoulder: point(self.shoulder),
			upper: turn * self.upper,
			elbow: point(self.elbow),
			fore: turn * self.fore,
			hand: Held {
				wrist: point(self.hand.wrist),
				turn: turn * self.hand.turn,
			},
		}
	}

	/// Writes the arm's turns into `pose`.
	pub fn write(&self, arm: &Arm, pose: &mut Pose) {
		let within = |parent: Quat, turn: Quat| (parent.conjugate() * turn).normalize();
		pose.turns[arm.upper] = within(self.above, self.upper);
		pose.turns[arm.fore] = within(self.upper, self.fore);
		pose.turns[arm.hand] = within(self.fore, self.hand.turn);
	}

	/// Which way the elbow points from the line between the shoulder and the
	/// wrist. A straight arm does not show it. How much of what it shows is left
	/// out for the way its bones are made to bend is up to `strict`.
	fn points(&self, arm: &Arm, strict: f32) -> Vec3 {
		let line = (self.hand.wrist - self.shoulder).normalize_or(Vec3::NEG_Y);
		let made = line.cross(self.upper * arm.hinge).normalize_or(Vec3::NEG_Z);
		let [upper, fore] = arm.lengths;
		let bend = (self.elbow - self.shoulder).cross(self.hand.wrist - self.elbow);
		let bend = bend.length() / (upper * fore);
		let shown = (self.elbow - self.shoulder).reject_from_normalized(line);
		let sure = between(SHOWS, bend).max(between(HINTS, bend) * (1.0 - strict));

		made.lerp(shown.normalize_or(made), sure)
			.reject_from_normalized(line)
			.normalize_or(made)
	}

	/// The way to bend this arm for a wrist at `wrist`, on a `chest` that is
	/// turned so. The more `strict`, the less of the motion's own bend is left.
	pub fn plan<'a>(&'a self, arm: &'a Arm, chest: Quat, wrist: Vec3, strict: f32) -> Plan<'a> {
		let way = wrist - self.shoulder;
		let from = (self.hand.wrist - self.shoulder).normalize_or(Vec3::NEG_Y);
		let line = way.normalize_or(from);
		let [upper, fore] = arm.lengths;
		let own_reach = self.hand.wrist.distance(self.shoulder);
		let least = arm.least_reach().min(own_reach).max(1.0e-3);
		let (away, most) = (way.length(), upper + fore);
		let far = away.min(most).lerp(arm.stretched(away), strict);
		let far = far.clamp(least, most);

		let own = self.points(arm, strict);
		let mirror = Vec3::new(arm.side, 1.0, 1.0);
		let [ahead, hangs] = [AHEAD, ELBOW].map(|way| chest * (way * mirror).normalize());
		let hangs = Quat::from_rotation_arc(ahead, line) * hangs;
		let swung = Quat::from_rotation_arc(from, line) * own;
		let hanging = between(SWINGS, from.angle_between(line));
		let elbow = swung.lerp(hangs, hanging).reject_from_normalized(line);
		let cosine = (upper * upper + far * far - fore * fore) / (2.0 * upper * far);

		Plan {
			limb: self,
			arm,
			own,
			line,
			far,
			elbow: elbow.normalize_or(line.any_orthonormal_vector()),
			cosine: cosine.clamp(-1.0, 1.0),
		}
	}
}

/// How an arm can be bent so that its wrist is in one place.
#[derive(Clone, Copy, Debug)]
pub(super) struct Plan<'a> {
	limb: &'a Limb,
	arm: &'a Arm,
	/// Which way its elbow points in the motion.
	own: Vec3,
	/// From the shoulder to the wrist, and how far that is.
	line: Vec3,
	far: f32,
	/// Which way the elbow points when it does not swing.
	elbow: Vec3,
	/// Of the angle at the shoulder between the upper arm and that line.
	cosine: f32,
}

impl Plan<'_> {
	/// The upper arm and the forearm as unit vectors, and what the elbow bends
	/// about, when it swings by `swivel`.
	fn bones(&self, swivel: f32) -> [Vec3; 3] {
		let (sine, cosine) = swivel.sin_cos();
		let out = self.elbow * cosine + self.line.cross(self.elbow) * sine;
		let sine = (1.0 - self.cosine * self.cosine).sqrt();
		let upper = self.line * self.cosine + out * sine;
		let fore = self.line * self.far - upper * self.arm.lengths[0];

		[upper, fore.normalize_or(self.line), out.cross(self.line)]
	}

	/// How far to swing the elbow so that the wrist is most at ease with the
	/// hand turned by `turn`, and how hard that still is on it.
	pub fn ease(&self, turn: Quat) -> (f32, f32) {
		let cost = |swivel: f32| {
			let [_, fore, hinge] = self.bones(swivel);
			let unwilling = swivel / SWIVEL;
			Wrist::of(self.arm, fore, hinge, turn).strain() + RELUCTANT * unwilling * unwilling
		};
		let size = SWIVEL / f32::from(TRIES);
		let tries = (-TRIES..=TRIES).map(|step| f32::from(step) * size);
		let best = tries
			.map(|swivel| (swivel, cost(swivel)))
			.reduce(|best, next| if next.1 < best.1 { next } else { best })
			.unwrap_or_default();
		// The lowest point of a curve through the best one and those beside it.
		let [before, after] = [-size, size].map(|step| cost(best.0 + step));
		let bend = before + after - 2.0 * best.1;
		let aside = if bend > 1.0e-6 {
			(before - after) / (2.0 * bend)
		} else {
			0.0
		};

		(
			(best.0 + aside.clamp(-0.5, 0.5) * size).clamp(-SWIVEL, SWIVEL),
			best.1,
		)
	}

	/// `turn` as far as the wrist goes with it, `share` of the way there.
	pub fn within_limits(&self, swivel: f32, turn: Quat, share: f32) -> Quat {
		let [_, fore, hinge] = self.bones(swivel);
		let wrist = Wrist::of(self.arm, fore, hinge, turn);
		let held = wrist.held();

		if wrist == held || share <= 0.0 {
			return turn;
		}

		let held = held.turn(self.arm, fore, hinge);
		(rotation(turn_between(turn, held) * share) * turn).normalize()
	}

	/// The arm bent like this, with its hand turned by `turn`.
	pub fn bend(&self, swivel: f32, turn: Quat) -> Limb {
		let Limb {
			above,
			shoulder,
			upper,
			elbow,
			fore,
			hand,
		} = *self.limb;
		let [to_elbow, to_wrist, hinge] = self.bones(swivel);
		let own_line = (hand.wrist - shoulder).normalize_or(Vec3::NEG_Y);
		let own_hinge = self.own.cross(own_line);
		let turned = |from: Vec3, to: Vec3| lie(to, hinge) * lie(from, own_hinge).conjugate();
		let new_elbow = shoulder + to_elbow * self.arm.lengths[0];

		Limb {
			above,
			shoulder,
			upper: turned(elbow - shoulder, to_elbow) * upper,
			elbow: new_elbow,
			fore: turned(hand.wrist - elbow, to_wrist) * fore,
			hand: Held {
				wrist: new_elbow + to_wrist * self.arm.lengths[1],
				turn,
			},
		}
	}
}

/// How a hand is turned on its forearm, in radians.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Wrist {
	/// Towards the palm.
	flex: f32,
	/// Towards one edge of the hand.
	aside: f32,
	/// Of the forearm, from where the palm faces the body when the arm hangs.
	roll: f32,
}

impl Wrist {
	/// Reads it from a hand turned by `turn` on a forearm along `fore`, whose
	/// elbow bends about `hinge`.
	fn of(arm: &Arm, fore: Vec3, hinge: Vec3, turn: Quat) -> Self {
		let [fingers, palm] = [arm.palm.fingers, arm.palm.out].map(|way| turn * way);
		let unbent = Quat::from_rotation_arc(fingers, fore) * palm;
		let straight = hinge * arm.side;
		let roll = fore.dot(straight.cross(unbent)).atan2(straight.dot(unbent));
		let bent = fingers.reject_from_normalized(fore);
		let size = bent.length();
		let angle = size.atan2(fingers.dot(fore)) / size.max(1.0e-6);

		Self {
			flex: bent.dot(unbent) * angle,
			aside: bent.dot(fore.cross(unbent)) * angle,
			roll,
		}
	}

	/// How each of the three is, with 1 as the most that is no effort.
	fn shares(self) -> [f32; 3] {
		let flex = if self.flex < 0.0 {
			BACK_AT_EASE
		} else {
			FLEX.1
		};
		[self.flex / flex, self.aside / ASIDE, self.roll / ROLL]
	}

	/// How hard it is on the wrist: about 1 for one of the three at that point.
	fn strain(self) -> f32 {
		let shares = self.shares().into_iter().map(|share| {
			let past = (share.abs() - 1.0).max(0.0);
			share * share + TOO_FAR * past * past
		});
		shares.sum()
	}

	fn held(self) -> Self {
		Self {
			flex: self.flex.clamp(FLEX.0, FLEX.1),
			aside: self.aside.clamp(-ASIDE, ASIDE),
			roll: self.roll.clamp(-ROLL, ROLL),
		}
	}

	/// The turn of a hand that is like this.
	fn turn(self, arm: &Arm, fore: Vec3, hinge: Vec3) -> Quat {
		let palm = Quat::from_axis_angle(fore, self.roll) * (hinge * arm.side);
		let bent = palm * self.flex + fore.cross(palm) * self.aside;
		let own = lie(arm.palm.out, arm.palm.fingers);

		rotation(fore.cross(bent)) * lie(palm, fore) * own.conjugate()
	}
}
