//! What a mouth and brows do while a recorded line is heard.
//!
//! It is worked out once for a line, from when each letter is said and from how
//! loud the voice is, and looked up while somebody says it, in `voice.rs`.
//!
//! The letters say which way the lips go, and the voice how far. A mouth does
//! not jump from one sound to the next: it is on its way to the one after while
//! it still makes the last. Only some sounds insist. Nobody can say an `m` with
//! open lips, so those meet however short it is.

use super::blend::settle;
use super::spelling::Said;
use super::spelling::Sound;
use super::spelling::sounds;
use crate::audio::AudioClip;

/// How many times a second it is worked out where a mouth is.
const RATE: f32 = 60.0;
/// How long a mouth takes from one sound to the next, as the deviation of a bell
/// curve in seconds. The jaw is heavier than the lips.
const LIPS_TAKE: f32 = 0.035;
const JAW_TAKES: f32 = 0.045;
/// How many seconds before a sound the mouth is there for it.
const AHEAD: f32 = 0.03;
/// Seconds in which lips that have to meet do so, and part again.
const MEET: f32 = 0.07;
/// The least they stay together. Any shorter, and there may be no frame of it.
const TOGETHER: f32 = 0.05;
/// How far around its letters it is looked where the voice is held back for such a
/// sound, in seconds.
const STRAYS: f32 = 0.04;
/// A pause longer than this shuts the mouth, in seconds.
const PAUSE: f32 = 0.25;
/// Below this share of how loud the line gets there is no voice.
const SILENT: f32 = 0.04;
/// Between these many hertz is what opens a mouth: over the hum that goes on
/// while the lips are shut, and under the hiss of an `s`.
const VOICE: (f32, f32) = (500.0, 3000.0);
/// A moment is stressed when the voice is as loud as this share of its loudest, and
/// the one before is this many seconds ago.
const STRESSED: f32 = 0.8;
const STRESSED_EVERY: f32 = 1.4;
/// How far the brows go up for a moment that is stressed, and for a question.
const FOR_STRESS: f32 = 0.18;
const FOR_QUESTION: f32 = 0.35;
/// The seconds in which they go up, and come down again.
const BROWS_RISE: f32 = 0.25;
const BROWS_FALL: f32 = 0.5;
/// One letter of a line, and when it is said.
///
/// Services that make voices give these with the sound. `ElevenLabs` calls them
/// an alignment. Give every character of the line, spaces and marks as well.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Letter {
	/// The character.
	pub letter: char,
	/// The second of the recording at which it begins.
	pub start: f32,
	/// The second at which it ends.
	pub end: f32,
}

/// What a face does while a recorded line is heard, for
/// [`Character::say`](super::Character::say).
///
/// ```
/// use leptoskit_game::AudioClip;
/// use leptoskit_game::Letter;
/// use leptoskit_game::Speech;
///
/// // Half a second of a voice that says "mum".
/// let voice = AudioClip::sine(200.0, 0.5, 48_000);
/// let letters = [('m', 0.0, 0.1), ('u', 0.1, 0.35), ('m', 0.35, 0.5)];
/// let letters = letters.map(|(letter, start, end)| Letter { letter, start, end });
/// let speech = Speech::new(&voice, &letters);
///
/// assert_eq!(speech.seconds(), 0.5);
/// ```
#[derive(Clone, Debug)]
pub struct Speech {
	seconds: f32,
	/// Where the mouth is at each moment, [`RATE`] times a second.
	moments: Vec<Mouth>,
}

/// How far each part of a mouth goes, by the names below.
pub(super) type Mouth = [f32; PARTS];

pub(super) const PARTS: usize = 9;
pub(super) const JAW: usize = 0;
/// The lips push forward.
pub(super) const PUCKER: usize = 1;
/// The lips open into a funnel.
pub(super) const FUNNEL: usize = 2;
/// The corners go apart.
pub(super) const WIDE: usize = 3;
/// The lower lip shows the teeth.
pub(super) const LOWER: usize = 4;
/// The upper lip does.
pub(super) const UPPER: usize = 5;
/// The lips meet, however open the jaw is.
pub(super) const SHUT: usize = 6;
/// The lower lip goes under the upper teeth.
pub(super) const TUCK: usize = 7;
pub(super) const BROWS: usize = 8;

