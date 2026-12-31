//! Reads a browser's stack trace as the frames of a crash report.

use crate::crash::Frame;
use crate::crash::MAX_FRAMES;
use crate::crash::Place;
use crate::crash::SourceFile;
use crate::crash::Symbol;

/// The frames in `stack`, innermost first. Browsers write a stack as text,
/// each in a way of its own, and a line that isn't a frame is left out.
pub(super) fn frames(stack: &str) -> Vec<Frame> {
	stack.lines().filter_map(frame).take(MAX_FRAMES).collect()
}

/// One line: `at name (source)` or `at source` in Chrome, and `name@source`
/// in Firefox and Safari.
///
/// A line of the error's message can be among them, when something changed the
/// message after the error was made. So a name alone isn't a frame: the line
/// has to say which address it's from, and where in it.
fn frame(line: &str) -> Option<Frame> {
	let line = line.trim();
	let (name, source) = match line.strip_prefix("at ") {
		Some(rest) => rest
			.strip_suffix(')')
			.and_then(|rest| rest.rsplit_once(" ("))
			.unwrap_or(("", rest)),
		None => line.split_once('@')?,
	};

	if source != "[wasm code]" && !is_address(source) {
		return None;
	}

	// Chrome writes a Wasm function's module before its name.
	let name = name.split_once(".wasm.").map_or(name, |(_, name)| name);
	// `app.wasm:wasm-function[12]:0x3f`, or in Safari the name is it.
	let function = line
		.split_once("wasm-function[")
		.and_then(|(_, rest)| rest.split_once(']'))
		.and_then(|(index, _)| index.parse().ok());
	let frame = Frame {
		symbol: Symbol::simplified(name),
		function,
		place: if function.is_some() {
			byte(source)
		} else {
			place(source)
		},
	};
	(function.is_some() || frame.place.is_some()).then_some(frame)
}

/// Whether `source` starts with a scheme, as in `https://app.example`.
fn is_address(source: &str) -> bool {
	source.split_once("://").is_some_and(|(scheme, _)| {
		!scheme.is_empty()
			&& scheme
				.chars()
				.all(|letter| letter.is_ascii_alphanumeric() || "+-.".contains(letter))
	})
}

/// `https://app.example/pkg/app.js:12:34`, without where it was served.
fn place(source: &str) -> Option<Place> {
	let mut parts = source.rsplitn(3, ':');
	let column = parts.next()?.parse().ok()?;
	let line = parts.next()?.parse().ok()?;
	let file = SourceFile::within_project(parts.next()?)?;
	Some(Place { file, line, column })
}

/// `https://app.example/pkg/app_bg.wasm:wasm-function[12]:0x3f`, as byte 0x3f
/// of the module. Safari doesn't say which module it was.
fn byte(source: &str) -> Option<Place> {
	let (module, byte) = source.split_once(":wasm-function[")?;
	let (_, byte) = byte.split_once(":0x")?;
	Some(Place {
		file: SourceFile::within_project(module)?,
		line: 0,
		column: u32::from_str_radix(byte, 16).ok()?,
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	/// Each frame as `symbol function place`, with `-` for what isn't there.
	fn read(stack: &str) -> Vec<String> {
		frames(stack)
			.into_iter()
			.map(|frame| {
				let symbol = frame
					.symbol
					.map_or("-".into(), |name| name.as_str().to_owned());
				let function = frame.function.map_or("-".into(), |index| index.to_string());
				let place = frame.place.map_or("-".into(), |place| {
					format!("{}:{}:{}", place.file.as_str(), place.line, place.column)
				});
				format!("{symbol} {function} {place}")
			})
			.collect()
	}

	#[test]
	fn chrome() {
		let stack = "RuntimeError: unreachable
    at app_bg.wasm.app::budget::save::h0123456789abcdef (https://app.example/pkg/app_bg.wasm:wasm-function[812]:0x1f2e)
    at https://app.example/pkg/app_bg.wasm:wasm-function[77]:0x9
    at real (https://app.example/pkg/app.js?user=jane:120:14)
    at HTMLButtonElement.<anonymous> (https://app.example/pkg/app.js:9:1)
    at https://app.example/notes/jane:3:5";
		assert_eq!(
			read(stack),
			[
				"app::budget::save 812 app_bg.wasm:0:7982",
				"- 77 app_bg.wasm:0:9",
				"real - app.js:120:14",
				"HTMLButtonElement. - app.js:9:1",
			]
		);
	}

	#[test]
	fn firefox_and_safari() {
		let stack =
			"app::budget::save@https://app.example/pkg/app_bg.wasm:wasm-function[812]:0x1f2e
wasm-function[77]@[wasm code]
<?>.wasm-function[78]@[wasm code]
real@https://app.example/pkg/app.js:120:14
@https://app.example/pkg/app.js:9:1
[native code]";
		assert_eq!(
			read(stack),
			[
				"app::budget::save 812 app_bg.wasm:0:7982",
				"- 77 -",
				"- 78 -",
				"real - app.js:120:14",
				"- - app.js:9:1",
			]
		);
	}

	#[test]
	fn a_message_is_not_a_frame() {
		assert_eq!(
			read("Error: paid Jane 20\npaid jane@example.com:1:2"),
			[] as [&str; 0]
		);
	}

	/// `error.message = ...` leaves the old message in the stack, where the
	/// script that cuts it out no longer finds it.
	#[test]
	fn a_changed_message_of_many_lines_is_not_a_frame() {
		let message = "Error: Could not send this to
jane@example.com
jane@example.com:12:34
jane@[wasm code]
jane@example.com wasm-function[7]
at Jane
at Jane (home.js:1:2)
    at jane.doe (<anonymous>)
";
		assert_eq!(read(message), [] as [&str; 0]);

		let chrome = format!("{message}    at pay (https://app.example/pkg/app.js:120:14)");
		assert_eq!(read(&chrome), ["pay - app.js:120:14"]);

		let safari = format!("{message}wasm-function[77]@[wasm code]");
		assert_eq!(read(&safari), ["- 77 -"]);
	}

	#[test]
	fn a_long_stack_keeps_its_innermost_frames() {
		let stack = "at f (https://app.example/a.js:1:1)\n".repeat(MAX_FRAMES * 2);
		assert_eq!(read(&stack).len(), MAX_FRAMES);
	}
}
