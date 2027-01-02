//! Hands that go to something and stay on it.
//!
//! In every step the place is looked up first, and where the wrist has to be for
//! the palm to lie on it. Then the collarbones and the chest take what the arms
//! are too short for, before the head looks at anything, so that the eyes are
//! exact. The arms are bent last of all, so that the hands are exact whatever
//! the rest of the body does.
//!
//! A hand on its way is where it goes to, and a difference that fades. The
//! difference begins at the hand's place and speed at that moment. So it may set
//! out, turn back, or go for something else at any time, like a change of motion.

use glam::Quat;
use glam::Vec3;

use super::arm::AT_EASE;
use super::arm::Arm;
use super::arm::Arms;
use super::arm::Held;
use super::arm::Limb;
use super::arm::STRETCH;
use super::arm::SURE;
use super::blend::Fade;
use super::blend::Spring;
use super::blend::rotation;
use super::blend::turn_between;
use super::body::Body;
use super::carry::Load;
use super::grasp::Grasp;
use super::grasp::lie;
use super::hand::Hand;
use super::hand::Reach;
use super::hand::Shape;
use super::hand::Spot;
use super::hand::Touch;
use super::hand::size_of;
use super::hand::to_model;
use super::hand::to_world;
use super::idle::turn_along;
use super::idle::turn_by;
use super::pose::Pose;
use crate::ecs::Entity;
use crate::hierarchy::Transform3d;
use crate::world::World;

/// How far the chest turns and leans to help an arm, and how far a collarbone
/// does, in radians.
const CHEST_TURNS: f32 = 20.0_f32.to_radians();
const CHEST_LEANS: f32 = 15.0_f32.to_radians();
const COLLAR: f32 = 15.0_f32.to_radians();
/// How much rather the collarbone moves than the chest.
const COLLAR_FIRST: f32 = 3.0;
/// How often the two hands take turns to pull at the chest.
const PASSES: u8 = 5;

/// How far a hand may be turned from how it should lie, in radians, before it
/// lets go, and before it sets out.
const ASKEW: (f32, f32) = (0.7, 0.5);
/// How often a hand that is held back by its wrist is fitted to the forearm.
const FITS: u8 = 5;
const FIT: f32 = 0.6;
/// How many ways to lay a hand down are tried.
const WAYS: u8 = 16;

/// Seconds a hand takes for no way at all, for each metre, and at most.
const TAKES: (f32, f32, f32) = (0.3, 0.6, 0.7);
/// How far a hand may swing on the way it was going, in metres and radians.
const CARRY: (f32, f32) = (0.12, 0.5);
/// How far off the straight way a hand goes so that it comes down on a surface
/// from above, as a share of the way, and at most, in metres.
const LIFTS: (f32, f32) = (0.25, 0.07);
/// Something whose movement changes by more than this in a step, in metres or
/// radians, jumped, and the hand goes there anew.
const JUMP: (f32, f32) = (0.04, 0.35);
/// The share of the way after which the fingers close.
const CLOSES: f32 = 0.5;
/// A palm this near its place, in metres, is there.
const NEAR: f32 = 0.01;

/// How each [`Spring`] pulls: most of the way in three seconds divided by this.
const CHEST_PULL: f32 = 7.0;
const HOLD_PULL: f32 = 11.0;
const SWIVEL_PULL: f32 = 9.0;
const FINGER_PULL: f32 = 16.0;
/// Below this, in radians or as a share, something is back.
const BACK: f32 = 1.0e-3;

/// A step of someone who reaches for something.
#[derive(Clone, Copy, Debug)]
pub(super) struct Moment<'a> {
	pub seconds: f32,
	/// Where the character is, and where it was a step ago. `None` for one that
	/// was put somewhere else.
	pub place: &'a Transform3d,
	pub before: Option<Transform3d>,
	/// Where its palms should be.
	pub spots: [Option<Spot>; 2],
	/// How it was drawn after the last step.
	pub last: &'a Pose,
}

