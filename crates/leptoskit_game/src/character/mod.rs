//! People and creatures that move: [`Character`] plays captured motions on a
//! model's skeleton.
//!
//! A [`Body`] is a model's skeleton and [`Motions`] are stretches of clips,
//! ready to play. Both are built once and shared. A [`Character`] is one body
//! playing one motion at a time, and [`Character::play`] changes to another.
//!
//! ```
//! use std::sync::Arc;
//!
//! use leptoskit_game::Body;
//! use leptoskit_game::Character;
//! use leptoskit_game::CharacterPlugin;
//! use leptoskit_game::GameApp;
//! use leptoskit_game::Mesh3d;
//! use leptoskit_game::Motion;
//! use leptoskit_game::Motions;
//! use leptoskit_game::Transform3d;
//! use leptoskit_game::leptoskit_3d::Asset;
//!
//! fn spawn(app: &mut GameApp, model: &Arc<Asset>) -> Result<(), leptoskit_game::Error> {
//! 	let body = Arc::new(Body::new(model)?);
//! 	let motions = Arc::new(
//! 		Motions::new()
//! 			.with(&body, &Motion::new("stand"))?
//! 			.with(&body, &Motion::new("walk").clip("Take 12").between(5.05, 6.2))?,
//! 	);
//!
//! 	app.add_plugin(CharacterPlugin);
//! 	app.world_mut().spawn((
//! 		Transform3d::default(),
//! 		Mesh3d::new(Arc::clone(model)),
//! 		Character::new(&body, &motions).playing("stand"),
//! 	));
//!
//! 	Ok(())
//! }
//! ```
//!
//! # The simulation moves, the character follows
//!
//! Gameplay owns where a character is. A walk does not carry its character
//! along: gameplay moves the [`Transform3d`], and the walk advances by how far
//! that went, so half the speed takes half as many steps a second. A motion
//! that stays in place runs on the clock.
//!
//! What counts is how far it goes in the world. A character that hangs from a
//! [`Parent`](crate::Parent) walks when its parent moves, so the entity with
//! the [`CharacterController`](crate::CharacterController) can carry the model
//! below its own middle.
//!
//! Characters step after [`Stage::FixedUpdate`], in
//! [`Stage::FixedPostUpdate`], and the same steps give the same poses. With an
//! [`Interpolation`](crate::Interpolation) they are drawn between two steps,
//! like everything else that moves.

mod blend;
mod body;
mod cue;
#[cfg_attr(all(target_arch = "wasm32", not(feature = "web")), allow(dead_code))]
mod drawn;
mod motion;
mod pose;

use std::borrow::Cow;
use std::sync::Arc;

pub use body::Body;
pub use body::BodyNames;
pub use body::LegNames;
pub use cue::Cue;
#[cfg_attr(
	all(target_arch = "wasm32", not(feature = "web")),
	allow(unused_imports)
)]
pub(crate) use drawn::pose_characters;
use glam::Vec3;
use leptoskit_3d::PartPose;
pub use motion::Motion;
pub use motion::Motions;
pub use motion::Stride;

use crate::ecs::Entity;
use crate::ecs::GameApp;
use crate::ecs::GamePlugin;
use crate::ecs::Stage;
use crate::ecs::SystemConfig;
use crate::ecs::Time;
use crate::ecs::Without;
use crate::hierarchy::Parent;
use crate::hierarchy::Transform3d;
use crate::world::Transform;
use crate::world::World;

/// What a radian of turning counts for beside a metre of walking, when a
/// motion is matched to how its character moves.
const TURN_WEIGHT: f32 = 0.3;
/// Moving further than this in one step, in metres, is a teleport: no motion
/// follows it.
const TELEPORT: f32 = 1.0;
/// The same for turning, in radians.
const TELEPORT_TURN: f32 = std::f32::consts::FRAC_PI_2;
/// Where a motion moves slower than the first of these, in metres a second, it
/// runs on the clock. Above the second it runs on distance alone.
const CLOCK_SPEEDS: (f32, f32) = (0.05, 0.2);
/// The longest chain of parents followed, so a cycle built by hand ends.
const MAX_PARENTS: usize = 64;
/// The fastest a loop runs to keep up, forwards or backwards.
const MAX_LOOP_RATE: f32 = 3.0;
/// The slowest and fastest a motion that plays once runs. It always gets to
/// its end, even when its character stands still.
const ONCE_RATES: (f32, f32) = (0.5, 2.0);

