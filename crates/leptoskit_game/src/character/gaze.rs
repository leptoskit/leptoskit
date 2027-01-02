//! Looking at something. The eyes get there first, the head follows, and the
//! chest helps when it is far to the side.
//!
//! It goes on top of the pose that is drawn, after everything else that moves
//! the head. In every step it works out where the eyes have to point. The head
//! and the chest each take their part of that turn in their own time, and the
//! eyes do what is left, so they stay on the target while the rest catches up.
//!
//! Ways to look are pairs of angles in radians: to the left, and down, from
//! where the chest faces.

use std::borrow::Cow;

use glam::Quat;
use glam::Vec2;
use glam::Vec3;

use super::Character;
use super::blend::Spring;
use super::blend::settle;
use super::blend::turn_between;
use super::body::Body;
use super::chance::Rhythm;
use super::face::Lids;
use super::idle::turn_along;
use super::idle::turn_by;
use super::idle::turn_eye_shapes;
use super::idle::turned_by_shapes;
use super::place_in_world;
use super::pose::Pose;
use super::stand::smooth;
use crate::ecs::Entity;
use crate::world::World;

/// How far each part turns: the chest over the hips, the head over the chest,
/// and the eyes in the head.
const CHEST: Limits = Limits::degrees(28.0, 8.0, 8.0);
const HEAD: Limits = Limits::degrees(68.0, 40.0, 45.0);
const EYES: Limits = Limits::degrees(35.0, 25.0, 35.0);
/// How far the eyes turn for something that is held in view. What takes more
/// than this and all of the rest is out of reach.
const EYES_AT_EASE: Limits = Limits::degrees(24.0, 18.0, 28.0);
/// Someone looks again at what was out of reach once it is so much nearer, in
/// radians, so that they never dither at the edge.
const AGAIN: f32 = 0.25;
/// Nobody looks at what is nearer to their eyes than this, in metres.
const NEAREST: f32 = 0.1;

/// The turn the eyes keep to themselves, and the one the head does without the
/// chest, in radians. The rest is for whoever comes next.
const EYES_KEEP: f32 = 0.21;
const HEAD_KEEPS: f32 = 0.52;
/// How much of what the head leaves the chest takes.
const CHEST_SHARE: f32 = 0.5;
/// How much of a turn downwards that the eyes leave is for the others. For what
/// is in their hands, people drop their eyes more than their head.
const DOWN_LEFT: f32 = 0.7;
/// How much the chest of someone who walks helps. More would swing their arms
/// out to the side.
const WALKING_CHEST: f32 = 0.4;
/// How a [`Spring`] pulls the head, and the chest: most of the way in three
/// seconds divided by this.
const HEAD_PULL: f32 = 8.5;
const CHEST_PULL: f32 = 5.0;
/// Below this turn, and this speed, in radians, a part is back.
const BACK: (f32, f32) = (1.0e-4, 1.0e-3);

/// Eyes that have to turn faster than this, in radians a second, jump. Up to
/// it they follow.
const FOLLOWS: f32 = 4.4;
/// Seconds a jump takes, and how many more for each radian.
const JUMP: (f32, f32) = (0.021, 0.126);
/// A jump over more than this, in radians, comes with a blink.
const BLINKS_FROM: f32 = 0.5;

/// Eyes that hold something in view jump about on it, about so often.
const FIXES: Rhythm = Rhythm {
	every: 0.55,
	takes: 0.0,
	stream: 4,
};
/// How far around the target they jump, in metres, and the least and the most
/// that is, as a share of its distance.
const AROUND: f32 = 0.045;
const AROUND_SEEN: (f32, f32) = (0.006, 0.03);

/// A chest that leans no further than the second of these, as the height of a
/// unit along it, is upright: the world's up is up for its head. Below the
/// first it lies, and up is where its head is.
const UPRIGHT: (f32, f32) = (0.3, 0.7);
/// From the joint of the head to between the eyes of an adult, in legs, for a
/// model without bones for its eyes.
const EYES_AT: Vec3 = Vec3::new(0.0, 0.1, 0.1);

