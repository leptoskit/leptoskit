//! Emails every app sends, ready to send.
//!
//! Each is a small struct of what it's about. `render` writes it in English
//! in a [`Brand`]'s look:
//!
//! ```
//! use leptoskit_email::Brand;
//! use leptoskit_email::Color;
//! use leptoskit_email::templates::OneTimeCode;
//!
//! let brand = Brand::new("Notes", Color::hex(0x3b5bdb));
//! let message = OneTimeCode {
//! 	recipient: "ada@example.com",
//! 	code: "482917",
//! 	expires_minutes: 10,
//! }
//! .render(&brand);
//!
//! assert_eq!(message.subject, "Your Notes code");
//! assert!(message.text.contains("\n482917\n"));
//! ```
//!
//! To say it in other words, or another language, take the English [`Words`]
//! and replace what you want, then `render_with` them:
//!
//! ```
//! # use leptoskit_email::Brand;
//! # use leptoskit_email::Color;
//! # use leptoskit_email::templates::OneTimeCode;
//! use leptoskit_email::templates::Words;
//!
//! # let brand = Brand::new("Notes", Color::hex(0x3b5bdb));
//! # let code = OneTimeCode { recipient: "ada@example.com", code: "482917", expires_minutes: 10 };
//! let words = Words {
//! 	subject: "Votre code Notes".into(),
//! 	heading: "Votre code".into(),
//! 	..code.words(&brand)
//! };
//! assert_eq!(code.render_with(&brand, &words).subject, "Votre code Notes");
//! ```
//!
//! What people typed, such as a team's name, is escaped and kept on one
//! line, and a web address in it isn't one a mail app makes a link of. An
//! email address is left as it is, for people to copy, so a mail app may
//! link it, as it may a phone number.
//!
//! The names in a subject and a lead sentence (who invites, to what, what's
//! due and when, a receipt's number and total) are cut to 80 characters. In
//! the lead they stand out from the app's own words, wherever a translation
//! puts them. A notice's event, details, steps and line items aren't cut.

use crate::Brand;
use crate::BrandedEmail;
use crate::Column;
use crate::Detail;
use crate::Element;
use crate::Message;
use crate::Row;
use crate::Span;
use crate::WebUrl;
use crate::clean;
use crate::wrap;

/// Everything a template says, whole sentences at a time. Leave one empty
/// to leave it out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Words {
	/// The subject. It shows on a locked phone, so it never has a code.
	pub subject: String,
	/// What an inbox shows after the subject. It shows on a locked phone
	/// too.
	pub preview: String,
	/// The title.
	pub heading: String,
	/// The first paragraph.
	pub lead: String,
	/// The button's label.
	pub button: String,
	/// The last words: why the email came, or what to do about it.
	pub note: String,
}

/// The start of a template: its subject, preview, title and lead, with the
/// `names` in the lead standing out.
fn opening<'a>(
	brand: &'a Brand,
	words: &Words,
	recipient: &str,
	names: &[&str],
) -> BrandedEmail<'a> {
	brand
		.email(&words.subject)
		.preview(&words.preview)
		.to(recipient)
		.child((!words.heading.is_empty()).then(|| brand.heading(&words.heading)))
		.child((!words.lead.is_empty()).then(|| brand.sentence(&words.lead, names)))
}

/// The button, when there's somewhere to go and a label to say so.
fn action(brand: &Brand, words: &Words, link: Option<&WebUrl>) -> Option<Element> {
	link.filter(|_| !words.button.is_empty())
		.map(|link| brand.button(&words.button, link))
}

/// The button and the last words. A button that ends the card leaves no
/// space of its own under it.
fn ending(brand: &Brand, words: &Words, link: Option<&WebUrl>) -> Vec<Element> {
	let note = note(brand, words);
	let button = action(brand, words, link).map(|button| {
		if note.is_some() {
			button
		} else {
			button.class("mb-0")
		}
	});
	button.into_iter().chain(note).collect()
}

/// The last words.
fn note(brand: &Brand, words: &Words) -> Option<Element> {
	(!words.note.is_empty()).then(|| brand.note(&words.note))
}

/// The facts, when there are any.
fn details(brand: &Brand, details: &[Detail<'_>]) -> Option<Element> {
	(!details.is_empty()).then(|| brand.details(details))
}

/// A code to type into the app: to sign in, or to confirm something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OneTimeCode<'a> {
	/// The address it goes to.
	pub recipient: &'a str,
	/// The code.
	pub code: &'a str,
	/// How many minutes the code works for.
	pub expires_minutes: u64,
}