/// Plays motions on the model of an entity that has a
/// [`Mesh3d`](crate::Mesh3d) of the same model.
///
/// See the [module](self) for a whole example. Add [`CharacterPlugin`] to the
/// app, or the character stands still.
///
/// For a door or a windmill, [`Animation3d`](crate::Animation3d) plays a clip
/// as its file has it, on any model.
#[derive(Clone, Debug)]
pub struct Character {
	body: Arc<Body>,
	motions: Arc<Motions>,
	/// Each of the body's bones in the motions' own list.
	fits: Vec<Option<usize>>,
	playing: Option<Playing>,
	next: Option<Next>,
	change: pose::Change,
	/// How the body stands after the last step, and after the one before.
	now: pose::Pose,
	before: pose::Pose,
	/// Where the last step had the character.
	place: Option<Transform3d>,
	/// The last motion asked for that there is none of, to say so once.
	missing: Option<Cow<'static, str>>,
}

#[derive(Clone, Copy, Debug)]
struct Playing {
	/// Its index in [`Motions::baked`].
	motion: usize,
	time: f32,
	speed: f32,
}

/// A change of motion the next step makes.
#[derive(Clone, Copy, Debug)]
struct Next {
	playing: Playing,
	fade: f32,
}

/// What a step works in, shared by every character.
#[derive(Debug, Default)]
struct Scratch {
	from: pose::Pose,
	to: pose::Pose,
	/// The characters that hang from another entity, and their places in the
	/// world.
	held: Vec<(Entity, Transform3d)>,
}

impl Character {
	/// A character in its model's own pose, that can play any of `motions`.
	#[must_use]
	pub fn new(body: &Arc<Body>, motions: &Arc<Motions>) -> Self {
		let rest = pose::Pose::rest(body);

		Self {
			fits: body
				.bone_names()
				.map(|name| motions.bones.iter().position(|bone| bone == name))
				.collect(),
			body: Arc::clone(body),
			motions: Arc::clone(motions),
			playing: None,
			next: None,
			change: pose::Change::default(),
			now: rest.clone(),
			before: rest,
			place: None,
			missing: None,
		}
	}

	/// Starts out playing `cue`, with nothing to change from.
	#[must_use]
	pub fn playing(mut self, cue: impl Into<Cue>) -> Self {
		self.play(cue);

		if let Some(next) = self.next.take() {
			let motion = &self.motions.baked[next.playing.motion];
			self.now
				.sample(&self.body, motion, &self.fits, next.playing.time);
			self.before.copy_from(&self.now);
			self.playing = Some(next.playing);
		}

		self
	}

	/// Changes to the motion `cue` names, from however the body stands and
	/// moves at that moment. A change may come at any time, also in the middle
	/// of another.
	///
	/// Asking for the motion that already plays changes only its speed, so this
	/// can be called on every step. A name there is no motion of is reported
	/// once and changes nothing.
	pub fn play(&mut self, cue: impl Into<Cue>) {
		let cue = cue.into();
		let Some(motion) = self.motions.index(&cue.motion) else {
			self.report_missing(cue.motion);
			return;
		};

		if !cue.again {
			if let Some(next) = &mut self.next
				&& next.playing.motion == motion
			{
				next.playing.speed = cue.speed;
				return;
			}

			if let Some(playing) = &mut self.playing
				&& playing.motion == motion
			{
				playing.speed = cue.speed;
				self.next = None;
				return;
			}
		}

		self.next = Some(Next {
			playing: Playing {
				motion,
				time: self.motions.baked[motion].duration() * cue.phase.clamp(0.0, 1.0),
				speed: cue.speed,
			},
			fade: cue.fade,
		});
	}

	/// The body this character has.
	#[must_use]
	pub const fn body(&self) -> &Arc<Body> {
		&self.body
	}

	/// The motions it can play.
	#[must_use]
	pub const fn motions(&self) -> &Arc<Motions> {
		&self.motions
	}

	/// The name of the motion that plays, or is about to.
	#[must_use]
	pub fn motion(&self) -> Option<&str> {
		let current = self.current()?;
		Some(&self.motions.baked[current.motion].name)
	}

