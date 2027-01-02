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
//! 			.with(&body, &Motion::new("walk").clip("Take 12").between(4.8, 6.2))?,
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
//!
//! # Feet stay where they are put
//!
//! While a foot stands it is held to the world, and the leg bends to reach it.
//! It lies on slopes, goes over steps and low ground obstacles, and lands where
//! the ground will be. When a leg cannot reach, its heel comes up if it was
//! about to, and otherwise the hips come down. The ground is every
//! [`Collider`](crate::Collider) that is neither a sensor nor a person, and
//! every [`MeshCollider`](crate::MeshCollider); [`Character::stand_on`] narrows
//! that down.
//!
//! When a foot stands is never guessed while the game runs. A tool finds out
//! once, with [`Body::find_contacts`], and stores it with the clip:
//!
//! ```no_run
//! use std::sync::Arc;
//!
//! use leptoskit_game::Body;
//! use leptoskit_game::leptoskit_3d::Asset;
//!
//! # fn label() -> Result<(), Box<dyn std::error::Error>> {
//! let file = std::fs::read("take.glb")?;
//! let body = Body::new(&Arc::new(Asset::from_slice(&file)?))?;
//! let labels = body.find_contacts("Take 12")?;
//!
//! std::fs::write("rider.glb", Asset::label_clip(&file, "Take 12", &labels)?)?;
//! # Ok(())
//! # }
//! ```
//!
//! [`Character::feet`] says how far each foot slides, for tests and for a
//! figure on the screen.
//!
//! # Nobody stands like a statue
//!
//! Someone who stands shifts their weight, breathes, and looks about, each in
//! their own time, without being told to. Their feet stay where they are. It
//! goes on top of the motion, leaves alone what the motion moves much itself,
//! and is gone once they walk. [`Character::set_idle_motion`] makes it less, or
//! none.
//!
//! # One motion over another
//!
//! [`Character::set_layer`] lays a motion over the one that plays, such as an arm
//! that carries something over a walk. It turns only the bones that its clip
//! turns, and goes along with whatever is under it.
//!
//! # A body that gives
//!
//! [`Character::react`] layers a procedural physical reaction — a
//! [stumble](Reaction::stumble), a [shove](Reaction::shove), or a sharp
//! [hit sting](Reaction::sting) — over whatever motion plays without
//! interrupting it. Hips, spine, shoulders, head, and arms give way in the
//! direction of the impulse and recover smoothly on critically-damped springs.
//!
//! # They look at things
//!
//! [`Character::look_at`] has someone look at a point, at another entity, or
//! into somebody's eyes. Their eyes jump there, their head follows, and their
//! chest helps when it is far to the side. The eyes stay on it whatever moves,
//! and are never quite still.
//!
//! # They reach for things
//!
//! [`Character::reach_for`] brings a hand onto a point, an entity, a named part of
//! its model, or somebody's shoulder, and keeps it there while that moves. A
//! [`Touch`] says how the hand lies on it. The game moves things, and hands follow
//! in the same step.
//!
//! A step has an order: the motion, the feet, the chest for a hand that needs it,
//! the look, and the arms. The chest is the hand's while one is on something, and
//! the head and the eyes do the rest of the look.
//!
//! # They carry things
//!
//! [`Character::hold`] keeps something in a hand, wherever that goes, and
//! [`Character::let_go`] puts it down or throws it. Someone's own step puts it
//! there, so it is never late.
//!
//! # They talk
//!
//! [`Character::say`] moves the lips, the jaw, and the brows along with a
//! recording. A [`Speech`] is what a face does in one line, worked out once from
//! the sound and from when each [`Letter`] is said.
//!
//! # Faces
//!
//! A clip's own face plays with it: what it does to the model's morph targets
//! blends from one motion to the next like everything else.
//! [`Character::set_face`] goes on top of that, by the name of a shape, and
//! someone whose model has the shapes `eyeBlinkLeft` and `eyeBlinkRight` blinks
//! without being told to. With `eyeLookDownLeft`, `eyeLookUpLeft`, and the same
//! on the right, their lids follow their eyes. [`BodyNames::caps`] says what the
//! face never does.
//! What nobody can see of a face is not drawn: a shape that weighs next to
//! nothing, all but the strongest of a face that is further away, and all of one
//! too far away to make out. A shape that moves clothes or the body more than the
//! head, such as one that opens a skirt for a knee, is always drawn.
//!
//! # They take fewer triangles from further away
//!
//! [`Body::with_level`] gives a body another model of the same person, and how
//! small they have to be in the picture for it to be drawn. The character never
//! knows: it goes on on the body's own model, with everything that plays, looks,
//! reaches, and holds.

