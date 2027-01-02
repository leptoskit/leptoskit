//! Somebody who says a [`Speech`]: which moment of it their mouth is at, and the
//! shapes of their face that it moves.

use std::sync::Arc;

use super::blend::settle;
use super::face;
use super::face::Shape;
use super::speech::BROWS;
use super::speech::FUNNEL;
use super::speech::JAW;
use super::speech::LOWER;
use super::speech::Mouth;
use super::speech::PARTS;
use super::speech::PUCKER;
use super::speech::SHUT;
use super::speech::Speech;
use super::speech::TUCK;
use super::speech::UPPER;
use super::speech::WIDE;
use super::speech::mix;

/// Seconds in which someone who is interrupted, or begins, gets to where the
/// mouth should be.
const TURNS: f32 = 0.12;

/// The shapes that move each part, and how far at most. The names are those of
/// `ARKit`.
const SHAPES: [(usize, &str, f32); 23] = [
	(JAW, "jawOpen", 1.0),
	(PUCKER, "mouthPucker", 1.0),
	(FUNNEL, "mouthFunnel", 1.0),
	(WIDE, "mouthStretchLeft", 0.5),
	(WIDE, "mouthStretchRight", 0.5),
	(WIDE, "mouthSmileLeft", 0.25),
	(WIDE, "mouthSmileRight", 0.25),
	(LOWER, "mouthLowerDownLeft", 1.0),
	(LOWER, "mouthLowerDownRight", 1.0),
	(UPPER, "mouthUpperUpLeft", 1.0),
	(UPPER, "mouthUpperUpRight", 1.0),
	(SHUT, "mouthPressLeft", 0.25),
	(SHUT, "mouthPressRight", 0.25),
	(SHUT, "mouthRollLower", 0.15),
	(SHUT, "mouthRollUpper", 0.1),
	(TUCK, "mouthRollLower", 0.7),
	(TUCK, "mouthUpperUpLeft", 0.2),
	(TUCK, "mouthUpperUpRight", 0.2),
	(BROWS, "browInnerUp", 1.0),
	(BROWS, "browInnerUpLeft", 1.0),
	(BROWS, "browInnerUpRight", 1.0),
	(BROWS, "browOuterUpLeft", 0.7),
	(BROWS, "browOuterUpRight", 0.7),
];

/// The shapes of a model that a voice moves.
#[derive(Clone, Debug, Default)]
pub(super) struct Lips {
	/// A part of the mouth, a shape that moves it, and how far.
	moves: Vec<(usize, usize, f32)>,
	jaw: Option<usize>,
	/// Shuts lips over an open jaw.
	close: Option<usize>,
	/// Give way to lips that push forward.
	smiles: [Option<usize>; 2],
}

impl Lips {
	pub fn find(shapes: &[Shape]) -> Self {
		let find = |name: &str| face::find(shapes, name);

		Self {
			moves: SHAPES
				.iter()
				.filter_map(|(part, name, most)| Some((*part, find(name)?, *most)))
				.collect(),
			jaw: find("jawOpen"),
			close: find("mouthClose"),
			smiles: ["mouthSmileLeft", "mouthSmileRight"].map(find),
		}
	}

	/// Whether the model can open its mouth.
	pub const fn can_speak(&self) -> bool {
		self.jaw.is_some()
	}

	/// Puts `mouth` on top of a face with these `weights`.
	fn put(&self, mouth: &Mouth, weights: &mut [f32]) {
		for smile in self.smiles.iter().flatten() {
			weights[*smile] *= 1.0 - 0.7 * mouth[PUCKER].clamp(0.0, 1.0);
		}

		for (part, shape, most) in &self.moves {
			let weight = &mut weights[*shape];
			*weight = (*weight + mouth[*part] * most).clamp(weight.min(0.0), weight.max(1.0));
		}

		if let (Some(jaw), Some(close)) = (self.jaw, self.close) {
			// It closes as far as the jaw is open, whoever opened that.
			weights[close] = weights[close].max(weights[jaw] * mouth[SHUT]);
		}
	}
}

/// What someone says.
#[derive(Clone, Debug, Default)]
pub(super) struct Voice {
	says: Option<Says>,
	/// Where the mouth is.
	mouth: Mouth,
	/// Where it was when what is said last changed, and how many seconds ago that
	/// was.
	from: Mouth,
	since: f32,
}

#[derive(Clone, Debug)]
struct Says {
	speech: Arc<Speech>,
	/// The second of the recording after the next step.
	second: f32,
	/// Whether the game gave that second, and the next step does not add to it.
	is_given: bool,
}

