//! How a body stands at one moment, and the change from one motion to another.

use glam::Mat4;
use glam::Quat;
use glam::Vec3;

use super::blend::Fade;
use super::blend::between;
use super::blend::between_by_way_of;
use super::blend::rotation;
use super::blend::settle;
use super::blend::turn_between;
use super::body::Body;
use super::motion::Baked;
use super::motion::Motions;

/// How far a joint may swing on in the direction it was going when a motion
/// changes, in radians. Less makes a leg in full swing brake with a jerk.
const JOINT_CARRY: f32 = 0.5;
/// The same for the hips' place, in leg lengths.
const HIPS_CARRY: f32 = 0.06;

/// Where to find what a body has in a set of [`Motions`].
#[derive(Clone, Debug)]
pub(super) struct Fits {
	/// Each of the body's bones in the motions' own list.
	bones: Vec<Option<usize>>,
	/// The same for the shapes of its face.
	shapes: Vec<Option<usize>>,
}

impl Fits {
	pub fn new(body: &Body, motions: &Motions) -> Self {
		let find = |known: &[String], name: &str| known.iter().position(|known| known == name);
		let shapes = body.shapes.iter();

		Self {
			bones: body
				.bone_names()
				.map(|name| find(&motions.bones, name))
				.collect(),
			shapes: shapes
				.map(|shape| find(&motions.shapes, &shape.name))
				.collect(),
		}
	}
}

/// Every bone's turn, where the hips are, in the space of the model, and the
/// face.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Pose {
	/// The hips' place in metres.
	pub hips: Vec3,
	/// The hips' turn in the model's space, then every other bone's in its
	/// parent's, in the order of [`Body::bones`].
	pub turns: Vec<Quat>,
	/// The weight of each of [`Body::shapes`].
	pub face: Vec<f32>,
}

impl Pose {
	/// How the model is while nothing moves it. It may sit, or lie.
	pub fn rest(body: &Body) -> Self {
		let to_model = body.below_hips.inverse();
		let hips = body.bones[0].rest;
		let mut turns: Vec<Quat> = body.bones.iter().map(|bone| bone.rest.rotation).collect();
		turns[0] = (body.below_turn.conjugate() * hips.rotation).normalize();

		Self {
			hips: to_model.transform_point3(hips.translation),
			turns,
			face: body.shapes.iter().map(|shape| shape.rest).collect(),
		}
	}

	/// How the model was made: upright on the ground, and facing ahead. All
	/// that is known about its shape is measured here.
	pub fn upright(body: &Body) -> Self {
		let mut turns: Vec<Quat> = body.bones.iter().map(|bone| bone.bound).collect();
		turns[0] = body.hips_turn;

		Self {
			hips: body.hips_at,
			turns,
			face: Vec::new(),
		}
	}

	pub fn copy_from(&mut self, other: &Self) {
		self.hips = other.hips;
		self.turns.clear();
		self.turns.extend_from_slice(&other.turns);
		self.face.clear();
		self.face.extend_from_slice(&other.face);
	}

	/// Puts `body` where `motion` has it at `time`.
	pub fn sample(&mut self, body: &Body, motion: &Baked, fits: &Fits, time: f32) {
		let moment = motion.moment(time);
		let (hips, turn) = motion.hips(moment);
		let leg = body.leg_length;
		self.hips = Vec3::new(hips.x * leg, body.hips_at.y + hips.y * leg, hips.z * leg);
		self.turns.clear();
		self.turns.push(turn);

		let bones = body.bones.iter().zip(&fits.bones).skip(1);
		self.turns.extend(bones.map(|(bone, fit)| {
			fit.and_then(|index| motion.turn(moment, index))
				.unwrap_or(bone.rest.rotation)
		}));

		let shapes = body.shapes.iter().zip(&fits.shapes);
		self.face.clear();
		self.face.extend(shapes.map(|(shape, fit)| {
			fit.and_then(|index| motion.shape(moment, index))
				.unwrap_or(shape.rest)
		}));
	}

	/// Turns the bones that the clip of `motion` turns the way it has them at
	/// `time`, `weight` of the way. The hips stay where they are.
	pub fn lay_over(
		&mut self,
		(body, motion, fits): (&Body, &Baked, &Fits),
		time: f32,
		weight: f32,
	) {
		let moment = motion.moment(time);
		let bones = body.bones.iter().zip(&fits.bones);

		for (turn, (bone, fit)) in self.turns.iter_mut().zip(bones).skip(1) {
			if let Some(over) = fit.and_then(|index| motion.own_turn(moment, index)) {
				*turn = between_by_way_of(bone.bound, *turn, over, weight);
			}
		}
	}

