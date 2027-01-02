//! One foot: where the motion wants it, where it is, and the way between.
//!
//! Lengths are shares of a leg, so that they fit a child and an adult.

use std::f32::consts::PI;

use glam::Quat;
use glam::Vec3;

use super::blend::Fade;
use super::blend::Spring;
use super::blend::rotation;
use super::blend::turn_between;
use super::flight::Flight;
use super::ground::Spot;
use super::hold::Hold;
use super::hold::Pivot;
use super::leg::Limb;
use super::sole::Sole;
use super::stand::Ease;
use super::stand::Stand;
use super::stand::level;
use super::steps::Contact;
use super::tread::Plan;
use super::tread::Tread;

/// How far over the ground a foot may be when it is held.
const LANDED: f32 = 0.035;
/// How fast it may still move then, a second, while the motion is changing.
const LANDED_SPEED: f32 = 0.6;
/// How far a held foot may be from where the motion wants it before it takes a
/// step of its own: standing, and in a motion that travels.
const STRAY: (f32, f32) = (0.12, 0.3);
/// The same for how it is turned, in radians.
const STRAY_TURN: f32 = 0.6;
/// Seconds such a step takes, and how high it goes.
const OWN_STEP: f32 = 0.3;
const OWN_STEP_HEIGHT: f32 = 0.07;
/// How much further behind it may get at first, while it speeds up.
const OWN_STEP_CARRY: f32 = 0.2;
/// Seconds in which a foot that lifts gets back to its motion, and the share
/// of its way through the air that may take.
const RELEASE: f32 = 0.25;
const RELEASE_SHARE: f32 = 0.7;
/// The furthest it goes for that, in legs a second. Further is a step of its
/// own, whatever the motion does meanwhile.
const HURRY: f32 = 1.5;
/// A foot that comes down again within this many seconds stays down.
const NO_TIME: f32 = 0.15;
/// Seconds in which a foot rolls flat, or off again.
const ROLL: f32 = 0.12;
/// How far a foot swings on when it is let go: in a motion, and while the
/// motion is changing and the foot may be wanted anywhere.
const CARRY: (f32, f32) = (0.02, 0.12);
/// How far it turns on, in radians.
const CARRY_TURN: f32 = 0.4;
/// The furthest a heel comes up so that the leg reaches, in radians, and how
/// quickly it does.
const HEEL_RAISE: f32 = 0.6;
const HEEL_RISE: f32 = 25.0;
/// How often the range that angle is in gets halved: to a thousandth of it.
const HALVINGS: usize = 10;
/// How near the ground a part of a held sole is when it stands on it. The rest
/// of the foot may still be on its way down.
const TOUCHES: f32 = 0.01;
/// How far ahead a swinging foot looks for something in its way, in seconds.
const LOOK_AHEAD: f32 = 0.05;

/// One foot, from step to step.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Foot {
	/// Where the motion has it on the ground there is, a step ago and now.
	aims: [Stand; 2],
	/// Where it was a step ago, and is now.
	stands: [Stand; 2],
	hold: Option<Hold>,
	/// Its way through the air, or the ground it will leave.
	flight: Flight,
	/// Whether the foot, and its toes, lie flat instead of as the motion turns
	/// them.
	flat: [bool; 2],
	/// How far its heel is up so that the leg reaches, in radians.
	raised: Spring,
	/// How much what it stands on rose in the last step.
	carried: f32,
	/// Seconds since it began a step of its own.
	own_step: Option<f32>,
	/// What is left between it and its aim: its place, and both turns.
	place: Ease,
	turns: [Ease; 2],
	slides: [Slide; 2],
}

impl Foot {
	/// A foot where the motion has it.
	pub fn new(tread: &Tread, sole: &Sole, limb: &Limb) -> Self {
		let wanted = Stand::of(limb, tread, 0.0);
		let ground = tread.ground_of(sole, &wanted);
		let aim = wanted.laid_on(&ground, tread, sole);

		Self {
			aims: [aim; 2],
			stands: [aim; 2],
			flight: Flight::from(ground),
			..Self::default()
		}
	}

	pub const fn is_held(&self) -> bool {
		self.hold.is_some()
	}

	pub const fn is_stepping(&self) -> bool {
		self.own_step.is_some()
	}

	pub const fn stand(&self) -> &Stand {
		&self.stands[1]
	}

	/// How much what it stands on rose in the last step.
	pub const fn carried(&self) -> f32 {
		self.carried
	}