/// Where the jaw and the lips are for `sound`. `None` leaves a part to the
/// sounds around it: the lips are round through all of `soon`.
fn mouth(sound: Sound) -> [Option<f32>; 6] {
	let lips = |jaw: f32, [pucker, funnel, wide]: [f32; 3], [lower, upper]: [f32; 2]| {
		[jaw, pucker, funnel, wide, lower, upper].map(Some)
	};
	let teeth =
		|[jaw, lower, upper]: [f32; 3]| [Some(jaw), None, None, None, Some(lower), Some(upper)];

	match sound {
		Sound::Ah => lips(0.5, [0.0, 0.0, 0.1], [0.25, 0.1]),
		Sound::Ae => lips(0.42, [0.0, 0.0, 0.4], [0.3, 0.15]),
		Sound::Eh => lips(0.33, [0.0, 0.0, 0.35], [0.25, 0.1]),
		Sound::Uh => lips(0.25, [0.0, 0.1, 0.05], [0.15, 0.05]),
		Sound::Ih => lips(0.2, [0.0, 0.0, 0.4], [0.2, 0.1]),
		Sound::Ee => lips(0.13, [0.0, 0.0, 0.75], [0.25, 0.15]),
		Sound::Aw => lips(0.42, [0.15, 0.35, 0.0], [0.1, 0.0]),
		Sound::Oh => lips(0.3, [0.4, 0.35, 0.0], [0.05, 0.0]),
		Sound::Oo => lips(0.12, [0.8, 0.2, 0.0], [0.0, 0.0]),
		Sound::Er => lips(0.17, [0.2, 0.3, 0.0], [0.15, 0.05]),
		Sound::Woo => lips(0.1, [0.9, 0.1, 0.0], [0.0, 0.0]),
		Sound::Shh => lips(0.08, [0.2, 0.65, 0.0], [0.25, 0.2]),
		Sound::Ess => teeth([0.04, 0.3, 0.15]),
		Sound::Th => teeth([0.14, 0.3, 0.1]),
		Sound::Tee => teeth([0.13, 0.2, 0.05]),
		Sound::Tuck => teeth([0.07, 0.0, 0.0]),
		Sound::Shut => teeth([0.08, 0.0, 0.0]),
		Sound::Kay => [Some(0.18), None, None, None, None, None],
		Sound::Rest => [Some(0.0); 6],
	}
}

impl Speech {
	/// Works out what a face does while `voice` is heard, for the `letters` that
	/// are said in it. They go by English spelling. What is in square brackets,
	/// such as `[softly]`, is for whoever speaks, and skipped.
	///
	/// Without letters, the jaw follows how loud the voice is. That does for a
	/// laugh, for a language that is not spelled like English, and for somebody
	/// far away. Lips that never meet show from close by.
	///
	/// This looks at the whole recording, which takes a millisecond or two for ten
	/// seconds of it. Do it where the recording is loaded.
	#[must_use]
	pub fn new(voice: &AudioClip, letters: &[Letter]) -> Self {
		let seconds = voice.samples.len() as f32 / voice.sample_rate.max(1) as f32;
		let count = (seconds * RATE).ceil() as usize + 1;
		let loud = loudness(voice, count);
		let mut moments = vec![[0.0; PARTS]; count];

		if letters.is_empty() {
			for (moment, loud) in moments.iter_mut().zip(blur(&loud, LIPS_TAKE)) {
				for (part, goal) in moment
					.iter_mut()
					.zip(mouth(Sound::Ah).into_iter().flatten())
				{
					*part = goal * loud;
				}
			}
		} else {
			let said = with_pauses(sounds(letters), seconds);
			shape_lips(&said, &loud, &mut moments);
			meet(&said, &loud, &mut moments);
		}

		raise_brows(&loud, letters, &mut moments);

		Self { seconds, moments }
	}