mod arm;
mod blend;
mod body;
mod carry;
mod chance;
mod cue;
#[cfg_attr(all(target_arch = "wasm32", not(feature = "web")), allow(dead_code))]
mod drawn;
#[cfg_attr(all(target_arch = "wasm32", not(feature = "web")), allow(dead_code))]
mod drawn_face;
mod face;
mod feet;
mod flight;
mod foot;
mod gaze;
mod grasp;
mod ground;
mod hand;
mod hold;
mod idle;
mod labels;
mod layer;
mod leg;
mod level;
mod motion;
mod pose;
mod reach;
mod reaction;
mod sole;
mod speech;
mod spelling;
mod stand;
mod steps;
mod tread;
mod voice;

use std::sync::Arc;

pub use body::ArmNames;
pub use body::Body;
pub use body::BodyNames;
pub use body::LegNames;
pub use body::TwistNames;
pub use cue::Cue;
#[cfg_attr(
	all(target_arch = "wasm32", not(feature = "web")),
	allow(unused_imports)
)]
pub(crate) use drawn::pose_characters;
pub use face::ShapeCap;
pub use gaze::Gaze;
use glam::Vec3;
pub use hand::Hand;
pub use hand::Reach;
pub use hand::Touch;
use leptoskit_3d::PartPose;
pub use motion::Motion;
pub use motion::Motions;
pub use motion::Stride;
pub use reaction::Reaction;
pub use reaction::ReactionKind;
pub use reaction::ReactionState;
pub use speech::Letter;
pub use speech::Speech;

use crate::ecs::Entity;
use crate::ecs::GameApp;
use crate::ecs::GamePlugin;
use crate::ecs::Stage;
use crate::ecs::SystemConfig;
use crate::ecs::Time;
use crate::hierarchy::Parent;
use crate::hierarchy::Transform3d;
use crate::physics::CharacterController;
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
/// How far around a character ground is looked for, in legs. A long step ends
/// well within it.
const GROUND_REACH: f32 = 3.0;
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
	fits: pose::Fits,
	playing: Option<Playing>,
	next: Option<Next>,
	layers: layer::Layers,
	change: pose::Change,
	/// Where the motion has the body after the last step, and after the one
	/// before.
	now: pose::Pose,
	before: pose::Pose,
	/// The same with its feet on the ground, and with everything on top of the
	/// face: how it is drawn.
	shown: pose::Pose,
	shown_before: pose::Pose,
	face: face::Face,
	idle: idle::Idle,
	reactions: reaction::Reactions,
	look: gaze::Look,
	hands: reach::Reaches,
	/// What is irregular about it is drawn from this, unless it is from its
	/// entity.
	seed: Option<u64>,
	feet: feet::Feet,
	holds_feet: bool,
	ground_layers: u32,
	/// Where the last step had the character.
	place: Option<Transform3d>,
	/// The motions asked for that there are none of, to say so once.
	missing: Vec<String>,
	/// Whether it has been said that the face lacks a shape.
	lacks_shape: bool,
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
	people: Vec<Person>,
	dropped: Vec<(Entity, carry::Carried)>,
	ground: ground::Ground,
}

/// A character that is about to be stepped.
#[derive(Clone, Copy, Debug)]
struct Person {
	entity: Entity,
	/// Where it is in the world.
	place: Transform3d,
	/// Whether its [`CharacterController`] stands on something.
	grounded: Option<bool>,
	/// Where what it looks at is in the world.
	target: Option<Vec3>,
	/// Whether a hand of it is on something, or on its way there or back, and
	/// whether there is something in one.
	reaches: bool,
	carries: bool,
	/// Where its palms should be, in the space of its model.
	spots: [Option<hand::Spot>; 2],
}

impl Person {
	/// Where what it looks at is, in the space of its model.
	fn target_in_model(&self) -> Option<Vec3> {
		let target = self.target.filter(|target| target.is_finite())?;
		let away = target - self.place.translation;
		let scale = self.place.scale.abs().max(Vec3::splat(1.0e-3));

		Some(self.place.rotation.conjugate() * away / scale)
	}
}

/// How one foot of a [`Character`] stands.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Footing {
	/// Whether the foot is held to the ground.
	pub planted: bool,
	/// How far any part of its sole has slid over the ground in this contact,
	/// in metres. In the air, how far it slid in the last one.
	pub slide: f32,
}