impl OneTimeCode<'_> {
	/// The English words.
	#[must_use]
	pub fn words(&self, brand: &Brand) -> Words {
		let (app, recipient) = (clean::name(&brand.name), self.recipient);
		let lasts = duration(self.expires_minutes);
		Words {
			subject: format!("Your {app} code"),
			preview: format!("It works once, for the next {lasts}."),
			heading: "Your code".to_owned(),
			lead: format!(
				"Enter this code in {app} to continue as {recipient}. It works once, for the next \
				 {lasts}."
			),
			button: String::new(),
			note: format!(
				"If you didn't ask for this code, you can ignore this email. Don't share it: nobody \
				 at {app} will ask you for it."
			),
		}
	}

	/// The email in English.
	#[must_use]
	pub fn render(&self, brand: &Brand) -> Message {
		self.render_with(brand, &self.words(brand))
	}

	/// The email in these words.
	#[must_use]
	pub fn render_with(&self, brand: &Brand, words: &Words) -> Message {
		opening(brand, words, self.recipient, &[self.recipient])
			.child(brand.code(self.code))
			.child(note(brand, words))
			.render()
	}
}

/// What opening an [`ActionLink`] does, which decides its English words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkPurpose {
	/// It signs in, as a "magic link".
	SignIn,
	/// It confirms that the address is the person's.
	ConfirmAddress,
	/// It lets them choose a new password.
	ResetPassword,
}

/// One link to open: to sign in, to confirm an address, or to choose a new
/// password.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActionLink<'a> {
	/// The address it goes to.
	pub recipient: &'a str,
	/// What the link does.
	pub purpose: LinkPurpose,
	/// The link.
	pub link: &'a WebUrl,
	/// How many minutes the link works for.
	pub expires_minutes: u64,
}

impl ActionLink<'_> {
	/// The English words.
	#[must_use]
	pub fn words(&self, brand: &Brand) -> Words {
		let (app, recipient) = (clean::name(&brand.name), self.recipient);
		let lasts = format!(
			"The link works once, for the next {}.",
			duration(self.expires_minutes)
		);
		let (subject, heading, lead, button, note) = match self.purpose {
			LinkPurpose::SignIn => (
				format!("Sign in to {app}"),
				format!("Sign in to {app}"),
				format!("Open {app} as {recipient}. {lasts}"),
				"Sign in",
				"If you didn't ask to sign in, you can ignore this email: nobody can sign in \
				 without this link, so don't forward it.",
			),
			LinkPurpose::ConfirmAddress => (
				format!("Confirm your email address for {app}"),
				"Confirm your email address".to_owned(),
				format!("Confirm that {recipient} is yours, so {app} can reach you there. {lasts}"),
				"Confirm address",
				"If you didn't give this address, you can ignore this email: it isn't used until \
				 it's confirmed.",
			),
			LinkPurpose::ResetPassword => (
				format!("Choose a new {app} password"),
				"Choose a new password".to_owned(),
				format!("Choose a new password for {recipient}. {lasts}"),
				"Choose a password",
				"If you didn't ask for this, you can ignore this email: your password stays as it \
				 is.",
			),
		};
		Words {
			subject,
			preview: lasts,
			heading,
			lead,
			button: button.to_owned(),
			note: note.to_owned(),
		}
	}

	/// The email in English.
	#[must_use]
	pub fn render(&self, brand: &Brand) -> Message {
		self.render_with(brand, &self.words(brand))
	}

	/// The email in these words.
	#[must_use]
	pub fn render_with(&self, brand: &Brand, words: &Words) -> Message {
		opening(brand, words, self.recipient, &[self.recipient])
			.child(action(brand, words, Some(self.link)))
			.child(brand.link_again(self.link))
			.child(note(brand, words))
			.render()
	}
}

/// The first email to someone who joined.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Welcome<'a> {
	/// The address it goes to.
	pub recipient: &'a str,
	/// What to do first, in order. Three at most is a good length.
	pub steps: &'a [&'a str],
	/// Where to start.
	pub link: &'a WebUrl,
}