	/// How the bone at `index` is turned in the model's space.
	pub fn turn_of(&self, body: &Body, index: usize) -> Quat {
		std::iter::successors(Some(index), |bone| body.bones[*bone].parent)
			.fold(Quat::IDENTITY, |below, bone| self.turns[bone] * below)
			.normalize()
	}

	/// Where the bone at `index` is in the model's space, in metres.
	pub fn place_of(&self, body: &Body, index: usize) -> Vec3 {
		self.bone_to_model(body, index).w_axis.truncate()
	}

	/// The matrix from the bone at `index` to the model's space, in the file's
	/// own units.
	pub fn bone_to_model(&self, body: &Body, index: usize) -> Mat4 {
		let mut to_model = Mat4::IDENTITY;
		let mut bone = Some(index);

		while let Some(index) = bone {
			let here = &body.bones[index];
			let local = if index == 0 {
				Mat4::from_scale_rotation_translation(
					here.rest.scale * body.unit,
					self.turns[0],
					self.hips,
				)
			} else {
				Mat4::from_scale_rotation_translation(
					here.rest.scale,
					self.turns[index],
					here.rest.translation,
				)
			};

			to_model = local * to_model;
			bone = here.parent;
		}

		to_model
	}
}

/// A change of motion under way: how far the body still is from the new one.
#[derive(Clone, Debug, Default)]
pub(super) struct Change {
	/// Seconds since it began, `None` when there is none.
	elapsed: Option<f32>,
	seconds: f32,
	hips: Fade,
	turns: Vec<Fade>,
	/// How far each shape of the face was from the new motion's.
	face: Vec<f32>,
}

impl Change {
	/// Starts a change to a motion that is at `from` now and at `to` a step of
	/// `step` seconds later. The body stands at `now` and stood at `before` a
	/// step ago, and carries on at that speed.
	pub fn begin(
		&mut self,
		seconds: f32,
		step: f32,
		leg: f32,
		(before, now): (&Pose, &Pose),
		(from, to): (&Pose, &Pose),
	) {
		self.elapsed = Some(0.0);
		self.seconds = seconds;
		let ahead = now.hips + (now.hips - before.hips);
		let offset = now.hips - from.hips;
		let velocity = ((ahead - to.hips) - offset) / step;
		self.hips = Fade::new(offset, velocity, seconds, HIPS_CARRY * leg);

		let shown = before.turns.iter().zip(&now.turns);
		let motion = from.turns.iter().zip(&to.turns);
		self.turns.clear();
		self.turns
			.extend(shown.zip(motion).map(|((before, now), (from, to))| {
				let ahead = *now * before.conjugate() * *now;
				let offset = turn_between(*from, *now);
				let moved = turn_between(*to, ahead) - offset;
				let velocity = without_spin(moved) / step;

				Fade::new(offset, velocity, seconds, JOINT_CARRY)
			}));

		let faces = now.face.iter().zip(&from.face);
		self.face.clear();
		self.face.extend(faces.map(|(now, from)| now - from));
	}

	/// Seconds until it is over.
	pub fn left(&self) -> f32 {
		self.elapsed
			.map_or(0.0, |elapsed| (self.seconds - elapsed).max(0.0))
	}

	/// Ends the change where the new motion is.
	pub const fn stop(&mut self) {
		self.elapsed = None;
	}

	/// Adds what is left of the change to `pose`, `step` seconds further on.
	pub fn apply(&mut self, step: f32, pose: &mut Pose) {
		let Some(elapsed) = self.elapsed.map(|elapsed| elapsed + step) else {
			return;
		};

		if elapsed >= self.seconds {
			self.elapsed = None;

			return;
		}

		self.elapsed = Some(elapsed);
		pose.hips += self.hips.at(elapsed, self.seconds);

		for (turn, fade) in pose.turns.iter_mut().zip(&self.turns) {
			*turn = (rotation(fade.at(elapsed, self.seconds)) * *turn).normalize();
		}

		let left = settle(elapsed / self.seconds);

		for (weight, offset) in pose.face.iter_mut().zip(&self.face) {
			*weight += offset * left;
		}
	}
}