	/// How long the recording is.
	#[must_use]
	pub const fn seconds(&self) -> f32 {
		self.seconds
	}

	/// Where the mouth is at a second of the recording, and at its end after that.
	pub(super) fn at(&self, second: f32) -> Mouth {
		let place = (second * RATE).max(0.0);
		let index = place as usize;
		let moment = |index: usize| &self.moments[index.min(self.moments.len() - 1)];
		mix(moment(index), moment(index + 1), place.fract())
	}
}

/// `share` of the way from one mouth to another.
pub(super) fn mix(from: &Mouth, to: &Mouth, share: f32) -> Mouth {
	std::array::from_fn(|part| from[part] + (to[part] - from[part]) * share)
}

/// The index of the moment at `second`, of `count`.
fn moment_at(second: f32, count: usize) -> usize {
	((second * RATE).round().max(0.0) as usize).min(count.saturating_sub(1))
}

/// How open a voice is at `count` moments, from 0 to about 1.
fn loudness(voice: &AudioClip, count: usize) -> Vec<f32> {
	let rate = voice.sample_rate.max(1) as f32;
	let keeps = |hertz: f32| (-std::f32::consts::TAU * hertz / rate).exp();
	let (low, high) = (keeps(VOICE.0), keeps(VOICE.1));
	let (mut hum, mut hiss) = ([0.0_f32; 2], 0.0_f32);
	let mut power = vec![(0.0_f32, 0_u32); count];

	for (index, sample) in voice.samples.iter().enumerate() {
		// Twice, because the hum of an `m` is loud.
		let mut left = *sample;

		for hum in &mut hum {
			*hum = left + (*hum - left) * low;
			left -= *hum;
		}

		hiss = left + (hiss - left) * high;
		let moment = &mut power[moment_at(index as f32 / rate, count)];
		moment.0 += hiss * hiss;
		moment.1 += 1;
	}

	let loud: Vec<f32> = power
		.iter()
		.map(|(power, samples)| (power / (*samples).max(1) as f32).sqrt())
		.collect();
	// What is louder than nine in ten moments, so that a single bang does not
	// have the rest of the line mumbled.
	let mut sorted = loud.clone();
	sorted.sort_unstable_by(f32::total_cmp);
	let full = sorted[(count * 9 / 10).min(count - 1)].max(1.0e-4);

	loud.iter()
		.map(|loud| (loud / full).min(1.4))
		.map(|loud| if loud < SILENT { 0.0 } else { loud.sqrt() })
		.collect()
}

/// `values` with every one of them spread over a bell curve that is `takes`
/// seconds wide.
fn blur(values: &[f32], takes: f32) -> Vec<f32> {
	let width = takes * RATE;
	let reach = (width * 3.0).ceil() as usize;
	let bell: Vec<f32> = (0..=2 * reach)
		.map(|index| (index as f32 - reach as f32) / width)
		.map(|away| (-0.5 * away * away).exp())
		.collect();
	let all: f32 = bell.iter().sum();
	let last = values.len().saturating_sub(1);

	(0..values.len())
		.map(|index| {
			let near = bell.iter().enumerate().map(|(place, share)| {
				values[(index + place).saturating_sub(reach).min(last)] * share
			});
			near.sum::<f32>() / all
		})
		.collect()
}

/// The same sounds with a rest wherever nobody speaks for a while, and before
/// and after all of them.
fn with_pauses(said: Vec<Said>, seconds: f32) -> Vec<Said> {
	let mut all: Vec<Said> = Vec::with_capacity(said.len() + 2);
	let rest = |start: f32, end: f32| Said {
		sound: Sound::Rest,
		start,
		end,
	};
	let mut last = f32::NEG_INFINITY;

	for sound in said {
		if sound.start - last > PAUSE {
			all.push(rest(last.max(-1.0), sound.start));
		}

		last = sound.end;
		all.push(sound);
	}

	all.push(rest(last.max(0.0), seconds + 1.0));

	all
}