/// A turn, as an axis scaled by its angle, that follows a goal.
#[derive(Clone, Copy, Debug, Default)]
struct Turning([Spring; 3]);

impl Turning {
	const fn at(&self) -> Vec3 {
		Vec3::new(self.0[0].at, self.0[1].at, self.0[2].at)
	}

	fn follow(&mut self, goal: Vec3, pull: f32, step: f32) {
		for (spring, goal) in self.0.iter_mut().zip(goal.to_array()) {
			spring.follow(goal, pull, step);
		}
	}

	fn is_back(&self) -> bool {
		self.at().length() < BACK
	}
}

/// Both hands of a character, from step to step.
#[derive(Clone, Debug, Default)]
pub(super) struct Reaches {
	pair: [Reaching; 2],
	/// How far the chest helps.
	chest: Turning,
}

impl Reaches {
	pub fn hand_mut(&mut self, hand: Hand) -> &mut Reaching {
		&mut self.pair[hand as usize]
	}

	pub const fn state(&self, hand: Hand) -> Reach {
		self.pair[hand as usize].state
	}

	/// What is in a hand.
	pub fn held(&self, hand: Hand) -> Option<Entity> {
		self.pair[hand as usize]
			.load
			.as_ref()
			.map(|load| load.thing)
	}

	/// Whether a hand is on something, or on its way there or back.
	pub fn is_reaching(&self) -> bool {
		self.pair
			.iter()
			.any(|hand| hand.touch.is_some() || hand.course.is_some())
	}

	/// Whether there is anything in a hand.
	pub fn is_carrying(&self) -> bool {
		self.pair.iter().any(|hand| hand.load.is_some())
	}

	/// Whether there is anything to do for them.
	pub fn is_busy(&self) -> bool {
		self.is_reaching() || self.pair.iter().any(Reaching::has_fingers)
	}

	/// Where the palms of a character at `place` should be.
	pub fn find(&self, world: &World, place: &Transform3d) -> [Option<Spot>; 2] {
		self.pair
			.each_ref()
			.map(|hand| hand.touch.as_ref()?.find(world, place))
	}

	/// Decides what each hand does in this step, and turns the chest for it.
	/// Returns whether the chest is taken.
	pub fn lean(&mut self, moment: &Moment, (body, arms): (&Body, &Arms), pose: &mut Pose) -> bool {
		if !self.is_reaching() {
			return false;
		}

		let torso = Torso::read((body, arms), pose);
		let mut asked = [false; 2];

		for (side, hand) in self.pair.iter_mut().enumerate() {
			asked[side] = hand.look(moment.spots[side], torso.arm(side), torso.turn);
		}

		let hoped = asked;
		let mut lean = torso.lean(&self.pair, asked);

		for (side, hand) in self.pair.iter_mut().enumerate() {
			if let Some((arm, limb)) = torso.arm(side).filter(|_| asked[side]) {
				let limb = torso.carried(limb, side, &lean);
				let chest = rotation(lean.chest) * torso.turn;
				hand.short = hand.falls_short((arm, &limb, chest));
				asked[side] = hand.short.is_none();
			}

			hand.decide(asked[side]);
		}

		if asked != hoped {
			lean = torso.lean(&self.pair, asked);
		}

		self.chest.follow(lean.chest, CHEST_PULL, moment.seconds);
		turn_along(body, pose, &body.upper.spine, self.chest.at());

		for (hand, goal) in self.pair.iter_mut().zip(lean.shoulders) {
			hand.shoulder.follow(goal, HOLD_PULL, moment.seconds);
		}

		self.pair.iter().any(|hand| hand.is_on)
	}

	/// Bends the arms of `pose` so that the hands are where they should be, and the
	/// fingers around what they hold.
	pub fn place(&mut self, moment: &Moment, (body, arms): (&Body, &Arms), pose: &mut Pose) {
		let chest = arms.chest(body, pose);
		let settled = self.chest.is_back();

		for (hand, arm) in self.pair.iter_mut().zip(&arms.pair) {
			let Some(arm) = arm else {
				continue;
			};

			if hand.is_on || hand.course.is_some() {
				hand.place(moment, (body, arm, chest), pose);

				if !hand.is_on && settled && hand.is_back() {
					hand.course = None;
				}
			}

			if hand.has_fingers() {
				hand.bend_fingers(moment, (body, arm), pose);
			}
		}
	}
}

