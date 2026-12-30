//! What a reader gets of each template.

use leptoskit_email::Brand;
use leptoskit_email::BrandWords;
use leptoskit_email::Color;
use leptoskit_email::Detail;
use leptoskit_email::Message;
use leptoskit_email::Problem;
use leptoskit_email::WebUrl;
use leptoskit_email::templates::ActionLink;
use leptoskit_email::templates::Invitation;
use leptoskit_email::templates::LineItem;
use leptoskit_email::templates::LinkPurpose;
use leptoskit_email::templates::OneTimeCode;
use leptoskit_email::templates::Receipt;
use leptoskit_email::templates::ReceiptKind;
use leptoskit_email::templates::Reminder;
use leptoskit_email::templates::SecurityNotice;
use leptoskit_email::templates::Welcome;
use leptoskit_email::templates::Words;

fn url(url: &str) -> WebUrl {
	WebUrl::parse(url).unwrap()
}

fn notes() -> Brand {
	Brand::new("Notes", Color::hex(0x3b_5bdb))
		.url(url("https://notes.example"))
		.support("help@notes.example")
		.footer(["Notes Ltd, 1 High Street"])
}

/// `html` as it reads: its words, without tags or styles.
fn read(html: &str) -> String {
	let body = html.split_once("<body").unwrap().1;
	let mut words = String::new();
	let mut in_tag = true;

	for character in body.chars() {
		match character {
			'<' => in_tag = true,
			'>' => in_tag = false,
			'\u{a0}' if !in_tag => words.push(' '),
			other if !in_tag => words.push(other),
			_ => {}
		}
	}

	words
}

/// Every address `html` links to or loads.
fn addresses(html: &str) -> Vec<&str> {
	["href=\"", "src=\"", "url("]
		.into_iter()
		.flat_map(|start| {
			html.split(start)
				.skip(1)
				.map(|rest| rest.split(['"', ')']).next().unwrap())
		})
		.collect()
}

#[test]
fn a_code_is_in_the_email_and_never_in_the_subject_or_the_preview() {
	let message = OneTimeCode {
		recipient: "ada@example.com",
		code: "482917",
		expires_minutes: 10,
	}
	.render(&notes());
	assert_eq!(message.subject, "Your Notes code");
	assert_eq!(
		message.text,
		"Notes\n\
		 \n\
		 Your code\n\
		 \n\
		 Enter this code in Notes to continue as ada@example.com. It works once, for the next 10 \
		 minutes.\n\
		 \n\
		 482917\n\
		 \n\
		 If you didn't ask for this code, you can ignore this email. Don't share it: nobody at \
		 Notes will ask you for it.\n\
		 \n\
		 Sent to ada@example.com by Notes (https://notes.example).\n\
		 \n\
		 Questions? Write to help@notes.example.\n\
		 \n\
		 Notes Ltd, 1 High Street"
	);
	// Two halves to read, one number to copy.
	assert!(read(&message.html).contains("482917"));
	assert!(message.html.contains(">482<span"));
	let (head, _) = message.html.split_once("<h1").unwrap();
	assert!(!head.contains("482"), "not in the title or the preview");
}

#[test]
fn a_code_with_a_dash_is_drawn_as_it_is() {
	let code = |code: &str| {
		OneTimeCode {
			recipient: "ada@example.com",
			code,
			expires_minutes: 60,
		}
		.render(&notes())
	};
	let dashed = code("K7QM-R2XD");
	assert!(dashed.html.contains(">K7QM-R2XD<"));
	assert!(dashed.text.contains("\nK7QM-R2XD\n"));
	assert!(dashed.text.contains("for the next 1 hour."));
	assert!(code("48291").html.contains(">48291<"));
	assert!(code("48291736").html.contains(">4829<span"));
}

