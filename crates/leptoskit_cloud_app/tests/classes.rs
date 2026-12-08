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
	"SKETCH_FONT",
	"MONO_FONT_FULL",
	"SKETCH_FONT_FULL",
	"FAVICON_PATH",
];

#[test]
fn every_class_in_the_sources_compiles() {
	let mut lists = Vec::new();
	collect(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut lists);
	assert!(lists.len() > 300, "found only {} class lists", lists.len());

	let failures: Vec<String> = lists
		.iter()
		.filter_map(|(place, classes)| {
			Tailwind::parse(classes)
				.err()
				.map(|error| format!("{place}: `{classes}`: {error}"))
		})
		.collect();

	assert!(failures.is_empty(), "classes that don't compile:\n{}", failures.join("\n"));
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

			let is_name = constant.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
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
