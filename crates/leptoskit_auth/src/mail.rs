//! Sending email: the [`Mailer`] trait, [`EmailRenderer`] templates, and a
//! mailbox for development and tests.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::Mutex;

use leptoskit_email::prelude::*;

/// An email to send.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mail {
	/// The recipient's address.
	pub to: String,
	/// The subject line.
	pub subject: String,
	/// The plain-text body (used as the fallback when `html` is present).
	pub text: String,
	/// Optional HTML body. Mailers send a `multipart/alternative` message with
	/// `text` as the plain-text fallback when present.
	pub html: Option<String>,
}

impl Mail {
	/// Builds a plain-text-only email.
	#[must_use]
	pub fn plain(
		to: impl Into<String>,
		subject: impl Into<String>,
		text: impl Into<String>,
	) -> Self {
		Self {
			to: to.into(),
			subject: subject.into(),
			text: text.into(),
			html: None,
		}
	}

	/// Builds an HTML email with a plain-text fallback.
	#[must_use]
	pub fn html(
		to: impl Into<String>,
		subject: impl Into<String>,
		text: impl Into<String>,
		html: impl Into<String>,
	) -> Self {
		Self {
			to: to.into(),
			subject: subject.into(),
			text: text.into(),
			html: Some(html.into()),
		}
	}
}

/// Data for rendering a sign-in verification code email.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignInCodeEmail<'a> {
	/// The app's display name (`AuthBuilder::app_name`).
	pub app_name: &'a str,
	/// The site's public origin, if configured (`AuthBuilder::origin`).
	pub origin: Option<&'a str>,
	/// The recipient email address.
	pub recipient: &'a str,
	/// The one-time sign-in code.
	pub code: &'a str,
	/// How many minutes the code stays valid.
	pub expires_minutes: u64,
}

/// Data for rendering the code that confirms a password sign-in on a
/// device the account hasn't used, when it has no second step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewDeviceCodeEmail<'a> {
	/// The code, and who it's for.
	pub code: SignInCodeEmail<'a>,
	/// The device that signed in, such as "Firefox 133 on Windows".
	pub device: &'a str,
	/// Roughly where it was, such as "Lagos, Nigeria", when the server knew.
	pub place: Option<&'a str>,
	/// Its IP address, when the server knew.
	pub ip: Option<&'a str>,
}

/// Data for rendering an account security notification email.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecurityNoticeEmail<'a> {
	/// The app's display name (`AuthBuilder::app_name`).
	pub app_name: &'a str,
	/// The site's public origin, if configured (`AuthBuilder::origin`).
	pub origin: Option<&'a str>,
	/// The recipient email address.
	pub recipient: &'a str,
	/// Short summary of what changed (used as the heading and subject suffix).
	pub title: &'a str,
	/// Detailed explanation and recommended action.
	pub message: &'a str,
}

/// Data for rendering an invitation to join an organization.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvitationEmail<'a> {
	/// The app's display name (`AuthBuilder::app_name`).
	pub app_name: &'a str,
	/// The invited address.
	pub recipient: &'a str,
	/// What people call the organization.
	pub organization: &'a str,
	/// The address of whoever sent it.
	pub inviter: Option<&'a str>,
	/// The role joining gives, such as `member`.
	pub role: &'a str,
	/// The link that opens the invitation: the app's invitation page.
	pub link: &'a str,
	/// How many days the link works.
	pub expires_days: u64,
}

/// Data for rendering the setup link an organization's owner sends its IT
/// admin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetupLinkEmail<'a> {
	/// The app's display name (`AuthBuilder::app_name`).
	pub app_name: &'a str,
	/// The address it's sent to, which opening it needs.
	pub recipient: Option<&'a str>,
	/// What people call the organization.
	pub organization: &'a str,
	/// The address of whoever made it.
	pub inviter: Option<&'a str>,
	/// What it sets up, in words, such as "single sign-on and directory
	/// sync".
	pub parts: &'a str,
	/// The link: the app's setup page.
	pub link: &'a str,
	/// How many days the link works.
	pub expires_days: u64,
}

