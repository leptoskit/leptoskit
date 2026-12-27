//! As much of Chromium's `DevTools` protocol as it takes to ask a page on an
//! Android device a question. `adb` connects to the socket, because a phone
//! doesn't let its own shell do that.

use std::time::Duration;

use base64::Engine as _;
use serde::Deserialize;
use serde_json::Value;
use serde_json::json;

use super::Error;
use super::remote::Remote;
use super::tools;
use super::tools::Conversation;

/// Long enough for a page that is busy. A tab in the background never answers.
const ANSWER: Duration = Duration::from_millis(1500);

/// The browser itself always answers, but its machine may be far away.
const CONNECTION: Duration = Duration::from_secs(5);

// How a web socket frames its messages: RFC 6455, section 5.2.
const LAST_FRAME: u8 = 0x80;
const KIND: u8 = 0x0F;
const TEXT: u8 = 1;
const BINARY: u8 = 2;
const CLOSE: u8 = 8;
const MASKED: u8 = 0x80;
const SIZE: u8 = 0x7F;
const SHORT_SIZE: u8 = 126;
const LONG_SIZE: u8 = 127;

/// A socket that a browser or a web view listens on.
#[derive(Clone, Copy)]
pub(super) struct Socket<'a> {
	pub(super) remote: Option<&'a Remote>,
	pub(super) serial: &'a str,
	pub(super) name: &'a str,
}

/// A page that a browser has open.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(super) struct Tab {
	#[serde(default)]
	pub(super) title: String,
	#[serde(default)]
	pub(super) url: String,
	#[serde(default, rename = "type")]
	kind: String,
	#[serde(default, rename = "webSocketDebuggerUrl")]
	address: String,
}

impl Tab {
	/// The path that the page is asked at.
	fn path(&self) -> Option<&str> {
		self.address
			.find("/devtools")
			.map(|start| &self.address[start..])
	}
}

impl Socket<'_> {
	fn connect(&self) -> Result<Conversation, Error> {
		let service = format!("localabstract:{}", self.name);
		let mut command = tools::adb_command(self.remote, self.serial, &["raw", &service])?;
		Conversation::start(&mut command)
	}

	/// The open pages, with the one that was used last in front.
	pub(super) fn tabs(&self) -> Result<Vec<Tab>, Error> {
		let mut line = self.connect()?;
		line.say(b"GET /json/list HTTP/1.1\r\nHost: localhost\r\n\r\n")?;
		let headers = line.hear(CONNECTION, headers)?;
		let length = content_length(&headers)
			.ok_or_else(|| Error::Response("an answer without a length".to_owned()))?;
		let body = line.hear(CONNECTION, |heard| {
			(heard.len() >= length).then(|| (length, heard[..length].to_vec()))
		})?;
		let tabs: Vec<Tab> = serde_json::from_slice(&body)
			.map_err(|error| Error::Response(format!("the list of open pages: {error}")))?;

		Ok(tabs
			.into_iter()
			.filter(|tab| tab.kind == "page" && tab.path().is_some())
			.collect())
	}

	/// Opens a line to one page.
	pub(super) fn open(&self, tab: &Tab) -> Result<Page, Error> {
		let path = tab.path().unwrap_or_default();
		let key = base64::engine::general_purpose::STANDARD.encode([0; 16]);
		let mut line = self.connect()?;
		line.say(
			format!(
				"GET {path} HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: \
				 Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: {key}\r\n\r\n"
			)
			.as_bytes(),
		)?;
		let answer = line.hear(CONNECTION, headers)?;

		if answer.contains(" 101 ") {
			Ok(Page { line, asked: 0 })
		} else {
			Err(Error::Response("the page takes no questions".to_owned()))
		}
	}
}

/// A line to one page.
pub(super) struct Page {
	line: Conversation,
	asked: u64,
}

impl Page {
	/// Runs an expression in the page and returns its value.
	pub(super) fn evaluate(&mut self, expression: &str) -> Result<Value, Error> {
		self.asked += 1;
		let call = json!({
			"id": self.asked,
			"method": "Runtime.evaluate",
			"params": { "expression": expression, "returnByValue": true },
		});
		self.line.say(&framed(call.to_string().as_bytes()))?;

		loop {
			let message = self.line.hear(ANSWER, message)?;
			let mut answer: Value = serde_json::from_slice(&message)
				.map_err(|error| Error::Response(format!("the page's answer: {error}")))?;

			if answer["id"] == self.asked {
				return Ok(answer["result"]["result"]["value"].take());
			}
		}
	}
}

