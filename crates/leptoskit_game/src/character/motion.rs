//! Motions: stretches of a model's clips, made ready to play on any body.

use std::borrow::Cow;
use std::ops::AddAssign;
use std::ops::Mul;
use std::ops::Sub;

use glam::Mat4;
use glam::Quat;
use glam::Vec2;
use glam::Vec3;
use leptoskit_3d::ClipLabel;
use leptoskit_3d::PartPose;

use super::blend::between;
use super::blend::rotation;
use super::blend::turn_between;
use super::body::Body;
use super::body::Bone;
use super::idle::Room;
use super::labels::CONTACTS;
use super::pose::Pose;
use super::steps::Landing;
use super::steps::Steps;
use crate::Error;
use crate::hierarchy::Transform3d;

/// Frames a second a motion is stored at, the rate of captured clips.
const RATE: f32 = 30.0;
/// The longest motion, so that a mistyped time does not fill the memory.
const MAX_FRAMES: usize = 30 * 600;
/// Seconds of smoothing that turn the hips' path into the body's.
const PATH_SMOOTHING: f32 = 0.2;
/// The same for which way the body faces, shorter so that a turn stays crisp.
const HEADING_SMOOTHING: f32 = 0.1;
/// A loop that gets no further than this share of a leg, or this many radians
/// round, stays in place.
const IN_PLACE: f32 = 0.1;
/// A bone that turns no further than this through a whole motion is still, and
/// so is a shape of the face whose weight is never further from its rest.
const STILL: f32 = 1.0e-4;

/// A stretch of one of a model's clips, and how it plays.
///
/// ```
/// use leptoskit_game::Motion;
///
/// // One take holds everything the performer did. The walk is one full cycle
/// // of it, from one left heel to the next.
/// let walk = Motion::new("walk").clip("Take 12").between(4.8, 6.2);
/// let stop = Motion::new("stop").clip("Take 12").between(6.2, 7.4).once();
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct Motion {
	name: Cow<'static, str>,
	clip: Option<Cow<'static, str>>,
	between: Option<(f32, f32)>,
	once: bool,
	timed: bool,
	anchored: bool,
	covers: Option<f32>,
}

impl Motion {
	/// The whole of the clip called `name`, looping.
	#[must_use]
	pub fn new(name: impl Into<Cow<'static, str>>) -> Self {
		Self {
			name: name.into(),
			clip: None,
			between: None,
			once: false,
			timed: false,
			anchored: false,
			covers: None,
		}
	}

	/// Takes the motion from the clip called `clip` instead of one with the
	/// motion's own name.
	#[must_use]
	pub fn clip(mut self, clip: impl Into<Cow<'static, str>>) -> Self {
		self.clip = Some(clip.into());
		self
	}

	/// Uses the part of the clip from `start` to `end`, in seconds.
	#[must_use]
	pub const fn between(mut self, start: f32, end: f32) -> Self {
		self.between = Some((start, end));
		self
	}

	/// Plays once and holds its last pose. Otherwise it loops, and what is
	/// left between its last pose and its first is spread along it.
	#[must_use]
	pub const fn once(mut self) -> Self {
		self.once = true;
		self
	}

	/// Runs on the clock even though it travels, as a fall or a dive does.
	/// Otherwise a motion that travels advances by how far the character does.
	#[must_use]
	pub const fn timed(mut self) -> Self {
		self.timed = true;
		self
	}

	/// Keeps the body where the clip has it in the space of the model, for someone
	/// who sits on a bench or holds a tool that is in the same file. Otherwise
	/// the hips come over the character's place and face ahead, wherever the
	/// performer was.
	///
	/// A clip that does not move the hips is anchored by itself.
	#[must_use]
	pub const fn anchored(mut self) -> Self {
		self.anchored = true;
		self
	}

	/// Says how many metres forward the motion covers on the model it comes
	/// from, for a clip that walks on the spot.
	#[must_use]
	pub const fn covers(mut self, metres: f32) -> Self {
		self.covers = Some(metres);
		self
	}
}