/// Data for rendering the code that proves someone receives mail at an
/// organization's email domain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DomainCodeEmail<'a> {
	/// The code, and the address at the domain it went to.
	pub code: SignInCodeEmail<'a>,
	/// What people call the organization.
	pub organization: &'a str,
	/// The domain, such as `acme.com`.
	pub domain: &'a str,
}

/// Rendered subject, plain-text fallback, and optional HTML body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenderedMail {
	pub subject: String,
	pub text: String,
	pub html: Option<String>,
}

/// Renders transactional emails sent by [`Auth`](crate::Auth).
///
/// [`DefaultEmailRenderer`] renders responsive HTML emails with plain-text
/// fallbacks via `leptoskit_email`. Supply a custom implementation via
/// [`AuthBuilder::email_renderer`](crate::AuthBuilder::email_renderer) to apply
/// your own brand styling.
pub trait EmailRenderer: Send + Sync + 'static {
	/// Renders the one-time sign-in code email.
	fn sign_in_code(&self, info: &SignInCodeEmail<'_>) -> RenderedMail;

	/// Renders the code that confirms an address a signed-in person is
	/// adding to their account. By default, [`DefaultEmailRenderer`]'s.
	fn confirm_email_code(&self, info: &SignInCodeEmail<'_>) -> RenderedMail {
		code_mail(info, CodeWords::confirm_email(info))
	}

	/// Renders the code that confirms a password sign-in on a device the
	/// account hasn't used, when it has no second step: it says which
	/// device, so someone who didn't sign in learns their password is
	/// known. By default, [`DefaultEmailRenderer`]'s.
	fn new_device_code(&self, info: &NewDeviceCodeEmail<'_>) -> RenderedMail {
		code_mail(&info.code, CodeWords::new_device(info))
	}

	/// Renders an account security notification email.
	fn security_notice(&self, info: &SecurityNoticeEmail<'_>) -> RenderedMail;

	/// Renders an invitation to join an organization. By default,
	/// [`DefaultEmailRenderer`]'s.
	fn organization_invitation(&self, info: &InvitationEmail<'_>) -> RenderedMail {
		invitation_mail(info)
	}

	/// Renders the code that proves someone receives mail at an
	/// organization's email domain. By default, [`DefaultEmailRenderer`]'s.
	fn domain_code(&self, info: &DomainCodeEmail<'_>) -> RenderedMail {
		code_mail(&info.code, CodeWords::domain(info))
	}

	/// Renders the setup link an organization's owner sends its IT admin.
	/// By default, [`DefaultEmailRenderer`]'s.
	fn setup_link(&self, info: &SetupLinkEmail<'_>) -> RenderedMail {
		setup_link_mail(info)
	}
}

/// What a code email says around its code.
struct CodeWords {
	subject: String,
	text: String,
	preview: String,
	heading: &'static str,
	lead: String,
}

impl CodeWords {
	fn sign_in(info: &SignInCodeEmail<'_>) -> Self {
		let (app, code, minutes) = (info.app_name, info.code, info.expires_minutes);
		Self {
			subject: format!("Your {app} sign-in code: {code}"),
			text: format!(
				"Your code to sign in to {app} is {code}.\n\nIt works once, for the next \
				 {minutes} minutes. If you didn't ask for it, you can ignore this email."
			),
			preview: format!("Your {app} sign-in code is {code} — valid for {minutes} minutes."),
			heading: "Your sign-in code",
			lead: format!(
				"Enter this one-time code to sign in to {app}. It works once and expires in \
				 {minutes} minutes."
			),
		}
	}

	fn new_device(info: &NewDeviceCodeEmail<'_>) -> Self {
		let SignInCodeEmail {
			app_name: app,
			code,
			expires_minutes: minutes,
			..
		} = info.code;
		let device = info.device;

		let from = match (info.place, info.ip) {
			(Some(place), Some(ip)) => format!(" near {place} ({ip})"),
			(Some(place), None) => format!(" near {place}"),
			(None, Some(ip)) => format!(" at IP address {ip}"),
			(None, None) => String::new(),
		};

		Self {
			subject: format!("Confirm it's you signing in to {app}: {code}"),
			text: format!(
				"Someone just signed in to {app} with your password on {device}{from}, which \
				 hasn't signed in to your account before. If it was you, enter {code} to \
				 finish. It works once, for the next {minutes} minutes.\n\nIf it wasn't you, \
				 someone knows your password: don't share this code with anyone, and change \
				 your password."
			),
			preview: format!(
				"Enter {code} to finish signing in on {device}. If it wasn't you, change your \
				 password."
			),
			heading: "Confirm it's you",
			lead: format!(
				"Someone just signed in to {app} with your password on {device}{from}, which \
				 hasn't signed in to your account before. If it was you, enter this code to \
				 finish; it works once and expires in {minutes} minutes. If it wasn't, change \
				 your password, and don't share this code."
			),
		}
	}

	fn domain(info: &DomainCodeEmail<'_>) -> Self {
		let SignInCodeEmail {
			app_name: app,
			code,
			expires_minutes: minutes,
			..
		} = info.code;
		let (organization, domain) = (info.organization, info.domain);
		Self {
			subject: format!("Your {app} code to verify {domain}: {code}"),
			text: format!(
				"Your code to verify {domain} for {organization} on {app} is {code}.\n\nIt \
				 works once, for the next {minutes} minutes. Once {domain} is verified, people \
				 with an address there may be able to join {organization}. If you didn't ask for \
				 it, you can ignore this email: nothing changes without it."
			),
			preview: format!(
				"Your code to verify {domain} is {code} — valid for {minutes} minutes."
			),
			heading: "Verify your organization's domain",
			lead: format!(
				"Enter this one-time code in {app} to verify {domain} for {organization}. It works \
				 once and expires in {minutes} minutes."
			),
		}
	}

	fn confirm_email(info: &SignInCodeEmail<'_>) -> Self {
		let (app, code, minutes) = (info.app_name, info.code, info.expires_minutes);
		Self {
			subject: format!("Your {app} confirmation code: {code}"),
			text: format!(
				"Your code to add this address to your {app} account is {code}.\n\nIt works \
				 once, for the next {minutes} minutes. If you didn't ask for it, you can ignore \
				 this email: the address isn't added without it."
			),
			preview: format!(
				"Your {app} confirmation code is {code} — valid for {minutes} minutes."
			),
			heading: "Confirm your email address",
			lead: format!(
				"Enter this one-time code in {app} to add this address to your account. It works \
				 once and expires in {minutes} minutes."
			),
		}
	}
}

/// Built-in responsive HTML + plain-text email renderer powered by
/// `leptoskit_email`.
#[derive(Clone, Copy, Debug, Default)]
pub struct DefaultEmailRenderer;

impl EmailRenderer for DefaultEmailRenderer {
	fn sign_in_code(&self, info: &SignInCodeEmail<'_>) -> RenderedMail {
		code_mail(info, CodeWords::sign_in(info))
	}

	fn security_notice(&self, info: &SecurityNoticeEmail<'_>) -> RenderedMail {
		let app = info.app_name;
		let subject = format!("{app}: {}", info.title);
		let text = info.message.to_owned();

		let action_button = info.origin.map(|origin| {
			Section()
				.class("pt-2 pb-2")
				.child(Button(format!("Open {app}"), origin).class(
					"bg-[#18181b] dark:bg-[#fafafa] text-white dark:text-[#18181b] px-5 py-3 \
					 rounded-lg text-sm font-semibold",
				))
		});

		let document = Html()
			.child(Head().title(&subject))
			.child(Preview(info.message))
			.child(
				Body()
					.class(
						"bg-[#f4f4f5] dark:bg-[#09090b] font-sans text-[#18181b] \
						 dark:text-[#fafafa] py-10 px-4 antialiased",
					)
					.child(
						Container()
							.class(
								"max-w-[560px] bg-white dark:bg-[#18181b] rounded-xl border \
								 border-[#e4e4e7] dark:border-[#27272a] p-8",
							)
							.child(Badge("SECURITY NOTICE").class(
								"bg-[#f4f4f5] dark:bg-[#27272a] text-[#52525b] \
								 dark:text-[#d4d4d8] uppercase",
							))
							.child(Heading(info.title).class(
								"m-0 mt-4 mb-3 text-2xl font-semibold leading-tight \
								 text-[#18181b] dark:text-[#fafafa]",
							))
							.child(Text(info.message).class(
								"m-0 mb-5 text-sm leading-relaxed text-[#52525b] \
								 dark:text-[#d4d4d8]",
							))
							.child_opt(action_button)
							.child(Hr().class("my-6 border-[#e4e4e7] dark:border-[#27272a]"))
							.child(
								Text(format!(
									"This security notice was sent to {} for your {app} account.",
									info.recipient
								))
								.class(
									"m-0 text-xs leading-relaxed text-[#71717a] \
									 dark:text-[#a1a1aa]",
								),
							),
					),
			);

		RenderedMail {
			subject,
			text,
			html: Some(render_html(&document)),
		}
	}
}

/// [`DefaultEmailRenderer`]'s layout for an email that carries a code.
fn code_mail(info: &SignInCodeEmail<'_>, words: CodeWords) -> RenderedMail {
	let app = info.app_name;
	let code = info.code;
	let document = Html()
		.child(Head().title(&words.subject))
		.child(Preview(&words.preview))
		.child(
			Body()
				.class(
					"bg-[#f4f4f5] dark:bg-[#09090b] font-sans text-[#18181b] \
					 dark:text-[#fafafa] py-10 px-4 antialiased",
				)
				.child(
					Container()
						.class(
							"max-w-[560px] bg-white dark:bg-[#18181b] rounded-xl border \
							 border-[#e4e4e7] dark:border-[#27272a] p-8",
						)
						.child(Text(app).class(
							"m-0 mb-5 text-sm font-semibold tracking-wide text-[#52525b] \
							 dark:text-[#a1a1aa]",
						))
						.child(Heading(words.heading).class(
							"m-0 mb-3 text-2xl font-semibold leading-tight text-[#18181b] \
							 dark:text-[#fafafa]",
						))
						.child(Text(&words.lead).class(
							"m-0 mb-6 text-sm leading-relaxed text-[#52525b] \
								 dark:text-[#d4d4d8]",
						))
						.child(
							Callout()
								.class(
									"bg-[#f4f4f5] dark:bg-[#27272a] border-[#e4e4e7] \
									 dark:border-[#3f3f46] rounded-lg py-6 px-4 text-center",
								)
								.child(Text(code).class(
									"m-0 font-mono text-3xl font-bold tracking-[0.22em] \
									 tabular-nums text-[#18181b] dark:text-[#fafafa]",
								)),
						)
						.child(Hr().class("my-6 border-[#e4e4e7] dark:border-[#27272a]"))
						.child(
							Text(
								"If you didn't ask for this code, you can safely ignore this \
								 email.",
							)
							.class(
								"m-0 text-xs leading-relaxed text-[#71717a] \
								 dark:text-[#a1a1aa]",
							),
						),
				),
		);

	RenderedMail {
		subject: words.subject,
		text: words.text,
		html: Some(render_html(&document)),
	}
}

/// [`DefaultEmailRenderer`]'s invitation to join an organization.
fn invitation_mail(info: &InvitationEmail<'_>) -> RenderedMail {
	let (app, organization, days) = (info.app_name, info.organization, info.expires_days);
	let who = info.inviter.map_or_else(
		|| "You've been".to_owned(),
		|inviter| format!("{inviter} has"),
	);
	let role = info.role;
	let lead = format!(
		"{who} invited you to join {organization} on {app}, as {} {role}. The link works \
		 for {days} days, for {} only.",
		article(role),
		info.recipient
	);
	let text = format!(
		"{lead}\n\nOpen it to join: {}\n\nIf you weren't expecting it, you can ignore \
		 this email: nothing happens without you.",
		info.link
	);

	link_mail(&LinkWords {
		app,
		subject: format!("Join {organization} on {app}"),
		heading: format!("Join {organization}"),
		lead,
		text,
		button: format!("Join {organization}"),
		link: info.link,
		footer: "If you weren't expecting this invitation, you can ignore this email: nothing \
		         happens without you.",
	})
}

/// [`DefaultEmailRenderer`]'s setup link for an organization's IT admin.
fn setup_link_mail(info: &SetupLinkEmail<'_>) -> RenderedMail {
	let (app, organization, days) = (info.app_name, info.organization, info.expires_days);
	let who = info.inviter.map_or_else(
		|| "You've been".to_owned(),
		|inviter| format!("{inviter} has"),
	);
	let lead = format!(
		"{who} asked you to set up {} for {organization} on {app}. The link works for \
		 {days} days{}, and you don't join {organization} by using it.",
		info.parts,
		if info.recipient.is_some() {
			", once you sign in with this address"
		} else {
			""
		},
	);
	let text = format!(
		"{lead}\n\nOpen it to start: {}\n\nIf you weren't expecting it, you can ignore \
		 this email: nothing changes without you.",
		info.link
	);

	link_mail(&LinkWords {
		app,
		subject: format!("Set up {organization} on {app}"),
		heading: format!("Set up {organization}"),
		lead,
		text,
		button: "Start setting up".to_owned(),
		link: info.link,
		footer: "If you weren't expecting this, you can ignore this email: nothing changes \
		         without you.",
	})
}

/// What an email that leads to one link says.
struct LinkWords<'a> {
	app: &'a str,
	subject: String,
	heading: String,
	lead: String,
	/// The whole plain-text body.
	text: String,
	button: String,
	link: &'a str,
	/// The small print under the button.
	footer: &'a str,
}

