//! The response checks against the real responses changed at random: each
//! accepted response in the corpus, mutated many times over with a fixed
//! seed, so a failure always comes back the same way.
//!
//! Whatever the bytes, the checks must not panic, and a mutant they accept
//! must say exactly what the original says: the same name, attributes,
//! session, and how and when the person signed in. A mutant can only be
//! accepted for a change that doesn't touch what was signed, such as the
//! response's own attributes when only the assertion is signed, or one XML
//! reads as the same thing, such as `&#65;` for `A`. Anything else is a
//! signature that didn't cover what was read.
//!
//! `SAML_MUTATIONS` sets how many mutants each response gets (default
//! 2,000), and `SAML_MUTATION_SEED` the seed, to search further than the
//! default run does:
//!
//! ```sh
//! SAML_MUTATIONS=20000 SAML_MUTATION_SEED=7 cargo test --release -p leptoskit_auth \
//!   --features saml,sqlite --lib -- saml::corpus::mutations --nocapture
//! ```

use std::panic::AssertUnwindSafe;

use super::*;

/// Pieces of XML, SAML and XML signatures that a mutation may insert: what
/// parsers have disagreed about, and the names the checks look for.
const TOKENS: &[&str] = &[
	"<!-- -->",
	"<?x?>",
	"<!DOCTYPE r [<!ENTITY e \"x\">]>",
	"&e;",
	"&amp;",
	"&#65;",
	"&#x0;",
	"<![CDATA[x]]>",
	"]]>",
	"\r\n",
	"\t",
	" ",
	"\u{feff}",
	"\u{0}",
	"xmlns=\"urn:x\"",
	" xmlns:saml=\"urn:oasis:names:tc:SAML:2.0:assertion\"",
	" xmlns:saml=\"urn:x\"",
	" xmlns:ds=\"http://www.w3.org/2000/09/xmldsig#\"",
	" ID=\"_x\"",
	" Id=\"_x\"",
	" id=\"_x\"",
	" xml:id=\"_x\"",
	"<saml:Assertion>",
	"</saml:Assertion>",
	"<saml:Subject><saml:NameID>attacker@evil.example</saml:NameID></saml:Subject>",
	"<saml:NameID>attacker@evil.example</saml:NameID>",
	"<saml:AttributeValue>attacker@evil.example</saml:AttributeValue>",
	"<ds:Signature></ds:Signature>",
	"<ds:Object>",
	"</ds:Object>",
	"<samlp:Extensions>",
	"</samlp:Extensions>",
	"attacker@evil.example",
	"\"",
	"'",
	"<",
	">",
	"/>",
	"=",
	":",
];

/// A small, seeded random number generator: `SplitMix64`.
struct Random(u64);

impl Random {
	fn next(&mut self) -> u64 {
		self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
		let mut z = self.0;
		z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
		z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
		z ^ (z >> 31)
	}

	/// A number below `bound`, which is more than zero.
	fn below(&mut self, bound: usize) -> usize {
		usize::try_from(self.next() % u64::try_from(bound).unwrap_or(u64::MAX)).unwrap_or(0)
	}

	fn chance(&mut self, one_in: usize) -> bool {
		self.below(one_in) == 0
	}
}

/// Where a mutation goes in `bytes`: half the time at a tag's edge, where
/// a change is likeliest to mean something to a parser.
fn place(bytes: &[u8], random: &mut Random) -> usize {
	if bytes.is_empty() {
		return 0;
	}

	let at = random.below(bytes.len() + 1);

	if random.chance(2)
		&& let Some(edge) = bytes[at..]
			.iter()
			.position(|byte| matches!(byte, b'<' | b'>' | b'"' | b' '))
	{
		return at + edge + usize::from(random.chance(2));
	}

	at
}

/// A whole element of `bytes`, or near enough: the start of a tag to the
/// end of one of the next few end tags.
fn element(bytes: &[u8], random: &mut Random) -> Option<std::ops::Range<usize>> {
	let starts: Vec<usize> = bytes
		.windows(2)
		.enumerate()
		.filter(|(_, pair)| pair[0] == b'<' && pair[1].is_ascii_alphabetic())
		.map(|(at, _)| at)
		.collect();
	let start = *starts.get(random.below(starts.len().max(1)))?;
	let (end_tag, _) = bytes[start..]
		.windows(2)
		.enumerate()
		.filter(|(_, pair)| pair == b"</")
		.nth(random.below(4))?;
	let close = bytes[start + end_tag..]
		.iter()
		.position(|byte| *byte == b'>')?;
	Some(start..start + end_tag + close + 1)
}