/// How far a character goes over the ground in some time, in its own space:
/// `+Z` ahead, `+X` to its left.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stride {
	/// Metres moved, level with the ground.
	pub travel: Vec3,
	/// Radians turned about `+Y`, to its left.
	pub turn: f32,
}

impl Stride {
	/// The character's place after this stride from `place`.
	#[must_use]
	pub fn from_place(self, place: &Transform3d) -> Transform3d {
		Transform3d {
			translation: place.translation + place.rotation * (self.travel * place.scale),
			rotation: (place.rotation * Quat::from_rotation_y(self.turn)).normalize(),
			scale: place.scale,
		}
	}

	pub(super) fn scaled(self, travel: f32) -> Self {
		Self {
			travel: self.travel * travel,
			turn: self.turn,
		}
	}
}

/// Where one bone's turns are in a [`Baked`] motion.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Track {
	/// The model the clip is in has no such bone.
	Absent,
	/// The clip leaves the bone at rest, at this place in [`Baked::still`].
	Rest(usize),
	/// The bone keeps one turn throughout, at this place in
	/// [`Baked::still`].
	Still(usize),
	/// The bone's column in [`Baked::turns`].
	Moving(usize),
}

/// The body's own path along a motion: where it stands and which way it
/// faces, in leg lengths and radians.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Place {
	at: Vec2,
	heading: f32,
}

/// A motion ready to play. Lengths are in leg lengths, so it fits any body.
#[derive(Debug)]
pub(super) struct Baked {
	pub name: String,
	pub looped: bool,
	/// Whether it advances by distance.
	pub travels: bool,
	/// Seconds from one frame to the next.
	step: f32,
	/// The hips' place on the body's path at each frame: sideways, height above
	/// their rest, and ahead.
	hips: Vec<Vec3>,
	/// The hips' turn, away from the way the body faces, at each frame.
	hips_turns: Vec<Quat>,
	path: Vec<Place>,
	/// What a looping motion covers in a second, always the same.
	pace: Option<Stride>,
	/// By the bone's index in [`Motions::bones`].
	tracks: Vec<Track>,
	still: Vec<Quat>,
	/// Every moving bone's turn at each frame, frame after frame.
	turns: Vec<Quat>,
	columns: usize,
	/// By the shape's index in [`Motions::shapes`], its weight at each frame.
	/// `None` for one the clip leaves alone.
	face: Vec<Option<Vec<f32>>>,
	/// When each foot is on the ground, `None` when the clip does not say.
	pub steps: Option<[Steps; 2]>,
	/// What it leaves to someone who stands to do by themselves.
	pub room: Room,
}

/// Two neighbouring frames and how far it is from one to the other.
#[derive(Clone, Copy, Debug)]
pub(super) struct Moment {
	frame: usize,
	mix: f32,
}

impl Baked {
	pub fn duration(&self) -> f32 {
		self.step * (self.path.len() - 1) as f32
	}

	/// Where `time` is once the motion has looped or stopped at its end.
	pub fn wrap(&self, time: f32) -> f32 {
		if self.looped {
			time.rem_euclid(self.duration())
		} else {
			time.clamp(0.0, self.duration())
		}
	}

	pub fn moment(&self, time: f32) -> Moment {
		let at = self.wrap(time) / self.step;
		let frame = (at as usize).min(self.path.len() - 2);
		Moment {
			frame,
			mix: (at - frame as f32).clamp(0.0, 1.0),
		}
	}

	/// The hips' place, in leg lengths, and their turn.
	pub fn hips(&self, at: Moment) -> (Vec3, Quat) {
		let Moment { frame, mix } = at;

		(
			self.hips[frame].lerp(self.hips[frame + 1], mix),
			between(self.hips_turns[frame], self.hips_turns[frame + 1], mix),
		)
	}

	/// The turn of the bone at `index` in [`Motions::bones`], or `None` when
	/// the motion does not have it.
	pub fn turn(&self, at: Moment, index: usize) -> Option<Quat> {
		match *self.tracks.get(index)? {
			Track::Absent => None,
			Track::Rest(index) | Track::Still(index) => Some(self.still[index]),
			Track::Moving(column) => {
				let here = at.frame * self.columns + column;
				Some(between(
					self.turns[here],
					self.turns[here + self.columns],
					at.mix,
				))
			}
		}
	}