/// What the arms hang from.
struct Torso<'a> {
	arms: &'a Arms,
	limbs: [Option<Limb>; 2],
	/// The joints of the collarbones.
	collars: [Vec3; 2],
	/// What the chest turns about, and how it is turned from upright.
	middle: Vec3,
	turn: Quat,
}

/// How the chest and the collarbones are turned to help.
#[derive(Clone, Copy, Debug, Default)]
struct Lean {
	chest: Vec3,
	shoulders: [Vec3; 2],
}

impl<'a> Torso<'a> {
	fn read((body, arms): (&Body, &'a Arms), pose: &Pose) -> Self {
		let limb = |arm: &Option<Arm>| Some(Limb::read(body, arm.as_ref()?, pose));
		let limbs = arms.pair.each_ref().map(limb);
		let collar = |side: usize| {
			let bone = arms.pair[side].as_ref()?.shoulder?;
			Some(pose.place_of(body, bone))
		};
		let spine = &body.upper.spine;
		let joints = spine.iter().map(|bone| pose.place_of(body, *bone));

		Self {
			arms,
			limbs,
			collars: [0, 1].map(|side| collar(side).unwrap_or_default()),
			middle: joints.sum::<Vec3>() / spine.len().max(1) as f32,
			turn: arms.chest(body, pose),
		}
	}

	fn arm(&self, side: usize) -> Option<(&'a Arm, &Limb)> {
		self.arms.pair[side].as_ref().zip(self.limbs[side].as_ref())
	}

	/// The arm on this side once the body leans like that.
	fn carried(&self, limb: &Limb, side: usize, lean: &Lean) -> Limb {
		limb.carried(self.collars[side], rotation(lean.shoulders[side]))
			.carried(self.middle, rotation(lean.chest))
	}

	/// How to help those `hands` that are `asked` for. An arm that is long enough
	/// needs none.
	fn lean(&self, hands: &[Reaching; 2], asked: [bool; 2]) -> Lean {
		let mut lean = Lean::default();
		let goals = [0, 1].map(|side| {
			let aim = hands[side].aim.filter(|_| asked[side])?;
			let (arm, limb) = self.arm(side)?;
			Some((side, arm, limb, aim.hand.wrist))
		});
		let shares = hands.iter().zip(asked).filter(|(_, asked)| *asked);
		let share = shares
			.filter_map(|(hand, _)| hand.touch.as_ref())
			.fold(1.0, |least: f32, touch| least.min(touch.chest));

		for _ in 0..PASSES {
			for (side, arm, limb, wrist) in goals.into_iter().flatten() {
				let from = self.carried(limb, side, &lean).shoulder;
				self.pull(&mut lean, side, (from, wrist), arm, share);
			}
		}

		lean
	}

	/// Leans further, until the arm from one place to the other is at ease.
	fn pull(&self, lean: &mut Lean, side: usize, (from, to): (Vec3, Vec3), arm: &Arm, share: f32) {
		let more = from.distance(to) - arm.reach(AT_EASE);

		if more <= 0.0 {
			return;
		}

		let way = (to - from).normalize_or(Vec3::Z);
		let chest = (from - self.middle).cross(way);
		let collar = if arm.shoulder.is_some() {
			let collar = rotation(lean.chest) * (self.collars[side] - self.middle) + self.middle;
			(from - collar).cross(way) * COLLAR_FIRST
		} else {
			Vec3::ZERO
		};
		let gain = chest.length_squared() + collar.length_squared() / COLLAR_FIRST;
		let turn = more / gain.max(1.0e-4);

		let shoulder = lean.shoulders[side] + collar * turn;
		lean.shoulders[side] = shoulder.clamp_length_max(COLLAR);

		let up = self.turn * Vec3::Y;
		let turned = lean.chest + chest * turn;
		let (turns, leans) = (CHEST_TURNS * share, CHEST_LEANS * share);
		let around = turned.dot(up).clamp(-turns, turns);
		let over = turned.reject_from_normalized(up);
		lean.chest = up * around + over.clamp_length_max(leans);
	}
}

/// Where a hand has to be to lie on something.
#[derive(Clone, Copy, Debug)]
pub(super) struct Aim {
	pub hand: Held,
	/// Where the palm is then.
	palm: Vec3,
	/// Out of the surface.
	out: Vec3,
}

impl Aim {
	/// For something at `spot` that faces and points so, on itself.
	pub fn new(spot: &Spot, [out, along]: [Vec3; 2], grasp: &Grasp) -> Self {
		let out = spot.turn * out.normalize_or(Vec3::Z);
		let turn = lie(out, spot.turn * along) * grasp.turn.conjugate();
		let palm = spot.at + out * spot.above;

		Self {
			hand: Held {
				wrist: palm - turn * grasp.at,
				turn,
			},
			palm,
			out,
		}
	}
}

/// One hand, from step to step.
#[derive(Clone, Debug, Default)]
pub(super) struct Reaching {
	/// What the game asks for.
	touch: Option<Touch>,
	/// Whether that is something else than before.
	is_new: bool,
	grasp: Option<Grasp>,
	pub state: Reach,
	/// Out of the surface, and where the fingers point, on the thing.
	ways: [Vec3; 2],
	aim: Option<Aim>,
	/// How far the aim went in the last step, if that is known.
	drift: Option<Vec3>,
	/// How much nearer it has to be, for one the hand does not get to.
	short: Option<f32>,
	/// Whether the hand is on its way there, or there.
	is_on: bool,
	/// Whether it sets out for there, or back, in this step.
	begins: bool,
	/// `None` while the arm is where the motion has it.
	course: Option<Course>,
	/// Where the motion had the hand.
	own: Held,
	way: Way,
	/// How much the arm is the hand's to move.
	hold: Spring,
	swivel: Spring,
	shoulder: Turning,
	/// How the fingers are bent, and how much they are the hand's to move.
	bends: [[[Spring; 3]; 3]; 5],
	closed: Spring,
	/// What is in it.
	pub load: Option<Load>,
}

/// Where a hand is, and how fast it goes and turns.
#[derive(Clone, Copy, Debug)]
struct Course {
	hand: Held,
	speed: [Vec3; 2],
}

/// The way a hand still has to go.
#[derive(Clone, Copy, Debug, Default)]
struct Way {
	seconds: f32,
	passed: f32,
	place: Fade,
	turn: Fade,
	lift: Vec3,
}

impl Way {
	/// Where a hand on this way is that ends at `goal`.
	fn before(&self, goal: Held) -> Held {
		let share = (self.passed / self.seconds).min(1.0);
		let lift = 4.0 * share * (1.0 - share);
		let turn = rotation(self.turn.at(self.passed, self.seconds));

		Held {
			wrist: goal.wrist
				+ self.place.at(self.passed, self.seconds)
				+ self.lift * (lift * lift),
			turn: (turn * goal.turn).normalize(),
		}
	}

