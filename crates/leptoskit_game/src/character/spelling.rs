//! From the letters of an English line to the sounds that a mouth has to make.
//!
//! Many sounds look alike: nobody can tell a `p` from a `b` without hearing it.
//! So this does not have to know how a word sounds, only how it looks, and a few
//! dozen rules are enough for that. A name goes by its letters.

use super::speech::Letter;

/// Where the mouth is for a sound, and for all that look like it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Sound {
	/// Father, my, now.
	Ah,
	/// Cat.
	Ae,
	/// Bed.
	Eh,
	/// About, but.
	Uh,
	/// Sit.
	Ih,
	/// See.
	Ee,
	/// Law, not.
	Aw,
	/// Go.
	Oh,
	/// Two.
	Oo,
	/// Red, her.
	Er,
	/// Man, boy, paddle: the lips meet.
	Shut,
	/// Fish, river: the lower lip meets the teeth.
	Tuck,
	/// Water.
	Woo,
	/// This: the tongue meets the teeth.
	Th,
	/// Sea, zebra: the teeth meet.
	Ess,
	/// Ship, chin, jump.
	Shh,
	/// Tin, dog, no, leaf: the tongue does it behind the teeth.
	Tee,
	/// Cut, go, sing, home: the lips take no part.
	Kay,
	/// Nobody speaks.
	Rest,
}

use Sound::Ae;
use Sound::Ah;
use Sound::Aw;
use Sound::Ee;
use Sound::Eh;
use Sound::Er;
use Sound::Ess;
use Sound::Ih;
use Sound::Kay;
use Sound::Oh;
use Sound::Oo;
use Sound::Shh;
use Sound::Shut;
use Sound::Tee;
use Sound::Th;
use Sound::Tuck;
use Sound::Uh;
use Sound::Woo;

impl Sound {
	/// Whether the voice rings in it, so that it takes most of a word's time.
	const fn is_vowel(self) -> bool {
		matches!(self, Ah | Ae | Eh | Uh | Ih | Ee | Aw | Oh | Oo)
	}
}

/// A sound, and the seconds of the line in which it is said.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Said {
	pub sound: Sound,
	pub start: f32,
	pub end: f32,
}

/// Where in a word a rule holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum At {
	Any,
	Start,
	End,
	/// The same, but not in the first syllable.
	Later,
	/// Before an `e`, an `i`, or a `y`.
	Soft,
	/// The whole word.
	Word,
}

use At::Any;
use At::End;
use At::Later;
use At::Soft;
use At::Start;
use At::Word;

