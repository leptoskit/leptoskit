//! Every template in one page, to look at a brand before it sends.

use std::fmt::Write as _;

use crate::Brand;
use crate::Detail;
use crate::Message;
use crate::WebUrl;
use crate::escape::escape_attr;
use crate::escape::escape_html;
use crate::templates::ActionLink;
use crate::templates::Invitation;
use crate::templates::LineItem;
use crate::templates::LinkPurpose;
use crate::templates::OneTimeCode;
use crate::templates::Receipt;
use crate::templates::ReceiptKind;
use crate::templates::Reminder;
use crate::templates::SecurityNotice;
use crate::templates::Welcome;

const DARK: &str = "@media (prefers-color-scheme: dark)";

const STYLE: &str = "
:root{color-scheme:light;font:16px/1.5 system-ui,sans-serif}
body{margin:0;padding:32px;background:#e9e9ee;color:#17171c}
h1{margin:0 0 8px}h2{margin:48px 0 4px}p{margin:0 0 12px}
fieldset{border:0;padding:0;margin:24px 0}label{margin-right:20px}
.frames{display:flex;gap:24px;align-items:flex-start;overflow-x:auto}
iframe{border:0;width:640px;height:760px;flex:none;border-radius:6px}
body:has(#phone:checked) iframe{width:390px}
pre{white-space:pre-wrap;max-width:640px;padding:16px;border-radius:6px;background:#fff}
.problem{color:#a3210b;font-weight:600}
";

/// Fits each frame to its email. The frames run no scripts of their own.
const FIT: &str = "
const fit = frame => {
	frame.style.height = '0';
	frame.style.height = frame.contentDocument.documentElement.scrollHeight + 'px';
};
const all = () => document.querySelectorAll('iframe').forEach(fit);
addEventListener('load', all);
document.querySelectorAll('input').forEach(input => input.addEventListener('change', all));
";

/// A web page with every [template](crate::templates) in `brand`'s look,
/// light and dark, at the width of a phone and of a desktop, each with its
/// plain text. It also shows what a reader with pictures off sees, and
/// names any colours that are hard to read and any email Gmail would cut.
///
/// The people, places and amounts in it are invented, and nothing is sent.
///
/// ```no_run
/// use leptoskit_email::Brand;
/// use leptoskit_email::Color;
/// use leptoskit_email::gallery;
///
/// let brand = Brand::new("Notes", Color::hex(0x3b5bdb));
/// std::fs::write("emails.html", gallery(&brand))?;
/// # Ok::<(), std::io::Error>(())
/// ```
#[must_use]
pub fn gallery(brand: &Brand) -> String {
	let name = escape_html(&brand.name);
	let mut page = format!(
		"<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><meta name=\"viewport\" \
		 content=\"width=device-width\"><title>{name} emails</title><style>{STYLE}</style>\
		 <h1>{name} emails</h1><p>Light, then dark. Everything in them is invented.</p>\
		 <fieldset><label><input type=\"radio\" name=\"width\" id=\"desktop\" checked> 640 pixels \
		 wide</label><label><input type=\"radio\" name=\"width\" id=\"phone\"> 390 pixels \
		 wide</label></fieldset>"
	);

	for problem in brand.hard_to_read() {
		push_problem(&mut page, &problem);
	}

	let samples = samples(brand);

	for (title, message) in &samples {
		let _ = write!(
			page,
			"<h2>{title}</h2><p><strong>{}</strong></p>",
			escape_html(&message.subject)
		);

		for problem in message.problems() {
			push_problem(&mut page, &problem.to_string());
		}

		page.push_str("<div class=\"frames\">");
		push_frame(
			&mut page,
			&format!("{title}, light"),
			&in_light(&message.html),
		);
		push_frame(
			&mut page,
			&format!("{title}, dark"),
			&in_dark(&message.html),
		);
		let _ = write!(
			page,
			"</div><details><summary>Plain text</summary><pre>{}</pre></details>",
			escape_html(&message.text)
		);
	}

	if let Some((_, message)) = samples.first() {
		page.push_str("<h2>With pictures off</h2><div class=\"frames\">");
		push_frame(
			&mut page,
			"With pictures off",
			&in_light(&message.html).replace("<img src=\"", "<img data-src=\""),
		);
		page.push_str("</div>");
	}

	let _ = write!(page, "<script>{FIT}</script></html>");
	page
}

fn push_problem(page: &mut String, problem: &str) {
	let _ = write!(page, "<p class=\"problem\">{}</p>", escape_html(problem));
}

fn push_frame(page: &mut String, title: &str, html: &str) {
	let _ = write!(
		page,
		"<iframe title=\"{}\" sandbox=\"allow-same-origin\" srcdoc=\"{}\"></iframe>",
		escape_attr(title),
		escape_attr(html)
	);
}

/// `html` as a light mail app shows it, whatever the reader's own theme.
fn in_light(html: &str) -> String {
	html.replace(DARK, "@media not all")
}

/// `html` as a dark mail app shows it.
fn in_dark(html: &str) -> String {
	html.replace(DARK, "@media all")
}

/// Each template once, with invented data.
fn samples(brand: &Brand) -> Vec<(&'static str, Message)> {
	let url = |url: &str| WebUrl::parse(url).expect("a sample's address is a web address");
	let recipient = "margaret@example.com";
	let home = url("https://app.example.com");
	let link =
		url("https://app.example.com/sign-in/link/an-example-of-a-long-link-that-works-once");
	let join =
		url("https://app.example.com/organizations/join/an-example-of-a-long-link-that-works-once");
	let action = |purpose: LinkPurpose, expires_minutes: u64| {
		ActionLink {
			recipient,
			purpose,
			link: &link,
			expires_minutes,
		}
		.render(brand)
	};
	let receipt = |kind: ReceiptKind, details: &[Detail<'_>]| {
		Receipt {
			recipient,
			kind,
			number: "2027-0142",
			details,
			items: &[
				LineItem {
					description: "Team plan, January",
					detail: Some("3 × £12.00"),
					amount: "£36.00",
				},
				LineItem {
					description: "Extra storage, 50 GB",
					detail: None,
					amount: "£4.50",
				},
			],
			subtotals: &[
				Detail::new("Subtotal", "£40.50"),
				Detail::new("VAT (20%)", "£8.10"),
			],
			total: Detail::new("Total", "£48.60"),
			link: Some(&home),
		}
		.render(brand)
	};

	vec![
		(
			"One-time code",
			OneTimeCode {
				recipient,
				code: "482917",
				expires_minutes: 10,
			}
			.render(brand),
		),
		("Sign in with a link", action(LinkPurpose::SignIn, 15)),
		(
			"Confirm an address",
			action(LinkPurpose::ConfirmAddress, 24 * 60),
		),
		(
			"Choose a new password",
			action(LinkPurpose::ResetPassword, 60),
		),
		(
			"Welcome",
			Welcome {
				recipient,
				steps: &[
					"Add something you're working on.",
					"Invite someone to work on it with you.",
					"Get the app for your phone, so it's with you everywhere.",
				],
				link: &home,
			}
			.render(brand),
		),
		(
			"Invitation",
			Invitation {
				recipient,
				inviter: Some("Katherine Johnson"),
				to: "Flight Research",
				role: Some("admin"),
				link: &join,
				expires_days: 7,
			}
			.render(brand),
		),
		(
			"Security notice",
			SecurityNotice {
				recipient,
				event: "Your password was changed",
				details: &[
					Detail::new("When", "14 January 2027, 09:26 UTC"),
					Detail::new("Device", "Firefox 148 on Windows"),
					Detail::new("Near", "Lagos, Nigeria"),
				],
				link: Some(&home),
			}
			.render(brand),
		),
		(
			"Reminder",
			Reminder {
				recipient,
				what: "Studio rent",
				when: "on 14 January 2027",
				details: &[
					Detail::new("Amount", "£640.00"),
					Detail::new("To", "Harbour Studios"),
				],
				link: Some(&home),
			}
			.render(brand),
		),
		(
			"Receipt",
			receipt(
				ReceiptKind::Receipt,
				&[
					Detail::new("Paid on", "14 January 2027"),
					Detail::new("Paid with", "Visa ending 4242"),
				],
			),
		),
		(
			"Invoice",
			receipt(
				ReceiptKind::Invoice,
				&[
					Detail::new("Due on", "28 January 2027"),
					Detail::new("Billed to", "Hamilton & Daughters Ltd"),
				],
			),
		),
	]
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::Color;
	use crate::Logo;

	#[test]
	fn the_gallery_has_every_template_light_and_dark() {
		let brand = Brand::new("Notes & Co", Color::hex(0x3b_5bdb));
		let page = gallery(&brand);
		assert!(page.contains("<title>Notes &amp; Co emails</title>"));

		for (title, message) in samples(&brand) {
			assert!(
				page.contains(&format!("title=\"{title}, light\"")),
				"{title}"
			);
			assert!(
				page.contains(&format!("title=\"{title}, dark\"")),
				"{title}"
			);
			assert!(page.contains(&escape_html(&message.text)), "{title}");
			assert_eq!(message.problems(), [], "{title}");
		}

		// Each frame decides its theme, not the reader's system.
		assert!(!page.contains("prefers-color-scheme"));
		assert!(page.contains("@media not all") && page.contains("@media all"));
		assert!(!page.contains("class=\"problem\""));
	}

	#[test]
	fn the_gallery_names_colours_that_are_hard_to_read() {
		let mut brand = Brand::new("Notes", Color::hex(0x3b_5bdb));
		brand.light.muted = Color::hex(0xcc_cccc);
		assert!(
			gallery(&brand).contains("class=\"problem\">In light mode, small print on the card")
		);
	}

	#[test]
	fn the_last_frame_has_no_pictures() {
		let logo = Logo::wordmark(
			WebUrl::parse("https://notes.example/logo.png").unwrap(),
			120,
			32,
		);
		let page = gallery(&Brand::new("Notes", Color::hex(0x3b_5bdb)).logo(logo));
		let (shown, off) = page.split_once("With pictures off").unwrap();
		assert!(shown.contains("&lt;img src="));
		assert!(!off.contains("&lt;img src="));
		assert!(off.contains("alt=&quot;Notes&quot;"));
	}
}