	fn is_over(&self) -> bool {
		self.passed >= self.seconds
	}
}

impl Reaching {
	pub fn reach_for(&mut self, touch: Touch) {
		let goes_on = self.touch.as_ref().is_some_and(|old| old.goes_on(&touch));

		if !goes_on {
			self.is_new = true;
			self.state = Reach::Reaching;
		}

		self.touch = Some(touch);
	}

	/// Holds `thing` there from the end of the next step on. The arm is the
	/// motion's.
	pub fn hold(&mut self, thing: Entity, touch: Touch) {
		let goes_on = self.load.as_ref().is_some_and(|load| load.touch == touch);
		let load = self.load.take().filter(|_| goes_on);

		self.let_go();
		self.load = Some(load.unwrap_or_else(|| Load::new(thing, touch)));
	}

	pub fn let_go(&mut self) {
		self.touch = None;
		self.load = None;
		self.state = Reach::Free;
	}

	/// Works out where the hand has to be for the place at `spot`, for an arm on a
	/// `chest` that is turned so. Returns whether there is such a place.
	fn look(&mut self, spot: Option<Spot>, limb: Option<(&Arm, &Limb)>, chest: Quat) -> bool {
		let before = self.aim.take();
		let Some(touch) = &self.touch else {
			self.short = None;

			return false;
		};
		let Some((spot, (arm, limb))) = spot.zip(limb) else {
			if self.state == Reach::Reaching && self.is_new {
				log::warn!(
					target: leptoskit_log::target::GPU,
					"a hand reaches for something that is not there: {:?}",
					touch.target
				);
			}

			self.short = Some(f32::INFINITY);

			return false;
		};
		// With something in it, that is what goes there.
		let shape = self.load.as_ref().map_or(touch, |load| &load.touch).shape;
		let grasp = self.grasp.filter(|_| !self.is_new);
		let grasp = grasp.unwrap_or_else(|| arm.palm.grasp(shape, spot.size));
		let lay = || choose(&spot, &grasp, (arm, limb, chest));

		if self.is_new || !self.is_on {
			self.ways = lay();
		} else if let Some(given) = spot.given() {
			self.ways = given;
		}

		let mut aim = Aim::new(&spot, self.ways, &grasp);
		let before = before.filter(|_| !self.is_new).map(|before| before.hand);
		let moved = before.map(|before| aim.hand.wrist - before.wrist);

		if let Some((before, moved)) = before.zip(moved) {
			let sudden = moved.distance(self.drift.unwrap_or(moved));

			if sudden > JUMP.0 || aim.hand.turn.angle_between(before.turn) > JUMP.1 {
				self.is_new = true;
				self.ways = lay();
				aim = Aim::new(&spot, self.ways, &grasp);
			}
		}

		// It sets out once more as soon as it is known how the thing moves.
		self.begins = self.is_new || (self.drift.is_none() && moved.is_some());
		self.drift = moved.filter(|_| !self.is_new);
		self.grasp = Some(grasp);
		self.aim = Some(aim);

		true
	}