/// Takes the jaw and the lips from each sound to the next.
fn shape_lips(said: &[Said], loud: &[f32], moments: &mut [Mouth]) {
	// Someone who speaks up opens their mouth, and in a gap that the letters do
	// not know of it falls shut.
	let voice = blur(loud, 0.06);

	for part in JAW..=UPPER {
		let mut goals = vec![0.0; moments.len()];
		let mut before: Option<(f32, f32)> = None;
		let known = said.iter().filter_map(|said| {
			Some((
				said.start - AHEAD,
				said.end - AHEAD,
				mouth(said.sound)[part]?,
			))
		});

		for (start, end, goal) in known {
			let from = before.map_or(0, |(end, _)| moment_at(end, goals.len()));
			let to = moment_at(end, goals.len());

			for (index, slot) in goals.iter_mut().enumerate().take(to + 1).skip(from) {
				let second = index as f32 / RATE;
				let way = before.filter(|(end, _)| second < start && start > *end);
				*slot = way.map_or(goal, |(end, last)| {
					let share = (second - end) / (start - end);
					last + (goal - last) * share.clamp(0.0, 1.0)
				});
			}

			before = Some((end, goal));
		}

		let takes = if part == JAW { JAW_TAKES } else { LIPS_TAKE };

		for ((moment, goal), voice) in moments.iter_mut().zip(blur(&goals, takes)).zip(&voice) {
			let effort = match part {
				JAW => 0.45 + 0.65 * voice,
				LOWER | UPPER => 0.6 + 0.4 * voice,
				_ => 1.0,
			};
			moment[part] = goal * effort.min(1.3) * (voice / 0.15).min(1.0);
		}
	}
}

/// The middle of the stretch around `sound` in which the voice is held back. The
/// letters are only near to where that is. But it is within them: in `gave me` the
/// voice is held back for the `v` as well.
fn quiet(sound: &Said, loud: &[f32]) -> f32 {
	let middle = f32::midpoint(sound.start, sound.end);
	let reach = (sound.end - sound.start) / 2.0 + STRAYS;
	let from = moment_at(middle - reach, loud.len());
	let to = moment_at(middle + reach, loud.len());
	let near = &loud[from..=to];
	let lowest = near.iter().copied().fold(f32::INFINITY, f32::min);
	let highest = near.iter().copied().fold(0.0, f32::max);
	// A voice that is held back too little to hear says nothing about it.
	let (mut all, mut sum) = (0.02, 0.0);

	for (index, loud) in near.iter().enumerate() {
		let away = (from + index) as f32 / RATE - middle;
		let held = (f32::midpoint(lowest, highest) - loud).max(0.0);
		all += held;
		sum += held * away;
	}

	(middle + sum / all).clamp(sound.start, sound.end)
}

/// Has the lips meet for every sound that is made with them, and the lower one
/// meet the teeth.
fn meet(said: &[Said], loud: &[f32], moments: &mut [Mouth]) {
	for sound in said {
		let part = match sound.sound {
			Sound::Shut => SHUT,
			Sound::Tuck => TUCK,
			_ => continue,
		};
		let middle = if part == SHUT {
			quiet(sound, loud)
		} else {
			f32::midpoint(sound.start, sound.end)
		};
		let half = ((sound.end - sound.start) * 0.3).clamp(TOGETHER / 2.0, 0.06);
		let from = moment_at(middle - half - MEET, moments.len());
		let to = moment_at(middle + half + MEET, moments.len());

		for (index, moment) in moments.iter_mut().enumerate().take(to + 1).skip(from) {
			let away = (index as f32 / RATE - middle).abs() - half;
			let share = settle((away / MEET).clamp(0.0, 1.0));
			moment[part] = moment[part].max(share);
		}
	}

	// Nothing shows of the teeth then.
	for moment in moments {
		moment[FUNNEL] *= 1.0 - moment[SHUT];
		moment[UPPER] *= 1.0 - moment[SHUT];
		moment[LOWER] *= (1.0 - moment[SHUT]) * (1.0 - moment[TUCK]);
	}
}