	/// The same, or `None` when the clip leaves the bone at rest.
	pub fn own_turn(&self, at: Moment, index: usize) -> Option<Quat> {
		match self.tracks.get(index)? {
			Track::Rest(_) => None,
			_ => self.turn(at, index),
		}
	}

	/// The weight of the shape at `index` in [`Motions::shapes`], or `None` when
	/// the motion does not move it.
	pub fn shape(&self, at: Moment, index: usize) -> Option<f32> {
		let weights = self.face.get(index)?.as_ref()?;
		let (from, to) = (weights[at.frame], weights[at.frame + 1]);
		Some(from + (to - from) * at.mix)
	}

	/// What the motion covers in the `seconds` after `time`, in leg lengths.
	pub fn stride(&self, time: f32, seconds: f32) -> Stride {
		if let Some(pace) = self.pace {
			return Stride {
				travel: pace.travel * seconds,
				turn: pace.turn * seconds,
			};
		}

		let from = self.place(time);
		let to = self.place(time + seconds);
		let ahead = facing(to.at - from.at, -from.heading);

		Stride {
			travel: Vec3::new(ahead.x, 0.0, ahead.y),
			turn: to.heading - from.heading,
		}
	}

	/// Where in the world the ball of a foot comes down, and in how many
	/// seconds of the motion, for a `body` that is at `place` now.
	pub fn landing(
		&self,
		time: f32,
		landing: Landing,
		body: &Body,
		place: &Transform3d,
	) -> (Vec3, f32) {
		let leg = body.leg_length;
		let then = self
			.stride(time, landing.after)
			.scaled(leg)
			.from_place(place);
		let spot = Vec3::new(landing.spot.x, 0.0, landing.spot.y) * leg;

		(
			then.translation + then.rotation * (spot * then.scale),
			landing.after,
		)
	}

	fn place(&self, time: f32) -> Place {
		let Moment { frame, mix } = self.moment(time);
		let (from, to) = (self.path[frame], self.path[frame + 1]);

		Place {
			at: from.at.lerp(to.at, mix),
			heading: from.heading + (to.heading - from.heading) * mix,
		}
	}
}

/// The motions a character can play, by name.
///
/// They come from any number of models, and play on any body whose bones have
/// the same names: a motion stores how each bone turns, and lengths as shares
/// of a leg. Build the set once and share it between characters.
#[derive(Debug, Default)]
pub struct Motions {
	/// Every bone any of the motions moves. The hips are first.
	pub(super) bones: Vec<String>,
	/// Every shape a face has in any of the models they come from.
	pub(super) shapes: Vec<String>,
	pub(super) baked: Vec<Baked>,
}

impl Motions {
	/// A set with no motions in it.
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	/// Every clip in `body`'s model under its own name, looping.
	pub fn from_model(body: &Body) -> Result<Self, Error> {
		let mut motions = Self::new();

		for clip in body.model().clip_names() {
			motions = motions.with(body, &Motion::new(clip.to_owned()))?;
		}

		Ok(motions)
	}

	/// Adds a motion from a clip in `body`'s model, replacing one of the same
	/// name.
	///
	/// Fails when the model has no such clip, or no such stretch of it.
	pub fn with(mut self, body: &Body, motion: &Motion) -> Result<Self, Error> {
		for bone in &body.bones {
			if !self.bones.contains(&bone.name) {
				self.bones.push(bone.name.clone());
			}
		}

		for shape in &body.shapes {
			if !self.shapes.contains(&shape.name) {
				self.shapes.push(shape.name.clone());
			}
		}

		let baked = Take::read(body, motion)?.bake(body, motion, &self);

		match self.index(&baked.name) {
			Some(index) => self.baked[index] = baked,
			None => self.baked.push(baked),
		}

		Ok(self)
	}

	/// The motions' names, in the order they were added.
	pub fn names(&self) -> impl ExactSizeIterator<Item = &str> {
		self.baked.iter().map(|motion| motion.name.as_str())
	}