	/// How much nearer the place has to be, in metres, for an arm that hangs from a
	/// body that leans. `None` when it gets there.
	fn falls_short(&self, (arm, limb, chest): (&Arm, &Limb, Quat)) -> Option<f32> {
		let aim = self.aim?;
		let away = limb.shoulder.distance(aim.hand.wrist);
		// It sets out for a little less than it holds on to, so that it never
		// dithers at the edge.
		let most = arm.reach(if self.is_on { STRETCH } else { SURE });
		let short = (away - most).max(arm.least_reach() - away);

		if short > 0.0 {
			return Some(short);
		}

		let plan = limb.plan(arm, chest, aim.hand.wrist, 1.0);
		let (swivel, _) = plan.ease(aim.hand.turn);
		let turn = plan.within_limits(swivel, aim.hand.turn, 1.0);
		let askew = if self.is_on { ASKEW.0 } else { ASKEW.1 };

		(turn.angle_between(aim.hand.turn) > askew).then_some(0.0)
	}

	/// Goes there from now on, or back to what the motion does.
	fn decide(&mut self, goes: bool) {
		self.begins = goes != self.is_on || (goes && self.begins);
		self.is_on = goes;

		if goes {
			self.is_new = false;
		} else {
			self.report(None);
		}
	}

	/// How much the arm should be the hand's to move by now.
	fn share(&self) -> f32 {
		if self.is_on {
			1.0
		} else if self.course.is_some() {
			(1.0 - self.way.passed / self.way.seconds).max(0.0)
		} else {
			0.0
		}
	}

	fn is_back(&self) -> bool {
		self.way.is_over()
			&& self.shoulder.is_back()
			&& self.hold.at.abs() < BACK
			&& self.swivel.at.abs() < BACK
	}