/// Raises the brows a little where the voice is loudest, and with a question.
fn raise_brows(loud: &[f32], letters: &[Letter], moments: &mut [Mouth]) {
	let voice = blur(loud, 0.1);
	let mut peaks: Vec<usize> = (1..voice.len().saturating_sub(1))
		.filter(|peak| voice[*peak] >= voice[*peak - 1] && voice[*peak] > voice[*peak + 1])
		.filter(|peak| voice[*peak] > STRESSED)
		.collect();
	peaks.sort_by(|one, other| voice[*other].total_cmp(&voice[*one]));
	let mut raised: Vec<(f32, f32)> = Vec::new();

	for peak in peaks {
		let second = peak as f32 / RATE;
		let is_near = |(other, _): &(f32, f32)| (other - second).abs() <= STRESSED_EVERY;

		if !raised.iter().any(is_near) {
			raised.push((second, FOR_STRESS));
		}
	}

	let asks = letters.iter().filter(|letter| letter.letter == '?');
	raised.extend(asks.map(|asks| (asks.start - 0.1, FOR_QUESTION)));

	for (index, moment) in moments.iter_mut().enumerate() {
		for (second, height) in &raised {
			let away = index as f32 / RATE - second;
			let takes = if away < 0.0 { BROWS_RISE } else { BROWS_FALL };
			let share = settle((away.abs() / takes).min(1.0));
			moment[BROWS] = moment[BROWS].max(height * share);
		}
	}
}

#[cfg(test)]
mod tests {
	use std::f32::consts::TAU;

	use super::*;

	const HERTZ: u32 = 48_000;
	/// What opens a mouth.
	const TONE: f32 = 1200.0;
	/// How far a jaw is open at least for an `a`.
	const OPEN: f32 = 0.25;
	/// What is as good as nothing, for a mouth and in seconds.
	const NOTHING: f32 = 0.01;
	/// How long `papa` is, and other words.
	const WORD: f32 = 0.9;

	/// A voice of so many `seconds` that is as loud as `level` has it.
	fn voice(seconds: f32, level: impl Fn(f32) -> f32) -> AudioClip {
		let samples = (0..(seconds * HERTZ as f32) as usize)
			.map(|index| index as f32 / HERTZ as f32)
			.map(|second| level(second) * (TAU * TONE * second).sin());

		AudioClip::new(HERTZ, samples.collect())
	}

	/// The letters of `line`, each with the second at which it ends.
	fn letters(line: &[(char, f32)]) -> Vec<Letter> {
		let starts = std::iter::once(0.0).chain(line.iter().map(|(_, end)| *end));

		line.iter()
			.zip(starts)
			.map(|((letter, end), start)| Letter {
				letter: *letter,
				start,
				end: *end,
			})
			.collect()
	}

	/// What a face does for `line` in an even voice.
	fn evenly(line: &[(char, f32)]) -> Speech {
		let seconds = line.last().map_or(0.0, |(_, end)| *end);

		Speech::new(&voice(seconds, |_| 1.0), &letters(line))
	}

	/// The middle of the seconds after `start` in which `part` of the mouth is all
	/// the way there, which it is for three moments at least.
	fn middle(speech: &Speech, part: usize, start: f32) -> f32 {
		let moments = speech.moments.iter().enumerate();
		let whole: Vec<f32> = moments
			.filter(|(_, moment)| moment[part] > 1.0 - NOTHING)
			.map(|(index, _)| index as f32 / RATE)
			.filter(|second| *second > start)
			.collect();
		assert!(whole.len() >= 3, "too short to be seen: {whole:?}");

		f32::midpoint(whole[0], whole[whole.len() - 1])
	}

