//! Sending email: the [`Mailer`] trait, [`EmailRenderer`] templates, and a
//! mailbox for development and tests.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::Mutex;

use leptoskit_email::Brand;
use leptoskit_email::Color;
use leptoskit_email::Message;
use leptoskit_email::WebUrl;
use leptoskit_email::templates::Invitation;
use leptoskit_email::templates::OneTimeCode;
use leptoskit_email::templates::SecurityNotice;
use leptoskit_email::templates::Words;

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

	/// The code this email carries, such as `K7QM-R2XD`, wherever the
	/// [`EmailRenderer`] put it: what a test types back in. It's the last
	/// one on a line of its own in the text, as the templates write it, or
	/// else the first word in the text or the subject that is written like
	/// a code.
	///
	/// `None` when nothing is. A name can be, such as a team's called
	/// `ACME-LABS`, so this doesn't tell whether an email has a code.
	///
	/// ```
	/// use leptoskit_auth::Mail;
	///
	/// let mail = Mail::plain("ada@example.com", "Your code", "Enter K7QM-R2XD.");
	/// assert_eq!(mail.code(), Some("K7QM-R2XD"));
	/// ```
	#[must_use]
	pub fn code(&self) -> Option<&str> {
		let is_code = |word: &&str| crate::secrets::is_written_code(word);
		// The last, as an email starts with the app's name on its own line.
		self.text.lines().map(str::trim).rfind(is_code).or_else(|| {
			[&self.text, &self.subject]
				.into_iter()
				.flat_map(|words| {
					words.split(|character: char| {
						!character.is_ascii_alphanumeric() && character != '-'
					})
				})
				.find(is_code)
		})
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
/// [`DefaultEmailRenderer`] writes them with `leptoskit_email`'s templates. To
/// have them in the app's own look, give
/// [`AuthBuilder::email_brand`](crate::AuthBuilder::email_brand) its
/// [`Brand`]. To write them yourself, implement this and pass it to
/// [`AuthBuilder::email_renderer`](crate::AuthBuilder::email_renderer).
pub trait EmailRenderer: Send + Sync + 'static {
	/// What these emails call the app, where that isn't
	/// [`AuthBuilder::app_name`](crate::AuthBuilder::app_name). The message
	/// of a [`SecurityNoticeEmail`] that names the app says this.
	fn app_name(&self) -> Option<&str> {
		None
	}

	/// Renders the one-time sign-in code email.
	fn sign_in_code(&self, info: &SignInCodeEmail<'_>) -> RenderedMail;

	/// Renders the code that confirms an address a signed-in person is
	/// adding to their account. By default, [`DefaultEmailRenderer`]'s.
	fn confirm_email_code(&self, info: &SignInCodeEmail<'_>) -> RenderedMail {
		unbranded(info.app_name, info.origin).confirm_email_code(info)
	}

	/// Renders the code that confirms a password sign-in on a device the
	/// account hasn't used, when it has no second step: it says which
	/// device, so someone who didn't sign in learns their password is
	/// known. By default, [`DefaultEmailRenderer`]'s.
	fn new_device_code(&self, info: &NewDeviceCodeEmail<'_>) -> RenderedMail {
		unbranded(info.code.app_name, info.code.origin).new_device_code(info)
	}

	/// Renders an account security notification email.
	fn security_notice(&self, info: &SecurityNoticeEmail<'_>) -> RenderedMail;

	/// Renders an invitation to join an organization. By default,
	/// [`DefaultEmailRenderer`]'s.
	fn organization_invitation(&self, info: &InvitationEmail<'_>) -> RenderedMail {
		unbranded(info.app_name, None).organization_invitation(info)
	}

	/// Renders the code that proves someone receives mail at an
	/// organization's email domain. By default, [`DefaultEmailRenderer`]'s.
	fn domain_code(&self, info: &DomainCodeEmail<'_>) -> RenderedMail {
		unbranded(info.code.app_name, info.code.origin).domain_code(info)
	}

	/// Renders the setup link an organization's owner sends its IT admin.
	/// By default, [`DefaultEmailRenderer`]'s.
	fn setup_link(&self, info: &SetupLinkEmail<'_>) -> RenderedMail {
		unbranded(info.app_name, None).setup_link(info)
	}
}

/// The renderer an app gets when it sets nothing: [`BrandedEmailRenderer`] in
/// plain black and white, named after the app.
#[derive(Clone, Copy, Debug, Default)]
pub struct DefaultEmailRenderer;

impl EmailRenderer for DefaultEmailRenderer {
	fn sign_in_code(&self, info: &SignInCodeEmail<'_>) -> RenderedMail {
		unbranded(info.app_name, info.origin).sign_in_code(info)
	}

	fn security_notice(&self, info: &SecurityNoticeEmail<'_>) -> RenderedMail {
		unbranded(info.app_name, info.origin).security_notice(info)
	}
}

/// The templates in black and white, for an app that has a name and no
/// [`Brand`].
fn unbranded(app_name: &str, origin: Option<&str>) -> BrandedEmailRenderer {
	const INK: Color = Color::hex(0x18_181b);
	let mut brand = Brand::new(app_name, INK);
	brand.url = origin.and_then(|origin| WebUrl::parse(origin).ok());
	BrandedEmailRenderer::new(brand)
}

/// Writes every email auth sends with `leptoskit_email`'s templates, in the
/// app's [`Brand`]: its name, colours, logo and footer.
///
/// [`AuthBuilder::email_brand`](crate::AuthBuilder::email_brand) sets one.
/// Emails call the app by the brand's name. A code is only ever in the body:
/// a subject shows on a locked phone.
#[derive(Clone, Debug)]
pub struct BrandedEmailRenderer {
	brand: Brand,
}

impl BrandedEmailRenderer {
	/// A renderer for `brand`.
	#[must_use]
	pub const fn new(brand: Brand) -> Self {
		Self { brand }
	}

	fn code(&self, info: &SignInCodeEmail<'_>, words: CodeWords) -> RenderedMail {
		let code = OneTimeCode {
			recipient: info.recipient,
			code: info.code,
			expires_minutes: info.expires_minutes,
		};
		// How long it lasts is said the same way under every subject.
		let lasts = code.words(&self.brand).preview;
		code.render_with(
			&self.brand,
			&Words {
				subject: words.subject,
				lead: format!("{} {lasts}", words.lead),
				preview: lasts,
				heading: words.heading.to_owned(),
				button: String::new(),
				note: words.note,
			},
		)
		.into()
	}

	/// An email that leads to a link, in the template's words unless it has
	/// its own. A link that isn't a web address, as from an app whose origin
	/// isn't one, can't go behind a button: that email is only a line of
	/// plain text.
	fn link(&self, email: &LinkEmail<'_>) -> RenderedMail {
		let Ok(link) = WebUrl::parse(email.link) else {
			let subject = self.brand.email(&email.subject).render().subject;
			return RenderedMail {
				text: format!("{subject}: {}", email.link),
				subject,
				html: None,
			};
		};
		let invitation = Invitation {
			recipient: email.recipient,
			inviter: email.inviter,
			to: email.organization,
			role: email.role,
			link: &link,
			expires_days: email.expires_days,
		};
		match &email.words {
			Some(words) => invitation.render_with(&self.brand, words),
			None => invitation.render(&self.brand),
		}
		.into()
	}
}

impl EmailRenderer for BrandedEmailRenderer {
	fn app_name(&self) -> Option<&str> {
		Some(&self.brand.name)
	}

	fn sign_in_code(&self, info: &SignInCodeEmail<'_>) -> RenderedMail {
		let (app, recipient) = (&self.brand.name, info.recipient);
		self.code(
			info,
			CodeWords {
				subject: format!("Your {app} sign-in code"),
				heading: "Your sign-in code",
				lead: format!("Enter this code to sign in to {app} as {recipient}."),
				note: format!(
					"If you didn't ask for it, you can ignore this email: nobody can finish this \
					 sign-in without the code. Don't share it: nobody at {app} will ask you for it."
				),
			},
		)
	}

	fn confirm_email_code(&self, info: &SignInCodeEmail<'_>) -> RenderedMail {
		let app = &self.brand.name;
		self.code(
			info,
			CodeWords {
				subject: format!("Your {app} confirmation code"),
				heading: "Confirm your email address",
				lead: format!("Enter this code to add this address to your {app} account."),
				note:
					"If you didn't ask for it, you can ignore this email: the address isn't added \
				       without it."
						.to_owned(),
			},
		)
	}

	fn new_device_code(&self, info: &NewDeviceCodeEmail<'_>) -> RenderedMail {
		let (app, device) = (&self.brand.name, info.device);
		let from = match (info.place, info.ip) {
			(Some(place), Some(ip)) => format!(" near {place} ({ip})"),
			(Some(place), None) => format!(" near {place}"),
			(None, Some(ip)) => format!(" at IP address {ip}"),
			(None, None) => String::new(),
		};
		self.code(
			&info.code,
			CodeWords {
				subject: format!("Confirm it's you signing in to {app}"),
				heading: "Confirm it's you",
				lead: format!(
					"Someone just signed in to {app} with your password on {device}{from}, which \
					 hasn't signed in to your account before. If it was you, enter this code to \
					 finish."
				),
				note: "If it wasn't you, someone knows your password: don't share this code with \
				       anyone, and change your password."
					.to_owned(),
			},
		)
	}

	fn security_notice(&self, info: &SecurityNoticeEmail<'_>) -> RenderedMail {
		let app = &self.brand.name;
		let (what, advice) = split_advice(info.message);
		let link = info.origin.and_then(|origin| WebUrl::parse(origin).ok());
		SecurityNotice {
			recipient: info.recipient,
			event: info.title,
			details: &[],
			link: link.as_ref(),
		}
		.render_with(
			&self.brand,
			&Words {
				subject: format!("{app}: {}", info.title),
				preview: what.to_owned(),
				heading: info.title.to_owned(),
				lead: what.to_owned(),
				button: format!("Open {app}"),
				note: advice.unwrap_or_default().to_owned(),
			},
		)
		.into()
	}

	fn organization_invitation(&self, info: &InvitationEmail<'_>) -> RenderedMail {
		self.link(&LinkEmail {
			recipient: info.recipient,
			inviter: info.inviter,
			organization: info.organization,
			role: Some(info.role),
			link: info.link,
			expires_days: info.expires_days,
			subject: format!("Join {} on {}", info.organization, self.brand.name),
			words: None,
		})
	}

	fn domain_code(&self, info: &DomainCodeEmail<'_>) -> RenderedMail {
		let app = &self.brand.name;
		let (organization, domain) = (info.organization, info.domain);
		self.code(
			&info.code,
			CodeWords {
				subject: format!("Verify your organization's domain on {app}"),
				heading: "Verify your organization's domain",
				lead: format!("Enter this code to verify {domain} for {organization} on {app}."),
				note: format!(
					"Once {domain} is verified, people with an address there may be able to join \
					 {organization}. If you didn't ask for the code, you can ignore this email: \
					 nothing changes without it."
				),
			},
		)
	}

	fn setup_link(&self, info: &SetupLinkEmail<'_>) -> RenderedMail {
		let (app, organization) = (&self.brand.name, info.organization);
		let asked = info.inviter.map_or_else(
			|| "You've been asked".to_owned(),
			|inviter| format!("{inviter} has asked you"),
		);
		let lead = format!(
			"{asked} to set up {} for {organization} on {app}.",
			info.parts
		);
		let sign_in = if info.recipient.is_some() {
			", once you sign in with this address"
		} else {
			""
		};
		let days = match info.expires_days {
			1 => "1 day".to_owned(),
			days => format!("{days} days"),
		};
		let subject = format!("Set up {organization} on {app}");
		self.link(&LinkEmail {
			recipient: info.recipient.unwrap_or_default(),
			inviter: info.inviter,
			organization,
			role: None,
			link: info.link,
			expires_days: info.expires_days,
			subject: subject.clone(),
			words: Some(Words {
				subject,
				preview: lead.clone(),
				heading: format!("Set up {organization}"),
				lead,
				button: "Start setting up".to_owned(),
				note: format!(
					"The link works for {days}{sign_in}, and you don't join {organization} by \
					 using it. If you weren't expecting this, you can ignore this email: nothing \
					 changes without you."
				),
			}),
		})
	}
}

/// What a code email says around its code, and around how long it lasts.
struct CodeWords {
	subject: String,
	heading: &'static str,
	lead: String,
	note: String,
}

/// An email that leads to a link an organization sends.
struct LinkEmail<'a> {
	recipient: &'a str,
	inviter: Option<&'a str>,
	organization: &'a str,
	role: Option<&'a str>,
	link: &'a str,
	expires_days: u64,
	subject: String,
	/// What it says, unless it's an invitation to join.
	words: Option<Words>,
}

impl From<Message> for RenderedMail {
	fn from(message: Message) -> Self {
		Self {
			subject: message.subject,
			text: message.text,
			html: Some(message.html),
		}
	}
}

/// Splits a security notice's message into what happened and what to do if
/// it wasn't them, at the first sentence that starts the advice: "If you
/// didn't…", "If it wasn't…", "If that wasn't you…", or a lockout's
/// "That needed a code…: if it wasn't you…".
#[must_use]
pub fn split_advice(message: &str) -> (&str, Option<&str>) {
	let lower = message.to_ascii_lowercase();
	[
		". if you didn't",
		". if it wasn't",
		". if that wasn't you",
		". that needed",
	]
	.iter()
	.filter_map(|marker| lower.find(marker))
	.min()
	.map_or((message, None), |stop| {
		(message[..=stop].trim(), Some(message[stop + 1..].trim()))
	})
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

	const CODE: SignInCodeEmail<'_> = SignInCodeEmail {
		app_name: "Notes",
		origin: Some("https://notes.example"),
		recipient: "ada@example.com",
		code: "K7QM-R2XD",
		expires_minutes: 10,
	};

	fn invitation(link: &str) -> InvitationEmail<'_> {
		InvitationEmail {
			app_name: "Notes",
			recipient: "ada@example.com",
			organization: "Acme",
			inviter: Some("grace@example.com"),
			role: "admin",
			link,
			expires_days: 7,
		}
	}

	fn mail_of(rendered: RenderedMail) -> Mail {
		Mail {
			to: "ada@example.com".to_owned(),
			subject: rendered.subject,
			text: rendered.text,
			html: rendered.html,
		}
	}

	#[test]
	fn every_code_is_in_the_body_and_never_in_the_subject_or_the_preview() {
		let renderer = DefaultEmailRenderer;
		let new_device = NewDeviceCodeEmail {
			code: CODE,
			device: "Firefox 148 on Windows",
			place: Some("Lagos, NG"),
			ip: Some("198.51.100.4"),
		};
		let domain = DomainCodeEmail {
			code: CODE,
			organization: "Acme",
			domain: "acme.example",
		};

		for (rendered, subject) in [
			(renderer.sign_in_code(&CODE), "Your Notes sign-in code"),
			(
				renderer.confirm_email_code(&CODE),
				"Your Notes confirmation code",
			),
			(
				renderer.new_device_code(&new_device),
				"Confirm it's you signing in to Notes",
			),
			(
				renderer.domain_code(&domain),
				"Verify your organization's domain on Notes",
			),
		] {
			let html = rendered.html.clone().expect("an HTML body");
			let (before_the_title, card) = html.split_once("<h1").expect("a title");
			assert!(!before_the_title.contains("K7QM"), "{subject}");
			assert!(card.contains("K7QM-R2XD"), "{subject}");
			assert!(rendered.text.contains("for the next 10 minutes"));
			let mail = mail_of(rendered);
			assert_eq!(mail.subject, subject);
			assert_eq!(mail.code(), Some("K7QM-R2XD"));
		}
	}

	#[test]
	fn a_new_device_email_says_where_as_far_as_it_is_known() {
		let text = |place: Option<&str>, ip: Option<&str>| {
			DefaultEmailRenderer
				.new_device_code(&NewDeviceCodeEmail {
					code: CODE,
					device: "Firefox",
					place,
					ip,
				})
				.text
		};
		let (place, ip) = (Some("Lagos, NG"), Some("198.51.100.4"));
		assert!(text(place, ip).contains("on Firefox near Lagos, NG (198.51.100.4), which"));
		assert!(text(place, None).contains("on Firefox near Lagos, NG, which"));
		assert!(text(None, ip).contains("on Firefox at IP address 198.51.100.4, which"));
		assert!(text(None, None).contains("on Firefox, which"));
		assert!(text(None, None).contains("change your password"));
	}

	#[test]
	fn an_app_with_a_brand_has_it_on_every_email() {
		let brand =
			Brand::new("Sundial", Color::hex(0xff_c93c)).footer(["Sundial Ltd, 1 High Street"]);
		let renderer = BrandedEmailRenderer::new(brand);
		let setup = SetupLinkEmail {
			app_name: "Notes",
			recipient: Some("it@acme.example"),
			organization: "Acme",
			inviter: None,
			parts: "single sign-on",
			link: "https://notes.example/setup?setup=1",
			expires_days: 7,
		};
		let notice = SecurityNoticeEmail {
			app_name: "Notes",
			origin: None,
			recipient: "ada@example.com",
			title: "A passkey was added",
			message: "A new passkey can sign in. If you didn't add it, remove it.",
		};

		for rendered in [
			renderer.sign_in_code(&CODE),
			renderer.confirm_email_code(&CODE),
			renderer.security_notice(&notice),
			renderer.organization_invitation(&invitation("https://notes.example/join")),
			renderer.setup_link(&setup),
		] {
			assert!(rendered.subject.contains("Sundial"), "{}", rendered.subject);
			assert!(rendered.text.contains("Sundial Ltd, 1 High Street"));
			let html = rendered.html.expect("an HTML body");
			assert!(html.contains("#ffc93c"), "{}", rendered.subject);
			assert!(!rendered.text.contains("Notes"), "{}", rendered.text);
		}

		let setup = renderer.setup_link(&setup).text;
		assert!(setup.contains("You've been asked to set up single sign-on for Acme on Sundial."));
		assert!(setup.contains("once you sign in with this address"));
	}

	#[test]
	fn a_notice_leads_with_what_happened_and_warns_with_the_advice() {
		let rendered = DefaultEmailRenderer.security_notice(&SecurityNoticeEmail {
			app_name: "Notes",
			origin: Some("https://notes.example"),
			recipient: "ada@example.com",
			title: "A passkey was added",
			message: "A new passkey can now sign in to your account. If you didn't add it, sign \
			          in and remove it.",
		});
		assert_eq!(rendered.subject, "Notes: A passkey was added");
		assert!(rendered.text.contains(
			"A new passkey can now sign in to your account.\n\nIf you didn't add it, sign in \
			 and remove it."
		));
		assert!(rendered.text.contains("Open Notes: https://notes.example"));
		assert_eq!(split_advice("Nothing to do."), ("Nothing to do.", None));
		assert_eq!(
			split_advice("Locked. That needed a code. If it wasn't you, reset it."),
			(
				"Locked.",
				Some("That needed a code. If it wasn't you, reset it.")
			)
		);
	}

	#[test]
	fn the_new_sign_in_notice_warns_with_its_advice() {
		let (title, message) = crate::sessions::new_sign_in_words(
			"Notes",
			&crate::RequestInfo::default(),
			leptoskit_db::now(),
		);
		let (what, advice) = split_advice(&message);
		assert!(
			what.ends_with("If this was you, there's nothing to do."),
			"{what}"
		);
		assert!(
			advice.is_some_and(|advice| advice.starts_with("If it wasn't, sign that device out")),
			"{message}"
		);
		let html = DefaultEmailRenderer
			.security_notice(&SecurityNoticeEmail {
				app_name: "Notes",
				origin: None,
				recipient: "ada@example.com",
				title: &title,
				message: &message,
			})
			.html
			.expect("an HTML body");
		assert!(html.contains(">!</span>"), "the drawn mark of a warning");
	}

	#[test]
	fn a_setup_link_that_works_for_one_day_says_so() {
		let note = |expires_days: u64| {
			DefaultEmailRenderer
				.setup_link(&SetupLinkEmail {
					app_name: "Notes",
					recipient: None,
					organization: "Acme",
					inviter: None,
					parts: "single sign-on",
					link: "https://notes.example/setup",
					expires_days,
				})
				.text
		};
		assert!(note(1).contains("The link works for 1 day, and"));
		assert!(note(7).contains("The link works for 7 days, and"));
	}

	#[test]
	fn a_name_that_looks_like_a_code_is_not_the_code() {
		let mail = mail_of(DefaultEmailRenderer.domain_code(&DomainCodeEmail {
			code: SignInCodeEmail {
				app_name: "TEAM-HUBS",
				..CODE
			},
			organization: "ACME-LABS",
			domain: "acme.example",
		}));
		assert!(mail.text.find("ACME-LABS") < mail.text.find("K7QM-R2XD"));
		assert_eq!(mail.code(), Some("K7QM-R2XD"));
	}

	#[test]
	fn an_invitation_without_a_web_address_is_plain_text() {
		let good =
			DefaultEmailRenderer.organization_invitation(&invitation("https://notes.example/join"));
		assert_eq!(good.subject, "Join Acme on Notes");
		assert!(
			good.text
				.contains("grace@example.com has invited you to join Acme on Notes, as an admin.")
		);
		assert!(good.html.is_some());

		let bad = DefaultEmailRenderer.organization_invitation(&invitation("notes:join?to=1"));
		assert_eq!(bad.subject, "Join Acme on Notes");
		assert_eq!(bad.text, "Join Acme on Notes: notes:join?to=1");
		assert_eq!(bad.html, None);
	}

	#[test]
	fn an_email_without_a_code_has_none() {
		for text in [
			"",
			"Welcome",
			"K7QM-R2X",
			"k7qm-r2xd",
			"K7QM-R2XDA",
			"K7QMR-2XD",
			"K1QM-R2XD",
		] {
			assert_eq!(
				Mail::plain("a@example.com", "Hi", text).code(),
				None,
				"{text}"
			);
		}
	}
}
