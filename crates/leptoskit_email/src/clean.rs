//! What someone typed, made safe to repeat in an email.
//!
//! HTML escaping is the renderer's work. This is the rest: a name can't
//! start a new line or header, hide text or turn it round, or become a link
//! because a mail app saw a web address in it.

/// The most characters of a name an email repeats. Longer ones are used to
/// send strangers a message of one's own under someone else's brand.
const LONGEST_NAME: usize = 80;
/// The most characters of a subject.
const LONGEST_SUBJECT: usize = 200;

/// Whether `character` takes no space and changes how others read: the
/// controls that turn text round, and the invisible ones no language needs.
/// The joiners (U+200C and U+200D) stay, as Persian and emoji use them.
pub(crate) fn is_hidden(character: char) -> bool {
	matches!(
		character,
		'\u{00ad}'
			| '\u{061c}'
			| '\u{180e}'
			| '\u{200b}'
			| '\u{200e}' | '\u{200f}'
			| '\u{202a}'..='\u{202e}'
			| '\u{2060}'..='\u{206f}'
			| '\u{feff}'
			| '\u{fff9}'..='\u{fffb}'
			| '\u{e0000}'..='\u{e007f}'
	)
}

/// `text` on one line: each run of spaces, line breaks and control
/// characters is one space, and hidden characters are gone.
pub(crate) fn one_line(text: &str) -> String {
	let visible: String = text
		.chars()
		.filter(|character| !is_hidden(*character))
		.map(|character| {
			if character.is_control() {
				' '
			} else {
				character
			}
		})
		.collect();
	// `split_whitespace` also splits at U+2028 and U+2029, the line and
	// paragraph separators. A no-break space is somebody's choice, but in a
	// name it's as good a space as another.
	visible.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A subject line: one line, of a length a mail server takes, in which a
/// web address is only words. A `brand` with a dot in its name, such as
/// `Notes.app`, keeps it as it is where it stands alone: that's the app's
/// own word, and people search their mail for it.
pub(crate) fn subject(text: &str, brand: &str) -> String {
	headline(&cut(one_line(text), LONGEST_SUBJECT), brand)
}

/// The line an inbox shows after the subject, cleaned the same way.
pub(crate) fn headline(text: &str, brand: &str) -> String {
	let (text, brand) = (one_line(text), name(brand));

	if brand.is_empty() {
		return unlinked(&text);
	}

	let mut out = String::with_capacity(text.len());
	let mut from = 0;

	for (at, found) in text.match_indices(brand.as_str()) {
		let end = at + found.len();

		if stands_alone(&text[..at], &text[end..]) {
			out.push_str(&unlinked(&text[from..at]));
			out.push_str(found);
			from = end;
		}
	}

	out.push_str(&unlinked(&text[from..]));
	out
}

/// Whether what's between `before` and `after` is a word of its own, and not
/// part of a longer one someone typed, such as `login-Notes.app`: it may
/// have an opening quote or bracket before it, and punctuation after it.
fn stands_alone(before: &str, after: &str) -> bool {
	let opens = |character| matches!(character, '(' | '[' | '"' | '\'' | '“' | '‘' | '„' | '«');
	let closes = |character| {
		matches!(
			character,
			'.' | ',' | ';' | ':' | '!' | '?' | '…' | ')' | ']' | '"' | '\'' | '”' | '’' | '»'
		)
	};
	before
		.chars()
		.next_back()
		.is_none_or(|character| character.is_whitespace() || opens(character))
		&& after
			.trim_start_matches(closes)
			.chars()
			.next()
			.is_none_or(char::is_whitespace)
}

/// A name someone typed (a person, a team), on one line and no longer than
/// a name is.
pub(crate) fn name(text: &str) -> String {
	cut(one_line(text), LONGEST_NAME)
}

fn cut(text: String, most: usize) -> String {
	if text.chars().count() <= most {
		return text;
	}

	let kept: String = text.chars().take(most - 1).collect();
	format!("{}…", kept.trim_end())
}

/// `text` with a joiner that shows nothing where a mail app would otherwise
/// see a web address and make a link of it: after the `:` of `://`, and
/// after a `.` between a letter or digit and a letter. An email address
/// stays as it is, so it can still be copied.
pub(crate) fn unlinked(text: &str) -> String {
	text.split_inclusive(char::is_whitespace)
		.map(|word| {
			if is_address(word.trim_end()) {
				word.to_owned()
			} else {
				unlinked_word(word)
			}
		})
		.collect()
}

fn unlinked_word(word: &str) -> String {
	const JOINER: char = '\u{200c}';
	let mut out = String::with_capacity(word.len());
	let mut before = ' ';
	let mut characters = word.chars().peekable();

	while let Some(character) = characters.next() {
		out.push(character);
		let after = characters.peek().copied().unwrap_or(' ');
		let links = match character {
			':' => after == '/',
			'.' => before.is_alphanumeric() && after.is_alphabetic(),
			_ => false,
		};

		if links {
			out.push(JOINER);
		}

		before = character;
	}

	out
}

/// Whether `text` is an email address and nothing more than the stop or
/// comma after it. One with a dot and anything unusual before its `@` isn't,
/// and nor is one whose domain couldn't be on the web: a mail app would find
/// the web address in `evil.example?a@b.example` and `evil.example@b`.
fn is_address(text: &str) -> bool {
	let plain = |part: &str, also: &[char]| {
		!part.is_empty()
			&& part
				.chars()
				.all(|character| character.is_alphanumeric() || also.contains(&character))
	};
	text.trim_end_matches(['.', ',', ';', ':', '!', '?'])
		.split_once('@')
		.is_some_and(|(local, domain)| {
			let is_domain = domain.split('.').all(|label| plain(label, &['-']))
				&& domain.rsplit_once('.').is_some_and(|(_, last)| {
					last.starts_with("xn--")
						|| last.chars().count() > 1 && last.chars().all(char::is_alphabetic)
				});
			let has_no_web_address = !local.is_empty() && !local.contains(['.', ':', '/']);
			(has_no_web_address || plain(local, &['.', '_', '-', '+'])) && is_domain
		})
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_name_is_one_visible_line() {
		assert_eq!(
			one_line(" Ada\r\nBcc: all@example.com\u{2028}\t x\u{0} "),
			"Ada Bcc: all@example.com x"
		);
		assert_eq!(one_line("a\u{202e}b\u{200b}c\u{feff}"), "abc");
		assert_eq!(
			one_line("👩\u{200d}🚀 می\u{200c}خواهم"),
			"👩\u{200d}🚀 می\u{200c}خواهم"
		);
	}

	#[test]
	fn long_names_and_subjects_are_cut() {
		assert_eq!(name(&"x".repeat(80)), "x".repeat(80));
		let long = name(&"é".repeat(81));
		assert_eq!(long.chars().count(), 80);
		assert!(long.ends_with("é…"));
		assert_eq!(subject(&"x".repeat(500), "").chars().count(), 200);
	}

	#[test]
	fn only_the_brand_keeps_a_web_address_in_a_subject() {
		assert_eq!(
			subject("Join evil.com\r\non Notes.app", "Notes.app"),
			"Join evil.\u{200c}com on Notes.app"
		);
		assert_eq!(subject("Join evil.com", ""), "Join evil.\u{200c}com");
		assert_eq!(subject("Your Notes code", "Notes"), "Your Notes code");
	}

	#[test]
	fn a_name_that_only_contains_the_brand_is_not_the_brand() {
		for (brand, typed) in [
			("Notes", "login-Notes.com"),
			("Notes", "Notes.com"),
			("Notes", "https://Notes/evil.com"),
			("Notes.com", "login-Notes.com"),
			("Notes.com", "evil.Notes.com"),
			("Notes.com", "Notes.com.evil.example"),
			("Notes.com", "Notes.com/evil"),
			("Notes.com", "Notes.com-login"),
			("Notes.com", "me@Notes.com:8080"),
		] {
			let subject = subject(&format!("Join {typed} on {brand}"), brand);
			assert!(!subject.contains(typed), "{subject}");
			assert!(subject.ends_with(&format!(" on {brand}")), "{subject}");
		}

		for kept in [
			"Notes.com: a code",
			"Is it (Notes.com)?",
			"On \u{201c}Notes.com.\u{201d}",
		] {
			assert_eq!(subject(kept, "Notes.com"), kept);
		}
	}

	#[test]
	fn a_name_that_is_a_web_address_is_not_one_a_mail_app_links() {
		assert_eq!(
			unlinked("https://evil.example/win"),
			"https:\u{200c}//evil.\u{200c}example/win"
		);
		assert_eq!(unlinked("www.evil.com"), "www.\u{200c}evil.\u{200c}com");
		assert_eq!(
			unlinked("Hi: see 2.5 and £36.00. Bye"),
			"Hi: see 2.5 and £36.00. Bye"
		);
		assert_eq!(unlinked("ada.b@mail.example"), "ada.b@mail.example");
		assert_eq!(
			unlinked("a_b+c.d@e-f.example, o'brien@mail.example"),
			"a_b+c.d@e-f.example, o'brien@mail.example"
		);
		assert_eq!(
			unlinked("This is\u{a0}ada@mail.example. Bye"),
			"This is\u{a0}ada@mail.example. Bye"
		);
		// An address in words, or a link dressed as one, isn't an address.
		for dressed in [
			"a@b evil.com",
			"evil.com/@b",
			"evil.com?a@b",
			"evil.com#a@b",
			"evil.com,a@b",
			"a@b?evil.com",
			"a@b@evil.com",
			"@evil.com",
			"https:a@b.com",
			"evil.com@x",
			"evil.com@x.",
			"evil.com@.x",
			"evil.com@x..example",
			"evil.com@10.0.0.1",
			"evil.com@b.xn--/evil",
		] {
			assert!(unlinked(dressed).contains(".\u{200c}com"), "{dressed}");
		}
	}
}