/// The first that fits is the one that counts, so what is longer comes first.
#[rustfmt::skip]
const RULES: &[(&str, At, &[Sound])] = &[
	// Words that are not said as they are written.
	("the", Word, &[Th, Uh]), ("a", Word, &[Uh]), ("i", Word, &[Ah, Ih]),
	("of", Word, &[Uh, Tuck]), ("to", Word, &[Tee, Oo]), ("do", Word, &[Tee, Oo]),
	("two", Word, &[Tee, Oo]), ("who", Word, &[Kay, Oo]), ("you", Word, &[Kay, Oo]),
	("your", Word, &[Kay, Aw]), ("one", Word, &[Woo, Uh, Tee]),
	("once", Word, &[Woo, Uh, Tee, Ess]), ("was", Word, &[Woo, Aw, Ess]),
	("what", Word, &[Woo, Aw, Tee]), ("said", Word, &[Ess, Eh, Tee]),
	("have", Word, &[Kay, Ae, Tuck]), ("give", Word, &[Kay, Ih, Tuck]),
	("live", Word, &[Tee, Ih, Tuck]), ("love", Word, &[Tee, Uh, Tuck]),
	("come", Word, &[Kay, Uh, Shut]), ("some", Start, &[Ess, Uh, Shut]),
	("done", Word, &[Tee, Uh, Tee]), ("gone", Word, &[Kay, Aw, Tee]),
	("where", Word, &[Woo, Eh]), ("there", Word, &[Th, Eh]), ("were", Word, &[Woo, Er]),
	("are", Word, &[Ah]), ("they", Word, &[Th, Eh, Ee]),
	("people", Word, &[Shut, Ee, Shut, Tee]), ("eye", Start, &[Ah, Ih]),
	("through", Word, &[Th, Er, Oo]), ("enough", Word, &[Ih, Tee, Uh, Tuck]),
	// More than one letter to a sound.
	("ought", Any, &[Aw, Tee]), ("aught", Any, &[Aw, Tee]), ("ould", End, &[Oo, Tee]),
	("tion", Any, &[Shh, Uh, Tee]), ("sion", Any, &[Shh, Uh, Tee]), ("eigh", Any, &[Eh, Ee]),
	("ture", End, &[Shh, Er]), ("ough", Any, &[Oh, Oo]), ("tch", Any, &[Shh]),
	("dge", Any, &[Shh]), ("igh", Any, &[Ah, Ih]), ("ind", End, &[Ah, Ih, Tee]),
	("ild", End, &[Ah, Ih, Tee]), ("all", Any, &[Aw, Tee]), ("alk", Any, &[Aw, Kay]),
	("ses", Later, &[Ess, Eh, Ess]), ("ces", Later, &[Ess, Eh, Ess]),
	("zes", Later, &[Ess, Eh, Ess]), ("xes", Later, &[Kay, Ess, Eh, Ess]),
	("shes", Later, &[Shh, Eh, Ess]), ("ches", Later, &[Shh, Eh, Ess]),
	("ges", Later, &[Shh, Eh, Ess]), ("ted", Later, &[Tee, Eh, Tee]),
	("ded", Later, &[Tee, Eh, Tee]), ("ed", Later, &[Tee]), ("own", End, &[Ah, Oo, Tee]),
	("ing", End, &[Ih, Kay]), ("sch", Start, &[Ess, Kay]), ("ch", Any, &[Shh]),
	("sh", Any, &[Shh]), ("th", Any, &[Th]), ("ph", Any, &[Tuck]), ("wh", Any, &[Woo]),
	("ck", Any, &[Kay]), ("ng", Any, &[Kay]), ("qu", Any, &[Kay, Woo]), ("kn", Start, &[Tee]),
	("wr", Start, &[Er]), ("gh", Start, &[Kay]), ("gh", Any, &[]), ("mb", End, &[Shut]),
	("mn", End, &[Shut]), ("ee", Any, &[Ee]), ("ea", Any, &[Ee]), ("ei", Any, &[Ee]),
	("ey", Any, &[Ee]), ("ie", Any, &[Ee]), ("ai", Any, &[Eh, Ee]), ("ay", Any, &[Eh, Ee]),
	("oa", Any, &[Oh, Oo]), ("oo", Any, &[Oo]), ("ou", Any, &[Ah, Oo]),
	("ow", End, &[Oh, Oo]), ("ow", Any, &[Ah, Oo]), ("oi", Any, &[Aw, Ih]),
	("oy", Any, &[Aw, Ih]), ("au", Any, &[Aw]), ("aw", Any, &[Aw]), ("ew", Any, &[Oo]),
	("ue", Any, &[Oo]), ("ui", Any, &[Oo]), ("eu", Any, &[Oo]), ("ar", Any, &[Ah]),
	("or", Any, &[Aw]), ("er", Any, &[Er]), ("ir", Any, &[Er]), ("ur", Any, &[Er]),
	("wa", Any, &[Woo, Aw]),
	// One letter.
	("a", End, &[Uh]), ("a", Any, &[Ae]), ("e", Later, &[]), ("e", Any, &[Eh]),
	("i", Any, &[Ih]), ("o", End, &[Oh, Oo]), ("o", Any, &[Aw]), ("u", End, &[Oo]),
	("u", Any, &[Uh]), ("y", Start, &[Ih]), ("y", End, &[Ee]), ("y", Any, &[Ih]),
	("m", Any, &[Shut]), ("b", Any, &[Shut]), ("p", Any, &[Shut]), ("f", Any, &[Tuck]),
	("v", Any, &[Tuck]), ("w", Any, &[Woo]), ("r", Any, &[Er]), ("c", Soft, &[Ess]),
	("s", Any, &[Ess]), ("z", Any, &[Ess]), ("x", Any, &[Kay, Ess]), ("j", Any, &[Shh]),
	("ge", End, &[Shh]), ("t", Any, &[Tee]), ("d", Any, &[Tee]), ("n", Any, &[Tee]),
	("l", Any, &[Tee]), ("c", Any, &[Kay]), ("k", Any, &[Kay]), ("g", Any, &[Kay]),
	("q", Any, &[Kay]), ("h", Any, &[Kay]),
];
const VOWELS: [char; 6] = ['a', 'e', 'i', 'o', 'u', 'y'];
/// What a vowel becomes when a single consonant and a last `e` come after it, as
/// in `take`, and when a word ends with it and has no other, as in `my`.
const LONG: [(char, &[Sound]); 6] = [
	('a', &[Eh, Ee]),
	('e', &[Ee]),
	('i', &[Ah, Ih]),
	('o', &[Oh, Oo]),
	('u', &[Oo]),
	('y', &[Ah, Ih]),
];
/// How much longer a vowel takes than a consonant.
const VOWEL: f32 = 2.0;