/// How far a turn `moved` in a step, or nothing when it went by about a whole
/// one: then the short way round flipped, which says nothing about the speed.
fn without_spin(moved: Vec3) -> Vec3 {
	if moved.length() < std::f32::consts::PI {
		moved
	} else {
		Vec3::ZERO
	}
}

/// `from` and `to` mixed, for the picture between two fixed steps.
pub(super) struct Mixed<'a> {
	pub from: &'a Pose,
	pub to: &'a Pose,
	pub mix: f32,
}

impl Mixed<'_> {
	pub fn hips(&self) -> Vec3 {
		self.from.hips.lerp(self.to.hips, self.mix)
	}

	pub fn turn(&self, index: usize) -> Quat {
		between(self.from.turns[index], self.to.turns[index], self.mix)
	}

	pub fn shape(&self, index: usize) -> f32 {
		let (from, to) = (self.from.face[index], self.to.face[index]);
		from + (to - from) * self.mix
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	const STEP: f32 = 1.0 / 60.0;

	fn pose(hips: f32, turn: f32) -> Pose {
		Pose {
			hips: Vec3::X * hips,
			turns: vec![Quat::from_rotation_y(turn)],
			face: Vec::new(),
		}
	}

	/// How the body stands `steps` after a change of 0.4 s from one pose, that
	/// it was moving through, to a motion that is moving too.
	fn changed(shown: [&Pose; 2], motion: [&Pose; 2], steps: usize) -> Pose {
		let mut change = Change::default();
		change.begin(0.4, STEP, 1.0, (shown[0], shown[1]), (motion[0], motion[1]));
		let mut now = motion[1].clone();

		for _ in 1..steps {
			change.apply(STEP, &mut now.clone());
		}

		change.apply(STEP, &mut now);

		now
	}

	#[test]
	fn a_change_carries_on_where_the_body_was_going() {
		let shown = [&pose(0.10, 0.30), &pose(0.103, 0.32)];
		let motion = [&pose(0.0, 0.0), &pose(0.001, -0.01)];
		let next = changed(shown, motion, 1);
		assert!((next.hips.x - 0.106).abs() < 3.0e-4, "{}", next.hips);
		let (_, turn) = next.turns[0].to_axis_angle();
		assert!((turn - 0.34).abs() < 2.0e-3, "{turn}");
	}

	#[test]
	fn a_change_ends_at_the_new_motion() {
		let shown = [&pose(0.10, 0.30), &pose(0.103, 0.32)];
		let motion = [&pose(0.0, 0.0), &pose(0.001, -0.01)];
		assert_eq!(&changed(shown, motion, 25), motion[1]);
	}

	#[test]
	fn a_change_of_half_a_turn_does_not_spin() {
		use std::f32::consts::PI;

		// The short way round flips from one side to the other in the step.
		let shown = [&pose(0.0, PI - 0.01), &pose(0.0, PI - 0.01)];
		let motion = [&pose(0.0, 0.0), &pose(0.0, -0.02)];
		let next = changed(shown, motion, 1);
		let left = turn_between(motion[1].turns[0], next.turns[0]).length();
		assert!((left - (PI - 0.01)).abs() < 0.05, "{left}");
	}

	/// A body that stands still, with the only shape of its face at `weight`.
	fn face(weight: f32) -> Pose {
		Pose {
			face: vec![weight],
			..pose(0.0, 0.0)
		}
	}

	#[test]
	fn a_change_to_a_face_that_has_moved_starts_from_the_one_that_shows() {
		let (shown, motion) = (face(0.2), face(0.7));
		let weights = [1, 12, 25].map(|steps| {
			let next = changed([&shown, &shown], [&motion, &motion], steps);
			next.face[0]
		});
		assert!((weights[0] - 0.2).abs() < 0.001, "{weights:?}");
		assert!((weights[1] - 0.45).abs() < 0.001, "{weights:?}");
		assert_eq!(weights[2], 0.7);
	}

	#[test]
	fn a_picture_between_two_steps_has_the_face_between_them() {
		let (from, to) = (face(0.2), face(0.6));
		let shape = |mix: f32| {
			let (from, to) = (&from, &to);
			Mixed { from, to, mix }.shape(0)
		};
		assert_eq!(shape(0.0), 0.2);
		assert!((shape(0.25) - 0.3).abs() < 1.0e-6, "{}", shape(0.25));
		assert!((shape(1.0) - 0.6).abs() < 1.0e-6, "{}", shape(1.0));
	}
}
