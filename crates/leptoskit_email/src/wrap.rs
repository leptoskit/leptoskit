//! Lines that break where a reader would break them.
//!
//! An email is read at 320 pixels as often as at 640, and it carries long
//! things with no spaces: addresses, links, names. These keep a short one
//! whole on a line, break a long one where print would, and never let one
//! widen the page.

use crate::Element;
use crate::Link;
use crate::Span;

/// `text` with its last two words held together by a no-break space when
/// they're short enough to share a phone's line (16 characters), so no
/// line ends with one word.
#[must_use]
pub fn held(text: &str) -> String {
	let trimmed = text.trim_end();

	match trimmed.rsplit_once(' ') {
		Some((rest, last)) => {
			let before = rest.rsplit(' ').next().unwrap_or_default();
			if before.chars().count() + 1 + last.chars().count() <= 16 {
				format!("{rest}\u{a0}{last}{}", &text[trimmed.len()..])
			} else {
				text.to_owned()
			}
		}
		None => text.to_owned(),
	}
}

/// `element`, whose long words (an address, a name with no spaces) break
/// anywhere rather than widen the email past a phone: a table sizes its
/// cells by their longest word unless a word may break.
#[must_use]
pub fn breaking(element: Element) -> Element {
	element
		.style("overflow-wrap", "anywhere")
		.style("word-break", "break-word")
}

/// `text` with places to break offered by `<wbr>`: after each of `after`
/// and before each of `before` ("…@example.com" breaks before the `@`,
/// a `.` and a `-`), but never so that five characters or fewer stand
/// alone on either side (".com", "_FROM", "lkinv"). Each run between is
/// an inline block no wider than its line, so it moves to the next line
/// whole (no break after a hyphen of the browser's own) and still breaks
/// inside where a line can't hold it, as under enlarged text.
#[must_use]
pub fn seams(text: &str, after: &[char], before: &[char]) -> Element {
	seams_as(text, after, before, "")
}

/// [`seams`] with the classes `look` on each run, for a link: a line under
/// a link isn't drawn under the inline blocks inside it.
fn seams_as(text: &str, after: &[char], before: &[char], look: &str) -> Element {
	const SHORTEST: usize = 5;
	let characters: Vec<char> = text.chars().collect();
	let mut runs: Vec<String> = Vec::new();
	let mut run = String::new();

	for (index, &character) in characters.iter().enumerate() {
		let rest = characters.len() - index;

		if before.contains(&character) && run.chars().count() > SHORTEST && rest > SHORTEST {
			runs.push(std::mem::take(&mut run));
		}

		run.push(character);

		if after.contains(&character) && run.chars().count() > SHORTEST && rest - 1 > SHORTEST {
			runs.push(std::mem::take(&mut run));
		}
	}

	if !run.is_empty() {
		runs.push(run);
	}

	let mut words = Span("");

	for (index, run) in runs.into_iter().enumerate() {
		if index > 0 {
			words = words.child(Element::void("wbr"));
		}

		let run = Span(run)
			.style("display", "inline-block")
			.style("max-width", "100%");
		words = words.child(if look.is_empty() {
			run
		} else {
			run.class(look)
		});
	}

	words
}

/// The seams print breaks a web address at, after its `//`: before a
/// `/`, `.`, `-`, `_`, `?`, `#` or `%`, after an `=` or `&`.
const URL_AFTER: &[char] = &['=', '&'];
const URL_BEFORE: &[char] = &['/', '.', '-', '_', '?', '#', '%'];

/// A web address without its `https://` ("cloud.example.com/acme"),
/// breaking where print breaks one: before a `.` or a `/`, never inside a
/// word.
#[must_use]
pub fn web_address(text: &str) -> Element {
	seams(text, URL_AFTER, URL_BEFORE)
}

/// `link` written out and leading to itself, for a mail app whose button
/// doesn't open. It breaks only where print breaks a web address, so no
/// line ends on what reads as a stop or a hyphen. `text` are the classes of
/// its type, and `look` those of its colour and underline, which every run
/// between two breaks repeats.
#[must_use]
pub fn web_link(link: &str, text: &str, look: &str) -> Element {
	let (scheme, rest) = link
		.split_once("//")
		.map_or(("", link), |(scheme, rest)| (scheme, rest));
	let mut words = breaking(Link("", link).class(text).class(look));

	if !scheme.is_empty() {
		words = words
			.child(Span(format!("{scheme}//")).style("white-space", "nowrap"))
			.child(Element::void("wbr"));
	}

	// The host whole, as an address's parts are: it fits a phone's line,
	// so the address breaks at its path first.
	let (host, path) = rest.find('/').map_or((rest, ""), |at| rest.split_at(at));
	let words = words.child(
		Span(host)
			.class(look)
			.style("display", "inline-block")
			.style("max-width", "100%"),
	);

	if path.is_empty() {
		words
	} else {
		words
			.child(Element::void("wbr"))
			.child(seams_as(path, URL_AFTER, URL_BEFORE, look))
	}
}

/// The most characters a name or an address keeps on one line: what a
/// 320px phone's line holds at 15px, a sentence's size.
const WHOLE_UP_TO: usize = 24;