	/// The height of the ground under it.
	pub fn level(&self) -> f32 {
		self.hold.map_or_else(
			|| self.flight.level(),
			|hold| hold.ground.height(self.stands[1].ankle),
		)
	}

	/// How much the hips have to come down for the foot, from 0 to 1.
	pub fn weight(&self) -> f32 {
		if self.is_held() {
			1.0
		} else {
			self.flight.weight()
		}
	}

	/// Moves the foot on by a step. `plan` is `None` when the character is in
	/// the air, or its motion does not say what the feet do; `lift` is how much
	/// higher the body is carried than its place. With `leaves`, the foot goes
	/// to where the motion wants it even though that has it stand.
	pub fn step(
		&mut self,
		tread: &Tread,
		sole: &Sole,
		limb: &Limb,
		plan: Option<&Plan>,
		lift: f32,
		leaves: bool,
	) {
		self.carried = self.hold.as_mut().map_or(0.0, |hold| hold.ride(tread));
		let aim = self.aim(tread, sole, limb, plan, lift);
		self.aims = [self.aims[1], aim];
		let contact = plan.map(|plan| self.contact(plan)).unwrap_or_default();

		if (leaves || !contact.any()) && self.is_held() {
			self.hold = None;
			let aim = self.aim(tread, sole, limb, plan, lift);
			self.let_go(tread, aim, plan, leaves);
		}

		let free = self.free(tread);
		let landed =
			contact.any() && !self.is_held() && self.has_landed(tread, sole, contact, &free);

		if landed {
			let pivot = Pivot::of(contact).unwrap_or(Pivot::Heel);
			let rises = (free.ankle.y - self.stands[1].ankle.y) / tread.seconds;
			self.hold = Some(Hold::new(tread, sole, pivot, &free, rises));
		}

		let last = if landed { free } else { self.stands[1] };

		let stand = match self.hold {
			Some(hold) => self.held(tread, sole, contact, hold, last),
			None => free,
		};

		self.stands = [self.stands[1], stand];
	}

	/// What the foot stands on by `plan`. A change of motion can have it lift
	/// just before it lands, and then it stays where it is.
	fn contact(&self, plan: &Plan) -> Contact {
		let lands = plan.landing.is_some_and(|(_, after)| after < NO_TIME);

		if self.is_held() && lands && !plan.contact.any() {
			Contact::FLAT
		} else {
			plan.contact
		}
	}

	/// Where the motion has the foot, on the ground there is.
	fn aim(
		&mut self,
		tread: &Tread,
		sole: &Sole,
		limb: &Limb,
		plan: Option<&Plan>,
		lift: f32,
	) -> Stand {
		let Some(plan) = plan else {
			self.flight = Flight::from(Spot::level(tread.place.translation));

			return Stand::of(limb, tread, lift);
		};
		let wanted = Stand::of(limb, tread, 0.0);

		if let Some(hold) = &self.hold {
			self.flight = Flight::from(hold.ground);

			return wanted.laid_on(&hold.ground, tread, sole);
		}

		let here = tread.ground_of(sole, &wanted);
		let ahead = level(self.aims[1].ankle - self.aims[0].ankle) * (LOOK_AHEAD / tread.seconds);
		let soon = Stand {
			ankle: wanted.ankle + ahead,
			..wanted
		};

		let landing = match plan.landing {
			Some((ball, after)) if !plan.contact.any() => {
				(tread.landing_ground(sole, ball).unwrap_or(here), after)
			}

			_ => {
				let own = self.own_step.map(|elapsed| OWN_STEP - elapsed);
				(here, own.unwrap_or(tread.changing))
			}
		};

		let around = [here, tread.ground_of(sole, &soon)];

		self.flight.go(tread, sole, &wanted, landing, around)
	}

	/// Where the foot is while nothing holds it: on its way back to its aim.
	fn free(&mut self, tread: &Tread) -> Stand {
		let aim = self.aims[1];

		if self.is_held() {
			return aim;
		}

		self.roll(tread, [false; 2], &aim);
		let mut stand = Stand {
			ankle: aim.ankle + self.place.next(tread.seconds),
			..self.turned(tread, aim)
		};

		if let Some(elapsed) = self.own_step {
			let elapsed = elapsed + tread.seconds;
			let up = (elapsed / OWN_STEP * PI).sin().max(0.0);
			stand.ankle.y += up * up * OWN_STEP_HEIGHT * tread.leg_length();
			self.own_step = (elapsed < OWN_STEP).then_some(elapsed);
		}

		stand
	}