	/// Bends the arm in `pose` so that the hand is where it should be by now.
	fn place(&mut self, moment: &Moment, (body, arm, chest): (&Body, &Arm, Quat), pose: &mut Pose) {
		if let Some(shoulder) = arm.shoulder {
			turn_by(body, pose, shoulder, self.shoulder.at());
		}

		let own = Limb::read(body, arm, pose);
		let step = moment.seconds;
		let aim = self.aim.filter(|_| self.is_on);
		let goal = aim.map_or(own.hand, |aim| aim.hand);

		if self.begins {
			self.set_out(moment, (body, arm, &own), goal);
		} else {
			self.way.passed += step;
		}

		self.hold.follow(self.share(), HOLD_PULL, step);
		let there = self.way.before(goal);
		let at = self.grasp.map_or(Vec3::ZERO, |grasp| grasp.at);
		let hold = self.hold.at.clamp(0.0, 1.0);

		let mut plan = own.plan(arm, chest, there.wrist, hold);
		let swivel = aim.map_or(0.0, |_| plan.ease(there.turn).0);
		self.swivel.follow(swivel, SWIVEL_PULL, step);
		// A wrist that does not turn far enough leaves the palm where it is, on
		// one edge of the hand. That moves the wrist, and so the forearm that the
		// hand is turned on.
		let (mut wrist, mut edge) = (there.wrist, Vec3::ZERO);

		for _ in 0..FITS {
			let turn = plan.within_limits(self.swivel.at, there.turn, hold);

			if turn == there.turn {
				break;
			}

			edge = aim.zip(self.grasp).map_or(Vec3::ZERO, |(aim, grasp)| {
				let sinks = grasp.sinks(turn, aim.out) - grasp.sinks(there.turn, aim.out);
				aim.out * sinks.max(0.0) * hold
			});
			let fits = there.wrist + there.turn * at - turn * at + edge;
			wrist = wrist.lerp(fits, FIT);
			plan = own.plan(arm, chest, wrist, hold);
		}

		let turn = plan.within_limits(self.swivel.at, there.turn, hold);
		let limb = plan.bend(self.swivel.at, turn);
		limb.write(arm, pose);

		let before = self.course.map_or(limb.hand, |course| course.hand);
		self.course = Some(Course {
			hand: limb.hand,
			speed: limb.hand.speed_from(before, step),
		});
		self.own = own.hand;
		let palm = limb.hand.wrist + limb.hand.turn * at;
		self.report(aim.map(|aim| aim.palm.distance(palm - edge)));
	}

	/// Sets out from wherever the hand is for `goal`.
	fn set_out(&mut self, moment: &Moment, (body, arm, own): (&Body, &Arm, &Limb), goal: Held) {
		let step = moment.seconds;
		let (now, own_speed) = if let Some(Course { hand, speed }) = self.course {
			let turn = rotation(speed[1] * step) * hand.turn;
			let wrist = hand.wrist + speed[0] * step;
			(Held { wrist, turn }, speed)
		} else {
			let last = Limb::read(body, arm, moment.last).hand;
			let speed = own.hand.speed_from(last, step);
			self.course = Some(Course { hand: last, speed });
			(own.hand, speed)
		};

		let goal_speed = goal.speed_from(self.goal_before(moment, goal), step);
		let away = now.wrist - goal.wrist;
		let (least, each, most) = TAKES;
		let takes = (least + each * away.length()).min(most);
		let seconds = self.touch.as_ref().and_then(|touch| touch.seconds);
		let seconds = seconds.unwrap_or(takes).max(step);
		let out = self
			.aim
			.map_or(self.way.lift.normalize_or_zero(), |aim| aim.out);

		self.way = Way {
			seconds,
			passed: 0.0,
			place: Fade::new(away, own_speed[0] - goal_speed[0], seconds, CARRY.0),
			turn: Fade::new(
				turn_between(goal.turn, now.turn),
				own_speed[1] - goal_speed[1],
				seconds,
				CARRY.1,
			),
			lift: out * (away.length() * LIFTS.0).min(LIFTS.1),
		};
	}