/// What a character looks at, and how much: see [`Character::look_at`].
///
/// ```
/// use glam::Vec3;
/// use leptoskit_game::Character;
/// use leptoskit_game::Entity;
/// use leptoskit_game::Gaze;
///
/// fn look(dad: &mut Character, boy: Entity, door: Vec3) {
/// 	dad.look_at(door);
/// 	// Into his eyes, if he is a character.
/// 	dad.look_at(boy);
/// 	// At what he does, without moving the hands that hold the knife.
/// 	dad.look_at(Gaze::at_bone(boy, "hand_r").chest(0.0));
/// }
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct Gaze {
	target: Target,
	weight: f32,
	chest: f32,
}

#[derive(Clone, Debug, PartialEq)]
enum Target {
	Point(Vec3),
	Entity(Entity),
	Bone(Entity, Cow<'static, str>),
}

impl Gaze {
	/// Looks at a point in the world, or at an [`Entity`] wherever it goes: into
	/// the eyes of one that has a [`Character`], and at the place of any other.
	#[must_use]
	pub fn at(target: impl Into<Self>) -> Self {
		target.into()
	}

	/// Looks at a bone of `entity`, which has a [`Character`]: at what someone
	/// does with their hands. Without such a bone it is the entity's own place.
	#[must_use]
	pub fn at_bone(entity: Entity, bone: impl Into<Cow<'static, str>>) -> Self {
		Self::of(Target::Bone(entity, bone.into()))
	}

	/// How much of the look there is, from 0 to 1. Less than 1 turns everything
	/// only so far from where the motion has it. That leaves more of what a
	/// performer did with their own head and eyes, and looks past the target.
	#[must_use]
	pub const fn weight(mut self, weight: f32) -> Self {
		self.weight = weight.clamp(0.0, 1.0);
		self
	}

	/// How much the chest helps, from 0 to 1. It takes the arms along, so give 0
	/// to someone whose hands hold on to something. They cannot look as far to
	/// the side then.
	#[must_use]
	pub const fn chest(mut self, share: f32) -> Self {
		self.chest = share.clamp(0.0, 1.0);
		self
	}

	const fn of(target: Target) -> Self {
		Self {
			target,
			weight: 1.0,
			chest: 1.0,
		}
	}

	/// Where that is in the world. `None` when it is gone.
	pub(super) fn find(&self, world: &World) -> Option<Vec3> {
		let (entity, bone) = match &self.target {
			Target::Point(point) => return Some(*point),
			Target::Entity(entity) => (*entity, None),
			Target::Bone(entity, bone) => (*entity, Some(bone)),
		};

		if !world.is_alive(entity) {
			return None;
		}

		let place = place_in_world(world, entity);
		let character = world.get_component::<Character>(entity);
		let within = character.and_then(|character| match bone {
			Some(bone) => Some(character.bone(bone)?.translation),
			None => character.between_eyes(),
		});

		Some(place.translation + place.rotation * (within.unwrap_or_default() * place.scale))
	}
}

impl From<Vec3> for Gaze {
	fn from(point: Vec3) -> Self {
		Self::of(Target::Point(point))
	}
}

impl From<Entity> for Gaze {
	fn from(entity: Entity) -> Self {
		Self::of(Target::Entity(entity))
	}
}

/// How far something turns to either side, up, and down.
#[derive(Clone, Copy, Debug)]
struct Limits {
	lowest: Vec2,
	highest: Vec2,
}

impl Limits {
	const fn degrees(aside: f32, up: f32, down: f32) -> Self {
		Self {
			lowest: Vec2::new(-aside.to_radians(), -up.to_radians()),
			highest: Vec2::new(aside.to_radians(), down.to_radians()),
		}
	}

	/// As much of `turn` as there is left for something that is turned by `own`
	/// already. What is past the limit by itself is not turned back.
	fn hold(&self, turn: Vec2, own: Vec2) -> Vec2 {
		turn.clamp(
			(self.lowest - own).min(Vec2::ZERO),
			(self.highest - own).max(Vec2::ZERO),
		)
	}
}

/// A bone, and where its model's front and top are in the space of the bone.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Part {
	bone: usize,
	ahead: Vec3,
	up: Vec3,
}

impl Part {
	/// `upright` is a model that faces ahead.
	fn measure(body: &Body, upright: &Pose, bone: usize) -> Self {
		let back = upright.turn_of(body, bone).conjugate();

		Self {
			bone,
			ahead: back * Vec3::Z,
			up: back * Vec3::Y,
		}
	}