	/// Whether a foot that should be on the ground is near enough to it, and
	/// slow enough, to be held there.
	fn has_landed(&self, tread: &Tread, sole: &Sole, contact: Contact, free: &Stand) -> bool {
		if self.is_stepping() {
			return false;
		}

		let size = tread.size();
		let lands = if contact.heel {
			free.heel(sole, size)
		} else {
			free.ball(sole, size)
		};

		let over = lands.y - self.flight.level();
		let moved = free.ankle.distance(self.stands[1].ankle);
		let slow = moved < LANDED_SPEED * tread.leg_length() * tread.seconds;

		over < LANDED * tread.leg_length() && (slow || tread.changing <= 0.0)
	}

	/// Lets go of the ground. `aim` is where the motion has the foot now, and
	/// it gets there before it lands again. When it `leaves`, or would have to
	/// hurry, that is a step of its own.
	fn let_go(&mut self, tread: &Tread, aim: Stand, plan: Option<&Plan>, leaves: bool) {
		let after = plan.and_then(|plan| plan.landing).map(|landing| landing.1);
		let seconds = after.map_or(RELEASE, |after| after * RELEASE_SHARE);
		let seconds = seconds.clamp(tread.seconds, RELEASE);
		// Where it would have been in the air a step ago, too.
		self.aims = self.aims.map(|held| held.moved(&self.aims[1], &aim));

		let offset = self.stands[1].ankle - self.aims[0].ankle;
		let own = self.stands[1].ankle - self.stands[0].ankle;
		let aimed = self.aims[1].ankle - self.aims[0].ankle;
		let velocity = (own - aimed) / tread.seconds;

		let hurries = offset.length() > HURRY * tread.leg_length() * seconds;
		let (seconds, carry) = if leaves || hurries {
			self.own_step = Some(0.0);
			(OWN_STEP, OWN_STEP_CARRY)
		} else if tread.changing > 0.0 {
			(seconds, CARRY.1)
		} else {
			(seconds, CARRY.0)
		};

		let fade = Fade::new(offset, velocity, seconds, carry * tread.leg_length());
		self.place = Ease::new(fade, seconds);
		self.flat = [false; 2];
		self.turn_from_here(tread, 0, None);
		self.turn_from_here(tread, 1, None);
	}

	/// Changes whether the foot and its toes lie flat, from however they are
	/// turned to how `target` has them.
	fn roll(&mut self, tread: &Tread, flat: [bool; 2], target: &Stand) {
		for (part, turn) in [target.foot, target.toes].into_iter().enumerate() {
			if self.flat[part] != flat[part] {
				self.flat[part] = flat[part];
				self.turn_from_here(tread, part, flat[part].then_some(turn));
			}
		}
	}

	/// Starts turning the foot, or its toes, from how they are to `target`, or
	/// to how the motion has them. A heel that is up is part of how they are.
	fn turn_from_here(&mut self, tread: &Tread, part: usize, target: Option<Quat>) {
		if part == 0 {
			self.raised = Spring::default();
		}

		let turns = |stand: &Stand| [stand.foot, stand.toes][part];
		let [before, now] = self.stands.each_ref().map(turns);
		let [aimed, aims] = self.aims.each_ref().map(turns);
		let (from, moves) = target.map_or_else(
			|| (aimed, turn_between(aimed, aims)),
			|target| (target, Vec3::ZERO),
		);
		let mut velocity = (turn_between(before, now) - moves) / tread.seconds;

		// Once it lies on the ground it only rolls, and swings no further round.
		if target.is_some() {
			velocity.y = 0.0;
		}

		let offset = turn_between(from, now);
		self.turns[part] = Ease::new(Fade::new(offset, velocity, ROLL, CARRY_TURN), ROLL);
	}

	/// A foot on its way to being turned like `target`.
	fn turned(&mut self, tread: &Tread, target: Stand) -> Stand {
		Stand {
			foot: rotation(self.turns[0].next(tread.seconds)) * target.foot,
			toes: rotation(self.turns[1].next(tread.seconds)) * target.toes,
			..target
		}
	}