	/// Where the hand's `goal` was a step ago. Something it has not followed until
	/// now stands still in the world, for all it knows.
	fn goal_before(&self, moment: &Moment, goal: Held) -> Held {
		let Some(before) = moment.before.filter(|_| self.is_on) else {
			return if self.is_on { goal } else { self.own };
		};
		let still = to_model(&before, to_world(moment.place, goal.wrist));

		Held {
			wrist: self.drift.map_or(still, |drift| goal.wrist - drift),
			turn: before.rotation.conjugate() * moment.place.rotation * goal.turn,
		}
	}

	/// Whether its fingers do anything but what the motion does.
	fn has_fingers(&self) -> bool {
		self.load.is_some() || self.course.is_some() || self.closed.at > BACK
	}

	/// Opens the fingers on the way, closes them around what they come to, and
	/// keeps them around what is in the hand.
	fn bend_fingers(&mut self, moment: &Moment, (body, arm): (&Body, &Arm), pose: &mut Pose) {
		let palm = &arm.palm;
		let step = moment.seconds;
		let open = palm.grasp(Shape::Flat, 1.0).bends;

		if self.closed.at < BACK {
			self.bends = open.map(|finger| finger.map(|bend| bend.to_array().map(Spring::still)));
		}

		let closes = self.is_on && self.way.passed > self.way.seconds * CLOSES;
		let grasp = self.grasp.filter(|_| closes);
		let (mut bends, mut share) = (grasp.map_or(open, |grasp| grasp.bends), self.share());
		let mut pull = HOLD_PULL;

		if let Some(load) = &mut self.load {
			bends = load.grasp(palm, size_of(moment.place)).bends;
			share = 1.0;
		}

		if self.load.is_some() || self.course.is_none() {
			pull = FINGER_PULL;
		}

		self.closed.follow(share, pull, step);

		for (joints, bends) in self.bends.iter_mut().zip(bends) {
			for (joint, bend) in joints.iter_mut().zip(bends) {
				for (axis, bend) in joint.iter_mut().zip(bend.to_array()) {
					axis.follow(bend, FINGER_PULL, step);
				}
			}
		}

		let bends = self
			.bends
			.map(|finger| finger.map(|joint| Vec3::from(joint.map(|axis| axis.at))));
		palm.bend(&bends, self.closed.at.clamp(0.0, 1.0), body, pose);
	}

	/// Tells the game how it is, with the palm so far from its place.
	fn report(&mut self, away: Option<f32>) {
		self.state = match away {
			Some(away) if self.way.is_over() && away < NEAR => Reach::There,
			Some(_) => Reach::Reaching,
			None => self.short.map_or(Reach::Free, Reach::OutOfReach),
		};
	}
}

/// The way to lay a hand on something at `spot`: out of the surface, and where the
/// fingers point, on the thing. What it leaves to the hand is what is easiest for
/// the wrist.
fn choose(spot: &Spot, grasp: &Grasp, (arm, limb, chest): (&Arm, &Limb, Quat)) -> [Vec3; 2] {
	if let Some(given) = spot.given() {
		return given;
	}

	let on_it = |way: Vec3| spot.turn.conjugate() * way;
	let comes = on_it(limb.shoulder - spot.at);
	let along = spot.along.and_then(Vec3::try_normalize);
	let across = along.map_or(comes, |along| comes.reject_from_normalized(along));
	let out = spot.out.unwrap_or(across);

	if let Some(along) = along {
		return [out, along];
	}

	let first = lie(out, on_it(Vec3::Y));
	let ways = (0..WAYS).map(|way| {
		let around = f32::from(way) / f32::from(WAYS) * std::f32::consts::TAU;
		let along = first * Vec3::new(around.sin(), around.cos(), 0.0);
		let hand = Aim::new(spot, [out, along], grasp).hand;
		let plan = limb.plan(arm, chest, hand.wrist, 1.0);
		(along, plan.ease(hand.turn).1)
	});
	let best = ways.reduce(|best, next| if next.1 < best.1 { next } else { best });

	[out, best.map_or(Vec3::Y, |(along, _)| along)]
}