	/// The most that a `part` of the mouth ever is.
	fn most(speech: &Speech, part: usize) -> f32 {
		let moments = speech.moments.iter();

		moments.map(|moment| moment[part]).fold(0.0, f32::max)
	}

	const PAPA: [(char, f32); 4] = [('p', 0.06), ('a', 0.4), ('p', 0.5), ('a', WORD)];

	#[test]
	fn lips_meet_where_the_voice_is_held_back() {
		// A little later than the letters have it.
		let held = 0.45..0.52;
		let level = |second: f32| f32::from(!held.contains(&second));
		let speech = Speech::new(&voice(WORD, level), &letters(&PAPA));
		let shut = middle(&speech, SHUT, 0.2);
		let expected = f32::midpoint(held.start, held.end);
		assert!((shut - expected).abs() < NOTHING, "{shut}");
		// They are open in between.
		assert_eq!([0.25, 0.7].map(|second| speech.at(second)[SHUT]), [0.0; 2]);
	}

	#[test]
	fn lips_meet_for_their_letter_when_the_voice_gives_nothing_away() {
		let shut = middle(&evenly(&PAPA), SHUT, 0.2);
		assert!((shut - 0.45).abs() < NOTHING, "{shut}");
	}

	#[test]
	fn lips_meet_within_their_letter() {
		let line = [('a', 0.2), ('v', 0.4), ('m', 0.5), ('a', WORD)];
		// It is quiet right before the letter, for another sound.
		let level = |second: f32| f32::from(!(0.2..0.39).contains(&second));
		let speech = Speech::new(&voice(WORD, level), &letters(&line));
		let shut = middle(&speech, SHUT, 0.0);
		assert!((shut - 0.4).abs() < NOTHING, "{shut}");
	}

	#[test]
	fn nothing_shows_of_the_teeth_while_the_lips_meet() {
		let speech = evenly(&PAPA);
		let shut = speech.moments.iter().filter(|moment| moment[SHUT] == 1.0);

		for moment in shut {
			let shows = [LOWER, UPPER, FUNNEL].map(|part| moment[part]);
			assert_eq!(shows, [0.0; 3]);
		}

		assert!(speech.at(0.2)[LOWER] > 0.1);
	}

	#[test]
	fn the_lower_lip_meets_the_teeth_for_an_f() {
		let speech = evenly(&[('i', 0.38), ('f', 0.4), ('f', 0.42), ('y', WORD)]);
		let tucked = middle(&speech, TUCK, 0.0);
		assert!((tucked - 0.4).abs() < NOTHING, "{tucked}");
		assert_eq!(most(&speech, SHUT), 0.0);
		assert!(speech.at(0.4)[LOWER] < NOTHING, "it hides its own teeth");
	}

	#[test]
	fn a_loud_voice_opens_the_mouth_further() {
		let level = |second: f32| if second < 1.0 { 0.15 } else { 1.0 };
		let speech = Speech::new(&voice(2.0, level), &letters(&[('a', 2.0)]));
		let [soft, loud] = [0.5, 1.5].map(|second| speech.at(second)[JAW]);
		assert!(loud > OPEN, "{loud}");
		assert!(soft > 0.1 && soft < 0.75 * loud, "{soft} and {loud}");
	}

	#[test]
	fn a_mouth_shuts_in_a_gap_the_letters_know_nothing_of() {
		let level = |second: f32| f32::from(!(0.8..1.4).contains(&second));
		let speech = Speech::new(&voice(2.0, level), &letters(&[('a', 2.0)]));
		let [before, within, after] = [0.5, 1.1, 1.7].map(|second| speech.at(second)[JAW]);
		assert!(before > OPEN && after > OPEN, "{before} and {after}");
		assert!(within < NOTHING, "{within}");
	}

	#[test]
	fn a_long_pause_shuts_the_mouth_and_a_short_one_does_not() {
		let within = |pause: f32| {
			let end = 0.4 + pause;
			let speech = evenly(&[('a', 0.4), (' ', end), ('a', end + 0.4)]);
			speech.at(f32::midpoint(0.4, end) - AHEAD)[JAW]
		};
		let [short, long] = [0.2, 0.6].map(within);
		assert!(short > OPEN, "{short}");
		assert!(long < 0.05, "{long}");
	}

