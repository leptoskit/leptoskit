//! The two limits past which Gmail quietly shows less of an email.

use std::fmt;

/// The most bytes of HTML Gmail shows before it cuts the email short with
/// "[Message clipped]". Google publishes no number: people know it as
/// 102 KB, and [measured emails](https://github.com/hteumeuleu/email-bugs/issues/41)
/// were cut from 99,507 bytes, so this stays under that.
pub const GMAIL_HTML_BYTES: usize = 99_000;

/// The most bytes of `<style>` Gmail reads. It
/// [drops a style element](https://github.com/hteumeuleu/email-bugs/issues/90)
/// that goes past them, and with it every phone and dark-mode rule.
pub const GMAIL_STYLE_BYTES: usize = 16_384;

/// Something a mail app would do to an email that its author wouldn't want.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Problem {
	/// Gmail cuts the end off: the HTML is longer than
	/// [`GMAIL_HTML_BYTES`].
	Clipped {
		/// How long the HTML is.
		bytes: usize,
	},
	/// Gmail drops styles: they're longer than [`GMAIL_STYLE_BYTES`].
	StylesDropped {
		/// How long the styles are.
		bytes: usize,
	},
}

impl fmt::Display for Problem {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::Clipped { bytes } => write!(
				formatter,
				"Gmail cuts this email short: its HTML is {bytes} bytes, over {GMAIL_HTML_BYTES}"
			),
			Self::StylesDropped { bytes } => write!(
				formatter,
				"Gmail drops this email's phone and dark-mode styles: they are {bytes} bytes, \
				 over {GMAIL_STYLE_BYTES}"
			),
		}
	}
}

/// What Gmail would cut from `html`, a whole rendered email. Empty when it
/// shows all of it.
#[must_use]
pub fn check(html: &str) -> Vec<Problem> {
	let styles = style_bytes(html);
	let mut problems = Vec::new();

	if html.len() > GMAIL_HTML_BYTES {
		problems.push(Problem::Clipped { bytes: html.len() });
	}

	if styles > GMAIL_STYLE_BYTES {
		problems.push(Problem::StylesDropped { bytes: styles });
	}

	problems
}

fn style_bytes(html: &str) -> usize {
	html.split("<style")
		.skip(1)
		.filter_map(|rest| {
			let (_, css) = rest.split_once('>')?;
			let (css, _) = css.split_once("</style>")?;
			Some(css.len())
		})
		.sum()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn an_email_at_the_limits_is_whole_and_a_byte_more_is_not() {
		let html = "x".repeat(GMAIL_HTML_BYTES);
		assert_eq!(check(&html), []);
		assert_eq!(
			check(&format!("{html}x")),
			[Problem::Clipped {
				bytes: GMAIL_HTML_BYTES + 1
			}]
		);

		let half = "y".repeat(GMAIL_STYLE_BYTES / 2);
		let styles = format!("<style type=\"text/css\">{half}</style><style>{half}</style>");
		assert_eq!(check(&styles), []);
		assert_eq!(
			check(&format!("{styles}<style>z</style>")),
			[Problem::StylesDropped {
				bytes: GMAIL_STYLE_BYTES + 1
			}]
		);
	}
}