impl Voice {
	/// Says `speech` from one of its seconds, or no longer anything. That is also what
	/// is left to say after the end of a recording.
	pub fn say(&mut self, speech: Option<(&Arc<Speech>, f32)>) {
		let speech = speech.filter(|(speech, second)| *second < speech.seconds());
		let goes_on = match (&self.says, speech) {
			(Some(says), Some((speech, second))) => {
				Arc::ptr_eq(&says.speech, speech) && (says.second - second).abs() < TURNS
			}
			(None, None) => true,
			_ => false,
		};

		if !goes_on {
			self.turn();
		}

		self.says = speech.map(|(speech, second)| Says {
			speech: Arc::clone(speech),
			second,
			is_given: true,
		});
	}

	/// The second of the recording that is heard.
	pub fn second(&self) -> Option<f32> {
		self.says.as_ref().map(|says| says.second)
	}

	/// Goes on by `step` seconds and moves the `lips` of a face.
	pub fn step(&mut self, step: f32, lips: &Lips, weights: &mut [f32]) {
		if let Some(says) = &mut self.says {
			says.second += if says.is_given { 0.0 } else { step };
			says.is_given = false;

			if says.second >= says.speech.seconds() {
				self.says = None;
				self.turn();
			}
		} else if self.mouth == [0.0; PARTS] {
			return;
		}

		self.since += step;
		// What is drawn lies between the step before this one and this one, so it is
		// always a step late. A line is known beforehand, which makes up for it.
		let goal = self
			.says
			.as_ref()
			.map(|says| says.speech.at(says.second + step));
		let left = settle((self.since / TURNS).min(1.0));
		self.mouth = mix(&goal.unwrap_or_default(), &self.from, left);
		lips.put(&self.mouth, weights);
	}

