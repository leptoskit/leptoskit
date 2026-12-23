//! Every class the console writes compiles. An unsupported class (such as
//! `items-baseline`) doesn't fail the build: leptoskit rejects it while
//! drawing, which panics the browser's client on the page that uses it.
//! This reads the sources for each literal class list (in `.class(…)`,
//! `style.rs`'s constants and the drop-ins' look) and parses it, so one
//! fails here instead.

use std::fs;
use std::path::Path;

use leptoskit::prelude::Tailwind;

/// `style.rs` constants that are paths, file names or CSS, not classes.
const NOT_CLASSES: &[&str] = &[
	"FONT_PATH",
	"MONO_FONT",
	"TEXT_FONT",
	"MONO_FONT_FULL",
	"TEXT_FONT_FULL",
	"FAVICON_PATH",
];

#[test]
fn every_class_in_the_sources_compiles() {
	let mut lists = Vec::new();
	collect(
		&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
		&mut lists,
	);
	assert!(lists.len() > 300, "found only {} class lists", lists.len());

	let failures: Vec<String> = lists
		.iter()
		.filter_map(|(place, classes)| {
			Tailwind::parse(classes)
				.err()
				.map(|error| format!("{place}: `{classes}`: {error}"))
		})
		.collect();

	assert!(
		failures.is_empty(),
		"classes that don't compile:\n{}",
		failures.join("\n")
	);
}

fn collect(dir: &Path, lists: &mut Vec<(String, String)>) {
	let mut entries: Vec<_> = fs::read_dir(dir)
		.expect("the sources")
		.map(|entry| entry.expect("an entry").path())
		.collect();
	entries.sort();

	for path in entries {
		if path.is_dir() {
			collect(&path, lists);
		} else if path.extension().is_some_and(|extension| extension == "rs") {
			let source = fs::read_to_string(&path).expect("a source file");
			let name = path.display().to_string();
			from_source(&name, &source, lists);
		}
	}
}

fn from_source(name: &str, source: &str, lists: &mut Vec<(String, String)>) {
	// Every literal inside `.class(…)`, including both arms of an `if`.
	for (at, _) in source.match_indices(".class(") {
		let call = balanced(&source[at + ".class(".len()..]);

		for literal in literals(call) {
			lists.push((format!("{name}@{at}"), literal));
		}
	}

	// The class constants.
	if name.ends_with("style.rs") {
		for (at, _) in source.match_indices("pub const ") {
			let rest = &source[at + "pub const ".len()..];
			let Some((constant, after)) = rest.split_once(": &str =") else {
				continue;
			};

			let is_name = constant
				.chars()
				.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');

			if !is_name || NOT_CLASSES.contains(&constant) {
				continue;
			}

			let end = after.find(';').unwrap_or(after.len());

			for literal in literals(&after[..end]) {
				lists.push((format!("{name}:{constant}"), literal));
			}
		}
	}

	// The drop-ins' look, written as match arms.
	if let Some(start) = source.find("const fn own_look(") {
		let body = &source[start..];
		let end = body.find("\n}\n").unwrap_or(body.len());

		for literal in literals(&body[..end]) {
			lists.push((format!("{name}:own_look"), literal));
		}
	}
}

/// What's between the opening parenthesis already passed and its match.
fn balanced(text: &str) -> &str {
	let mut depth = 1;
	let mut chars = text.char_indices();

	while let Some((index, c)) = chars.next() {
		match c {
			'"' => skip_string(&mut chars),
			'(' => depth += 1,
			')' => {
				depth -= 1;
				if depth == 0 {
					return &text[..index];
				}
			}
			_ => {}
		}
	}

	text
}

fn skip_string(chars: &mut std::str::CharIndices<'_>) {
	while let Some((_, c)) = chars.next() {
		match c {
			'\\' => {
				chars.next();
			}
			'"' => return,
			_ => {}
		}
	}
}

/// The plain string literals in `text`, with line continuations joined as
/// Rust joins them. A literal with `{` is a format string, not classes.
fn literals(text: &str) -> Vec<String> {
	let mut found = Vec::new();
	let mut chars = text.chars().peekable();

	while let Some(c) = chars.next() {
		if c != '"' {
			continue;
		}

		let mut literal = String::new();

		while let Some(c) = chars.next() {
			match c {
				'\\' => match chars.next() {
					Some('\n') => {
						while chars.peek().is_some_and(|c| c.is_whitespace()) {
							chars.next();
						}
					}
					Some(other) => literal.push(other),
					None => {}
				},
				'"' => break,
				other => literal.push(other),
			}
		}

		if !literal.contains('{') && !literal.trim().is_empty() {
			found.push(literal);
		}
	}

	found
}