	/// How far through its motion the character is, from 0 to 1.
	#[must_use]
	pub fn phase(&self) -> f32 {
		self.current().map_or(0.0, |current| {
			current.time / self.motions.baked[current.motion].duration()
		})
	}

	/// Whether a motion that plays [`once`](Motion::once) has reached its end
	/// and holds its last pose.
	#[must_use]
	pub fn is_finished(&self) -> bool {
		self.current().is_some_and(|current| {
			let motion = &self.motions.baked[current.motion];
			!motion.looped && current.time >= motion.duration()
		})
	}

	/// How far the motion itself goes in the next `seconds`, at the pace it
	/// was captured at.
	///
	/// A game may move its characters however it likes, and their steps follow.
	/// Moving them by this instead gives a start, a stop, or a turn on the spot
	/// the weight the performer gave it:
	///
	/// ```
	/// use leptoskit_game::Character;
	/// use leptoskit_game::Transform3d;
	///
	/// fn follow_performer(character: &Character, place: &mut Transform3d, dt: f32) {
	/// 	*place = character.stride(dt).from_place(place);
	/// }
	/// ```
	#[must_use]
	pub fn stride(&self, seconds: f32) -> Stride {
		self.current().map_or_else(Stride::default, |current| {
			self.motions.baked[current.motion]
				.stride(current.time, seconds * current.speed)
				.scaled(self.body.leg_length)
		})
	}

	/// Where the bone called `name` is after the last step, in the character's
	/// own space: multiply it by the character's transform for the world's.
	#[must_use]
	pub fn bone(&self, name: &str) -> Option<Transform3d> {
		let bone = self.body.bone_named(name)?;
		let (scale, rotation, translation) = self
			.now
			.bone_to_model(&self.body, bone)
			.to_scale_rotation_translation();

		Some(Transform3d {
			translation,
			rotation,
			scale,
		})
	}

	fn current(&self) -> Option<Playing> {
		self.next.map(|next| next.playing).or(self.playing)
	}

	fn report_missing(&mut self, name: Cow<'static, str>) {
		if self.missing.as_ref() == Some(&name) {
			return;
		}

		log::warn!(
			target: leptoskit_log::target::GPU,
			"the character has no motion named {name:?}; it has {:?}",
			self.motions.names().collect::<Vec<_>>()
		);
		self.missing = Some(name);
	}

	/// Moves on by one fixed step of `seconds`, at the end of which the
	/// character is at `place`.
	fn step(&mut self, place: &Transform3d, seconds: f32, scratch: &mut Scratch) {
		let moved = self
			.place
			.replace(*place)
			.and_then(|before| movement(&before, place));
		let next = self.next.take();

		if let Some(next) = next {
			self.playing = Some(next.playing);
		}

		let Some(playing) = &mut self.playing else {
			return;
		};
		let motion = &self.motions.baked[playing.motion];
		let from = playing.time;
		let rate = rate(motion, from, seconds, self.body.leg_length, moved);
		playing.time = motion.wrap(from + seconds * playing.speed * rate);
		scratch
			.to
			.sample(&self.body, motion, &self.fits, playing.time);

		if let Some(next) = next {
			if next.fade > 0.0 {
				scratch.from.sample(&self.body, motion, &self.fits, from);
				self.change.begin(
					next.fade,
					seconds,
					self.body.leg_length,
					(&self.before, &self.now),
					(&scratch.from, &scratch.to),
				);
			} else {
				self.change.stop();
			}
		}

		std::mem::swap(&mut self.before, &mut self.now);
		self.now.copy_from(&scratch.to);
		self.change.apply(seconds, &mut self.now);
	}

	/// Where each part of the model sits, `mix` of the way from the step before
	/// last to the last.
	#[cfg_attr(all(target_arch = "wasm32", not(feature = "web")), allow(dead_code))]
	fn parts(&self, mix: f32) -> impl Iterator<Item = (usize, PartPose)> {
		let mixed = pose::Mixed {
			from: &self.before,
			to: &self.now,
			mix,
		};

		self.body
			.bones
			.iter()
			.enumerate()
			.map(move |(index, bone)| {
				let turn = mixed.turn(index);
				let place = if index == 0 {
					PartPose {
						translation: self.body.below_hips.transform_point3(mixed.hips()),
						rotation: (self.body.below_turn * turn).normalize(),
						..bone.rest
					}
				} else {
					PartPose {
						rotation: turn,
						..bone.rest
					}
				};

				(bone.part, place)
			})
	}
}