impl Character {
	/// A character in its model's own pose, that can play any of `motions`.
	#[must_use]
	pub fn new(body: &Arc<Body>, motions: &Arc<Motions>) -> Self {
		let rest = pose::Pose::rest(body);

		Self {
			fits: pose::Fits::new(body, motions),
			body: Arc::clone(body),
			motions: Arc::clone(motions),
			playing: None,
			next: None,
			layers: layer::Layers::default(),
			change: pose::Change::default(),
			now: rest.clone(),
			before: rest.clone(),
			shown: rest.clone(),
			shown_before: rest,
			face: face::Face::default(),
			idle: idle::Idle::default(),
			reactions: reaction::Reactions::default(),
			look: gaze::Look::default(),
			hands: reach::Reaches::default(),
			seed: None,
			feet: feet::Feet::default(),
			holds_feet: true,
			ground_layers: u32::MAX,
			place: None,
			missing: Vec::new(),
			lacks_shape: false,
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
			self.shown.copy_from(&self.now);
			feet::twist(&self.body, &mut self.shown);
			self.shown_before.copy_from(&self.shown);
			self.playing = Some(next.playing);
		}

		self
	}

	/// Whether feet stay where they are put down, on the ground there is. They
	/// do unless this says otherwise, in motions whose clips have labels for
	/// it: see [`Body::find_contacts`].
	#[must_use]
	pub const fn hold_feet(mut self, hold: bool) -> Self {
		self.holds_feet = hold;
		self
	}

	/// Stands only on colliders in one of these
	/// [layers](crate::Collider::layer), instead of on all of them.
	#[must_use]
	pub const fn stand_on(mut self, layers: u32) -> Self {
		self.ground_layers = layers;
		self
	}