	/// How many seconds the motion called `name` lasts at its own pace.
	#[must_use]
	pub fn duration(&self, name: &str) -> Option<f32> {
		self.index(name).map(|index| self.baked[index].duration())
	}

	pub(super) fn index(&self, name: &str) -> Option<usize> {
		self.baked.iter().position(|motion| motion.name == name)
	}
}

/// A stretch of a clip as its file has it, frame by frame.
struct Take {
	/// Where in the clip it is, in seconds.
	range: (f32, f32),
	/// Seconds from one frame to the next.
	step: f32,
	frames: Vec<Vec<PartPose>>,
	/// The hips in the model's space, in metres.
	hips: Vec<(Vec3, Quat)>,
	/// The weight of every morph target, frame by frame. Empty when the clip
	/// moves none.
	faces: Vec<Vec<f32>>,
}

impl Take {
	fn read(body: &Body, motion: &Motion) -> Result<Self, Error> {
		let model = body.model();
		let clip = motion.clip.as_ref().unwrap_or(&motion.name);
		let length = model.clip_duration(clip).ok_or_else(|| {
			Error::Character(format!(
				"the model has no clip named {clip:?}; it has {:?}",
				model.clip_names().collect::<Vec<_>>()
			))
		})?;
		let (start, end) = motion.between.unwrap_or((0.0, length));
		let end = end.min(length);

		// Negated so that a time that is not a number is refused too.
		if !(start >= 0.0 && end >= start) || (motion.between.is_some() && end <= start) {
			return Err(Error::Character(format!(
				"{:?} runs from {start} s to {end} s of {clip:?}, which is {length} s long",
				motion.name
			)));
		}

		let frames = (((end - start) * RATE).round() as usize).clamp(1, MAX_FRAMES) + 1;
		// A clip of one pose still has a length, so that time can pass in it.
		let step = ((end - start) / (frames - 1) as f32).max(1.0 / RATE / 4.0);
		let hips_part = body.bones[0].part;
		let above: Vec<usize> = std::iter::successors(Some(hips_part), |part| {
			model.parts().nth(*part).and_then(|part| part.parent)
		})
		.collect();
		let mut take = Self {
			range: (start, end),
			step,
			frames: Vec::with_capacity(frames),
			hips: Vec::with_capacity(frames),
			faces: Vec::new(),
		};

		for frame in 0..frames {
			let time = (start + step * frame as f32).min(end);
			let pose = model.clip_pose(clip, time).unwrap_or_default();
			let to_model = above.iter().fold(Mat4::IDENTITY, |below, part| {
				pose[*part].to_matrix() * below
			});
			let (_, turn, at) = to_model.to_scale_rotation_translation();
			take.hips.push((at, turn.normalize()));
			take.frames.push(pose);
			take.faces.extend(model.clip_weights(clip, time));
		}

		Ok(take)
	}

	fn bake(&self, body: &Body, motion: &Motion, known: &Motions) -> Baked {
		let bones = &known.bones;
		let looped = !motion.once;
		let leg = body.leg_length;
		let (path, mut pace) = if motion.anchored || self.leaves_hips(body) {
			let path = vec![Place::default(); self.hips.len()];
			(path, looped.then(Stride::default))
		} else {
			self.path(body, looped)
		};

		let mut hips = Vec::with_capacity(path.len());
		let mut hips_turns = Vec::with_capacity(path.len());

		for ((at, turn), place) in self.hips.iter().zip(&path) {
			let aside = facing(Vec2::new(at.x, at.z) / leg - place.at, -place.heading);
			hips.push(Vec3::new(aside.x, (at.y - body.hips_at.y) / leg, aside.y));
			hips_turns.push(Quat::from_rotation_y(-place.heading) * *turn);
		}

		if looped {
			close_loop(&mut hips);
			close_turns(&mut hips_turns);
		}

		keep_sign(&mut hips_turns);

		if let Some(metres) = motion.covers {
			let seconds = self.step * (path.len() - 1) as f32;
			pace = Some(Stride {
				travel: Vec3::Z * (metres / leg / seconds),
				turn: 0.0,
			});
		}

		let travels = pace.map_or_else(
			|| {
				let ends = (path[0], path[path.len() - 1]);
				ends.0.at.distance(ends.1.at) > IN_PLACE
					|| (ends.1.heading - ends.0.heading).abs() > IN_PLACE
			},
			|pace| pace != Stride::default(),
		);
		let mut baked = Baked {
			name: motion.name.clone().into_owned(),
			looped,
			travels: travels && !motion.timed,
			step: self.step,
			hips,
			hips_turns,
			path,
			pace,
			tracks: Vec::with_capacity(bones.len()),
			still: Vec::new(),
			turns: Vec::new(),
			columns: 0,
			face: self.bake_face(body, &known.shapes, looped),
			steps: None,
			room: self.room(body),
		};
		self.bake_turns(body, bones, &mut baked);
		baked.steps = self.steps(body, motion, &baked);

		baked
	}