	/// Leaves from where the mouth is for something else.
	const fn turn(&mut self) {
		self.from = self.mouth;
		self.since = 0.0;
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::audio::AudioClip;

	const STEP: f32 = 1.0 / 60.0;
	/// The most that a mouth does in a step, softly.
	const SOFT: f32 = 0.15;
	/// How far a jaw is open at least for a loud voice.
	const OPEN: f32 = 0.25;

	/// Two seconds of a voice without letters, which rises and falls.
	fn line() -> Arc<Speech> {
		let mut voice = AudioClip::sine(1200.0, 2.0, 48_000);

		for (index, sample) in voice.samples.iter_mut().enumerate() {
			*sample *= if index / 12_000 % 2 == 0 { 1.0 } else { 0.02 };
		}

		Arc::new(Speech::new(&voice, &[]))
	}

	/// The weights of a face after `mouth` is put on top of them. Its shapes are
	/// called `names`.
	fn put(names: &[&str], weights: &[f32], parts: &[(usize, f32)]) -> Vec<f32> {
		let mut mouth = [0.0; PARTS];
		let mut weights = weights.to_vec();

		for (part, share) in parts {
			mouth[*part] = *share;
		}

		lips(names).put(&mouth, &mut weights);

		weights
	}

	fn lips(names: &[&str]) -> Lips {
		let shapes = names.iter().map(|name| Shape {
			name: (*name).to_owned(),
			targets: Vec::new(),
			rest: 0.0,
			is_on_head: true,
		});

		Lips::find(&shapes.collect::<Vec<_>>())
	}

	#[test]
	fn lips_shut_over_a_jaw_that_is_open_for_another_reason() {
		let names = ["jawOpen", "mouthClose"];
		assert_eq!(put(&names, &[0.5, 0.0], &[(SHUT, 1.0)]), [0.5, 0.5]);
		let both = put(&names, &[0.5, 0.0], &[(SHUT, 1.0), (JAW, 0.25)]);
		assert_eq!(both, [0.75, 0.75]);
		assert_eq!(put(&names, &[0.5, 0.0], &[]), [0.5, 0.0]);
	}

	#[test]
	fn a_smile_gives_way_to_lips_that_push_forward() {
		let names = ["mouthSmileLeft", "mouthPucker"];
		let weights = put(&names, &[1.0, 0.0], &[(PUCKER, 1.0)]);
		assert!((0.2..0.4).contains(&weights[0]), "{weights:?}");
		assert_eq!(weights[1], 1.0);
		assert_eq!(put(&names, &[1.0, 0.0], &[(JAW, 1.0)]), [1.0, 0.0]);
	}

	#[test]
	fn a_voice_takes_no_shape_further_than_it_goes() {
		let jaw = |weight: f32| put(&["jawOpen"], &[weight], &[(JAW, 0.5)])[0];
		// But the game may have.
		assert_eq!([0.75, 1.5, -0.5].map(jaw), [1.0, 1.5, 0.0]);
	}

	#[test]
	fn a_model_may_write_the_sides_of_its_mouth_in_short() {
		let weights = put(&["jawOpen", "mouthLowerDown_L"], &[0.0; 2], &[(LOWER, 0.5)]);
		assert_eq!(weights, [0.0, 0.5]);
	}

	/// Someone with nothing but a jaw, and where that was after each step.
	#[derive(Default)]
	struct Person {
		voice: Voice,
		way: Vec<f32>,
	}

	impl Person {
		fn say(&mut self, speech: &Arc<Speech>, second: f32) {
			self.voice.say(Some((speech, second)));
		}

		/// Goes on by so many `steps`, and says where the jaw is then.
		fn go_on(&mut self, steps: usize) -> f32 {
			let lips = lips(&["jawOpen"]);

			for _ in 0..steps {
				let mut weights = [0.0];
				self.voice.step(STEP, &lips, &mut weights);
				self.way.push(weights[0]);
			}

			self.way[self.way.len() - 1]
		}

		/// The most that the jaw did in a step.
		fn fastest(&self) -> f32 {
			let steps = self.way.windows(2).map(|pair| pair[1] - pair[0]);

			steps.map(f32::abs).fold(self.way[0], f32::max)
		}
	}

	#[test]
	fn a_picture_shows_the_moment_that_is_heard() {
		let speech = line();
		let mut person = Person::default();
		person.say(&speech, 0.0);
		person.go_on(60);

		// A picture at the beginning of a step shows the step before. The first are
		// for getting there.
		for (step, drawn) in (1..).zip(&person.way).skip(8) {
			let heard = speech.at(step as f32 * STEP)[JAW];
			assert!((heard - drawn).abs() < 1.0e-3, "{heard} and {drawn}");
		}
	}

	#[test]
	fn a_mouth_opens_and_shuts_softly_whatever_happens() {
		let speech = line();
		let [loud, soft] = [0.1, 0.4];
		let mut person = Person::default();
		person.say(&speech, loud);
		assert!(person.go_on(6) > OPEN);
		person.voice.say(None);
		assert_eq!(person.voice.second(), None);
		assert_eq!(person.go_on(8), 0.0, "hushed");

		// To another place in the same line, and back.
		person.say(&speech, soft);
		person.go_on(3);
		person.say(&speech, loud);
		assert!(person.go_on(6) > OPEN);
		person.say(&speech, soft);
		person.go_on(3);
		assert!(person.fastest() < SOFT, "{}", person.fastest());
	}

	#[test]
	fn a_line_that_interrupts_another_begins_softly() {
		let silence = AudioClip::new(48_000, vec![0.0; 96_000]);
		let mut person = Person::default();
		person.say(&line(), 0.1);
		assert!(person.go_on(6) > OPEN);
		// It is as far as the other one was.
		let second = person.voice.second().unwrap();
		person.say(&Arc::new(Speech::new(&silence, &[])), second);
		assert_eq!(person.go_on(8), 0.0);
		assert!(person.fastest() < SOFT, "{}", person.fastest());
	}

	#[test]
	fn the_end_of_a_recording_shuts_a_mouth_that_is_open() {
		// It is cut off while it is loud.
		let voice = AudioClip::sine(1200.0, 1.0, 48_000);
		let mut person = Person::default();
		person.say(&Arc::new(Speech::new(&voice, &[])), 0.5);
		assert!(person.go_on(30) > OPEN);
		assert_eq!(person.go_on(10), 0.0);
		assert_eq!(person.voice.second(), None);
		assert!(person.fastest() < SOFT, "{}", person.fastest());
	}

	#[test]
	fn a_game_can_give_the_second_on_every_step() {
		let voice = AudioClip::sine(1200.0, 1.0, 48_000);
		let speech = Arc::new(Speech::new(&voice, &[]));
		let mut person = Person::default();

		// The sound plays at half the speed.
		for step in 0..120 {
			let second = step as f32 * STEP / 2.0;
			person.say(&speech, second);
			person.go_on(1);
			assert_eq!(person.voice.second(), Some(second), "it adds nothing");
		}

		assert!(person.way[60] > OPEN);

		// The sound is over, and the game goes on to tell where it is.
		for _ in 0..10 {
			person.say(&speech, speech.seconds());
			person.go_on(1);
		}

		assert_eq!(person.way[129], 0.0);
		assert!(person.fastest() < SOFT, "{}", person.fastest());
	}

	#[test]
	fn nobody_says_a_recording_of_nothing() {
		let mut person = Person::default();
		person.say(
			&Arc::new(Speech::new(&AudioClip::new(48_000, Vec::new()), &[])),
			0.0,
		);
		assert_eq!(person.voice.second(), None);
	}
}