impl Welcome<'_> {
	/// The English words.
	#[must_use]
	pub fn words(&self, brand: &Brand) -> Words {
		let app = clean::name(&brand.name);
		let ready = "Your account is ready.";
		Words {
			subject: format!("Welcome to {app}"),
			preview: ready.to_owned(),
			heading: format!("Welcome to {app}"),
			lead: if self.steps.is_empty() {
				ready.to_owned()
			} else {
				format!("{ready} Here's a good way to start:")
			},
			button: format!("Open {app}"),
			note: String::new(),
		}
	}

	/// The email in English.
	#[must_use]
	pub fn render(&self, brand: &Brand) -> Message {
		self.render_with(brand, &self.words(brand))
	}

	/// The email in these words.
	#[must_use]
	pub fn render_with(&self, brand: &Brand, words: &Words) -> Message {
		opening(brand, words, self.recipient, &[])
			.child((!self.steps.is_empty()).then(|| brand.steps(self.steps)))
			.child(ending(brand, words, Some(self.link)))
			.render()
	}
}

/// An invitation to join a team, a project or anything else with a name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Invitation<'a> {
	/// The address it goes to.
	pub recipient: &'a str,
	/// Who invites them: a name or an address.
	pub inviter: Option<&'a str>,
	/// What they're invited to.
	pub to: &'a str,
	/// What they'd be there, such as `admin`.
	pub role: Option<&'a str>,
	/// The link that opens the invitation.
	pub link: &'a WebUrl,
	/// How many days the invitation works for.
	pub expires_days: u64,
}

impl Invitation<'_> {
	/// The English words.
	#[must_use]
	pub fn words(&self, brand: &Brand) -> Words {
		let app = clean::name(&brand.name);
		let to = clean::name(self.to);
		let invited = self.inviter.map_or_else(
			|| "You've been invited".to_owned(),
			|inviter| format!("{} has invited you", clean::name(inviter)),
		);
		let role = self
			.role
			.map(clean::name)
			.map(|role| format!(", as {} {role}", article(&role)))
			.unwrap_or_default();
		let lead = format!("{invited} to join {to} on {app}{role}.");
		Words {
			subject: format!("Join {to} on {app}"),
			preview: lead.clone(),
			heading: format!("Join {to}"),
			lead,
			button: "Accept invitation".to_owned(),
			note: format!(
				"The invitation is for {} and works for {}. If you weren't expecting it, you can \
				 ignore this email: nothing happens without you.",
				self.recipient,
				counted(self.expires_days, "day")
			),
		}
	}

	/// The email in English.
	#[must_use]
	pub fn render(&self, brand: &Brand) -> Message {
		self.render_with(brand, &self.words(brand))
	}

	/// The email in these words.
	#[must_use]
	pub fn render_with(&self, brand: &Brand, words: &Words) -> Message {
		let names = [self.inviter.unwrap_or_default(), self.to];
		opening(brand, words, self.recipient, &names)
			.child(action(brand, words, Some(self.link)))
			.child(brand.link_again(self.link))
			.child(note(brand, words))
			.render()
	}
}

/// Something happened to an account that its owner should know about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SecurityNotice<'a> {
	/// The address it goes to.
	pub recipient: &'a str,
	/// What happened, such as `Your password was changed`.
	pub event: &'a str,
	/// Where it happened, when, and on which device.
	pub details: &'a [Detail<'a>],
	/// Where they can look into it.
	pub link: Option<&'a WebUrl>,
}

impl SecurityNotice<'_> {
	/// The English words. The note is the advice, which is shown as a
	/// warning.
	#[must_use]
	pub fn words(&self, brand: &Brand) -> Words {
		let app = clean::name(&brand.name);
		let lead = format!("This just happened to your {app} account.");
		Words {
			subject: format!("{app}: {}", self.event),
			preview: lead.clone(),
			heading: self.event.to_owned(),
			lead,
			button: "Check your account".to_owned(),
			note:
				"If this was you, there's nothing to do. If it wasn't, someone else can get into \
			       your account: change how you sign in now."
					.to_owned(),
		}
	}

	/// The email in English.
	#[must_use]
	pub fn render(&self, brand: &Brand) -> Message {
		self.render_with(brand, &self.words(brand))
	}

	/// The email in these words.
	#[must_use]
	pub fn render_with(&self, brand: &Brand, words: &Words) -> Message {
		opening(brand, words, self.recipient, &[])
			.child(details(brand, self.details))
			.child((!words.note.is_empty()).then(|| brand.warning(&words.note)))
			.child(action(brand, words, self.link).map(|button| button.class("mb-0")))
			.render()
	}
}