	/// What the clip does not move much itself.
	fn room(&self, body: &Body) -> Room {
		let frames = self.frames.len();
		let most = |values: &dyn Fn(usize) -> f32| (0..frames).map(values).fold(0.0, f32::max);
		let furthest = |spot: &dyn Fn(usize) -> Vec3| {
			let first = spot(0);
			most(&|frame| spot(frame).distance(first))
		};
		let feet = body.legs.iter().flatten().map(|leg| {
			let part = body.bones[leg.foot].part;
			furthest(&|frame| {
				let at = body.part_to_model(&self.frames[frame], part).w_axis;
				at.truncate()
			})
		});
		let way = feet.fold(furthest(&|frame| self.hips[frame].0), f32::max);
		let turns = |bone: usize| {
			let part = body.bones[bone].part;
			let turn = |frame: usize| self.frames[frame][part].rotation.normalize();
			most(&|frame| turn_between(turn(0), turn(frame)).length())
		};
		let shapes = |shape: usize| {
			let shape = &body.shapes[shape];
			let of = |frame: usize| self.faces.get(frame).map(|face| face[shape.targets[0]]);
			most(&|frame| (of(frame).unwrap_or(shape.rest) - shape.rest).abs())
		};

		Room::beside(body, way / body.leg_length, turns, shapes)
	}

	/// When the feet are on the ground, from the labels stored with the clip.
	fn steps(&self, body: &Body, motion: &Motion, baked: &Baked) -> Option<[Steps; 2]> {
		let clip = motion.clip.as_ref().unwrap_or(&motion.name);
		let labels = body.model().clip_labels(clip);
		let is_contact = |label: &ClipLabel| CONTACTS.as_flattened().contains(&&*label.name);
		let legs = body
			.legs
			.as_ref()
			.filter(|_| labels.iter().any(is_contact))?;

		Some([0, 1].map(|side| {
			let toes = body.bones[legs[side].toes].part;
			let spot = |time: f32| {
				let last = self.frames.len() - 1;
				let frame = ((time / self.step).round() as usize).min(last);
				let place = baked.path[frame];
				let ball = body.part_to_model(&self.frames[frame], toes).w_axis;
				let ball = Vec2::new(ball.x, ball.z) / body.leg_length;
				facing(ball - place.at, -place.heading)
			};
			Steps::cut(labels, CONTACTS[side], self.range, baked.looped, spot)
		}))
	}

	fn bake_turns(&self, body: &Body, bones: &[String], baked: &mut Baked) {
		let mut moving: Vec<Vec<Quat>> = Vec::new();

		for name in bones {
			let track = body.bone_named(name).map_or(Track::Absent, |bone| {
				let Bone { part, rest, .. } = body.bones[bone];
				let mut turns: Vec<Quat> = self
					.frames
					.iter()
					.map(|frame| frame[part].rotation.normalize())
					.collect();
				let rests = |frame: &Vec<PartPose>| frame[part].rotation == rest.rotation;

				if baked.looped {
					close_turns(&mut turns);
				}

				keep_sign(&mut turns);
				let first = turns[0];

				if turns
					.iter()
					.all(|turn| turn_between(first, *turn).length() < STILL)
				{
					baked.still.push(first);
					let index = baked.still.len() - 1;

					if self.frames.iter().all(rests) {
						Track::Rest(index)
					} else {
						Track::Still(index)
					}
				} else {
					moving.push(turns);
					Track::Moving(moving.len() - 1)
				}
			});
			baked.tracks.push(track);
		}

		baked.columns = moving.len();
		baked.turns = (0..self.frames.len())
			.flat_map(|frame| moving.iter().map(move |turns| turns[frame]))
			.collect();
	}