/// No string the console draws holds a tab. A line continuation that loses
/// its `\` keeps the next line's indent inside the sentence, and every
/// element in the browser is `white-space: pre-wrap`, so the tabs show as
/// holes in the words.
#[test]
fn no_sentence_holds_a_tab() {
	let mut found = Vec::new();
	tabs_in(
		&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
		&mut found,
	);
	assert!(
		found.is_empty(),
		"strings with a tab in them:\n{}",
		found.join("\n")
	);
}

fn tabs_in(dir: &Path, found: &mut Vec<String>) {
	for entry in fs::read_dir(dir).expect("the sources") {
		let path = entry.expect("an entry").path();
		// The server's own strings aren't drawn (its tests keep JSON in
		// raw strings).
		if path.is_dir() && !path.ends_with("server") {
			tabs_in(&path, found);
		} else if path.extension().is_some_and(|extension| extension == "rs") {
			let source = fs::read_to_string(&path).expect("a source file");

			for line in lines_with_tabbed_strings(&source) {
				found.push(format!("{}:{line}", path.display()));
			}
		}
	}
}

/// How many hashes open the raw string whose `r` was just read, or `None`
/// when that `r` is only a letter.
fn raw_string_hashes(after: &std::iter::Peekable<std::str::Chars<'_>>) -> Option<usize> {
	let mut ahead = after.clone();
	let mut hashes = 0;

	while ahead.peek() == Some(&'#') {
		ahead.next();
		hashes += 1;
	}

	(ahead.next() == Some('"')).then_some(hashes)
}

/// Reads what follows a string's backslash, and answers how many lines it
/// passes: none for an escape; a line continuation skips the next line's
/// indent.
fn lines_escaped(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> usize {
	if chars.next() != Some('\n') {
		return 0;
	}

	let mut passed = 1;

	while let Some(next) = chars.next_if(|next| next.is_whitespace()) {
		passed += usize::from(next == '\n');
	}

	passed
}

/// The lines (from 1) where a string literal holds a tab, skipping
/// comments and character literals.
fn lines_with_tabbed_strings(source: &str) -> Vec<usize> {
	let mut lines = Vec::new();
	let mut line = 1;
	let mut chars = source.chars().peekable();
	let mut in_string = false;

	while let Some(character) = chars.next() {
		if character == '\n' {
			line += 1;
		}

		if in_string {
			match character {
				'\\' => line += lines_escaped(&mut chars),
				'"' => in_string = false,
				'\t' if lines.last() != Some(&line) => lines.push(line),
				_ => {}
			}

			continue;
		}

		match character {
			// A raw string, up to its closing quote and hashes: the quotes
			// inside it end nothing.
			'r' if raw_string_hashes(&chars).is_some() => {
				let hashes = raw_string_hashes(&chars).unwrap_or_default();
				let end = format!("\"{}", "#".repeat(hashes));
				let mut read = String::new();
				chars.by_ref().take(hashes + 1).for_each(drop);

				for inside in chars.by_ref() {
					read.push(inside);

					match inside {
						'\n' => line += 1,
						'\t' if lines.last() != Some(&line) => lines.push(line),
						_ => {}
					}

					if read.ends_with(&end) {
						break;
					}
				}
			}
			'"' => in_string = true,
			'/' if chars.peek() == Some(&'/') => {
				for skipped in chars.by_ref() {
					if skipped == '\n' {
						line += 1;
						break;
					}
				}
			}
			// A character literal such as '"' or '\'', not a lifetime.
			'\'' => {
				let mut ahead = chars.clone();
				match (ahead.next(), ahead.next()) {
					(Some('\\'), _) => {
						chars.next();
						chars.next();
						while chars.next().is_some_and(|c| c != '\'') {}
					}
					(Some(_), Some('\'')) => {
						chars.next();
						chars.next();
					}
					_ => {}
				}
			}

			_ => {}
		}
	}

	lines
}

#[test]
fn a_tab_is_found_in_plain_and_raw_strings_only() {
	let source = concat!(
		"\tlet a = \"x\ty\";\n",
		"\tlet b = r#\"one \"two\" http://x\n\tthree\"#;\n",
		"\tlet c = 1; // \"a\tb\"\n",
		"\tlet d = \"plain\";\n",
	);
	assert_eq!(lines_with_tabbed_strings(source), [1, 3]);
}