/// Takes the headers of an answer, with the empty line after them.
fn headers(heard: &[u8]) -> Option<(usize, String)> {
	let end = heard.windows(4).position(|part| part == b"\r\n\r\n")? + 4;
	Some((end, String::from_utf8_lossy(&heard[..end]).into_owned()))
}

fn content_length(headers: &str) -> Option<usize> {
	headers
		.lines()
		.filter_map(|line| line.split_once(':'))
		.find(|(name, _)| name.eq_ignore_ascii_case("content-length"))?
		.1
		.trim()
		.parse()
		.ok()
}

/// Frames one message. What a client sends has to be masked, if only with
/// zeros.
fn framed(message: &[u8]) -> Vec<u8> {
	let mut frame = vec![LAST_FRAME | TEXT, MASKED | LONG_SIZE];
	frame.extend((message.len() as u64).to_be_bytes());
	frame.extend([0; 4]);
	frame.extend(message);
	frame
}

/// Takes one message, which may come in several frames. It is empty when the
/// page hung up.
fn message(heard: &[u8]) -> Option<(usize, Vec<u8>)> {
	let mut message = Vec::new();
	let mut at = 0;

	loop {
		let first = *heard.get(at)?;
		let (start, size) = frame_size(heard, at + 1)?;
		let part = heard.get(start..start.checked_add(size)?)?;
		at = start + size;

		match first & KIND {
			CLOSE => return Some((at, Vec::new())),
			0..=BINARY => message.extend(part),
			// A ping.
			_ => continue,
		}

		if first & LAST_FRAME != 0 {
			return Some((at, message));
		}
	}
}

/// Where the content of a frame starts, and how long it is.
fn frame_size(heard: &[u8], at: usize) -> Option<(usize, usize)> {
	let start = at + 1;

	match heard.get(at)? & SIZE {
		SHORT_SIZE => {
			let size = heard.get(start..start + 2)?.try_into().ok()?;
			Some((start + 2, usize::from(u16::from_be_bytes(size))))
		}
		LONG_SIZE => {
			let size = heard.get(start..start + 8)?.try_into().ok()?;
			Some((start + 8, usize::try_from(u64::from_be_bytes(size)).ok()?))
		}
		size => Some((start, usize::from(size))),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// What a server sends: the same frame without a mask.
	fn sent(kind: u8, content: &[u8]) -> Vec<u8> {
		let mut frame = vec![kind];

		if let Ok(size @ 0..126) = u8::try_from(content.len()) {
			frame.push(size);
		} else {
			frame.push(SHORT_SIZE);
			frame.extend(u16::try_from(content.len()).unwrap().to_be_bytes());
		}

		frame.extend(content);
		frame
	}

	#[test]
	fn an_answer_is_read_once_all_of_it_is_there() {
		let long = vec![b'x'; 300];
		let mut heard = sent(TEXT, b"ab");
		heard.extend(sent(LAST_FRAME | 9, b"ping"));
		heard.extend(sent(LAST_FRAME, &long));
		let whole = heard.len();
		heard.extend(sent(LAST_FRAME | TEXT, b"next"));

		assert_eq!(message(&heard[..whole - 1]), None);
		let (used, first) = message(&heard).unwrap();
		assert_eq!(used, whole);
		assert_eq!(first, [b"ab".as_slice(), &long].concat());
		assert_eq!(message(&heard[used..]).unwrap().1, b"next");
		assert_eq!(message(&sent(LAST_FRAME | CLOSE, b"")).unwrap().1, b"");
	}

	#[test]
	fn a_question_is_masked_and_says_how_long_it_is() {
		let frame = framed(b"{}");

		assert_eq!(frame[..2], [0x81, 0xFF]);
		assert_eq!(frame[2..10], 2u64.to_be_bytes());
		assert_eq!(&frame[10..], b"\0\0\0\0{}");
	}

	#[test]
	fn the_length_of_a_list_is_in_its_headers() {
		let answer = b"HTTP/1.1 200 OK\r\nContent-Length:448\r\nX: y\r\n\r\n[]";
		let (used, said) = headers(answer).unwrap();

		assert_eq!(&answer[used..], b"[]");
		assert_eq!(content_length(&said), Some(448));
		assert_eq!(headers(b"HTTP/1.1 200 OK\r\n"), None);
	}
}