#[test]
fn a_link_email_says_what_its_link_does() {
	let link = url("https://notes.example/in?token=9f3c2a7d&next=/home");
	let action = |purpose: LinkPurpose, expires_minutes: u64| {
		ActionLink {
			recipient: "ada@example.com",
			purpose,
			link: &link,
			expires_minutes,
		}
		.render(&notes())
	};
	let sign_in = action(LinkPurpose::SignIn, 15);
	assert_eq!(sign_in.subject, "Sign in to Notes");
	assert!(
		sign_in
			.text
			.contains("Sign in: https://notes.example/in?token=9f3c2a7d&next=/home\n")
	);
	assert_eq!(
		sign_in.text.matches("token=").count(),
		1,
		"plain text says the link once"
	);
	assert!(read(&sign_in.html).contains("Or open this link in your browser:"));
	assert_eq!(
		sign_in
			.html
			.matches("href=\"https://notes.example/in?token=9f3c2a7d&amp;next=/home\"")
			.count(),
		2,
		"the button, and the link written out"
	);

	let confirm = action(LinkPurpose::ConfirmAddress, 2 * 24 * 60);
	assert_eq!(confirm.subject, "Confirm your email address for Notes");
	assert!(confirm.text.contains("for the next 2 days."));
	let reset = action(LinkPurpose::ResetPassword, 90);
	assert_eq!(reset.subject, "Choose a new Notes password");
	assert!(reset.text.contains("for the next 90 minutes."));
}

#[test]
fn a_welcome_numbers_its_steps() {
	let home = url("https://notes.example");
	let welcome = |steps: &[&str]| {
		Welcome {
			recipient: "ada@example.com",
			steps,
			link: &home,
		}
		.render(&notes())
	};
	let steps = welcome(&["Write a note.", "Share it."]);
	assert!(
		steps
			.text
			.contains("way to start:\n\n1. Write a note.\n2. Share it.\n\nOpen Notes: https://")
	);
	let plain = welcome(&[]);
	assert!(plain.text.contains("Your account is ready.\n\nOpen Notes:"));
	assert!(!plain.html.contains(">1<"));
}

#[test]
fn a_receipt_reads_as_a_list_in_plain_text() {
	let link = url("https://notes.example/receipts/142");
	let receipt = |kind: ReceiptKind| {
		Receipt {
			recipient: "ada@example.com",
			kind,
			number: "2027-0142",
			details: &[Detail::new("Paid on", "14 January 2027")],
			items: &[
				LineItem {
					description: "Team plan",
					detail: Some("3 × £12.00"),
					amount: "£36.00",
				},
				LineItem {
					description: "Storage",
					detail: None,
					amount: "£4.50",
				},
			],
			subtotals: &[Detail::new("VAT (20%)", "£8.10")],
			total: Detail::new("Total", "£48.60"),
			link: Some(&link),
		}
		.render(&notes())
	};
	let paid = receipt(ReceiptKind::Receipt);
	assert_eq!(paid.subject, "Your Notes receipt 2027-0142");
	assert!(
		paid.text.contains(
			"Thank you. You paid £48.60.\n\
			 \n\
			 Paid on: 14 January 2027\n\
			 Team plan (3 × £12.00): £36.00\n\
			 Storage: £4.50\n\
			 VAT (20%): £8.10\n\
			 Total: £48.60\n\
			 \n\
			 View receipt: https://notes.example/receipts/142\n"
		),
		"{}",
		paid.text
	);
	// A real table, so a screen reader says which amount is whose.
	assert_eq!(paid.html.matches("<th scope=\"row\"").count(), 4);

	let due = receipt(ReceiptKind::Invoice);
	assert_eq!(due.subject, "Invoice 2027-0142 from Notes");
	assert!(due.text.contains("£48.60 is due to Notes."));
}