/// An email that leads to one link, with a button for it.
fn link_mail(words: &LinkWords<'_>) -> RenderedMail {
	let document = Html()
		.child(Head().title(&words.subject))
		.child(Preview(&words.lead))
		.child(
			Body()
				.class(
					"bg-[#f4f4f5] dark:bg-[#09090b] font-sans text-[#18181b] \
					 dark:text-[#fafafa] py-10 px-4 antialiased",
				)
				.child(
					Container()
						.class(
							"max-w-[560px] bg-white dark:bg-[#18181b] rounded-xl border \
							 border-[#e4e4e7] dark:border-[#27272a] p-8",
						)
						.child(Text(words.app).class(
							"m-0 mb-5 text-sm font-semibold tracking-wide text-[#52525b] \
							 dark:text-[#a1a1aa]",
						))
						.child(Heading(words.heading.clone()).class(
							"m-0 mb-3 text-2xl font-semibold leading-tight text-[#18181b] \
							 dark:text-[#fafafa]",
						))
						.child(Text(&words.lead).class(
							"m-0 mb-6 text-sm leading-relaxed text-[#52525b] \
							 dark:text-[#d4d4d8]",
						))
						.child(Section().class("pt-2 pb-2").child(
							Button(words.button.clone(), words.link).class(
								"bg-[#18181b] dark:bg-[#fafafa] text-white \
									 dark:text-[#18181b] px-5 py-3 rounded-lg text-sm \
									 font-semibold",
							),
						))
						.child(Hr().class("my-6 border-[#e4e4e7] dark:border-[#27272a]"))
						.child(Text(words.footer).class(
							"m-0 text-xs leading-relaxed text-[#71717a] \
							 dark:text-[#a1a1aa]",
						)),
				),
		);

	RenderedMail {
		subject: words.subject.clone(),
		text: words.text.clone(),
		html: Some(render_html(&document)),
	}
}