	/// Draws what is irregular about the character from `seed`: when it blinks,
	/// shifts its weight, breathes in, and looks where. The same seed gives the
	/// same moments. Without one it is the character's [`Entity`], so no two do
	/// it together.
	#[must_use]
	pub const fn seed(mut self, seed: u64) -> Self {
		self.seed = Some(seed);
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
			self.report_missing(&cue.motion);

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

	/// Lays `motion` over the one that plays, up to `weight`, from 0 to 1, and
	/// keeps it there. It gets there in `seconds`, softly, from wherever it is.
	///
	/// ```
	/// use leptoskit_game::Character;
	///
	/// /// Someone walks with something in front of them.
	/// fn carry(character: &mut Character) {
	/// 	character.play("walk");
	/// 	character.set_layer("carry_right", 1.0, 0.3);
	/// }
	///
	/// /// Before they sit down, or give it away.
	/// fn lower_arm(character: &mut Character) {
	/// 	character.set_layer("carry_right", 0.0, 0.3);
	/// }
	/// ```
	///
	/// It turns only the bones that its clip turns: a bone that rests all through
	/// the clip is left to the motion under it, and so are the hips and the face.
	/// It is always as far through its clip as the motion under it is through its
	/// own, so an arm sways with the steps, and is nearly still over someone who
	/// stands.
	///
	/// Several can be on at once, each until its weight is 0 again. Where two turn
	/// the same bone, the one that came later lies on top. A hand that
	/// [reaches](Self::reach_for) for something, and fingers around what they
	/// [hold](Self::hold), go before all of them.
	///
	/// Asking for the same on every step changes nothing. In 0 seconds it is there
	/// at once, for a weight that the game itself moves from step to step. That
	/// there is no such motion is reported once.
	pub fn set_layer(&mut self, motion: &str, weight: f32, seconds: f32) {
		match self.motions.index(motion) {
			Some(motion) => self.layers.set(motion, weight, seconds),
			None => self.report_missing(motion),
		}
	}

	/// How much of `motion` lies over the one that plays after the last step,
	/// from 0 to 1. See [`Self::set_layer`].
	#[must_use]
	pub fn layer(&self, motion: &str) -> f32 {
		let motion = self.motions.index(motion);
		motion.map_or(0.0, |motion| self.layers.weight(motion))
	}

	/// Takes a shape of the face to `weight`, from 0 to 1, and holds it there.
	/// It gets there in about `seconds`, softly, from wherever it is.
	///
	/// `shape` is the name of a morph target. Models for face capture use the
	/// names of `ARKit`. Whether the model writes a side as `Left` or as `_L`
	/// makes no difference:
	///
	/// ```
	/// use leptoskit_game::Character;
	///
	/// fn smile(character: &mut Character) {
	/// 	for side in ["mouthSmileLeft", "mouthSmileRight"] {
	/// 		character.set_face(side, 0.25, 0.5);
	/// 	}
	/// }
	/// ```
	///
	/// It goes on top of what the motion does with that shape, and a weight of
	/// 0 leaves it to the motion again. Asking for the same on every step
	/// changes nothing, and asking for something else on every step follows it,
	/// `seconds` behind. What the face never does, it does not do for this
	/// either: see [`BodyNames::caps`]. That the model has no such shape is
	/// reported once.
	pub fn set_face(&mut self, shape: &str, weight: f32, seconds: f32) {
		match self.body.shape_named(shape) {
			Some(shape) => self.face.set(shape, weight, seconds),
			None => self.report_no_shape(shape),
		}
	}

	/// The weight of a shape of the face after the last step, with the motion,
	/// [`Self::set_face`], blinking, and the caps all in it. `None` when the model has no
	/// such shape.
	#[must_use]
	pub fn face(&self, shape: &str) -> Option<f32> {
		let shape = self.body.shape_named(shape)?;
		Some(self.shown.face[shape])
	}

	/// Says `speech` from its beginning: the lips, the jaw, and the brows go along
	/// with it from the next step on. Start the sound in the same step.
	///
	/// ```
	/// use std::sync::Arc;
	///
	/// use leptoskit_game::Character;
	/// use leptoskit_game::Speech;
	///
	/// fn greet(character: &mut Character, line: &Arc<Speech>) {
	/// 	// Not over what they are saying already.
	/// 	if character.saying().is_none() {
	/// 		character.say(line);
	/// 	}
	/// }
	/// ```
	///
	/// It goes on top of the face that the motion and [`Self::set_face`] give, so
	/// people can smile while they talk. Somebody who says something else already
	/// is interrupted. The model needs the mouth shapes of `ARKit`, `jawOpen`
	/// first of all. That it has none is reported once.
	pub fn say(&mut self, speech: &Arc<Speech>) {
		self.say_from(speech, 0.0);
	}

	/// Says `speech` as it is at this many `seconds` of the recording.
	///
	/// Speech otherwise runs on the clock of the game. A sound may not: it can
	/// begin late, stop to load, or play slower. Then call this on every step with
	/// where the sound is, and the lips stay with it.
	pub fn say_from(&mut self, speech: &Arc<Speech>, seconds: f32) {
		if self.body.lips.can_speak() {
			self.face.voice.say(Some((speech, seconds)));
		} else {
			self.report_no_shape("jawOpen");
		}
	}

	/// Says no more. The mouth shuts softly. It does so by itself at the end of a
	/// line.
	pub fn hush(&mut self) {
		self.face.voice.say(None);
	}

	/// The second of the recording at which somebody is who says something.
	#[must_use]
	pub fn saying(&self) -> Option<f32> {
		self.face.voice.second()
	}

	/// Whether the character blinks. It does unless this says otherwise, when
	/// its model has the shapes `eyeBlinkLeft` and `eyeBlinkRight`.
	pub fn set_blinking(&mut self, blinks: bool) {
		self.face.blink(blinks);
	}

	/// How much the character moves by itself while it stands. It shifts its
	/// weight from one leg to the other, breathes, and looks about, so that
	/// nobody stands like a statue. 1 is what it does unless this says
	/// otherwise, less is calmer, and 0 is not at all: for a guard at attention,
	/// or for the dead. More than 2 is as much as 2.
	///
	/// Its feet stay where they are. What the motion moves much itself is left
	/// to it, and all of this is gone soon after a motion that goes somewhere
	/// begins.
	pub const fn set_idle_motion(&mut self, strength: f32) {
		self.idle.set(strength);
	}

	/// Layers a procedural physical [`Reaction`] — a stumble, shove, or hit
	/// sting — over whatever motion plays without interrupting or replacing it.
	///
	/// The body gives way along the reaction's direction across whatever hips,
	/// spine, shoulders, head, and arms the skeleton has, and recovers smoothly
	/// on critically-damped springs. Zero, negative, or non-finite inputs are
	/// ignored safely.
	pub fn react(&mut self, reaction: Reaction) {
		self.reactions.push(reaction);
	}

	/// Stumbles toward `direction` (world space) with `intensity` in `0..=1`,
	/// such as when tripping or brushing an obstacle. Shorthand for
	/// [`Self::react`] with [`Reaction::stumble`].
	pub fn stumble(&mut self, direction: Vec3, intensity: f32) {
		self.react(Reaction::stumble(direction, intensity));
	}

	/// Recoils from a shove pushing toward `direction` (world space) with
	/// `intensity` in `0..=1`. Shorthand for [`Self::react`] with
	/// [`Reaction::shove`].
	pub fn shove(&mut self, direction: Vec3, intensity: f32) {
		self.react(Reaction::shove(direction, intensity));
	}

	/// Flinches sharply from a strike pushing toward `direction` (world space)
	/// with `intensity` in `0..=1`. Shorthand for [`Self::react`] with
	/// [`Reaction::sting`].
	pub fn flinch(&mut self, direction: Vec3, intensity: f32) {
		self.react(Reaction::sting(direction, intensity));
	}

	/// How strongly the character is currently displaced by a physical
	/// [`Reaction`] after the last step, from `0` at rest to `1`.
	#[must_use]
	pub const fn reaction_weight(&self) -> f32 {
		self.reactions.weight()
	}

	/// Read-only state of the character's active physical reaction after the
	/// last step: weight, strongest active [`ReactionKind`], and whether it is
	/// still recovering.
	#[must_use]
	pub const fn reaction(&self) -> ReactionState {
		self.reactions.state()
	}

	/// Looks at `gaze`: a point in the world, an [`Entity`], or a [`Gaze`] that
	/// says more. The eyes get there first, then the head, and then the chest,
	/// each as far as it turns. The eyes stay on the target when it moves, and
	/// when the character does.
	///
	/// It lasts until [`Self::look_freely`], or until there is something else to
	/// look at. It begins, changes, and ends softly by itself, so say it once, or
	/// on every step for a point that moves. Someone whose eyes go far blinks on
	/// the way. What is behind them, or gone, they do not look at until they can.
	///
	/// It goes on top of the motion, whatever that is. A model without the
	/// [head](BodyNames::head) cannot look. That is reported once for each look.
	pub fn look_at(&mut self, gaze: impl Into<Gaze>) {
		if self.body.sight.is_none() && self.look.gaze.is_none() {
			log::warn!(
				target: leptoskit_log::target::GPU,
				"the character has no head to look with; see BodyNames::head"
			);
		}

		self.look.gaze = Some(gaze.into());
	}

	/// Looks wherever the motion does again.
	pub fn look_freely(&mut self) {
		self.look.gaze = None;
	}

	/// Brings a hand onto something and keeps it there: a point in the world, an
	/// [`Entity`], or a [`Touch`] that says more. The hand sets out from wherever
	/// the motion has it, comes down softly, and stays on what moves.
	///
	/// It lasts until [`Self::let_go`], or until the hand is told to reach for
	/// something else. Say it once, or on every step for a point that moves.
	/// Something that jumps is reached for anew.
	///
	/// It goes on top of the motion, whatever that is, and moves only what it has
	/// to: the arm first, and the collarbone and the chest when that is too short.
	/// The hips and the feet stay where they are, and nothing stretches.
	/// [`Self::hand`] says whether the hand is there, or how far off.
	///
	/// While a hand is on something, the chest is the hand's: who looks at
	/// something as well does it with their head and their eyes. An arm goes
	/// straight to its place, and does not see what is in between.
	///
	/// A model without the [arm](BodyNames::arms) cannot do this. That is reported
	/// once for each reach.
	pub fn reach_for(&mut self, hand: Hand, touch: impl Into<Touch>) {
		let touch = touch.into();
		let is_in_it = touch.thing().is_some() && touch.thing() == self.held(hand);

		if self.has_arm(hand) && !is_in_it {
			self.hands.hand_mut(hand).reach_for(touch);
		}
	}

	/// Takes something into a hand, and keeps it there: an [`Entity`], or a
	/// [`Touch`] on one that says how the hand lies on it. The thing goes wherever
	/// the hand does, in the same step.
	///
	/// ```
	/// use glam::Vec3;
	/// use leptoskit_game::Character;
	/// use leptoskit_game::Entity;
	/// use leptoskit_game::Hand;
	/// use leptoskit_game::Reach;
	/// use leptoskit_game::Touch;
	///
	/// /// Picks up a fruit that is 5 cm high: call it in every step.
	/// fn pick_up(boy: &mut Character, fruit: Entity) {
	/// 	let touch = Touch::at(fruit).facing(Vec3::Y).grip(0.025);
	///
	/// 	if boy.hand(Hand::Right) == Reach::There {
	/// 		boy.hold(Hand::Right, touch);
	/// 	} else {
	/// 		boy.reach_for(Hand::Right, touch);
	/// 	}
	/// }
	/// ```
	///
	/// It is the same touch as for [`Self::reach_for`]. What it doesn't say about
	/// how the thing is turned stays as it is at that moment. Whatever is
	/// different in the hand then is soon gone. A hand that was reaching goes back
	/// to the motion with it, and one that is told to reach for something else
	/// brings it there.
	///
	/// It lasts until [`Self::let_go`], until the hand is told to hold something
	/// else, or until another hand takes the thing. Then it goes on as fast as the
	/// hand did, if it has a [`RigidBody`](crate::RigidBody). While it is held,
	/// neither gravity nor anything else moves it, and nobody bumps into its
	/// [`Collider`](crate::Collider).
	pub fn hold(&mut self, hand: Hand, touch: impl Into<Touch>) {
		let touch = touch.into();

		let Some(thing) = touch.thing() else {
			log::warn!(
				target: leptoskit_log::target::GPU,
				"a hand can only hold an entity, or a part of one, and not {touch:?}"
			);

			return;
		};

		if self.has_arm(hand) {
			self.hands.hand_mut(hand).hold(thing, touch);
		}
	}

	/// What a hand [holds](Self::hold). `None` once it is gone, or somebody else
	/// has it.
	#[must_use]
	pub fn held(&self, hand: Hand) -> Option<Entity> {
		self.hands.held(hand)
	}

	/// Leaves a hand to the motion again. It goes back softly. What it
	/// [holds](Self::hold) it lets go of, as fast as the hand is at that moment:
	/// that puts something down as well as it throws it.
	pub fn let_go(&mut self, hand: Hand) {
		self.hands.hand_mut(hand).let_go();
	}

	/// Whether there is an arm for `hand`, and says so if there is none.
	fn has_arm(&self, hand: Hand) -> bool {
		let arms = self.body.arms.as_ref();
		let has = arms.is_some_and(|arms| arms.pair[hand as usize].is_some());

		if !has {
			log::warn!(
				target: leptoskit_log::target::GPU,
				"the character has no {hand:?} arm to reach with; see BodyNames::arms"
			);
		}

		has
	}

	/// Where a hand is after the last step, in its own space.
	fn hand_in_model(&self, hand: Hand) -> Option<arm::Held> {
		let arm = self.body.arms.as_ref()?.pair[hand as usize].as_ref()?;
		Some(arm::Limb::read(&self.body, arm, &self.shown).hand)
	}

	/// How a hand is doing with what it was told to [reach for](Self::reach_for),
	/// after the last step.
	#[must_use]
	pub const fn hand(&self, hand: Hand) -> Reach {
		self.hands.state(hand)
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
			.shown
			.bone_to_model(&self.body, bone)
			.to_scale_rotation_translation();

		Some(Transform3d {
			translation,
			rotation,
			scale,
		})
	}

	/// The place between its eyes after the last step, in its own space.
	fn between_eyes(&self) -> Option<Vec3> {
		let sight = self.body.sight.as_ref()?;
		Some(sight.between_eyes(&self.body, &self.shown))
	}

	/// How the left foot stands after the last step, then the right one. `None`
	/// for a body without legs.
	#[must_use]
	pub fn feet(&self) -> Option<[Footing; 2]> {
		self.body.legs.as_ref().map(|_| {
			self.feet.pair().map(|foot| Footing {
				planted: foot.is_held(),
				slide: foot.slide(),
			})
		})
	}

	fn current(&self) -> Option<Playing> {
		self.next.map(|next| next.playing).or(self.playing)
	}

	fn report_missing(&mut self, name: &str) {
		if self.missing.iter().any(|missing| missing == name) {
			return;
		}

		log::warn!(
			target: leptoskit_log::target::GPU,
			"the character has no motion named {name:?}; it has {:?}",
			self.motions.names().collect::<Vec<_>>()
		);
		self.missing.push(name.to_owned());
	}

	fn report_no_shape(&mut self, name: &str) {
		if self.lacks_shape {
			return;
		}

		let shapes = self.body.shapes.iter();
		log::warn!(
			target: leptoskit_log::target::GPU,
			"the character's face has no shape named {name:?}; it has {:?}",
			shapes.map(|shape| &shape.name).collect::<Vec<_>>()
		);
		self.lacks_shape = true;
	}

	/// Moves on by one fixed step of `seconds`, at the end of which the
	/// character is where `person` says.
	fn step(&mut self, person: &Person, seconds: f32, scratch: &mut Scratch) {
		let before = self.place.replace(person.place);
		let moved = before.and_then(|before| movement(&before, &person.place));

		if moved.is_none() {
			self.feet.lift_off();
		}

		let seed = self.seed.unwrap_or_else(|| person.entity.to_bits());
		let passed = self.play_on(moved, seconds, scratch);
		std::mem::swap(&mut self.shown_before, &mut self.shown);
		self.shown.copy_from(&self.now);
		let room = self.idle_room(person);
		self.idle
			.step(seconds, seed, room, &self.body, &mut self.shown);
		self.reactions.step(
			seconds,
			&person.place,
			person.grounded,
			&self.body,
			&mut self.shown,
		);
		self.stand(person, passed, seconds, &mut scratch.ground);

		let reach = reach::Moment {
			seconds,
			place: &person.place,
			before: before.filter(|_| moved.is_some()),
			spots: person.spots,
			last: &self.shown_before,
		};
		let arms = self.body.arms.as_ref().filter(|_| self.hands.is_busy());
		let leans = arms.is_some_and(|arms| {
			let arms = (&*self.body, arms);
			self.hands.lean(&reach, arms, &mut self.shown)
		});

		if let Some(sight) = &self.body.sight {
			let moment = gaze::Moment {
				seconds,
				seed,
				target: person.target_in_model(),
				walks: self
					.playing
					.is_some_and(|playing| self.motions.baked[playing.motion].travels),
				leans,
			};

			if self
				.look
				.step(&moment, (&self.body, sight), &mut self.shown)
			{
				self.face.blink_now();
			}

			sight.move_lids(&self.body, &mut self.shown);
		}

		if let Some(arms) = arms {
			let arms = (&*self.body, arms);
			self.hands.place(&reach, arms, &mut self.shown);
			feet::twist(&self.body, &mut self.shown);
		}

		self.face.step(
			seconds,
			seed,
			(&self.body.lids, &self.body.lips, &self.body.caps),
			&mut self.shown.face,
		);
	}

	/// Moves the motion on by `seconds` and gives how many of its own seconds
	/// that was, for a character that `moved` meanwhile.
	fn play_on(&mut self, moved: Option<Stride>, seconds: f32, scratch: &mut Scratch) -> f32 {
		let Some(from) = self.current() else {
			return 0.0;
		};
		let next = self.next.take();
		let motion = &self.motions.baked[from.motion];
		let rate = rate(motion, from.time, seconds, self.body.leg_length, moved);
		let passed = seconds * from.speed * rate;
		let to = Playing {
			time: motion.wrap(from.time + passed),
			..from
		};
		let fades = next.is_some_and(|next| next.fade > 0.0);

		if fades {
			self.sample(from, &mut scratch.from);
		}

		self.layers.step(seconds);
		self.sample(to, &mut scratch.to);
		self.playing = Some(to);

		if let Some(next) = next {
			if fades {
				self.change.begin(
					next.fade,
					seconds,
					self.body.leg_length,
					(&self.before, &self.now),
					(&scratch.from, &scratch.to),
				);
			} else {
				self.change.stop();
				self.feet.lift_off();
			}
		}

		std::mem::swap(&mut self.before, &mut self.now);
		self.now.copy_from(&scratch.to);
		self.change.apply(seconds, &mut self.now);

		passed
	}

	/// Puts `pose` where the motion that is `playing` has the body, with every
	/// layer over it.
	fn sample(&self, playing: Playing, pose: &mut pose::Pose) {
		let Playing { motion, time, .. } = playing;
		let motion = &self.motions.baked[motion];
		pose.sample(&self.body, motion, &self.fits, time);
		let phase = time / motion.duration();
		let own = (&*self.body, &*self.motions, &self.fits);
		self.layers.lay(phase, own, pose);
	}

	/// What there is room for of what someone who stands does by themselves.
	fn idle_room(&self, person: &Person) -> idle::Room {
		let stands = person.grounded != Some(false);
		let motion = self
			.playing
			.map(|playing| &self.motions.baked[playing.motion]);

		let room = match motion {
			Some(motion) if motion.travels || !stands => idle::Room::default(),
			Some(motion) => motion.room,
			None => idle::Room::ALL,
		};

		room.while_looking(self.look.weight())
	}

	/// Puts the feet of the pose that shows on the ground, `passed` of the
	/// motion's own seconds after the last step.
	fn stand(&mut self, person: &Person, passed: f32, seconds: f32, ground: &mut ground::Ground) {
		if let (Some(legs), Some(playing)) = (&self.body.legs, self.playing) {
			let motion = &self.motions.baked[playing.motion];
			let place = &person.place;
			let reach = self.body.leg_length * place.scale.max_element() * GROUND_REACH;
			let has_ground =
				self.holds_feet && ground.approach(place.translation, reach, self.ground_layers);
			let plan = |steps: &steps::Steps| tread::Plan {
				contact: steps.at(playing.time),
				landing: steps
					.next(playing.time)
					.filter(|_| passed >= 0.0)
					.map(|landing| motion.landing(playing.time, landing, &self.body, place)),
			};
			let tread = tread::Tread {
				body: &self.body,
				legs,
				place,
				plans: motion.steps.as_ref().map(|feet| feet.each_ref().map(plan)),
				passed,
				changing: self.change.left(),
				travels: motion.travels,
				seconds,
				grounded: person.grounded,
				ground,
				has_ground,
				holds: self.holds_feet,
			};

			self.feet.step(&tread, &mut self.shown);
		}

		feet::twist(&self.body, &mut self.shown);
	}

	/// The weight of the shape at `index` in [`Body::shapes`], `mix` of the way
	/// from the step before last to the last.
	#[cfg_attr(all(target_arch = "wasm32", not(feature = "web")), allow(dead_code))]
	fn shape(&self, index: usize, mix: f32) -> f32 {
		self.mixed(mix).shape(index)
	}

	#[cfg_attr(all(target_arch = "wasm32", not(feature = "web")), allow(dead_code))]
	const fn mixed(&self, mix: f32) -> pose::Mixed<'_> {
		pose::Mixed {
			from: &self.shown_before,
			to: &self.shown,
			mix,
		}
	}