/// Something is due, or about to happen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reminder<'a> {
	/// The address it goes to.
	pub recipient: &'a str,
	/// What it's about, such as `Rent`.
	pub what: &'a str,
	/// When, as it follows "is due": `tomorrow`, `on 14 January 2027`.
	pub when: &'a str,
	/// Anything else to know.
	pub details: &'a [Detail<'a>],
	/// Where to deal with it.
	pub link: Option<&'a WebUrl>,
}

impl Reminder<'_> {
	/// The English words.
	#[must_use]
	pub fn words(&self, brand: &Brand) -> Words {
		let (what, when) = (clean::name(self.what), clean::name(self.when));
		let lead = format!("{what} is due {when}.");
		Words {
			subject: format!("Reminder: {what} is due {when}"),
			preview: lead.clone(),
			heading: what,
			lead,
			button: format!("Open {}", clean::name(&brand.name)),
			note: String::new(),
		}
	}

	/// The email in English.
	#[must_use]
	pub fn render(&self, brand: &Brand) -> Message {
		self.render_with(brand, &self.words(brand))
	}

	/// The email in these words.
	#[must_use]
	pub fn render_with(&self, brand: &Brand, words: &Words) -> Message {
		opening(brand, words, self.recipient, &[self.what, self.when])
			.child(details(brand, self.details))
			.child(ending(brand, words, self.link))
			.render()
	}
}

/// Whether a [`Receipt`] says money came in, or asks for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReceiptKind {
	/// It was paid.
	Receipt,
	/// It's to be paid.
	Invoice,
}

/// One line of a [`Receipt`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineItem<'a> {
	/// What was bought.
	pub description: &'a str,
	/// How the amount comes about, such as `3 × £12.00`.
	pub detail: Option<&'a str>,
	/// What it costs, as money is written: `£36.00`.
	pub amount: &'a str,
}

/// A receipt or an invoice.
///
/// Amounts are text, so the app writes them in its currency and the
/// reader's language, and nothing here can round one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Receipt<'a> {
	/// The address it goes to.
	pub recipient: &'a str,
	/// Whether it's been paid.
	pub kind: ReceiptKind,
	/// Its number, such as `2027-0142`.
	pub number: &'a str,
	/// When it was paid or is due, how, and who it's billed to.
	pub details: &'a [Detail<'a>],
	/// What was bought.
	pub items: &'a [LineItem<'a>],
	/// What comes between the items and the total: a subtotal, tax, a
	/// discount.
	pub subtotals: &'a [Detail<'a>],
	/// The total, with its label.
	pub total: Detail<'a>,
	/// Where to see it, or to pay.
	pub link: Option<&'a WebUrl>,
}

impl Receipt<'_> {
	/// The English words.
	#[must_use]
	pub fn words(&self, brand: &Brand) -> Words {
		let app = clean::name(&brand.name);
		let (number, total) = (clean::name(self.number), clean::name(self.total.value));
		let (subject, heading, lead, button) = match self.kind {
			ReceiptKind::Receipt => (
				format!("Your {app} receipt {number}"),
				format!("Receipt {number}"),
				format!("Thank you. You paid {total}."),
				"View receipt",
			),
			ReceiptKind::Invoice => (
				format!("Invoice {number} from {app}"),
				format!("Invoice {number}"),
				format!("{total} is due to {app}."),
				"View invoice",
			),
		};
		Words {
			subject,
			preview: lead.clone(),
			heading,
			lead,
			button: button.to_owned(),
			note: String::new(),
		}
	}

	/// The email in English.
	#[must_use]
	pub fn render(&self, brand: &Brand) -> Message {
		self.render_with(brand, &self.words(brand))
	}

	/// The email in these words.
	///
	/// A few hundred items make an email longer than Gmail shows whole:
	/// see [`Message::problems`].
	#[must_use]
	pub fn render_with(&self, brand: &Brand, words: &Words) -> Message {
		opening(brand, words, self.recipient, &[self.total.value])
			.child(details(brand, self.details))
			.child(brand.amounts(self.items, self.subtotals, self.total))
			.child(ending(brand, words, self.link))
			.render()
	}
}

/// The parts only templates use, as they come with their data.
impl Brand {
	/// Numbered steps. In plain text each is a line, `1. Write a note`.
	fn steps(&self, steps: &[&str]) -> Element {
		let mut well = self.well();

		for (index, step) in steps.iter().enumerate() {
			let number = (index + 1).to_string();
			let step = clean::one_line(step);
			let top = if index == 0 { "" } else { "mt-3" };
			let row = Row()
				.class(top)
				.plain_text_as(format!("{number}. {}\n", clean::unlinked(&step)))
				.child(
					Column()
						.valign("top")
						.style("width", "20px")
						.child(self.text(&number).class("mb-0 font-semibold tabular-nums")),
				)
				.child(Column().valign("top").child(self.text(&step).class("mb-0")));
			well = well.child(row);
		}

		well
	}

