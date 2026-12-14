//! Extracts valid Tailwind utility classes from Rust source files passed on
//! the command line and prints one compiled CSS stylesheet to stdout.

use std::collections::BTreeSet;
use std::io::Write as _;
use std::path::Path;

use leptoskit_native::tailwind::Tailwind;

fn main() -> Result<(), Box<dyn std::error::Error>> {
	let mut candidates = BTreeSet::new();
	for arg in std::env::args().skip(1) {
		collect_path(Path::new(&arg), &mut candidates)?;
	}

	let valid: Vec<&str> = candidates
		.iter()
		.map(String::as_str)
		.filter(|token| Tailwind::parse(token).is_ok())
		.collect();

	if !valid.is_empty() {
		let joined = valid.join(" ");
		let css = Tailwind::parse(&joined)?.css();
		std::io::stdout().write_all(css.as_bytes())?;
	}
	Ok(())
}

fn collect_path(path: &Path, out: &mut BTreeSet<String>) -> std::io::Result<()> {
	if path.is_dir() {
		for entry in std::fs::read_dir(path)? {
			collect_path(&entry?.path(), out)?;
		}
	} else if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
		let source = std::fs::read_to_string(path)?;
		scan_strings(&source, out);
	}
	Ok(())
}

fn scan_strings(source: &str, out: &mut BTreeSet<String>) {
	let bytes = source.as_bytes();
	let mut i = 0;
	while i < bytes.len() {
		if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'/') {
			i += 2;
			while i < bytes.len() && bytes[i] != b'\n' {
				i += 1;
			}
			continue;
		}
		if bytes[i] == b'"' {
			i += 1;
			let start = i;
			while i < bytes.len() && bytes[i] != b'"' {
				if bytes[i] == b'\\' {
					i += 2;
				} else {
					i += 1;
				}
			}
			for token in source[start..i.min(bytes.len())].split_ascii_whitespace() {
				if !token.is_empty() && token.len() <= 80 {
					out.insert(token.to_owned());
				}
			}
			i = i.saturating_add(1);
			continue;
		}
		i += 1;
	}
}