/// The sounds of `letters`, in order. What is in square brackets is for whoever
/// speaks, and nobody says it.
pub(super) fn sounds(letters: &[Letter]) -> Vec<Said> {
	let mut said = Vec::new();
	let mut word: Vec<Letter> = Vec::new();
	let mut is_aside = false;

	for letter in letters {
		is_aside |= letter.letter == '[';
		let plain = plain(letter.letter).filter(|_| !is_aside);
		is_aside &= letter.letter != ']';

		if let Some(plain) = plain {
			word.push(Letter {
				letter: plain,
				..*letter
			});
		} else if !matches!(letter.letter, '\'' | '’') {
			say(&word, &mut said);
			word.clear();
		}
	}

	say(&word, &mut said);

	said
}

/// A letter in lower case and without what is above or below it.
fn plain(letter: char) -> Option<char> {
	let letter = letter.to_lowercase().next()?;

	Some(match letter {
		'a'..='z' => letter,
		'à'..='å' | 'ạ' => 'a',
		'è'..='ë' | 'ẹ' => 'e',
		'ì'..='ï' | 'ị' => 'i',
		'ò'..='ö' | 'ọ' => 'o',
		'ù'..='ü' | 'ụ' => 'u',
		'ñ' | 'ṅ' => 'n',
		'ç' | 'ṣ' => 's',
		_ => return None,
	})
}

/// Adds the sounds of one `word` to what is `said`.
fn say(word: &[Letter], said: &mut Vec<Said>) {
	let spelling: String = word.iter().map(|letter| letter.letter).collect();
	let mut at = 0;

	while at < word.len() {
		let (letters, sounds) = next(&spelling, at);
		let span = &word[at..at + letters];
		at += letters;
		let start = span[0].start;
		let end = span[letters - 1].end;
		let share = |sound: Sound| if sound.is_vowel() { VOWEL } else { 1.0 };
		let all: f32 = sounds.iter().map(|sound| share(*sound)).sum();
		let mut from = start;

		if sounds.is_empty() {
			// The sound before it goes on.
			if let Some(last) = said.last_mut() {
				last.end = last.end.max(end);
			}
		}

		for sound in sounds {
			let to = from + (end - start) * share(*sound) / all;
			said.push(Said {
				sound: *sound,
				start: from,
				end: to,
			});
			from = to;
		}
	}
}

/// How many letters of `word` make the next sounds from `at`, and which.
fn next(word: &str, at: usize) -> (usize, &'static [Sound]) {
	let rest = &word[at..];
	let mut after = rest.chars();
	let first = after.next().unwrap_or_default();
	let doubled = after.next() == Some(first);

	// The `y` of `yes` is not a vowel.
	let is_first = !word[..at].trim_start_matches('y').contains(VOWELS);
	let is_only_vowel = rest.len() == 1 && is_first;
	let long = LONG.iter().find(|(vowel, _)| *vowel == first);

	if let Some((_, long)) = long.filter(|_| is_long(rest) || (first != 'a' && is_only_vowel)) {
		return (1, long);
	}

	let fits = |(letters, place, _): &&(&str, At, &[Sound])| {
		let Some(after) = rest.strip_prefix(letters) else {
			return false;
		};
		// A plural and a possessive end like the word itself.
		let is_end = after.is_empty() || (after == "s" && at > 0);

		match place {
			Any => true,
			Start => at == 0,
			End => is_end,
			Later => is_end && !is_first,
			Soft => after.starts_with(['e', 'i', 'y']),
			Word => at == 0 && after.is_empty(),
		}
	};
	let (letters, _, sounds) = RULES
		.iter()
		.find(fits)
		.expect("every letter has a rule of its own");
	let is_one = letters.len() == 1 && doubled;

	(letters.len() + usize::from(is_one), sounds)
}