	/// Line items over their total: a table, whose rows a screen reader
	/// reads as such. In plain text each is a line, `Pro plan (3 × £12.00):
	/// £36.00`.
	fn amounts(
		&self,
		items: &[LineItem<'_>],
		subtotals: &[Detail<'_>],
		total: Detail<'_>,
	) -> Element {
		let ink = self.tint("text", |palette| palette.ink);
		let muted = self.tint("text", |palette| palette.muted);
		let line = self.tint("border", |palette| palette.line);
		let strong_line = self.tint("border", |palette| palette.muted);
		let mut rows = Element::new("tbody");

		for item in items {
			let detail = item
				.detail
				.map(|detail| clean::unlinked(&clean::one_line(detail)));
			let words = format!("text-[16px] leading-[24px] {ink}");
			let detail_line = detail.as_deref().map(|detail| {
				Span(detail)
					.class(format!("text-[13px] leading-[20px] {muted}"))
					.style("display", "block")
			});
			let in_brackets = detail
				.as_deref()
				.map(|detail| format!(" ({detail})"))
				.unwrap_or_default();
			rows = rows.child(self.amount_row(
				Detail::new(item.description, item.amount),
				&in_brackets,
				detail_line,
				&words,
				&format!("border-b {line}"),
			));
		}

		for subtotal in subtotals {
			let words = format!("text-[14px] leading-[22px] {muted}");
			rows = rows.child(self.amount_row(*subtotal, "", None, &words, ""));
		}

		rows = rows.child(self.amount_row(
			total,
			"",
			None,
			&format!("text-[18px] leading-[26px] font-semibold {ink}"),
			&format!("border-t {strong_line}"),
		));

		Element::new("table")
			.attr("width", "100%")
			.attr("border", "0")
			.attr("cellpadding", "0")
			.attr("cellspacing", "0")
			.class("mb-6")
			.child(rows)
	}

	fn amount_row(
		&self,
		amount: Detail<'_>,
		in_brackets: &str,
		under: Option<Element>,
		words: &str,
		edge: &str,
	) -> Element {
		let label = clean::unlinked(&clean::one_line(amount.label));
		let value = clean::unlinked(&clean::one_line(amount.value));
		let end = if self.start() == "left" {
			"right"
		} else {
			"left"
		};
		Element::new("tr")
			.plain_text_as(format!("{label}{in_brackets}: {value}\n"))
			.child(
				wrap::breaking(Element::new("th"))
					.attr("scope", "row")
					.align(self.start())
					.valign("top")
					.class(format!("py-[10px] font-normal {words} {edge}"))
					.style("text-align", self.start())
					.child(label)
					.child(under),
			)
			.child(
				Element::new("td")
					.align(end)
					.valign("top")
					.class(format!(
						"py-[10px] tabular-nums whitespace-nowrap {words} {edge}"
					))
					.style("text-align", end)
					.style("padding-left", "16px")
					.style("padding-right", "0")
					.child(value),
			)
	}
}

/// `minutes` as people say it: `10 minutes`, `1 hour`, `2 days`.
fn duration(minutes: u64) -> String {
	const HOUR: u64 = 60;
	const DAY: u64 = 24 * HOUR;

	match minutes {
		0 => counted(0, "minute"),
		_ if minutes.is_multiple_of(DAY) => counted(minutes / DAY, "day"),
		_ if minutes.is_multiple_of(HOUR) => counted(minutes / HOUR, "hour"),
		_ => counted(minutes, "minute"),
	}
}

fn counted(count: u64, thing: &str) -> String {
	let ending = if count == 1 { "" } else { "s" };
	format!("{count} {thing}{ending}")
}

/// "a" or "an", for `word`: by how it's said, as in "a user".
fn article(word: &str) -> &'static str {
	const SAID_WITH_A_CONSONANT: [&str; 5] = ["eu", "one", "uni", "use", "uti"];
	let word = word.to_ascii_lowercase();

	if word.starts_with(['a', 'e', 'i', 'o', 'u'])
		&& !SAID_WITH_A_CONSONANT
			.iter()
			.any(|start| word.starts_with(start))
	{
		"an"
	} else {
		"a"
	}
}