	fn faces(&self, body: &Body, pose: &Pose) -> Vec3 {
		pose.turn_of(body, self.bone) * self.ahead
	}
}

/// What a body looks with.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Sight {
	chest: Part,
	head: Part,
	/// Left, then right. Empty when the face turns its eyes by shapes.
	eyes: Vec<Part>,
	/// The place between the eyes, in the space of the head.
	between: Vec3,
}

impl Sight {
	pub fn measure(body: &Body, head: usize) -> Self {
		let upright = Pose::upright(body);
		let part = |bone: usize| Part::measure(body, &upright, bone);
		let eyes: Vec<Part> = body.upper.eyes.iter().map(|eye| part(*eye)).collect();
		let head_to_model = upright.bone_to_model(body, head);
		let places = eyes.iter().map(|eye| upright.place_of(body, eye.bone));
		let between = places
			.reduce(Vec3::midpoint)
			.unwrap_or_else(|| upright.place_of(body, head) + EYES_AT * body.leg_length);

		Self {
			chest: part(body.upper.spine.last().copied().unwrap_or(0)),
			head: part(head),
			eyes,
			between: head_to_model.inverse().transform_point3(between),
		}
	}

	/// The bone that carries the face.
	pub const fn head(&self) -> usize {
		self.head.bone
	}

	/// The place between the eyes, in the space of the model.
	pub fn between_eyes(&self, body: &Body, pose: &Pose) -> Vec3 {
		pose.bone_to_model(body, self.head.bone)
			.transform_point3(self.between)
	}

	/// Takes the lids to where the eyes look in the head, whatever turned them.
	pub fn move_lids(&self, body: &Body, pose: &mut Pose) {
		if !body.lids.iter().any(Lids::follow_it) {
			return;
		}

		let up = pose.turn_of(body, self.head.bone) * self.head.up;

		for (eye, lids) in self.eyes.iter().zip(&body.lids) {
			let down = -eye.faces(body, pose).dot(up);
			lids.follow(down.clamp(-1.0, 1.0).asin(), &mut pose.face);
		}
	}
}

/// What ways to look are measured from.
#[derive(Clone, Copy, Debug)]
struct Axes {
	ahead: Vec3,
	left: Vec3,
	up: Vec3,
}

impl Axes {
	/// Straight ahead for a chest that faces `ahead` with its top at `up`.
	fn new(ahead: Vec3, up: Vec3) -> Self {
		let (lies, stands) = UPRIGHT;
		let upright = smooth((up.y - lies) / (stands - lies));
		let up = up.lerp(Vec3::Y, upright).normalize_or(Vec3::Y);
		let ahead = ahead.reject_from_normalized(up).normalize_or(Vec3::Z);

		Self {
			ahead,
			left: up.cross(ahead),
			up,
		}
	}

	/// How far to the left and down `way` is.
	fn angles(&self, way: Vec3) -> Vec2 {
		let way = way.normalize_or(self.ahead);

		Vec2::new(
			way.dot(self.left).atan2(way.dot(self.ahead)),
			(-way.dot(self.up)).clamp(-1.0, 1.0).asin(),
		)
	}

	/// The turn of something that looks `from` one way `to` another and does not
	/// tip to the side, as an axis scaled by its angle.
	fn turn(&self, from: Vec2, to: Vec2) -> Vec3 {
		let look = |angles: Vec2| {
			Quat::from_axis_angle(self.up, angles.x) * Quat::from_axis_angle(self.left, angles.y)
		};

		turn_between(Quat::IDENTITY, look(to) * look(from).conjugate())
	}
}

/// A part of the body on its way to a turn.
#[derive(Clone, Copy, Debug, Default)]
struct Turning([Spring; 2]);

impl Turning {
	const fn at(&self) -> Vec2 {
		Vec2::new(self.0[0].at, self.0[1].at)
	}

	fn follow(&mut self, goal: Vec2, pull: f32, step: f32) {
		for (spring, goal) in self.0.iter_mut().zip(goal.to_array()) {
			spring.follow(goal, pull, step);
		}
	}

	fn is_back(&self) -> bool {
		self.0
			.iter()
			.all(|spring| spring.at.abs() < BACK.0 && spring.speed.abs() < BACK.1)
	}
}

