//! Things that stay in a hand: [`Load`] is the character's side of it, and
//! [`Carried`] the thing's.
//!
//! A hand that reaches goes to the thing. Here it is the other way round: the
//! thing goes where the hand is, in the same step. Both are the same place on
//! it, a [`Touch`], so a hand that has reached for something holds it without
//! moving it.

use glam::Quat;
use glam::Vec3;

use super::Character;
use super::Person;
use super::TELEPORT;
use super::ancestors;
use super::arm::Held;
use super::blend::Fade;
use super::blend::rotation;
use super::blend::turn_between;
use super::grasp::Grasp;
use super::grasp::Palm;
use super::hand::Hand;
use super::hand::Touch;
use super::hand::to_model;
use super::hand::to_world;
use super::place_in_world;
use super::reach::Aim;
use crate::ecs::Entity;
use crate::hierarchy::Transform3d;
use crate::interpolate::Interpolation;
use crate::physics::BodyKind;
use crate::physics::Collider;
use crate::physics::RigidBody;
use crate::world::World;

/// How long something takes to lie as it should in the hand that took it, in
/// seconds.
const SETTLES: f32 = 0.2;
/// Something further from the hand than this, in metres, does not fly there: it
/// is there at once.
const FAR: f32 = 0.3;

/// What is in a hand, or will be after the next step.
#[derive(Clone, Debug)]
pub(super) struct Load {
	pub thing: Entity,
	pub touch: Touch,
	/// How the hand lies on it, once that is worked out.
	grasp: Option<Grasp>,
	/// Where it is in the hand, once it is in there.
	fit: Option<Fit>,
}

/// Where something is in the space of a hand's bone.
#[derive(Clone, Copy, Debug)]
struct Fit {
	at: Vec3,
	turn: Quat,
	/// How far off that it was when the hand took it, and since when.
	away: Fade,
	turned: Fade,
	passed: f32,
}

/// Says on a thing whose hand it is in.
#[derive(Clone, Copy, Debug)]
pub(super) struct Carried {
	by: Entity,
	hand: Hand,
	free: Free,
	/// Where the last step put it: on what it hangs from, and in the world.
	local: Transform3d,
	place: Transform3d,
	/// How fast it went and turned then, in the world.
	speed: [Vec3; 2],
}

/// What something is while nobody has it.
#[derive(Clone, Copy, Debug)]
struct Free {
	/// What moves it, if it has a [`RigidBody`].
	kind: Option<BodyKind>,
	/// Whether others bump into it.
	is_solid: bool,
}

impl Load {
	pub const fn new(thing: Entity, touch: Touch) -> Self {
		Self {
			thing,
			touch,
			grasp: None,
			fit: None,
		}
	}

	/// How `palm` lies on it, for a model whose metres are `size` of the world's.
	pub fn grasp(&mut self, palm: &Palm, size: f32) -> &Grasp {
		let shape = self.touch.shape;
		self.grasp.get_or_insert_with(|| palm.grasp(shape, size))
	}

	/// Puts the thing into a hand of `person`. Returns whether it is still theirs
	/// to put anywhere.
	fn follow(
		&mut self,
		world: &mut World,
		person: &Person,
		(hand, held): (Hand, Held),
		seconds: f32,
	) -> bool {
		let last = world.get_component::<Carried>(self.thing).copied();
		let own = last.filter(|last| last.by == person.entity && last.hand == hand);

		if self.fit.is_some() && own.is_none() {
			return false;
		}

		let Some(mut fit) = self.fit.or_else(|| self.take(world, person, held)) else {
			return false;
		};
		let (at, turn) = fit.after(seconds);
		self.fit = Some(fit);

		let place = Transform3d {
			translation: to_world(&person.place, held.wrist + held.turn * at),
			rotation: (person.place.rotation * held.turn * turn).normalize(),
			scale: Vec3::ONE,
		};
		let speed = own.map_or_else(Default::default, |own| speed(&own.place, &place, seconds));
		let carried = Carried {
			by: person.entity,
			hand,
			free: last.map_or_else(|| Free::pick_up(world, self.thing), |last| last.free),
			local: put(world, self.thing, &place),
			place,
			speed,
		};

		world.insert_component(self.thing, carried)
	}

	/// Works out where it goes in a hand that is `held` like that. What the touch
	/// leaves open stays as it is.
	fn take(&self, world: &mut World, person: &Person, held: Held) -> Option<Fit> {
		let (spot, grasp) = self.touch.find(world, &person.place).zip(self.grasp)?;
		let surface = spot.turn.conjugate() * held.turn * grasp.turn;
		let out = spot.out.unwrap_or(surface * Vec3::Z);
		let along = spot.along.unwrap_or(surface * Vec3::Y);
		let should = Aim::new(&spot, [out, along], &grasp).hand;

		let thing = place_in_world(world, self.thing);
		let at = to_model(&person.place, thing.translation);
		let turn = person.place.rotation.conjugate() * thing.rotation;
		let seen_from = |hand: Held| {
			let back = hand.turn.conjugate();
			(back * (at - hand.wrist), back * turn)
		};
		let ((at, turn), (is_at, is_turned)) = (seen_from(should), seen_from(held));
		let mut fades = [is_at - at, turn_between(turn, is_turned)];

		if fades[0].length() > FAR {
			fades = [Vec3::ZERO; 2];
			snap(world, self.thing);
		}

		let [away, turned] = fades.map(|from| Fade::new(from, Vec3::ZERO, SETTLES, 0.0));

		Some(Fit {
			at,
			turn,
			away,
			turned,
			passed: 0.0,
		})
	}
}