	/// Where each part of the model in `level` sits, `mix` of the way from the
	/// step before last to the last.
	#[cfg_attr(all(target_arch = "wasm32", not(feature = "web")), allow(dead_code))]
	fn parts(&self, level: usize, mix: f32) -> impl Iterator<Item = (usize, PartPose)> {
		let mixed = self.mixed(mix);

		self.body
			.bones
			.iter()
			.enumerate()
			.filter_map(move |(index, bone)| {
				let part = self.body.part_in(level, index)?;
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

				Some((part, place))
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
	let mut people = std::mem::take(&mut scratch.people);
	let mut holds_feet = false;
	world.for_each_read::<(Entity, &Character)>(|(entity, character)| {
		holds_feet |= character.holds_feet;
		people.push(Person {
			entity,
			place: place_in_world(world, entity),
			grounded: is_grounded(world, entity),
			target: character
				.look
				.gaze
				.as_ref()
				.and_then(|gaze| gaze.find(world)),
			reaches: character.hands.is_reaching(),
			carries: character.hands.is_carrying(),
			spots: [None; 2],
		});
	});

	if holds_feet {
		scratch.ground.survey(world);
	}

	for person in people.iter().filter(|person| !person.reaches) {
		step_person(world, person, seconds, scratch);
	}

	// Who puts a hand on somebody steps after them, or on what they carry.
	for person in people.iter_mut().filter(|person| person.reaches) {
		if let Some(character) = world.get_component::<Character>(person.entity) {
			person.spots = character.hands.find(world, &person.place);
		}

		step_person(world, person, seconds, scratch);
	}

	carry::drop_all(world, seconds, &mut scratch.dropped);
	people.clear();

	if holds_feet {
		scratch.ground.leave(world);
	}

	scratch.people = people;
}

/// Steps one of them, and what is in their hands.
fn step_person(world: &mut World, person: &Person, seconds: f32, scratch: &mut Scratch) {
	if let Some(character) = world.get_component_mut::<Character>(person.entity) {
		character.step(person, seconds, scratch);
	}

	if person.carries {
		carry::bring(world, person, seconds);
	}
}

/// Whether the controller that carries `entity`, its own or that of something
/// it hangs from, stands on the ground.
fn is_grounded(world: &World, entity: Entity) -> Option<bool> {
	ancestors(world, entity)
		.find_map(|entity| world.get_component::<CharacterController>(entity))
		.map(|controller| controller.grounded)
}

/// `entity`, what it hangs from, and so on up.
fn ancestors(world: &World, entity: Entity) -> impl Iterator<Item = Entity> {
	std::iter::successors(Some(entity), |entity| {
		let parent = world.get_component::<Parent>(*entity)?.0;
		world.is_alive(parent).then_some(parent)
	})
	.take(MAX_PARENTS)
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

	for parent in ancestors(world, entity).skip(1) {
		let above = local(parent);
		place = Transform3d {
			translation: above.translation + above.rotation * (place.translation * above.scale),
			rotation: (above.rotation * place.rotation).normalize(),
			scale: above.scale * place.scale,
		};
	}

	place
}