/// Where an eye looks.
#[derive(Clone, Copy, Debug, Default)]
struct Eye {
	/// Where the motion has it look.
	own: Vec2,
	/// Where it should look.
	aim: Vec2,
	/// Where it does.
	line: Vec2,
	/// How far from its aim it was at the last jump.
	offset: Vec2,
}

/// The last jump of the eyes.
#[derive(Clone, Copy, Debug, Default)]
struct Jump {
	seconds: f32,
	passed: f32,
}

impl Jump {
	/// A jump over `far`, in radians.
	fn over(far: f32) -> Self {
		Self {
			seconds: JUMP.0 + JUMP.1 * far,
			passed: 0.0,
		}
	}

	/// How much of the way is left.
	fn left(self) -> f32 {
		if self.passed < self.seconds {
			settle(self.passed / self.seconds)
		} else {
			0.0
		}
	}
}

/// A step of a look.
#[derive(Clone, Copy, Debug)]
pub(super) struct Moment {
	pub seconds: f32,
	pub seed: u64,
	/// Where the target is, in the space of the model.
	pub target: Option<Vec3>,
	/// Whether the character is on its way somewhere.
	pub walks: bool,
	/// Whether its chest leans for a hand.
	pub leans: bool,
}

/// What a character looks at, from step to step.
#[derive(Clone, Debug, Default)]
pub(super) struct Look {
	/// What the game asks for.
	pub gaze: Option<Gaze>,
	/// Seconds of its life so far.
	age: f64,
	/// Whether it can look there.
	reaches: bool,
	/// Whether it turns anything.
	is_on: bool,
	chest: Turning,
	head: Turning,
	eyes: [Eye; 2],
	jump: Jump,
}

impl Look {
	/// How much of a look there is, from 0 to 1.
	pub fn weight(&self) -> f32 {
		let gaze = self.gaze.as_ref().filter(|_| self.reaches);
		gaze.map_or(0.0, |gaze| gaze.weight)
	}

	/// Moves on by a step and turns `pose`. Returns whether the eyes left for
	/// somewhere far off.
	pub fn step(
		&mut self,
		moment: &Moment,
		(body, sight): (&Body, &Sight),
		pose: &mut Pose,
	) -> bool {
		self.age += f64::from(moment.seconds);

		if moment.target.is_none() && !self.is_on {
			return false;
		}

		let chest = sight.chest.faces(body, pose);
		let chest_up = pose.turn_of(body, sight.chest.bone) * sight.chest.up;
		let axes = Axes::new(chest, chest_up);
		let own_chest = axes.angles(chest);
		let own_head = axes.angles(sight.head.faces(body, pose));
		self.read_eyes(&axes, own_head, (body, sight), pose);

		let way = moment
			.target
			.map(|target| target - sight.between_eyes(body, pose));
		let there = way.map_or(own_head, |way| axes.angles(way));
		let helps = self.gaze.as_ref().map_or(0.0, |gaze| gaze.chest);
		let helps = match moment {
			Moment { leans: true, .. } => 0.0,
			Moment { walks: true, .. } => helps * WALKING_CHEST,
			_ => helps,
		};

		self.reaches = way.is_some_and(|way| {
			way.length() > NEAREST && self.is_in_reach(there - own_chest, helps)
		});
		let mut turn = beyond((there - own_head) * self.weight(), EYES_KEEP);

		if turn.y > 0.0 {
			turn.y *= DOWN_LEFT;
		}

		self.turn_chest_and_head(moment.seconds, turn, helps, own_head - own_chest);

		let turned = own_chest + self.chest.at();
		let spine = axes.turn(own_chest, turned);
		turn_along(body, pose, &body.upper.spine, spine);
		let head = own_head + self.chest.at() + self.head.at();
		let neck = axes.turn(axes.angles(sight.head.faces(body, pose)), head);
		turn_along(body, pose, &body.upper.neck, neck);

		let spot = moment.target.map(|target| {
			let way = way.unwrap_or(axes.ahead);
			target + self.fixes(moment.seed, &axes, way)
		});
		let jumped = self.aim_eyes(moment.seconds, spot, &axes, (body, sight), pose);
		self.turn_eyes(&axes, (own_head, head), (body, sight), pose);

		// The eyes are back long before the head.
		self.is_on = self.reaches || !self.chest.is_back() || !self.head.is_back();

		jumped > BLINKS_FROM
	}

