//! What a hand goes to: [`Touch`].

use std::borrow::Cow;

use glam::Mat4;
use glam::Quat;
use glam::Vec3;
use leptoskit_3d::Asset;

use super::Character;
use super::place_in_world;
use crate::ecs::Entity;
use crate::hierarchy::Transform3d;
use crate::parts::Parts3d;
use crate::render3d::Mesh3d;
use crate::world::World;

/// One of the hands of a [`Character`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Hand {
	/// The one on its own left.
	Left,
	/// The one on its own right.
	Right,
}

/// Where a hand is on its way to what it was told to
/// [reach for](Character::reach_for).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Reach {
	/// It has nothing to reach for, and does what the motion does.
	#[default]
	Free,
	/// It is on its way.
	Reaching,
	/// It is on it.
	There,
	/// The arm does not get there, and does what the motion does. The place has
	/// to come about so many metres nearer: infinitely many when it is gone or
	/// was never there, and 0 when only the wrist cannot turn that way.
	OutOfReach(f32),
}

/// What a hand goes to, or has in it, and how it lies on it: see
/// [`Character::reach_for`] and [`Character::hold`].
///
/// ```
/// use glam::Vec3;
/// use leptoskit_game::Character;
/// use leptoskit_game::Entity;
/// use leptoskit_game::Hand;
/// use leptoskit_game::Touch;
///
/// fn touch(dad: &mut Character, boy: Entity, basket: Entity, post: Vec3) {
/// 	// Flat on the side of a post that faces along +Z.
/// 	dad.reach_for(Hand::Right, Touch::at(post).facing(Vec3::Z));
/// 	// Around the handle that the basket's model calls `handle_l`.
/// 	dad.reach_for(Hand::Left, Touch::on(basket, "handle_l").grip(0.012));
/// 	// On a shoulder, 5 cm over its joint, which is where the jacket is.
/// 	let shoulder = Touch::on_bone(boy, "upperarm_l").facing(Vec3::Y);
/// 	dad.reach_for(Hand::Left, shoulder.above(0.05));
/// }
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct Touch {
	pub(super) target: Target,
	offset: Vec3,
	above: f32,
	facing: Option<Vec3>,
	pointing: Option<Vec3>,
	pub(super) shape: Shape,
	pub(super) seconds: Option<f32>,
	pub(super) chest: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Target {
	Point(Vec3),
	Entity(Entity),
	Part(Entity, Cow<'static, str>),
	Bone(Entity, Cow<'static, str>),
}

/// How the fingers lie.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Shape {
	Flat,
	Relaxed,
	/// Closed around a bar with this radius, in metres.
	Grip(f32),
}

impl Touch {
	/// Touches a point in the world, or an [`Entity`] at its own place, wherever
	/// it goes.
	#[must_use]
	pub fn at(target: impl Into<Self>) -> Self {
		target.into()
	}

	/// Touches the part called `name` of the model that `entity` has as its
	/// [`Mesh3d`]: an empty object that you put there in Blender will do. Its
	/// `+Z` points out of the surface against the palm, and its `+Y` where the
	/// fingers go.
	///
	/// The hand goes along with the entity, and with a part that you move with
	/// [`Parts3d`]. It does not see a clip that moves the part.
	#[must_use]
	pub fn on(entity: Entity, name: impl Into<Cow<'static, str>>) -> Self {
		Self::of(Target::Part(entity, name.into()))
	}

	/// Touches somebody: the bone called `name` of `entity`, which has a
	/// [`Character`]. Say with [`Self::above`] how far over the joint its skin
	/// or cloth is.
	#[must_use]
	pub fn on_bone(entity: Entity, name: impl Into<Cow<'static, str>>) -> Self {
		Self::of(Target::Bone(entity, name.into()))
	}

	/// Which way the surface faces: out of it, against the palm. Without this
	/// the palm goes on the side its arm comes from.
	///
	/// This, [`Self::pointing`], and [`Self::offset`] are along the axes of the
	/// world for a point, and along those of the entity for anything on it. For
	/// a bone they are what they were while the model stood upright and faced
	/// `+Z`, and turn with the bone from there. So `Vec3::Y` is the top of a
	/// shoulder, whatever its owner does.
	#[must_use]
	pub const fn facing(mut self, way: Vec3) -> Self {
		self.facing = Some(way);
		self
	}

	/// Which way the fingers point along the surface. Without this it is
	/// whichever way the wrist is most at ease.
	#[must_use]
	pub const fn pointing(mut self, way: Vec3) -> Self {
		self.pointing = Some(way);
		self
	}

	/// Moves the place by `metres`, to a spot that has no name.
	#[must_use]
	pub const fn offset(mut self, metres: Vec3) -> Self {
		self.offset = metres;
		self
	}

	/// Holds the palm so many metres over the place, out of the surface. Less
	/// than 0 is into it.
	#[must_use]
	pub const fn above(mut self, metres: f32) -> Self {
		self.above = metres;
		self
	}

	/// Lays the hand down with its fingers straight and its palm flat, which is
	/// what it does unless you say otherwise.
	#[must_use]
	pub const fn flat(mut self) -> Self {
		self.shape = Shape::Flat;
		self
	}

	/// Rests the hand on the heel of its palm and on its fingertips, with its
	/// fingers a little bent.
	#[must_use]
	pub const fn relaxed(mut self) -> Self {
		self.shape = Shape::Relaxed;
		self
	}

	/// Closes the hand around a bar of this `radius`, in metres, that lies across
	/// the palm. The place is then the middle of the bar, and
	/// [`Self::facing`] the side of it that the palm is on. For a fruit or a
	/// stone, it is half of how high that is.
	///
	/// The thumb faces the fingers across it. It lies on them if that is thin, and
	/// stays beside them if it is too thick for the hand.
	#[must_use]
	pub const fn grip(mut self, radius: f32) -> Self {
		self.shape = Shape::Grip(radius.max(0.0));
		self
	}

	/// Takes `seconds` for the way there and for the way back. Without this it is
	/// between 0.3 and 0.7, by how far it is.
	#[must_use]
	pub const fn over(mut self, seconds: f32) -> Self {
		self.seconds = Some(seconds.max(0.0));
		self
	}

	/// How much the chest helps when the arm alone is too short, from 0 to 1. It
	/// takes the other arm along, so give 0 to someone whose other hand works.
	/// They cannot reach as far then.
	#[must_use]
	pub const fn chest(mut self, share: f32) -> Self {
		self.chest = share.clamp(0.0, 1.0);
		self
	}

	const fn of(target: Target) -> Self {
		Self {
			target,
			offset: Vec3::ZERO,
			above: 0.0,
			facing: None,
			pointing: None,
			shape: Shape::Flat,
			seconds: None,
			chest: 1.0,
		}
	}

	/// Whether `other` is the same hold on the same thing, even if that has
	/// moved.
	pub(super) fn goes_on(&self, other: &Self) -> bool {
		let points = matches!(
			(&self.target, &other.target),
			(Target::Point(_), Target::Point(_))
		);

		(points || self.target == other.target) && self.shape == other.shape
	}

	/// The thing it is on. `None` for a point, and for somebody.
	pub(super) const fn thing(&self) -> Option<Entity> {
		match &self.target {
			Target::Entity(entity) | Target::Part(entity, _) => Some(*entity),
			Target::Point(_) | Target::Bone(..) => None,
		}
	}

	/// Where that is, for a character at `from`. `None` when it is gone.
	pub(super) fn find(&self, world: &World, from: &Transform3d) -> Option<Spot> {
		let (entity, at, turn, own) = match &self.target {
			Target::Point(point) => {
				let spot = self.spot(*point, Quat::IDENTITY, None);
				return Some(spot.seen_from(from));
			}
			Target::Entity(entity) => (*entity, Vec3::ZERO, Quat::IDENTITY, None),
			Target::Part(entity, name) => {
				let model = &world.get_component::<Mesh3d>(*entity)?.asset;
				let index = model.parts().position(|part| part.name == *name)?;
				let part = Placed::find(model, world.get_component(*entity), index)?;
				let (_, turn, at) = (part.moved * part.rest).to_scale_rotation_translation();
				(*entity, at, Quat::IDENTITY, Some(turn))
			}
			Target::Bone(entity, name) => {
				let character = world.get_component::<Character>(*entity)?;
				let bone = character.body.bone_named(name)?;
				let at = character.shown.place_of(&character.body, bone);
				let upright = character.body.upright_turn(bone);
				let turn = character.shown.turn_of(&character.body, bone) * upright.conjugate();
				(*entity, at, turn, None)
			}
		};

		if !world.is_alive(entity) {
			return None;
		}

		let place = place_in_world(world, entity);
		let spot = self.spot(at, turn, own);

		Some(
			Spot {
				at: place.translation + place.rotation * (spot.at * place.scale),
				turn: place.rotation * spot.turn,
				..spot
			}
			.seen_from(from),
		)
	}

	/// The spot at `at` on something that is turned by `turn`, where a named
	/// part has its `own` turn.
	fn spot(&self, at: Vec3, turn: Quat, own: Option<Quat>) -> Spot {
		Spot {
			at: at + turn * self.offset,
			turn,
			out: self.facing.or_else(|| own.map(|own| own * Vec3::Z)),
			along: self.pointing.or_else(|| own.map(|own| own * Vec3::Y)),
			above: self.above,
			size: 1.0,
		}
	}
}

impl From<Vec3> for Touch {
	fn from(point: Vec3) -> Self {
		Self::of(Target::Point(point))
	}
}

impl From<Entity> for Touch {
	fn from(entity: Entity) -> Self {
		Self::of(Target::Entity(entity))
	}
}

/// Where a palm should be, in the space of the model whose hand it is.
#[derive(Clone, Copy, Debug)]
pub(super) struct Spot {
	pub at: Vec3,
	/// How the thing it is on is turned.
	pub turn: Quat,
	/// Out of the surface, and the way the fingers point, on the thing. `None`
	/// for one that is left to the hand.
	pub out: Option<Vec3>,
	pub along: Option<Vec3>,
	/// How far over the surface the palm is held.
	pub above: f32,
	/// How many of the world's metres one of the model's is.
	pub size: f32,
}

impl Spot {
	fn seen_from(self, from: &Transform3d) -> Self {
		let size = size_of(from);

		Self {
			at: to_model(from, self.at),
			turn: from.rotation.conjugate() * self.turn,
			above: self.above / size,
			size,
			..self
		}
	}

	/// Both ways, when none is left to the hand.
	pub fn given(&self) -> Option<[Vec3; 2]> {
		self.out.zip(self.along).map(|(out, along)| [out, along])
	}
}

/// How many of the world's metres one of a model at `place` is.
pub(super) fn size_of(place: &Transform3d) -> f32 {
	(place.scale.abs().element_sum() / 3.0).max(1.0e-3)
}

/// Where a point in the world is in the space of a model at `place`.
pub(super) fn to_model(place: &Transform3d, point: Vec3) -> Vec3 {
	let scale = place.scale.abs().max(Vec3::splat(1.0e-3));
	place.rotation.conjugate() * (point - place.translation) / scale
}

/// Where a point of a model at `place` is in the world.
pub(super) fn to_world(place: &Transform3d, point: Vec3) -> Vec3 {
	place.translation + place.rotation * (point * place.scale)
}

/// A part in the space of its model.
#[derive(Clone, Copy, Debug, Default)]
struct Placed {
	/// Where its file has it.
	rest: Mat4,
	/// How the game moved it from there, with all that it hangs from.
	moved: Mat4,
}

impl Placed {
	fn find(model: &Asset, parts: Option<&Parts3d>, index: usize) -> Option<Self> {
		let part = model.parts().nth(index)?;
		let above = part.parent.map_or(Some(Self::default()), |above| {
			Self::find(model, parts, above)
		})?;
		let rest = above.rest * part.rest.to_matrix();
		let moved = parts.and_then(|parts| parts.0.get(part.name));
		let moved = moved.map_or(Mat4::IDENTITY, |moved| {
			// It turns about its own origin.
			let origin = rest.w_axis.truncate();
			Mat4::from_rotation_translation(moved.rotation, origin + moved.translation)
				* Mat4::from_translation(-origin)
		});

		Some(Self {
			rest,
			moved: above.moved * moved,
		})
	}
}
