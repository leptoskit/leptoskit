//! Motions that lie over the one that plays, such as an arm that carries
//! something while the legs walk.
//!
//! They are laid over the motion as it is sampled, before anything else is done
//! with the pose. So a change of motion under them carries the arm along like
//! every other limb, and feet, looks, and hands have the last word as they do
//! over any motion.

use super::blend::coast;
use super::blend::settle;
use super::body::Body;
use super::motion::Motions;
use super::pose::Fits;
use super::pose::Pose;

/// One motion over the one that plays.
#[derive(Clone, Copy, Debug, Default)]
struct Layer {
	/// Its index in [`Motions::baked`].
	motion: usize,
	/// How much of it there is, and how much that changes in a second.
	weight: f32,
	speed: f32,
	/// The same when its last fade began.
	from: (f32, f32),
	/// Where that fade ends, how many seconds it takes, and how many are over.
	goal: f32,
	seconds: f32,
	passed: f32,
}

impl Layer {
	fn fade(&mut self, goal: f32, seconds: f32) {
		if self.goal == goal {
			return;
		}

		self.from = (self.weight, self.speed);
		self.goal = goal;
		self.seconds = seconds;
		self.passed = 0.0;
	}

	fn step(&mut self, step: f32) {
		self.passed += step;

		if self.passed >= self.seconds {
			(self.weight, self.speed) = (self.goal, 0.0);

			return;
		}

		let (weight, speed) = self.from;
		let share = self.passed / self.seconds;
		let left = (weight - self.goal) * settle(share);
		let carried = speed * self.seconds * coast(share);
		let next = (self.goal + left + carried).clamp(0.0, 1.0);
		self.speed = (next - self.weight) / step;
		self.weight = next;
	}
}

/// Every motion over the one that plays. The last lies on top.
#[derive(Clone, Debug, Default)]
pub(super) struct Layers(Vec<Layer>);

impl Layers {
	/// Takes `motion` to `weight` in `seconds`, from wherever it is.
	pub fn set(&mut self, motion: usize, weight: f32, seconds: f32) {
		let known = self.0.iter().position(|layer| layer.motion == motion);
		let index = known.unwrap_or_else(|| {
			self.0.push(Layer {
				motion,
				..Layer::default()
			});
			self.0.len() - 1
		});

		self.0[index].fade(weight.clamp(0.0, 1.0), seconds);
	}

	/// How much of `motion` there is after the last step.
	pub fn weight(&self, motion: usize) -> f32 {
		let layer = self.0.iter().find(|layer| layer.motion == motion);
		layer.map_or(0.0, |layer| layer.weight)
	}

	/// Moves every fade on by `seconds`, and drops what is gone.
	pub fn step(&mut self, seconds: f32) {
		for layer in &mut self.0 {
			layer.step(seconds);
		}

		self.0
			.retain(|layer| layer.goal != 0.0 || layer.weight != 0.0);
	}

	/// Lays them over `pose`, which is as far through its own motion as `phase`
	/// says, from 0 to 1.
	pub fn lay(
		&self,
		phase: f32,
		(body, motions, fits): (&Body, &Motions, &Fits),
		pose: &mut Pose,
	) {
		for layer in &self.0 {
			let motion = &motions.baked[layer.motion];
			let time = motion.duration() * phase;
			pose.lay_over((body, motion, fits), time, layer.weight);
		}
	}
}