	/// Finds where the motion has the eyes look.
	fn read_eyes(&mut self, axes: &Axes, head: Vec2, (body, sight): (&Body, &Sight), pose: &Pose) {
		let by_shapes = head + turned_by_shapes(&body.upper.looks, pose);

		for (index, eye) in self.eyes.iter_mut().enumerate() {
			let part = sight.eyes.get(index);
			eye.own = part.map_or(by_shapes, |part| axes.angles(part.faces(body, pose)));

			if !self.is_on {
				(eye.aim, eye.line, eye.offset) = (eye.own, eye.own, Vec2::ZERO);
			}
		}
	}

	/// Whether something `there` from straight ahead can be held in view, when
	/// the chest `helps` so much.
	fn is_in_reach(&self, there: Vec2, helps: f32) -> bool {
		let edge = if self.reaches { 0.0 } else { AGAIN };
		let lowest = CHEST.lowest * helps + HEAD.lowest + EYES_AT_EASE.lowest + edge;
		let highest = CHEST.highest * helps + HEAD.highest + EYES_AT_EASE.highest - edge;

		there.cmpge(lowest).all() && there.cmple(highest).all()
	}

	/// Takes the chest and the head further to where they do `turn` between
	/// them. `own` is how far the motion has the head turned on the chest.
	fn turn_chest_and_head(&mut self, step: f32, turn: Vec2, helps: f32, own: Vec2) {
		// The chest goes by what is done, not by what is to do, so it starts
		// after the head. The head gives back what the chest takes over.
		let done = self.chest.at() + self.head.at();
		let chest = beyond(done, HEAD_KEEPS) * CHEST_SHARE * helps;
		self.chest
			.follow(CHEST.hold(chest, Vec2::ZERO), CHEST_PULL, step);
		let head = HEAD.hold(turn - self.chest.at(), own);
		self.head.follow(head, HEAD_PULL, step);
	}

	/// Where on the target the eyes are, from its middle. They never rest.
	fn fixes(&self, seed: u64, axes: &Axes, way: Vec3) -> Vec3 {
		let (count, passed) = FIXES.at(seed, self.age);
		let count = count + u64::from(passed >= 0.0);
		let [aside, up, far] = [1, 2, 3].map(|of| FIXES.chance(seed, count, of));
		let (least, most) = AROUND_SEEN;
		let far = far * AROUND.clamp(way.length() * least, way.length() * most);
		let left = axes.up.cross(way).normalize_or(axes.left);

		(left * (aside * 2.0 - 1.0) + axes.up * (up * 2.0 - 1.0)) * far
	}

	/// Takes the eyes further to `target`, each from where it is. Returns how
	/// far they jump if they do so now.
	fn aim_eyes(
		&mut self,
		step: f32,
		target: Option<Vec3>,
		axes: &Axes,
		(body, sight): (&Body, &Sight),
		pose: &Pose,
	) -> f32 {
		let weight = self.weight();
		let mut fastest = 0.0_f32;

		for (index, eye) in self.eyes.iter_mut().enumerate() {
			let from = match sight.eyes.get(index) {
				Some(part) => pose.place_of(body, part.bone),
				None => sight.between_eyes(body, pose),
			};

			let there = target.map_or(eye.own, |target| axes.angles(target - from));
			let aim = eye.own + (there - eye.own) * weight;
			fastest = fastest.max(aim.distance(eye.aim));
			eye.aim = aim;
		}

		let mut jumped = 0.0_f32;

		if fastest > FOLLOWS * step {
			for eye in &mut self.eyes {
				eye.offset = eye.line - eye.aim;
				jumped = jumped.max(eye.offset.length());
			}

			self.jump = Jump::over(jumped);
		}

		self.jump.passed += step;
		let left = self.jump.left();

		for eye in &mut self.eyes {
			eye.line = eye.aim + eye.offset * left;
		}

		jumped
	}

	/// Turns the eyes in a head that the motion had at `own_head`, and that is
	/// at `head` now.
	fn turn_eyes(
		&self,
		axes: &Axes,
		(own_head, head): (Vec2, Vec2),
		(body, sight): (&Body, &Sight),
		pose: &mut Pose,
	) {
		let turns = self.eyes.map(|eye| {
			let own = eye.own - own_head;
			own + EYES.hold(eye.line - head - own, own)
		});

		for (part, turn) in sight.eyes.iter().zip(turns) {
			let from = axes.angles(part.faces(body, pose));
			turn_by(body, pose, part.bone, axes.turn(from, head + turn));
		}

		let looks = &body.upper.looks;
		turn_eye_shapes(looks, pose, turns[0] - (self.eyes[0].own - own_head));
	}
}