impl Fit {
	/// Where it is in the hand now. It is nearer to its place after `seconds`.
	fn after(&mut self, seconds: f32) -> (Vec3, Quat) {
		let at = self.at + self.away.at(self.passed, SETTLES);
		let turn = rotation(self.turned.at(self.passed, SETTLES)) * self.turn;
		self.passed += seconds;

		(at, turn)
	}
}

impl Free {
	/// Takes `thing` out of the way of everything else, and remembers how it was.
	fn pick_up(world: &mut World, thing: Entity) -> Self {
		let kind = world.get_component_mut::<RigidBody>(thing).map(|body| {
			body.linear_velocity = Vec3::ZERO;
			body.angular_velocity = Vec3::ZERO;
			std::mem::replace(&mut body.kind, BodyKind::Kinematic)
		});
		let collider = world.get_component_mut::<Collider>(thing);
		let is_solid =
			collider.is_some_and(|collider| !std::mem::replace(&mut collider.is_sensor, true));

		Self { kind, is_solid }
	}
}

impl Carried {
	/// Leaves `thing` to itself again. It flies on from where it was.
	fn drop(&self, world: &mut World, thing: Entity, seconds: f32) {
		world.remove_component::<Self>(thing);

		if let Some(collider) = world.get_component_mut::<Collider>(thing) {
			collider.is_sensor &= !self.free.is_solid;
		}

		let Some(body) = world.get_component_mut::<RigidBody>(thing) else {
			return;
		};
		body.kind = self.free.kind.unwrap_or(body.kind);

		if body.kind != BodyKind::Dynamic {
			return;
		}

		let [goes, turns] = self.speed;
		(body.linear_velocity, body.angular_velocity) = (goes, turns);

		// Unless the game has put it somewhere else.
		if world.get_component::<Transform3d>(thing) == Some(&self.local) {
			let place = Transform3d {
				translation: self.place.translation + goes * seconds,
				rotation: rotation(turns * seconds) * self.place.rotation,
				..self.place
			};
			put(world, thing, &place);
		}
	}
}

/// Puts what `person` carries into their hands, as they are after this step.
pub(super) fn bring(world: &mut World, person: &Person, seconds: f32) {
	for hand in [Hand::Left, Hand::Right] {
		let Some(character) = world.get_component_mut::<Character>(person.entity) else {
			return;
		};
		let Some(mut load) = character.hands.hand_mut(hand).load.take() else {
			continue;
		};
		let held = character.hand_in_model(hand);
		let stays = held.is_some_and(|held| load.follow(world, person, (hand, held), seconds));

		if !stays {
			continue;
		}

		if is_snapped(world, person.entity) {
			snap(world, load.thing);
		}

		if let Some(character) = world.get_component_mut::<Character>(person.entity) {
			character.hands.hand_mut(hand).load = Some(load);
		}
	}
}

/// Lets go of everything that is in nobody's hand any more. `dropped` is room to
/// work in.
pub(super) fn drop_all(world: &mut World, seconds: f32, dropped: &mut Vec<(Entity, Carried)>) {
	world.for_each_read::<(Entity, &Carried)>(|(thing, carried)| {
		let holder = world.get_component::<Character>(carried.by);

		if holder.and_then(|holder| holder.held(carried.hand)) != Some(thing) {
			dropped.push((thing, *carried));
		}
	});

	for (thing, carried) in dropped.drain(..) {
		carried.drop(world, thing, seconds);
	}
}

/// How fast something goes and turns that was at `from` a step ago. What was put
/// somewhere else goes nowhere.
fn speed(from: &Transform3d, to: &Transform3d, seconds: f32) -> [Vec3; 2] {
	let moved = to.translation - from.translation;

	if moved.length() > TELEPORT {
		return Default::default();
	}

	[moved, turn_between(from.rotation, to.rotation)].map(|moved| moved / seconds)
}

/// Puts `thing` at `place` in the world, whatever it hangs from, and returns
/// where that is on it. It stays as large as it is.
fn put(world: &mut World, thing: Entity, place: &Transform3d) -> Transform3d {
	let above = ancestors(world, thing).nth(1);
	let above = above.map_or(Transform3d::IDENTITY, |above| place_in_world(world, above));
	let own = world.get_component::<Transform3d>(thing);
	let local = Transform3d {
		translation: to_model(&above, place.translation),
		rotation: (above.rotation.conjugate() * place.rotation).normalize(),
		scale: own.map_or(Vec3::ONE, |own| own.scale),
	};
	world.insert_component(thing, local);

	local
}