/// `text` as a name: one that fits a phone's line ("ana@example.com",
/// "Acme Corp") moves to the next line whole; a longer one breaks at its
/// spaces, each word kept whole as a short name is, and a word too long
/// for a line breaks only at its seams, before an `@`, a `.` or a `-`, so
/// a line never ends on what reads as a stop or a hyphen and the next
/// line reads as going on.
#[must_use]
pub fn whole(text: &str) -> Element {
	// A long address is its name and its `@domain`, each kept whole the
	// same way, so it breaks at its `@` first and inside a part only
	// where the part can't fit a line of its own.
	if text.chars().count() > WHOLE_UP_TO
		&& !text.contains(' ')
		&& let Some(at) = text.find('@').filter(|at| *at > 0)
	{
		let part = |part: &str| {
			if part.chars().count() <= WHOLE_UP_TO {
				whole(part)
			} else {
				seams(part, &[], &['.', '-'])
					.style("display", "inline-block")
					.style("max-width", "100%")
			}
		};

		return Span("")
			.child(part(&text[..at]))
			.child(Element::void("wbr"))
			.child(part(&text[at..]));
	}

	if text.chars().count() > WHOLE_UP_TO && text.contains(' ') {
		let mut words = Span("");

		for (index, word) in text.split(' ').filter(|word| !word.is_empty()).enumerate() {
			if index > 0 {
				words = words.child(" ");
			}

			words = words.child(whole(word));
		}

		return words;
	}

	if text.chars().count() <= WHOLE_UP_TO {
		// One box in the line: it moves to the next line whole, and breaks
		// inside only where even a line of its own can't hold it (a narrow
		// well, larger text), so it never runs past the sheet.
		Span(text.replace(' ', "\u{a0}"))
			.style("display", "inline-block")
			.style("max-width", "100%")
	} else {
		seams(text, &[], &['@', '.', '-'])
	}
}

/// A preview line under the subject: whole sentences up to the 200
/// characters a client shows, or whole words and an ellipsis.
#[must_use]
pub fn previewed(text: &str) -> String {
	const MOST: usize = 200;

	if text.chars().count() <= MOST {
		return text.to_owned();
	}

	let cut: String = text.chars().take(MOST - 1).collect();

	if let Some(stop) = cut.rfind(". ") {
		return cut[..=stop].to_owned();
	}

	match cut.rsplit_once(' ') {
		Some((words, _)) => format!("{}…", words.trim_end_matches([',', ':', ';'])),
		None => cut,
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::IntoNode;
	use crate::render_html;
	use crate::render_text;

	/// The runs `element` may be broken into, in order.
	fn runs(element: &Element) -> Vec<String> {
		render_html(element)
			.split("<wbr />")
			.map(|part| {
				let mut words = String::new();
				let mut in_tag = false;

				for character in part.chars() {
					match character {
						'<' => in_tag = true,
						'>' => in_tag = false,
						other if !in_tag => words.push(other),
						_ => {}
					}
				}

				words
			})
			.collect()
	}

	#[test]
	fn the_last_two_short_words_stay_together() {
		assert_eq!(held("Your code is ready."), "Your code is\u{a0}ready.");
		assert_eq!(held("to your account "), "to your\u{a0}account ");
		assert_eq!(
			held("an extraordinarily long one"),
			"an extraordinarily long\u{a0}one"
		);
		assert_eq!(
			held("an extraordinarily overlong"),
			"an extraordinarily overlong"
		);
		assert_eq!(held("Welcome"), "Welcome");
	}

	#[test]
	fn a_long_address_breaks_at_its_at_sign_and_a_short_one_does_not() {
		assert_eq!(runs(&whole("ana@example.com")), ["ana@example.com"]);
		assert_eq!(
			runs(&whole("margaret.hamilton@apollo.example")),
			["margaret.hamilton", "@apollo.example"]
		);
		assert_eq!(
			whole("Acme Corp").children,
			vec!["Acme\u{a0}Corp".into_node()]
		);
		assert_eq!(
			render_text(&whole("The Very Long Name Of A Company")),
			"The Very Long Name Of A Company"
		);
	}

	#[test]
	fn a_link_breaks_only_where_print_breaks_one() {
		let link = "https://notes.example/organizations/join?invitation=9f3c2a7d1e8b405a";
		let written = web_link(link, "text-sm", "underline");
		assert_eq!(
			runs(&written),
			[
				"https://",
				"notes.example",
				"/organizations",
				"/join?invitation=",
				"9f3c2a7d1e8b405a"
			]
		);
		assert_eq!(
			runs(&web_link("https://notes.example", "", "")),
			["https://", "notes.example"]
		);
	}

	#[test]
	fn a_long_preview_ends_on_a_whole_sentence_or_word() {
		assert_eq!(previewed("Short."), "Short.");
		assert_eq!(previewed(&"x".repeat(200)), "x".repeat(200));
		let sentences = format!("One. {} two. {}", "a".repeat(100), "b".repeat(150));
		assert_eq!(
			previewed(&sentences),
			format!("One. {} two.", "a".repeat(100))
		);
		let words = previewed(&"word, ".repeat(60));
		assert!(words.ends_with("word…"), "{words}");
		assert!(words.chars().count() <= 200);
	}
}