/// What is left of `turn` for the next one when this one keeps up to `kept` of
/// it, in radians: hardly anything of a small turn, and nearly all of the rest
/// of a large one.
fn beyond(turn: Vec2, kept: f32) -> Vec2 {
	let size = turn.length();

	if size < 1.0e-6 {
		return Vec2::ZERO;
	}

	turn * (1.0 - kept * (1.0 - (-size / kept).exp()) / size)
}

#[cfg(test)]
mod tests {
	use super::super::blend::rotation;
	use super::*;

	#[test]
	fn a_turn_does_not_tip_to_the_side() {
		let axes = Axes::new(Vec3::Z, Vec3::Y);
		let quarter = 90.0_f32.to_radians();
		assert!((axes.angles(Vec3::X) - Vec2::X * quarter).length() < 1.0e-6);
		assert!((axes.angles(-Vec3::Y).y - quarter).abs() < 1.0e-6);
		let (from, to) = (Vec2::new(0.4, 0.6), Vec2::new(-0.9, -0.3));
		let look = |angles| rotation(axes.turn(Vec2::ZERO, angles));
		let turn = rotation(axes.turn(from, to));

		for (way, expected) in [(from, to), (to, to)] {
			let turned = if way == from { turn } else { Quat::IDENTITY };
			let now = turned * look(way);
			assert!((axes.angles(now * Vec3::Z) - expected).length() < 1.0e-4);
			assert!((now * Vec3::X).y.abs() < 1.0e-4, "it stays level");
		}
	}

	#[test]
	fn up_is_up_for_who_stands_and_where_the_head_is_for_who_lies() {
		let leaning = Quat::from_rotation_x(0.7);
		let axes = Axes::new(leaning * Vec3::Z, leaning * Vec3::Y);
		assert!(axes.up.distance(Vec3::Y) < 1.0e-6 && axes.ahead.distance(Vec3::Z) < 1.0e-6);

		// On the back, with the head towards -Z.
		let lying = Axes::new(Vec3::Y, Vec3::NEG_Z);
		assert_eq!((lying.ahead, lying.up), (Vec3::Y, Vec3::NEG_Z));
		assert_eq!(lying.left, Vec3::X);
		let bedside = lying.angles(Vec3::new(1.0, 1.0, 0.0));
		assert!((bedside - Vec2::new(45.0_f32.to_radians(), 0.0)).length() < 1.0e-6);

		// All the way down, no angle makes them jump.
		let mut last = Vec3::Z;

		for degrees in 0..=180_u8 {
			let turn = Quat::from_rotation_x(-f32::from(degrees).to_radians());
			let axes = Axes::new(turn * Vec3::Z, turn * Vec3::Y);
			assert!(axes.ahead.distance(last) < 0.12, "at {degrees}");
			last = axes.ahead;
		}
	}

	#[test]
	fn what_is_past_its_limit_is_not_turned_back() {
		let own = Vec2::new(80.0_f32.to_radians(), 0.0);
		assert_eq!(HEAD.hold(Vec2::new(0.5, 0.0), own), Vec2::ZERO);
		assert_eq!(HEAD.hold(Vec2::new(-0.5, 0.0), own), Vec2::new(-0.5, 0.0));
		let most = HEAD.hold(Vec2::splat(9.0), Vec2::ZERO);
		assert_eq!(most, HEAD.highest);
		assert_eq!(HEAD.hold(Vec2::splat(-9.0), Vec2::ZERO), HEAD.lowest);
	}

	#[test]
	fn a_small_turn_is_kept_and_most_of_a_large_one_is_passed_on() {
		let passed = |turn: f32| beyond(Vec2::new(0.0, turn), 0.2).y;
		assert_eq!(passed(0.0), 0.0);
		assert!(passed(0.02) < 0.002);
		assert!((passed(1.5) - 1.3).abs() < 0.001);
		assert_eq!(passed(-1.5), -passed(1.5));
	}
}