/// A range of `bytes`, from `start`, at most `longest` long.
fn range(bytes: &[u8], random: &mut Random, longest: usize) -> std::ops::Range<usize> {
	let start = random.below(bytes.len().max(1));
	let end = (start + 1 + random.below(longest)).min(bytes.len());
	start..end
}

/// Changes `bytes` once, in one of the ways a fuzzer would: a byte, a range
/// gone, copied, or moved, a token put in, or a name or address in it
/// changed to the attacker's.
fn mutate(bytes: &mut Vec<u8>, random: &mut Random) {
	match random.below(8) {
		0 => {
			if !bytes.is_empty() {
				let at = random.below(bytes.len());
				bytes[at] ^= u8::try_from(1 + random.below(255)).unwrap_or(1);
			}
		}
		1 => {
			let gone = range(bytes, random, 48);
			bytes.drain(gone);
		}
		2 => {
			let copied = range(bytes, random, 512);
			let piece = bytes[copied].to_vec();
			let at = place(bytes, random);
			bytes.splice(at..at, piece);
		}
		3 => {
			let moved = range(bytes, random, 512);
			let piece: Vec<u8> = bytes.drain(moved).collect();
			let at = place(bytes, random);
			bytes.splice(at..at, piece);
		}
		4 | 5 => {
			let token = TOKENS[random.below(TOKENS.len())].as_bytes();
			let at = place(bytes, random);
			bytes.splice(at..at, token.iter().copied());
		}
		6 => {
			// A whole element copied next to itself, or elsewhere.
			if let Some(copied) = element(bytes, random) {
				let end = copied.end;
				let piece = bytes[copied].to_vec();
				let at = if random.chance(2) {
					end
				} else {
					place(bytes, random)
				};

				bytes.splice(at..at, piece);
			}
		}
		_ => {
			// The text of an element, such as a name or an address,
			// swapped for the attacker's.
			let texts: Vec<std::ops::Range<usize>> = bytes
				.windows(2)
				.enumerate()
				.filter(|(_, pair)| pair[0] == b'>' && pair[1] != b'<')
				.filter_map(|(at, _)| {
					let start = at + 1;
					let length = bytes[start..].iter().position(|byte| *byte == b'<')?;
					Some(start..start + length)
				})
				.collect();

			if !texts.is_empty() {
				let text = texts[random.below(texts.len())].clone();
				bytes.splice(text, b"attacker@evil.example".iter().copied());
			}
		}
	}
}

fn setting(name: &str, default: u64) -> u64 {
	std::env::var(name)
		.ok()
		.and_then(|value| value.parse().ok())
		.unwrap_or(default)
}

#[test]
fn mutants_of_real_responses_never_say_something_else() {
	let mutants = setting("SAML_MUTATIONS", 2000);
	let seed = setting("SAML_MUTATION_SEED", 0x5A41_4D4C);
	let mut wrong = Vec::new();
	let mut accepted = 0_usize;
	let mut tried = 0_usize;

	for case in corpus().cases {
		if !matches!(case.outcome, Outcome::Accepted(_)) {
			continue;
		}

		let original = read(&format!("responses/{}.xml", case.name));
		let keys = keys(&case.keys);
		let expected = Expected {
			issuer: &case.issuer,
			audience: &case.audience,
			recipient: &case.recipient,
			request_id: &case.request,
			now: at(&case.now),
			max_age: None,
		};
		let said = check_response(&original, &keys, &expected)
			.unwrap_or_else(|refused| panic!("{}: {refused}", case.name));

		for mutant in 0..mutants {
			let mut random = Random(seed ^ mutant.wrapping_mul(0x2545_F491_4F6C_DD1D));
			let mut bytes = original.clone().into_bytes();

			for _ in 0..=random.below(3) {
				mutate(&mut bytes, &mut random);
			}

			if bytes == original.as_bytes() {
				continue;
			}

			let xml = String::from_utf8_lossy(&bytes);
			tried += 1;
			let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| {
				check_response(&xml, &keys, &expected)
			}));

			match outcome {
				Err(_) => wrong.push(format!("{} mutant {mutant}: panicked", case.name)),
				Ok(Ok(assertion)) if assertion != said => wrong.push(format!(
					"{} mutant {mutant}: accepted, saying {assertion:?}",
					case.name
				)),
				Ok(Ok(_)) => accepted += 1,
				Ok(Err(_)) => {}
			}
		}
	}

	println!("{tried} mutants, {accepted} accepted as saying the same");
	assert!(wrong.is_empty(), "seed {seed}:\n{}", wrong.join("\n"));
}
