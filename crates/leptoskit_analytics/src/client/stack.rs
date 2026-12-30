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
fn frame(line: &str) -> Option<Frame> {
	let line = line.trim();
	let (name, source) = match line.strip_prefix("at ") {
		Some(rest) => rest
			.strip_suffix(')')
			.and_then(|rest| rest.rsplit_once(" ("))
			.unwrap_or(("", rest)),
		None => line.split_once('@')?,
	};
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
		place: function.is_none().then(|| place(source)).flatten(),
	};
	let says_something = frame.symbol.is_some() || function.is_some() || frame.place.is_some();
	says_something.then_some(frame)
}

/// `https://app.example/pkg/app.js:12:34`, without where it was served.
fn place(source: &str) -> Option<Place> {
	let mut parts = source.rsplitn(3, ':');
	let column = parts.next()?.parse().ok()?;
	let line = parts.next()?.parse().ok()?;
	let file = SourceFile::within_project(parts.next()?)?;
	Some(Place { file, line, column })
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
				"app::budget::save 812 -",
				"- 77 -",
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
				"app::budget::save 812 -",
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

	#[test]
	fn a_long_stack_keeps_its_innermost_frames() {
		let stack = "at f (https://app.example/a.js:1:1)\n".repeat(MAX_FRAMES * 2);
		assert_eq!(read(&stack).len(), MAX_FRAMES);
	}
}