/// "a" or "an", for `word`.
fn article(word: &str) -> &'static str {
	if word.starts_with(['a', 'e', 'i', 'o', 'u']) {
		"an"
	} else {
		"a"
	}
}

/// Why an email wasn't sent.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct MailError(pub String);

/// A future a [`Mailer`] returns.
pub type MailFuture<'a> = Pin<Box<dyn Future<Output = Result<(), MailError>> + Send + 'a>>;

/// Sends email, however the app does it. Implement it in a few lines over
/// a provider's HTTP API:
///
/// ```ignore
/// impl Mailer for Resend {
/// 	fn send(&self, mail: Mail) -> MailFuture<'_> {
/// 		Box::pin(async move {
/// 			self.client.post(&self.url).json(&mail_json(&mail)).send().await
/// 				.map_err(|error| MailError(error.to_string()))?;
/// 			Ok(())
/// 		})
/// 	}
/// }
/// ```
pub trait Mailer: Send + Sync + 'static {
	/// Sends `mail`, returning once the provider accepted it.
	fn send(&self, mail: Mail) -> MailFuture<'_>;
}

/// Keeps the newest [`Mailbox::CAP`] emails instead of sending them: the
/// development mailbox, and the way tests read the codes they were sent.
#[derive(Clone, Debug, Default)]
pub struct Mailbox {
	messages: Arc<Mutex<Vec<Mail>>>,
}