	/// Where a held foot is: turning about the part it stands on.
	fn held(
		&mut self,
		tread: &Tread,
		sole: &Sole,
		contact: Contact,
		mut hold: Hold,
		last: Stand,
	) -> Stand {
		let aim = self.aims[1];
		let pivot = Pivot::of(contact).unwrap_or(hold.pivot);

		if pivot != hold.pivot {
			hold.shift(tread, sole, pivot, &last);

			if self.raised.at > 0.0 {
				self.turn_from_here(tread, 0, None);
			}
		}

		if !contact.flat() && pivot == Pivot::Joint {
			hold.swivel(tread, sole, aim.foot);
		} else if contact.flat() && !self.flat[0] {
			hold.lie_down(tread, sole, &last);
		}

		hold.sink(sole, tread.size(), tread.seconds);
		self.hold = Some(hold);

		let flat = [contact.flat(), contact.ball];
		let lying = hold.lying();
		let target = Stand {
			foot: if flat[0] { lying * sole.flat } else { aim.foot },

			toes: if flat[1] {
				lying * sole.toes_flat
			} else {
				aim.toes
			},
			..aim
		};

		self.roll(tread, flat, &target);

		hold.stand(sole, tread.size(), self.turned(tread, target))
	}

	/// Lifts the heel of a foot that stands on its ball when its leg reaches no
	/// further than `reach` from `hip`, and lets it down again. `over` is the
	/// axis it turns about.
	pub fn raise_heel(&mut self, tread: &Tread, hip: Vec3, reach: f32, over: Vec3) {
		let Some(hold) = self.hold.filter(|hold| hold.pivot == Pivot::Joint) else {
			self.raised = Spring::default();

			return;
		};
		let stand = &mut self.stands[1];
		let arm = stand.ankle - hold.at;
		let turned = |angle: f32| Quat::from_axis_angle(over, angle);
		let short = |angle: f32| (hold.at + turned(angle) * arm).distance(hip) > reach;
		// It gets nearer all the way up, so half the range can go each time.
		let (mut low, mut high) = (0.0, if short(0.0) { HEEL_RAISE } else { 0.0 });

		for _ in 0..HALVINGS {
			let middle = f32::midpoint(low, high);

			if short(middle) {
				low = middle;
			} else {
				high = middle;
			}
		}

		self.raised.follow(high, HEEL_RISE, tread.seconds);
		stand.ankle = hold.at + turned(self.raised.at) * arm;
		stand.foot = (turned(self.raised.at) * stand.foot).normalize();
	}

	/// How far the foot is held from where the motion wants it, as a share of
	/// how far it may be. Past 1 it takes a step of its own.
	pub fn stray(&self, tread: &Tread) -> f32 {
		if !self.is_held() {
			return 0.0;
		}

		let (aim, stand) = (&self.aims[1], &self.stands[1]);
		let far = level(stand.ankle - aim.ankle).length() / tread.leg_length();
		let limit = if tread.travels { STRAY.1 } else { STRAY.0 };
		let turned = turn_between(aim.foot, stand.foot).y.abs();

		(far / limit).max(turned / STRAY_TURN)
	}

	/// Measures how far the sole slides, from where the leg really puts it.
	pub fn measure(&mut self, tread: &Tread, sole: &Sole, limb: &Limb, plan: Option<&Plan>) {
		let contact = plan.map(|plan| self.contact(plan)).unwrap_or_default();
		let stand = Stand::of(limb, tread, 0.0);
		let size = tread.size();

		let stands = |point: Vec3| match self.hold {
			Some(hold) => point.y - hold.ground.height(point) < TOUCHES * tread.leg_length(),
			None => !tread.holds && tread.changing <= 0.0,
		};

		let parts = [
			(contact.heel, stand.heel(sole, size)),
			(contact.ball, stand.ball(sole, size)),
		];
		let parts = parts.map(|(down, point)| (down && stands(point), point));

		for (slide, (stands, point)) in self.slides.iter_mut().zip(parts) {
			slide.follow(stands, point);
		}
	}

	/// The furthest any part of the sole has slid in this contact, or in the
	/// last one when the foot is in the air.
	pub fn slide(&self) -> f32 {
		self.slides[0].furthest.max(self.slides[1].furthest)
	}
}

/// How far a part of the sole has slid since it came down.
#[derive(Clone, Copy, Debug, Default)]
struct Slide {
	landed: Option<Vec3>,
	/// How far it is now. It counts once the part is still on the ground a
	/// step later: the last step of a contact belongs to the lift.
	now: f32,
	furthest: f32,
}

impl Slide {
	fn follow(&mut self, on_ground: bool, at: Vec3) {
		if !on_ground {
			self.landed = None;

			return;
		}

		let Some(landed) = self.landed else {
			*self = Self {
				landed: Some(at),
				..Self::default()
			};

			return;
		};
		self.furthest = self.furthest.max(self.now);
		self.now = level(at - landed).length();
	}
}