/// Draws `thing` where this step puts it, not on the way there.
fn snap(world: &mut World, thing: Entity) {
	if let Some(interpolation) = world.get_mut::<Interpolation>() {
		interpolation.snap(thing);
	}
}

/// Whether that is so for `entity`, or for something it hangs from.
fn is_snapped(world: &World, entity: Entity) -> bool {
	world.get::<Interpolation>().is_some_and(|interpolation| {
		ancestors(world, entity).any(|entity| interpolation.is_snapped(entity))
	})
}

#[cfg(test)]
mod tests {
	use std::sync::Arc;

	use super::super::arm::Limb;
	use super::super::drawn::figure;
	use super::super::motion::Motion;
	use super::super::motion::Motions;
	use super::*;
	use crate::character::Body;
	use crate::character::CharacterPlugin;
	use crate::ecs::GameApp;
	use crate::ecs::Stage;
	use crate::hierarchy::propagate_transforms;
	use crate::interpolate::Placement;

	/// How many frames are drawn in a step, and how long one is in seconds.
	const FRAMES: u32 = 4;
	const FRAME: f32 = 1.0 / 240.0;

	/// Someone who holds something, in a game that draws more often than it steps.
	struct Rig {
		app: GameApp,
		person: Entity,
		thing: Entity,
	}

	impl Rig {
		/// They walk round in a circle, and are far away after so many steps.
		fn playing(motion: &'static str, leaves: usize) -> Self {
			let body = Arc::new(Body::new(&figure::working(1.0)).unwrap());
			let known = Motions::new()
				.with(&body, &Motion::new("walk").between(1.0, 2.0))
				.and_then(|known| known.with(&body, &Motion::new("throw")))
				.unwrap();
			let mut character = Character::new(&body, &Arc::new(known)).playing(motion);
			let mut app = GameApp::new();
			app.add_plugin(CharacterPlugin)
				.insert_resource(Interpolation::default());
			let at = Transform3d::from_xyz(-0.2, 0.8, 0.0);
			let thing = app.world_mut().spawn((at,));
			character.hold(Hand::Right, Touch::at(thing).grip(0.025));
			let person = app.world_mut().spawn((Transform3d::IDENTITY, character));
			let mut steps = 0;
			app.add_fn(Stage::FixedUpdate, "drive", move |world: &mut World| {
				let place = world.get_component_mut::<Transform3d>(person).unwrap();
				place.translation += place.rotation * Vec3::Z * 0.02;
				place.rotation *= Quat::from_rotation_y(0.03);
				steps += 1;

				if steps == leaves {
					place.translation.x += 25.0;
					snap(world, person);
				}
			});

			Self { app, person, thing }
		}

		/// Where the thing is in the hand, both as they are drawn now.
		fn drawn(&mut self) -> Vec3 {
			propagate_transforms(self.app.world_mut());
			let world = self.app.world();
			let character = world.get_component::<Character>(self.person).unwrap();
			let arm = character.body.arms.as_ref().unwrap().pair[1]
				.as_ref()
				.unwrap();
			let mixed = character.mixed(world.get::<Interpolation>().unwrap().alpha());
			let mut pose = character.shown.clone();
			pose.hips = mixed.hips();
			pose.turns = (0..pose.turns.len()).map(|bone| mixed.turn(bone)).collect();

			let hand = Limb::read(&character.body, arm, &pose).hand;
			let mut placement = Placement::new(world);
			let person = placement.of(self.person);
			let thing = placement.of(self.thing).w_axis.truncate();
			let in_model = person.inverse().transform_point3(thing);

			hand.turn.conjugate() * (in_model - hand.wrist)
		}
	}

	/// How far the thing gets from its place in the hand, as they are drawn in the
	/// next second.
	fn strays(rig: &mut Rig) -> f32 {
		let first = rig.drawn();
		let strays = (0..60 * FRAMES).map(|_| {
			rig.app.update(FRAME);
			rig.drawn().distance(first)
		});

		strays.fold(0.0, f32::max)
	}

	#[test]
	fn it_is_drawn_in_the_hand_between_two_steps() {
		// The hand goes round in between, and the thing straight on. A throw is
		// where that is the most.
		for (motion, most) in [("walk", 1.0e-3), ("throw", 8.0e-3)] {
			let mut rig = Rig::playing(motion, usize::MAX);
			(0..20 * FRAMES).for_each(|_| rig.app.update(FRAME));
			let strays = strays(&mut rig);
			assert!(strays < most, "{motion}: it is drawn {strays} m off");
		}
	}

	#[test]
	fn it_is_put_somewhere_else_with_its_owner() {
		let mut rig = Rig::playing("walk", 40);
		(0..20 * FRAMES).for_each(|_| rig.app.update(FRAME));
		let strays = strays(&mut rig);
		// For one step the hand is still on its way there.
		assert!(strays < 0.03, "it is drawn {strays} m off");
	}
}