impl Mailbox {
	/// The most emails a [`Mailbox`] keeps: past it, the oldest go, so one
	/// that lives as long as a process holds a bounded amount.
	pub const CAP: usize = 500;

	/// An empty mailbox.
	pub fn new() -> Self {
		Self::default()
	}

	/// The emails kept so far, oldest first: the newest [`Self::CAP`] sent.
	pub fn messages(&self) -> Vec<Mail> {
		self.lock().clone()
	}

	/// The newest email kept that was sent to `address`.
	pub fn latest_to(&self, address: &str) -> Option<Mail> {
		self.lock()
			.iter()
			.rev()
			.find(|mail| mail.to.eq_ignore_ascii_case(address))
			.cloned()
	}

	fn lock(&self) -> std::sync::MutexGuard<'_, Vec<Mail>> {
		// A panic while holding the lock can't leave a `Vec` half-pushed.
		self.messages
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner)
	}
}

impl Mailer for Mailbox {
	fn send(&self, mail: Mail) -> MailFuture<'_> {
		{
			let mut messages = self.lock();
			messages.push(mail);

			if messages.len() > Self::CAP {
				let excess = messages.len() - Self::CAP;
				drop(messages.drain(..excess));
			}
		}
		Box::pin(async { Ok(()) })
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn mail(to: &str) -> Mail {
		Mail::plain(to, "Your code", format!("The code for {to}"))
	}