#[test]
fn a_reminder_and_a_notice_say_what_and_when() {
	let reminder = Reminder {
		recipient: "ada@example.com",
		what: "Rent",
		when: "tomorrow",
		details: &[],
		link: None,
	}
	.render(&notes());
	assert_eq!(reminder.subject, "Reminder: Rent is due tomorrow");
	assert!(!reminder.text.contains("Open Notes"), "nowhere to go");

	let account = url("https://notes.example/account");
	let notice = SecurityNotice {
		recipient: "ada@example.com",
		event: "Your password was changed",
		details: &[
			Detail::new("Device", "Firefox on Windows"),
			Detail::new("Near", "Lagos, Nigeria"),
		],
		link: Some(&account),
	}
	.render(&notes());
	assert_eq!(notice.subject, "Notes: Your password was changed");
	assert!(
		notice
			.text
			.contains("Device: Firefox on Windows\nNear: Lagos, Nigeria\n")
	);
	assert!(notice.text.contains("If it wasn't, someone else"));
	assert!(
		notice
			.text
			.contains("Check your account: https://notes.example/account")
	);
}

/// An invitation from someone who typed `inviter`, to a team they called
/// `team`.
fn invitation(inviter: &str, team: &str) -> Message {
	Invitation {
		recipient: "ada@example.com",
		inviter: Some(inviter),
		to: team,
		role: Some("admin"),
		link: &url("https://notes.example/join?invitation=1"),
		expires_days: 1,
	}
	.render(&notes())
}

#[test]
fn an_invitation_says_who_and_to_what() {
	let message = invitation("Grace Hopper", "Compilers");
	assert_eq!(message.subject, "Join Compilers on Notes");
	assert!(
		message
			.text
			.contains("Grace Hopper has invited you to join Compilers on Notes, as an admin.")
	);
	assert!(
		message
			.text
			.contains("is for ada@example.com and works for 1 day.")
	);

	let nobody = Invitation {
		recipient: "ada@example.com",
		inviter: None,
		to: "Compilers",
		role: None,
		link: &url("https://notes.example/join"),
		expires_days: 7,
	}
	.render(&notes());
	assert!(
		nobody
			.text
			.contains("You've been invited to join Compilers on Notes.\n")
	);
}

#[test]
fn what_someone_typed_is_only_ever_words() {
	let message = invitation(
		"<img src=x onerror=alert(1)>\r\nBcc: everyone@example.com",
		"Prize\n\nClaim it at https://evil.example/win or www.evil.com\u{202e}",
	);
	assert!(!message.subject.contains(['\r', '\n', '\u{202e}']));
	assert!(!message.subject.contains("evil.example"));
	assert_eq!(message.subject.lines().count(), 1);
	assert!(!message.html.contains("<img"), "markup is escaped");
	assert!(message.html.contains("&lt;img"));

	// A mail app that looks for web addresses in words finds none.
	for body in [&message.html, &message.text] {
		assert!(!body.contains("https://evil"), "{body}");
		assert!(!body.contains("evil.example") && !body.contains("evil.com"));
	}

	assert!(
		message.text.contains("Prize Claim it at"),
		"no lines of their own: {}",
		message.text
	);

	for address in addresses(&message.html) {
		assert!(
			address.starts_with("https://notes.example"),
			"every link is the app's: {address}"
		);
	}

	let long = invitation("Grace", &"spam ".repeat(100));
	assert!(long.subject.chars().count() < 100, "{}", long.subject);
	assert!(long.text.matches("spam").count() < 40);
}

#[test]
fn what_someone_typed_on_a_receipt_is_only_ever_words() {
	let typed = "pay at https://evil.example/x or www.evil.com";
	let message = Receipt {
		recipient: "ada@example.com",
		kind: ReceiptKind::Invoice,
		number: typed,
		details: &[Detail::new(typed, typed)],
		items: &[LineItem {
			description: typed,
			detail: Some(typed),
			amount: typed,
		}],
		subtotals: &[Detail::new(typed, typed)],
		total: Detail::new(typed, typed),
		link: None,
	}
	.render(&notes());

	for part in [&message.subject, &message.html, &message.text] {
		assert!(!part.contains("https://evil"), "{part}");
		assert!(!part.contains("evil.example") && !part.contains("evil.com"));
	}
}