/// How far a character went from `from` to `to`, in its own space at the
/// start. `None` for a teleport.
fn movement(from: &Transform3d, to: &Transform3d) -> Option<Stride> {
	let back = from.rotation.conjugate();
	let travel = back * (to.translation - from.translation);
	let ahead = back * (to.rotation * Vec3::Z);
	let turn = ahead.x.atan2(ahead.z);

	if travel.length() > TELEPORT || turn.abs() > TELEPORT_TURN {
		return None;
	}

	let scale = from.scale.abs().max(Vec3::splat(1.0e-3));
	Some(Stride {
		travel: Vec3::new(travel.x / scale.x, 0.0, travel.z / scale.z),
		turn,
	})
}

/// How much of a second of `motion` a second takes, so that it covers the
/// ground its character `moved` over in the last step.
fn rate(motion: &motion::Baked, time: f32, seconds: f32, leg: f32, moved: Option<Stride>) -> f32 {
	let (true, Some(moved)) = (motion.travels, moved) else {
		return 1.0;
	};
	let weigh =
		|stride: Stride| Vec3::new(stride.travel.x, stride.travel.z, stride.turn * TURN_WEIGHT);
	let own = weigh(motion.stride(time, seconds).scaled(leg));
	let (clock, distance) = CLOCK_SPEEDS;
	let sure = ((own.length() / seconds - clock) / (distance - clock)).clamp(0.0, 1.0);

	if sure == 0.0 {
		return 1.0;
	}

	let followed = weigh(moved).dot(own) / own.length_squared();
	let followed = if motion.looped {
		followed.clamp(-MAX_LOOP_RATE, MAX_LOOP_RATE)
	} else {
		followed.clamp(ONCE_RATES.0, ONCE_RATES.1)
	};
	1.0 + (followed - 1.0) * sure
}

/// Moves every [`Character`] on after each fixed step.
#[derive(Clone, Copy, Debug, Default)]
pub struct CharacterPlugin;

impl GamePlugin for CharacterPlugin {
	fn build(&self, app: &mut GameApp) {
		let mut scratch = Scratch::default();
		app.insert_resource(drawn::DrawnCharacters::default())
			.add_system(
				Stage::FixedPostUpdate,
				SystemConfig::new("characters", move |world: &mut World| {
					let seconds = world.get::<Time>().map_or(1.0 / 60.0, |time| time.fixed_dt);
					step_characters(world, seconds, &mut scratch);
				}),
			);
	}
}

fn step_characters(world: &mut World, seconds: f32, scratch: &mut Scratch) {
	world.for_each_filtered::<(&mut Character, &Transform3d), Without<Parent>>(
		0,
		|(character, place)| character.step(place, seconds, scratch),
	);

	let mut held = std::mem::take(&mut scratch.held);
	world.for_each_read::<(Entity, &Character, &Parent)>(|(entity, ..)| {
		held.push((entity, place_in_world(world, entity)));
	});

	for (entity, place) in held.drain(..) {
		if let Some(character) = world.get_component_mut::<Character>(entity) {
			character.step(&place, seconds, scratch);
		}
	}

	scratch.held = held;
}

/// Where `entity` is after the systems that ran so far. Its
/// [`GlobalTransform`](crate::GlobalTransform) is worked out once a frame, so
/// it is late by a step or more.
fn place_in_world(world: &World, entity: Entity) -> Transform3d {
	let local = |entity| {
		world
			.get_component::<Transform3d>(entity)
			.copied()
			.or_else(|| {
				world
					.get_component::<Transform>(entity)
					.map(|at| (*at).into())
			})
			.unwrap_or_default()
	};
	let mut place = local(entity);
	let mut holder = world.get_component::<Parent>(entity).map(|parent| parent.0);

	for _ in 0..MAX_PARENTS {
		let Some(parent) = holder.filter(|parent| world.is_alive(*parent)) else {
			break;
		};
		let above = local(parent);
		place = Transform3d {
			translation: above.translation + above.rotation * (place.translation * above.scale),
			rotation: (above.rotation * place.rotation).normalize(),
			scale: above.scale * place.scale,
		};
		holder = world.get_component::<Parent>(parent).map(|parent| parent.0);
	}

	place
}
