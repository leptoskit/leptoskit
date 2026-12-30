//! A recorded line for somebody in a film to say.

use std::error::Error;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;

use leptoskit_game::AudioClip;
use leptoskit_game::Character;
use leptoskit_game::Letter;
use leptoskit_game::Speech;

/// Samples a second to read a recording with.
const RATE: u32 = 48_000;
/// The second of the film at which the line begins.
pub const BEGINS: f32 = 0.5;

/// A recording, and what the lips do with it.
#[derive(Clone, Debug)]
pub struct Line {
	pub voice: PathBuf,
	speech: Arc<Speech>,
}

impl Line {
	/// Reads a recording of any kind that `ffmpeg` knows, and when each letter is
	/// said in it. `letters` has a line for each: the character, when it begins,
	/// and when it ends, with a tab between them. With an empty name there are
	/// none.
	pub fn read(voice: &str, letters: &str) -> Result<Self, Box<dyn Error>> {
		let sound = Command::new("ffmpeg")
			.args(["-v", "error", "-i", voice, "-ac", "1"])
			.args(["-ar", &RATE.to_string(), "-f", "f32le", "-"])
			.output()?;

		if !sound.status.success() {
			return Err(String::from_utf8_lossy(&sound.stderr).into());
		}

		let samples = sound.stdout.as_chunks::<4>().0.iter();
		let sound = AudioClip::new(
			RATE,
			samples.map(|sample| f32::from_le_bytes(*sample)).collect(),
		);
		let letters = if letters.is_empty() {
			Vec::new()
		} else {
			let text = std::fs::read_to_string(letters)?;
			text.lines().map(parse_letter).collect::<Result<_, _>>()?
		};
		let start = std::time::Instant::now();
		let speech = Arc::new(Speech::new(&sound, &letters));
		println!(
			"{:.1} s of speech in {:.2?}",
			speech.seconds(),
			start.elapsed()
		);

		Ok(Self {
			voice: voice.into(),
			speech,
		})
	}

	/// How long the film has to be for it.
	pub fn seconds(&self) -> f32 {
		BEGINS + self.speech.seconds() + BEGINS
	}

	/// Has `character` say it once the film gets there.
	pub fn direct(&self, character: &mut Character, time: f32) {
		let heard = time - BEGINS;

		if (0.0..self.speech.seconds()).contains(&heard) {
			character.say_from(&self.speech, heard);
		}
	}
}

fn parse_letter(line: &str) -> Result<Letter, Box<dyn Error>> {
	let mut fields = line.split('\t');
	let mut next = || fields.next().ok_or("write letter, start, and end");
	let letter = next()?.chars().next().ok_or("which letter?")?;

	Ok(Letter {
		letter,
		start: next()?.parse()?,
		end: next()?.parse()?,
	})
}