	#[tokio::test]
	async fn past_its_cap_a_mailbox_keeps_the_newest_and_drops_the_oldest() {
		let mailbox = Mailbox::new();
		let sent = Mailbox::CAP + 2;

		for index in 0..sent {
			mailbox
				.send(mail(&format!("{index}@example.com")))
				.await
				.unwrap();
		}

		let kept = mailbox.messages();
		assert_eq!(kept.len(), Mailbox::CAP, "the two oldest are gone");
		assert_eq!(kept[0].to, "2@example.com");
		assert_eq!(
			kept.last().unwrap().to,
			format!("{}@example.com", sent - 1),
			"the newest is still there"
		);
		assert!(mailbox.latest_to("1@example.com").is_none());
		assert_eq!(
			mailbox.latest_to("2@example.com").unwrap().text,
			"The code for 2@example.com"
		);
	}

	#[tokio::test]
	async fn up_to_its_cap_a_mailbox_keeps_every_email() {
		let mailbox = Mailbox::new();

		for index in 0..Mailbox::CAP {
			mailbox
				.send(mail(&format!("{index}@example.com")))
				.await
				.unwrap();
		}

		let kept = mailbox.messages();
		assert_eq!(kept.len(), Mailbox::CAP);
		assert_eq!(kept[0].to, "0@example.com", "nothing was dropped");
		assert_eq!(
			kept.last().unwrap().to,
			format!("{}@example.com", Mailbox::CAP - 1)
		);
	}

	#[test]
	fn default_renderer_produces_html_and_plain_text() {
		let rendered = DefaultEmailRenderer.sign_in_code(&SignInCodeEmail {
			app_name: "Notes",
			origin: Some("https://notes.example"),
			recipient: "ada@example.com",
			code: "482910",
			expires_minutes: 10,
		});
		assert_eq!(rendered.subject, "Your Notes sign-in code: 482910");
		assert!(rendered.text.contains("482910"));
		let html = rendered.html.expect("HTML body");
		assert!(html.starts_with("<!DOCTYPE html"));
		assert!(html.contains("482910"));
		assert!(html.contains("Notes"));
	}

	#[test]
	fn the_confirmation_email_says_what_the_code_is_for() {
		let rendered = DefaultEmailRenderer.confirm_email_code(&SignInCodeEmail {
			app_name: "Notes",
			origin: Some("https://notes.example"),
			recipient: "ada@example.com",
			code: "482910",
			expires_minutes: 10,
		});
		assert_eq!(rendered.subject, "Your Notes confirmation code: 482910");
		assert!(
			rendered
				.text
				.contains("add this address to your Notes account")
		);
		let html = rendered.html.expect("HTML body");
		assert!(html.contains("Confirm your email address"));
		assert!(html.contains("482910"));
	}
}