	/// What the clip does with each of `shapes`.
	fn bake_face(&self, body: &Body, shapes: &[String], looped: bool) -> Vec<Option<Vec<f32>>> {
		let bake = |name: &String| {
			let shape = &body.shapes[body.shape_named(name)?];
			let moves = |weight: &f32| (weight - shape.rest).abs() > STILL;
			let mut weights = shape
				.targets
				.iter()
				.map(|target| self.faces.iter().map(|face| face[*target]).collect())
				.find(|weights: &Vec<f32>| weights.iter().any(moves))?;

			if looped {
				close_loop(&mut weights);
			}

			Some(weights)
		};

		shapes.iter().map(bake).collect()
	}

	/// Whether the hips stay where the model rests.
	fn leaves_hips(&self, body: &Body) -> bool {
		let rest = Pose::rest(body);

		self.hips.iter().all(|(at, turn)| {
			at.abs_diff_eq(rest.hips, STILL) && turn_between(rest.turns[0], *turn).length() < STILL
		})
	}

	/// Where the body stands and faces at each frame, and for a loop, the even
	/// pace that takes it there.
	///
	/// The hips sway and turn with each step; the body they belong to does
	/// not. What is left over stays with the pose.
	fn path(&self, body: &Body, looped: bool) -> (Vec<Place>, Option<Stride>) {
		let leg = body.leg_length;
		let ahead = body.hips_turn.conjugate() * Vec3::Z;
		let mut headings: Vec<f32> = Vec::with_capacity(self.hips.len());

		for (_, turn) in &self.hips {
			let ahead = *turn * ahead;
			let heading = ahead.x.atan2(ahead.z);
			let before = headings.last().copied().unwrap_or(heading);
			headings.push(before + wrap_angle(heading - before));
		}

		let spots: Vec<Vec2> = self
			.hips
			.iter()
			.map(|(at, _)| Vec2::new(at.x, at.z) / leg)
			.collect();

		if looped {
			let (path, pace) = self.even_path(&spots, &headings);

			return (path, Some(pace));
		}

		let across: Vec<f32> = spots.iter().map(|spot| spot.x).collect();
		let along: Vec<f32> = spots.iter().map(|spot| spot.y).collect();
		let across = smooth(&across, PATH_SMOOTHING / self.step);
		let along = smooth(&along, PATH_SMOOTHING / self.step);
		let headings = smooth(&headings, HEADING_SMOOTHING / self.step);
		let path = across
			.iter()
			.zip(&along)
			.zip(&headings)
			.map(|((x, y), heading)| Place {
				at: Vec2::new(*x, *y),
				heading: *heading,
			})
			.collect();

		(path, None)
	}