/// Whether a word that ends in `rest` says the vowel at its start as the letter
/// is called.
fn is_long(rest: &str) -> bool {
	let rest = rest.strip_suffix(['s', 'd']).unwrap_or(rest);
	let mut after = rest.chars().skip(1);
	let consonant = after.next().filter(|letter| !VOWELS.contains(letter));

	consonant.is_some() && after.eq(['e'])
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The letters of `line`, a tenth of a second each.
	fn letters(line: &str) -> Vec<Letter> {
		let letter = |(index, letter): (usize, char)| Letter {
			letter,
			start: index as f32 * 0.1,
			end: (index + 1) as f32 * 0.1,
		};

		line.chars().enumerate().map(letter).collect()
	}

	fn said(line: &str) -> Vec<Sound> {
		sounds(&letters(line))
			.iter()
			.map(|said| said.sound)
			.collect()
	}

	#[test]
	fn words_look_as_they_are_said() {
		let words: [(&str, &[Sound]); 44] = [
			("asked", &[Ae, Ess, Kay, Tee]),
			("mama", &[Shut, Ae, Shut, Uh]),
			("beach", &[Shut, Ee, Shh]),
			("bigger", &[Shut, Ih, Kay, Er]),
			("bed", &[Shut, Eh, Tee]),
			("boat", &[Shut, Oh, Oo, Tee]),
			("bring", &[Shut, Er, Ih, Kay]),
			("brought", &[Shut, Er, Aw, Tee]),
			("city", &[Ess, Ih, Tee, Ee]),
			("come", &[Kay, Uh, Shut]),
			("cut", &[Kay, Uh, Tee]),
			("enough", &[Ih, Tee, Uh, Tuck]),
			("dishes", &[Tee, Ih, Shh, Eh, Ess]),
			("fish", &[Tuck, Ih, Shh]),
			("go", &[Kay, Oh, Oo]),
			("he", &[Kay, Ee]),
			("home", &[Kay, Oh, Oo, Shut]),
			("houses", &[Kay, Ah, Oo, Ess, Eh, Ess]),
			("hungry", &[Kay, Uh, Kay, Er, Ee]),
			("i", &[Ah, Ih]),
			("knee", &[Tee, Ee]),
			("lamb", &[Tee, Ae, Shut]),
			("large", &[Tee, Ah, Shh]),
			("light", &[Tee, Ah, Ih, Tee]),
			("may", &[Shut, Eh, Ee]),
			("my", &[Shut, Ah, Ih]),
			("named", &[Tee, Eh, Ee, Shut, Tee]),
			("phone", &[Tuck, Oh, Oo, Tee]),
			("places", &[Shut, Tee, Eh, Ee, Ess, Eh, Ess]),
			("queen", &[Kay, Woo, Ee, Tee]),
			("river", &[Er, Ih, Tuck, Er]),
			("sea", &[Ess, Ee]),
			("some", &[Ess, Uh, Shut]),
			("something", &[Ess, Uh, Shut, Th, Ih, Kay]),
			("station", &[Ess, Tee, Ae, Shh, Uh, Tee]),
			("takes", &[Tee, Eh, Ee, Kay, Ess]),
			("the", &[Th, Uh]),
			("then", &[Th, Eh, Tee]),
			("walk", &[Woo, Aw, Tee, Kay]),
			("wanted", &[Woo, Aw, Tee, Tee, Eh, Tee]),
			("watch", &[Woo, Aw, Shh]),
			("water", &[Woo, Aw, Tee, Er]),
			("what", &[Woo, Aw, Tee]),
			("yes", &[Ih, Eh, Ess]),
		];

		for (word, sounds) in words {
			assert_eq!(said(word), sounds, "{word}");
		}
	}

	#[test]
	fn every_letter_moves_the_mouth_or_goes_on() {
		for letter in 'a'..='z' {
			for word in [format!("{letter}"), format!("{letter}{letter}")] {
				assert!(!said(&word).is_empty(), "{word}");
				assert!(!said(&format!("n{word}n")).is_empty(), "{word}");
			}
		}
	}

	#[test]
	fn marks_part_words_and_an_apostrophe_does_not() {
		assert_eq!(said("Go, go!"), [said("go"), said("go")].concat());
		assert_eq!(said("don't"), said("dont"));
		assert_eq!(said("it’s"), said("its"));
		assert_eq!(said("hat"), [Kay, Ae, Tee]);
		assert_eq!(said("h a t"), [Kay, Uh, Tee], "each a word of its own");
		assert_eq!(said("1, 2 – …"), []);
	}

	#[test]
	fn nobody_says_what_is_in_brackets() {
		assert_eq!(said("[teasing, warm] go"), said("go"));
		assert_eq!(said("go [it's a sigh]go"), said("go go"));
		assert_eq!(said("go [and then"), said("go"));
		let go = sounds(&letters("[sad] go"));
		assert!((go[0].start - 0.6).abs() < 1.0e-6, "{}", go[0].start);
	}

	#[test]
	fn letters_with_marks_are_said_like_those_without() {
		assert_eq!(said("Ṣọlá"), said("sola"));
		assert_eq!(said("Émile"), said("emile"));
		assert_eq!(said("NIÑO"), said("nino"));
	}

	#[test]
	fn sounds_share_the_time_of_their_letters() {
		let near = |said: Said, sound: Sound, start: f32, end: f32| {
			assert_eq!(said.sound, sound);
			let off = (said.start - start).abs().max((said.end - end).abs());
			assert!(off < 1.0e-4, "{said:?} from {start} to {end}");
		};

		// Two letters for one sound.
		let ship = sounds(&letters("ship"));
		near(ship[0], Shh, 0.0, 0.2);
		near(ship[1], Ih, 0.2, 0.3);
		// Two sounds for one letter: a consonant is shorter than a vowel.
		let you = sounds(&letters("you"));
		near(you[0], Kay, 0.0, 0.1);
		near(you[1], Oo, 0.1, 0.3);
		// What nobody hears makes the sound before it longer.
		let home = sounds(&letters("home"));
		near(home[3], Shut, 0.2, 0.4);
	}
}
