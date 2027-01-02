//! Answers one request after another from a process that stays. A request is one line of
//! JSON on standard input and its reply one line on standard output, in the same order.
//!
//! A request holds the words of a command, and its reply is what that command prints with
//! the request's `id` added. So whatever a caller can do with a command it can do here, and
//! nothing else has to be learned. A mistake is a reply too, and the next line is read.
use crate::{
	failure::{Code, Failure, Result, envelope},
	strict::{self, Fault},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::io::{self, BufRead, Read, Write};

/// The commands that a request may hold. The others measure this very process, or print
/// something that is no reply.
pub const SERVED: [&str; 4] = ["describe", "check", "run", "query"];
/// Bytes of one request, far more than any command takes.
pub const MAX_LINE: usize = 1 << 20;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
	args: Vec<String>,
}

fn refused(fault: &Fault) -> Failure {
	Failure::new(
		Code::Usage,
		format!("the request is not valid: {}", fault.message),
		r#"send one object a line: {"id": ANY, "args": ["query", "FOLDER", "status"]}"#,
	)
	.field(fault.path.as_str())
}

// The id comes back as it was sent, or null when there is none. So does that of a request
// that is wrong elsewhere, as long as it can be read.
fn parsed(line: &[u8]) -> (Value, Result<Vec<String>>) {
	let mut id = Value::Null;
	let args = std::str::from_utf8(line)
		.map_err(|_| Fault::at("", "it is not UTF-8 text"))
		.and_then(strict::parse)
		.and_then(|mut request| {
			let fields = request.as_object_mut();
			id = fields.and_then(|f| f.remove("id")).unwrap_or_default();
			strict::read(request)
		})
		.map_err(|fault| refused(&fault))
		.and_then(|Request { args }| served(args));
	(id, args)
}

fn served(args: Vec<String>) -> Result<Vec<String>> {
	let command = args.first().map(String::as_str).unwrap_or_default();

	if !SERVED.contains(&command) {
		return Err(Failure::new(
			Code::Usage,
			format!("`{command}` is not a command that a request may hold"),
			"send one of the allowed, or run it in a process of its own",
		)
		.field("args[0]")
		.allowed(json!(SERVED)));
	}

	if let Some(at) = args.iter().position(|arg| arg == "--pretty") {
		return Err(Failure::new(
			Code::Usage,
			"`--pretty` does not apply here: a reply is one line",
			"leave it out",
		)
		.field(format!("args[{at}]")));
	}

	Ok(args)
}

// The next line without its end, or the refusal of one that is too long. Nothing when
// there are no more.
fn next_line(requests: &mut impl BufRead) -> io::Result<Option<Result<Vec<u8>>>> {
	let mut line = Vec::new();
	let most = MAX_LINE as u64 + 1;

	if requests.by_ref().take(most).read_until(b'\n', &mut line)? == 0 {
		return Ok(None);
	}

	if line.last() == Some(&b'\n') {
		line.pop();
	} else if line.len() > MAX_LINE {
		// Whatever is left of it is no request of its own.
		requests.skip_until(b'\n')?;
		return Ok(Some(Err(Failure::new(
			Code::LimitExceeded,
			"the request is longer than any command",
			format!("keep each line within {MAX_LINE} bytes"),
		)
		.allowed(json!([0, MAX_LINE])))));
	}

	Ok(Some(Ok(line)))
}

/// Replies to each request until there are no more. A reply goes out before the next
/// request is read, so a caller may wait for it or send several at once.
pub fn serve(
	requests: &mut impl BufRead,
	replies: &mut impl Write,
	mut answer: impl FnMut(&[String]) -> Result<Value>,
) -> io::Result<()> {
	while let Some(line) = next_line(requests)? {
		if line.as_ref().is_ok_and(|line| line.trim_ascii().is_empty()) {
			continue;
		}

		let (id, args) = match line {
			Ok(line) => parsed(&line),
			Err(failure) => (Value::Null, Err(failure)),
		};
		let mut reply = envelope(&args.and_then(|args| answer(&args)));
		reply["id"] = id;
		writeln!(replies, "{reply}")?;
		replies.flush()?;
	}

	Ok(())
}

#[cfg(test)]
mod tests;