	/// A path at one speed and one rate of turn that ends where a loop does.
	fn even_path(&self, spots: &[Vec2], headings: &[f32]) -> (Vec<Place>, Stride) {
		let last = spots.len() - 1;
		let count = spots.len() as f32;
		let way = spots[last] - spots[0];
		let turned = headings[last] - headings[0];
		let stays = way.length() < IN_PLACE && turned.abs() < IN_PLACE;
		let (way, turned) = if stays {
			(Vec2::ZERO, 0.0)
		} else {
			(way, turned)
		};

		let middle = headings.iter().sum::<f32>() / count;
		let heading = |step: f32| middle + turned * (step / last as f32 - 0.5);

		// The velocity, in the body's own space, that gets there while turning.
		let steps = 0..last;
		let mean = steps
			.map(|step| Vec2::from_angle(heading(step as f32 + 0.5)))
			.sum::<Vec2>()
			/ last as f32;
		let ahead = Vec2::new(
			mean.x * way.x - mean.y * way.y,
			mean.y * way.x + mean.x * way.y,
		) / mean.length_squared().max(1.0e-6);

		let mut at = Vec2::ZERO;
		let mut path = Vec::with_capacity(spots.len());

		for step in 0..spots.len() {
			path.push(Place {
				at,
				heading: heading(step as f32),
			});
			at += facing(ahead / last as f32, heading(step as f32 + 0.5));
		}

		let aside = spots
			.iter()
			.zip(&path)
			.map(|(spot, place)| *spot - place.at)
			.sum::<Vec2>()
			/ count;

		for place in &mut path {
			place.at += aside;
		}

		let seconds = self.step * last as f32;
		let pace = Stride {
			travel: Vec3::new(ahead.x, 0.0, ahead.y) / seconds,
			turn: turned / seconds,
		};

		(path, pace)
	}
}

/// `way`, given in the space of something that faces `heading`, over the
/// ground: `x` across and `y` along `Z`.
fn facing(way: Vec2, heading: f32) -> Vec2 {
	let (sine, cosine) = heading.sin_cos();
	Vec2::new(way.x * cosine + way.y * sine, way.y * cosine - way.x * sine)
}

/// The same angle between half a turn left and half a turn right.
pub(super) fn wrap_angle(angle: f32) -> f32 {
	use std::f32::consts::PI;
	use std::f32::consts::TAU;

	(angle + PI).rem_euclid(TAU) - PI
}

/// A Gaussian blur `width` frames wide. Past its ends the path carries on at
/// the speed it had, so a clip that starts in full stride keeps its pace.
fn smooth(values: &[f32], width: f32) -> Vec<f32> {
	let last = values.len() as isize - 1;
	let reach = (width * 3.0).ceil() as isize;
	let value = |index: isize| {
		if index < 0 {
			2.0 * values[0] - values[(-index).min(last) as usize]
		} else if index > last {
			2.0 * values[last as usize] - values[(2 * last - index).max(0) as usize]
		} else {
			values[index as usize]
		}
	};

	let weight = |offset: isize| (-0.5 * (offset as f32 / width).powi(2)).exp();
	let total: f32 = (-reach..=reach).map(weight).sum();

	(0..=last)
		.map(|index| {
			(-reach..=reach)
				.map(|offset| value(index + offset) * weight(offset))
				.sum::<f32>()
				/ total
		})
		.collect()
}

/// Spreads what separates a loop's last frame from its first along it.
fn close_loop<T>(values: &mut [T])
where
	T: Copy + AddAssign + Sub<Output = T> + Mul<f32, Output = T>,
{
	let last = values.len() - 1;
	let gap = values[0] - values[last];

	for (index, value) in values.iter_mut().enumerate() {
		*value += gap * (index as f32 / last as f32);
	}
}

fn close_turns(turns: &mut [Quat]) {
	let last = turns.len() - 1;
	let gap = turn_between(turns[last], turns[0]);

	for (index, turn) in turns.iter_mut().enumerate() {
		*turn = (rotation(gap * (index as f32 / last as f32)) * *turn).normalize();
	}
}

/// Gives neighbouring rotations the same sign, so that blending them goes the
/// short way.
fn keep_sign(turns: &mut [Quat]) {
	for index in 1..turns.len() {
		if turns[index].dot(turns[index - 1]) < 0.0 {
			turns[index] = -turns[index];
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_loop_spreads_its_gap_along_the_way() {
		let mut places = [0.0, 1.0, 2.0, 3.0, 4.0].map(|x| Vec3::new(x, 1.0, 0.0));
		close_loop(&mut places);
		assert_eq!(places, [Vec3::Y; 5]);

		let mut turns = [0.0, 0.1, 0.2].map(Quat::from_rotation_x);
		close_turns(&mut turns);
		assert!(
			turns
				.iter()
				.all(|turn| turn.angle_between(Quat::IDENTITY) < 1.0e-3)
		);
	}
}