#[test]
fn a_role_has_the_article_it_is_said_with() {
	for (role, said) in [
		("member", "as a member."),
		("user", "as a user."),
		("unit lead", "as a unit lead."),
		("European editor", "as a European editor."),
		("owner", "as an owner."),
		("Editor", "as an Editor."),
		("underwriter", "as an underwriter."),
	] {
		let link = url("https://notes.example/join");
		let text = Invitation {
			recipient: "ada@example.com",
			inviter: None,
			to: "Compilers",
			role: Some(role),
			link: &link,
			expires_days: 7,
		}
		.render(&notes())
		.text;
		assert!(text.contains(said), "{text}");
	}
}

#[test]
fn a_name_in_translated_words_is_still_only_words() {
	let (inviter, team) = ("Grace\nHopper", "evil.example");
	let link = url("https://notes.example/join");
	let invitation = Invitation {
		recipient: "ada@example.com",
		inviter: Some(inviter),
		to: team,
		role: None,
		link: &link,
		expires_days: 7,
	};
	let words = Words {
		subject: format!("Rejoignez {team}\r\nBcc: x"),
		lead: format!("{inviter} vous invite à rejoindre {team}."),
		note: String::new(),
		..invitation.words(&notes())
	};
	let message = invitation.render_with(&notes(), &words);
	assert_eq!(message.subject, "Rejoignez evil.\u{200c}example Bcc: x");
	assert!(!message.text.contains("evil.example"));
	assert!(message.text.contains("Grace Hopper vous invite à"));
	assert!(
		!message.text.contains("works for"),
		"an empty note is left out"
	);
	// The names stand out from the app's own words.
	let names = message
		.html
		.split("font-weight:600")
		.filter(|rest| {
			let words = rest.split_once('>').map_or("", |(_, words)| words);
			words.starts_with("Grace\u{a0}Hopper") || words.starts_with("evil.")
		})
		.count();
	assert_eq!(names, 2, "{}", message.html);
}

#[test]
fn a_button_that_ends_a_card_adds_no_space_under_it() {
	let link = url("https://notes.example");
	let welcome = Welcome {
		recipient: "ada@example.com",
		steps: &[],
		link: &link,
	};
	let space_under_the_button = |note: &str| {
		let words = Words {
			note: note.to_owned(),
			..welcome.words(&notes())
		};
		let html = welcome.render_with(&notes(), &words).html;
		let (before, _) = html.split_once("Open Notes</span>").expect("a button");
		let (_, space) = before.rsplit_once("margin-bottom:").expect("a margin");
		space.split([';', '"']).next().map(str::to_owned)
	};
	assert_eq!(space_under_the_button(""), Some("0px".to_owned()));
	assert_eq!(
		space_under_the_button("See you there."),
		Some("24px".to_owned())
	);
}

#[test]
fn a_right_to_left_email_is_turned_round() {
	let brand = Brand::new("ملاحظات", Color::hex(0x3b_5bdb)).translated("ar", BrandWords::default());
	let html = Receipt {
		recipient: "ada@example.com",
		kind: ReceiptKind::Receipt,
		number: "1",
		details: &[],
		items: &[],
		subtotals: &[],
		total: Detail::new("المجموع", "48"),
		link: None,
	}
	.render(&brand)
	.html;
	assert!(html.contains("<html dir=\"rtl\" lang=\"ar\""));
	assert!(html.contains("<td dir=\"rtl\" lang=\"ar\""));
	assert!(html.contains("<th scope=\"row\" align=\"right\""));
	assert!(html.contains("<td align=\"left\""));
}

#[test]
fn an_invoice_too_long_for_gmail_says_so() {
	let line = LineItem {
		description: "Hosting",
		detail: None,
		amount: "£1.00",
	};
	let invoice = |items: &[LineItem<'_>]| {
		Receipt {
			recipient: "ada@example.com",
			kind: ReceiptKind::Invoice,
			number: "1",
			details: &[],
			items,
			subtotals: &[],
			total: Detail::new("Total", "£1.00"),
			link: None,
		}
		.render(&notes())
		.problems()
	};
	assert_eq!(invoice(&vec![line; 40]), []);
	assert!(matches!(
		invoice(&vec![line; 400])[..],
		[Problem::Clipped { .. }]
	));
}