	#[test]
	fn lips_are_round_before_the_sound_that_rounds_them() {
		let pucker = |vowel: char| {
			let word = [('s', 0.2), (vowel, 0.4), (vowel, 0.6), ('n', WORD)];
			evenly(&word).at(0.1)[PUCKER]
		};
		let [soon, seen] = ['o', 'e'].map(pucker);
		assert!(soon > 0.5, "{soon}");
		assert!(seen < NOTHING, "{seen}");
	}

	#[test]
	fn a_mouth_is_there_a_little_before_the_sound() {
		// From open to nearly shut: half way there before the letter begins.
		let speech = evenly(&[('a', 0.5), ('s', 1.0)]);
		let [open, shut] = [0.25, 0.75].map(|second| speech.at(second)[JAW]);
		let [before, begins] = [0.45, 0.5].map(|second| speech.at(second)[JAW]);
		let half = f32::midpoint(open, shut);
		assert!(before > half && half > begins, "{before}, {half}, {begins}");
	}

	#[test]
	fn without_letters_the_jaw_follows_the_voice() {
		let level = |second: f32| f32::from(second < 1.0);
		let speech = Speech::new(&voice(2.0, level), &[]);
		let [loud, silent] = [0.5, 1.5].map(|second| speech.at(second)[JAW]);
		assert!(loud > OPEN && silent < NOTHING, "{loud} and {silent}");
		let lips = [SHUT, TUCK, PUCKER].map(|part| most(&speech, part));
		assert_eq!(lips, [0.0; 3]);
	}

	#[test]
	fn a_hum_and_a_hiss_open_a_mouth_less() {
		let jaw = |hertz: f32| {
			// A voice first, for what is loud in this line.
			let mut sound = voice(1.0, |_| 1.0);
			sound
				.samples
				.extend(AudioClip::sine(hertz, 1.0, HERTZ).samples);
			Speech::new(&sound, &[]).at(1.5)[JAW]
		};
		let [hum, voice, hiss] = [120.0, TONE, 7500.0].map(jaw);
		assert!(hum < 0.35 * voice, "{hum} of {voice}");
		assert!(hiss < 0.7 * voice, "{hiss} of {voice}");
	}

	#[test]
	fn brows_rise_with_what_is_loud_but_not_all_the_time() {
		// Five loud moments, half a second from each other, the loudest first.
		let level = |second: f32| {
			if second % 0.5 < 0.3 {
				1.0 - 0.1 * second
			} else {
				0.1
			}
		};
		let speech = Speech::new(&voice(2.5, level), &letters(&[('a', 2.5)]));
		let highest = speech
			.moments
			.iter()
			.filter(|moment| moment[BROWS] == FOR_STRESS);
		assert_eq!(highest.count(), 2);
	}

	#[test]
	fn brows_rise_with_a_question() {
		let level = |second: f32| if second < 0.3 { 1.0 } else { 0.3 };
		let asks = letters(&[('s', 1.0), ('o', 2.0), ('?', 2.0)]);
		let speech = Speech::new(&voice(2.0, level), &asks);
		let [before, asks] = [1.0, 1.9].map(|second| speech.at(second)[BROWS]);
		assert!(asks > FOR_STRESS && before < NOTHING, "{before} and {asks}");
	}

	#[test]
	fn nobody_opens_their_mouth_in_silence() {
		let silence = voice(WORD, |_| 0.0);
		assert_eq!(most(&Speech::new(&silence, &letters(&PAPA)), JAW), 0.0);
		let nothing = Speech::new(&AudioClip::new(HERTZ, Vec::new()), &letters(&PAPA));
		assert_eq!(nothing.seconds(), 0.0);
		assert_eq!(nothing.at(0.2)[JAW], 0.0);
	}
}
