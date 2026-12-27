//! Transactional emails sent from `LeptosKit` Cloud (`cloud@leptoskit.com`),
//! built with `leptoskit_email` in the shared design language's palette, as
//! the console has it (`style::TOKENS` in `leptoskit_cloud_app`), light and
//! dark: the sheet `#ffffff` on a 1px ink edge and its offset block over the
//! desk `#fef0fc`, as the console's sheets lie, ink words, a stamp,
//! borderless sunken wells for what an email is about (the code, the
//! details, the link), the `warn` ink for an alert, and sun for the one
//! button. Email clients draw no web fonts, so the faces are the
//! reader's own (`docs/agents/cloud-design.md` §4 "Where Cloud differs").
//! Its sizes are a phone's unless a client reads the head's `sm:` rules, so a
//! client that reads no `<style>` still fits a phone.
//!
//! Every email carries both a responsive cross-client HTML version (with dark
//! mode and Outlook MSO support) and a clean plain-text fallback.

use std::borrow::Cow;
use std::fmt::Write as _;

use leptoskit_auth::EmailRenderer;
use leptoskit_auth::InvitationEmail;
use leptoskit_auth::Mail;
use leptoskit_auth::RenderedMail;
use leptoskit_auth::SecurityNoticeEmail;
use leptoskit_auth::SetupLinkEmail;
use leptoskit_auth::SignInCodeEmail;
use leptoskit_email::prelude::*;

use crate::access::Role;
use crate::project_access::ProjectGrant;

/// The inks, light then dark, as `style::TOKENS` has them: ink, then the
/// secondary and the quiet ink.
const INK: &str = "text-[#2a1a40] dark:text-[#ffffff]";
const INK_2: &str = "text-[#4f4264] dark:text-[#cacad3]";
const INK_3: &str = "text-[#6c5984] dark:text-[#bcb1d3]";
/// The `warn` ink, and as an edge: an alert's mark and stamp. Its fact
/// stays in ink.
const WARN: &str = "text-[#86520c] dark:text-[#fadb2c]";
const WARN_EDGE: &str = "border-[#86520c] dark:border-[#fadb2c]";
/// A link's line: coral under ink words, as every link in the console.
const LINK_LINE: &str = "underline decoration-[#fb6a50] dark:decoration-[#ff8c70] \
                         underline-offset-[3px]";
/// A well's sunken fill.
const SUNKEN: &str = "bg-[#ffddef] dark:bg-[#342556]";
/// An ink edge, as the console's stamps and sheets have.
const INK_EDGE: &str = "border-[#2a1a40] dark:border-[#ffffff]";

/// Branded email renderer for `LeptosKit` Cloud's `leptoskit_auth` instance:
/// sign-in verification codes, account security notifications, and the
/// invitations and IT admin setup links sent from an organisation's settings
/// page, which read as the cloud's own.
#[derive(Clone, Copy, Debug, Default)]
pub struct CloudEmailRenderer;

impl EmailRenderer for CloudEmailRenderer {
	fn sign_in_code(&self, info: &SignInCodeEmail<'_>) -> RenderedMail {
		render_sign_in_code(info)
	}

	fn confirm_email_code(&self, info: &SignInCodeEmail<'_>) -> RenderedMail {
		render_confirm_email_code(info)
	}

	fn security_notice(&self, info: &SecurityNoticeEmail<'_>) -> RenderedMail {
		render_security_notice(info)
	}

	fn organization_invitation(&self, info: &InvitationEmail<'_>) -> RenderedMail {
		// Auth mails the invitation as it makes it, so it ends this many
		// days from now.
		let days = i64::try_from(info.expires_days).unwrap_or(i64::MAX / 86_400);
		let expires_at =
			leptoskit_db::now() + chrono::TimeDelta::try_days(days).unwrap_or_default();
		let mail = organization_invitation_mail(
			info.recipient.to_owned(),
			&OrganizationInvitation {
				inviter: info.inviter,
				organization: info.organization,
				role: Role::from_auth_name(info.role),
				projects: &[],
				origin: origin_of(info.link),
				link: info.link,
				expires_at,
			},
		);
		RenderedMail {
			subject: mail.subject,
			text: mail.text,
			html: mail.html,
		}
	}

	fn setup_link(&self, info: &SetupLinkEmail<'_>) -> RenderedMail {
		setup_link_mail(info)
	}
}

/// The scheme and host of `link`, such as `https://cloud.leptoskit.dev`.
fn origin_of(link: &str) -> &str {
	let host = link.find("://").map_or(0, |scheme| scheme + 3);
	link[host..]
		.find('/')
		.map_or(link, |path| &link[..host + path])
}

/// Visual tone for a transactional email's stamp.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StampTone {
	/// Ink on a 2px ink edge, no fill (e.g. `SIGN-IN`).
	Neutral,
	/// The `warn` ink and edge, for a notice of anything that changes how
	/// the account is reached, or of a change to the cloud's own setup.
	Alert,
}

/// Renders the `LeptosKit` Cloud sign-in verification code email (HTML + plain
/// text fallback).
#[must_use]
pub fn render_sign_in_code(info: &SignInCodeEmail<'_>) -> RenderedMail {
	let app = info.app_name;
	let code = info.code;
	let minutes = info.expires_minutes;
	render_code(
		info,
		&CodeWords {
			subject: format!("Your {app} sign-in code: {code}"),
			preheader: format!(
				"Your {app} sign-in code is {code}. It works once, for the next {minutes} minutes."
			),
			stamp: "Sign-in",
			label: "Code",
			heading: "Your sign-in code",
			lead: format!("Enter this code in {app} to finish signing in as "),
			tail: ".",
			safety: "If you didn't ask for this code, you can ignore this email: without it, nobody \
			         can finish this sign-in.",
		},
	)
}

/// Renders the `LeptosKit` Cloud code that confirms an address someone is
/// adding to their account (HTML + plain text fallback).
#[must_use]
pub fn render_confirm_email_code(info: &SignInCodeEmail<'_>) -> RenderedMail {
	let app = info.app_name;
	let code = info.code;
	let minutes = info.expires_minutes;
	render_code(
		info,
		&CodeWords {
			subject: format!("Your {app} confirmation code: {code}"),
			preheader: format!(
				"Your {app} confirmation code is {code}. It works once, for the next {minutes} \
				 minutes."
			),
			stamp: "Confirmation",
			label: "Code",
			heading: "Confirm your email address",
			lead: format!("Enter this code in {app} to add "),
			tail: " to your account.",
			safety: "If you didn't ask for this code, you can ignore this email: the address isn't \
			         added without it.",
		},
	)
}

/// What a code email says around its code.
struct CodeWords {
	subject: String,
	preheader: String,
	stamp: &'static str,
	label: &'static str,
	heading: &'static str,
	/// The lead-in, before the recipient's address.
	lead: String,
	/// What follows the address.
	tail: &'static str,
	safety: &'static str,
}

fn render_code(info: &SignInCodeEmail<'_>, words: &CodeWords) -> RenderedMail {
	let minutes = info.expires_minutes;
	let subject = words.subject.clone();
	let spaced_code = format_code_display(info.code);
	// The plain text says what the HTML says, in its order.
	let text = format!(
		"{}\n\n{}{}{}\n\n{}: {}\n\nIt works once, for the next {minutes} minutes.\n\n{}\n",
		words.heading, words.lead, info.recipient, words.tail, words.label, info.code, words.safety
	);
	let preheader = words.preheader.clone();

	// The code is the one thing this email is about: a borderless sunken
	// well, as a command well lies on a card, the code on one line at every
	// width. Its size is a phone's unless the client reads the wider rule,
	// so `K7QM-R2XD` fits 320px in a client that reads no `<style>` too,
	// with room to spare; larger text breaks it at its dash, never past
	// the well.
	let code_well = Section().class(format!("{SUNKEN} rounded-lg my-6")).child(
		Section()
			.class("px-3 pt-4 pb-5 text-center sm:px-6")
			.child(label_heading(words.label, INK_2).class("mb-2"))
			.child(
				Text(spaced_code)
					.class(format!(
						"m-0 font-mono text-[24px] leading-[32px] tracking-[0.12em] \
						 tabular-nums {INK} sm:text-[34px] sm:leading-[42px] \
						 sm:tracking-[0.22em] sm:pl-[0.22em]"
					))
					.style("padding-left", "0.12em"),
			)
			.child(
				Text("It works once, for the next ")
					.class(format!("m-0 mt-2 text-[13px] leading-relaxed {INK_2}"))
					.child(figure(minutes.to_string()))
					.child("\u{a0}minutes."),
			),
	);

	let document = cloud_shell(
		&subject,
		&preheader,
		words.stamp,
		StampTone::Neutral,
		info.origin,
		info.recipient,
		Fragment([
			heading(words.heading).into_node(),
			sentence(&words.lead)
				.child(named(info.recipient))
				.child(held(words.tail))
				.into_node(),
			code_well.into_node(),
			fine(words.safety).into_node(),
		]),
	);

	RenderedMail {
		subject,
		text,
		html: Some(render_html(&document)),
	}
}

/// How many projects an invitation's mail names before it counts the rest.
const PROJECTS_NAMED: usize = 10;

/// What an invitation's mail says.
#[derive(Clone, Copy, Debug)]
pub struct OrganizationInvitation<'a> {
	/// The inviter's address, when they have one.
	pub inviter: Option<&'a str>,
	/// The organisation's name.
	pub organization: &'a str,
	pub role: Role,
	/// The projects it comes with, and the role on each.
	pub projects: &'a [ProjectGrant],
	/// The console's origin.
	pub origin: &'a str,
	pub link: &'a str,
	pub expires_at: leptoskit_db::Timestamp,
}

/// Renders an organization invitation email for `LeptosKit` Cloud (HTML + plain
/// text fallback).
#[must_use]
pub fn organization_invitation_mail(to: String, invitation: &OrganizationInvitation<'_>) -> Mail {
	let OrganizationInvitation {
		inviter,
		organization,
		role,
		projects,
		origin,
		link,
		expires_at,
	} = *invitation;
	let who = inviter.unwrap_or("Someone");
	let article = if matches!(role, Role::Owner | Role::Admin) {
		"an"
	} else {
		"a"
	};

	let expires = expires_at.format("%-d %B %Y, %H:%M UTC").to_string();
	let subject = format!("Join {organization} on LeptosKit Cloud");
	// The plain text says what the HTML says, in its order.
	let projects = super::project_access::listed(projects, PROJECTS_NAMED);
	let on_projects = projects
		.as_deref()
		.map(|projects| format!("Projects: {projects}\n"))
		.unwrap_or_default();
	let text = format!(
		"Join {organization}\n\n{who} invited you to join {organization} on LeptosKit Cloud as \
		 {article} {role}.\n\nSign in as: {to}\n{on_projects}Works until: {expires}\n\nAccept \
		 invitation: {link}\n\n{INVITATION_SAFETY}\n"
	);
	let preheader =
		format!("{who} invited you to join {organization} on LeptosKit Cloud as {article} {role}.");

	// What the sentence above doesn't say: who to sign in as, what to work
	// on, and until when.
	let mut details = well()
		.class("my-6")
		.child(detail_row("Sign in as", named(to.as_str())))
		.child(detail_divider());

	if let Some(projects) = projects.as_deref() {
		details = details
			.child(detail_row("Projects", named(projects)))
			.child(detail_divider());
	}

	let details = details.child(detail_row("Works until", date_and_time(expires_at)));

	let document = cloud_shell(
		&subject,
		&preheader,
		"Invitation",
		StampTone::Neutral,
		Some(origin),
		&to,
		Fragment([
			heading(format!("Join {organization}")).into_node(),
			sentence("")
				.child(named(who))
				.child(" invited you to join ")
				.child(named(organization))
				.child(held(&format!(" on LeptosKit Cloud as {article} {role}.")))
				.into_node(),
			details.into_node(),
			primary("Accept invitation", link).into_node(),
			link_well(link).into_node(),
			fine(INVITATION_SAFETY).into_node(),
		]),
	);

	Mail {
		to,
		subject,
		text,
		html: Some(render_html(&document)),
	}
}

/// Renders the setup link an organisation's owner sends its IT admin from
/// the settings page, for `LeptosKit` Cloud (HTML + plain text fallback).
#[must_use]
pub fn setup_link_mail(info: &SetupLinkEmail<'_>) -> RenderedMail {
	let (organization, parts, days) = (info.organization, info.parts, info.expires_days);
	let who = info.inviter.unwrap_or("Someone");
	let subject = format!("Set up {organization} on LeptosKit Cloud");
	// The plain text says what the HTML says, in its order.
	let safety = format!(
		"It stops working sooner if you say you're done or they end it. You set up only what the \
		 link covers, and you don't join {organization}. If you weren't expecting this, you can \
		 ignore it: nothing changes without you."
	);
	let sign_in_as = info
		.recipient
		.map(|recipient| format!("Sign in as: {recipient}\n"))
		.unwrap_or_default();
	let text = format!(
		"Set up {organization}\n\n{who} asked you to set up {parts} for {organization} on \
		 LeptosKit Cloud.\n\n{sign_in_as}Works for: {days} days\n\nStart setting up: {}\n\n\
		 {safety}\n",
		info.link
	);
	let preheader =
		format!("{who} asked you to set up {parts} for {organization} on LeptosKit Cloud.");

	// What the sentence above doesn't say: who to sign in as, and for how
	// long.
	let works_for = detail_row(
		"Works for",
		Span("")
			.class(INK)
			.child(figure(days.to_string()))
			.child(" days"),
	);

	let details = match info.recipient {
		Some(recipient) => well()
			.class("my-6")
			.child(detail_row("Sign in as", named(recipient)))
			.child(detail_divider())
			.child(works_for),
		None => well().class("my-6").child(works_for),
	};

	let document = cloud_shell(
		&subject,
		&preheader,
		"Setup",
		StampTone::Neutral,
		Some(origin_of(info.link)),
		info.recipient.unwrap_or_default(),
		Fragment([
			heading(format!("Set up {organization}")).into_node(),
			sentence("")
				.child(named(who))
				.child(format!(" asked you to set up {parts} for "))
				.child(named(organization))
				.child(held(" on LeptosKit Cloud."))
				.into_node(),
			details.into_node(),
			primary("Start setting up", info.link).into_node(),
			link_well(info.link).into_node(),
			fine(safety.as_str()).into_node(),
		]),
	);

	RenderedMail {
		subject,
		text,
		html: Some(render_html(&document)),
	}
}

/// Renders the email someone gets when an operator lets them in from the
/// waitlist: their personal organisation and its plan, with the day a
/// grant or a trial of it ends, `until` (HTML + plain text fallback).
#[must_use]
pub fn waitlist_admission_mail(
	to: String,
	organization: &str,
	plan: &str,
	until: Option<leptoskit_db::Timestamp>,
	origin: &str,
) -> Mail {
	let subject = "You're in: LeptosKit Cloud".to_owned();
	// For how long, as the console's Billing says a grant's end: a date
	// in words.
	let name = capitalised(plan);
	let ends = until.map(|ends| ends.format("%-d %B %Y").to_string());

	let plan = match &ends {
		Some(ends) => format!("{name}, until {ends}"),
		None => name.clone(),
	};

	let login = login_command(origin);
	// The plain text says what the HTML says, in its order.
	let text = format!(
		"You're in\n\n{WAITLIST_LEAD}\n\nOrganisation: {organization}\nPlan: {plan}\nSign in \
		 as: {to}\n\nSign in: {origin}\n\nOr run `{login}` in a terminal, where `lk` is short for \
		 the `leptoskit` command line.\n\n{WAITLIST_SAFETY}\n"
	);

	let preheader = match &ends {
		Some(ends) => {
			format!("Your organisation {organization} is ready on the {name} plan, until {ends}.")
		}
		None => format!("Your organisation {organization} is ready on the {name} plan."),
	};

	let details = well()
		.class("my-6")
		.child(detail_row("Organisation", named(organization)))
		.child(detail_divider())
		.child(detail_row("Plan", named(plan.as_str())))
		.child(detail_divider())
		.child(detail_row("Sign in as", named(to.as_str())));

	let document = cloud_shell(
		&subject,
		&preheader,
		"Welcome",
		StampTone::Neutral,
		Some(origin),
		&to,
		Fragment([
			heading("You're in").into_node(),
			sentence(WAITLIST_LEAD).into_node(),
			details.into_node(),
			primary("Sign in", origin).into_node(),
			// `lk` is code, so it's a chip as the console sets it: in the
			// reader's sans, "lk" reads as "Ik".
			fine("Or run ")
				.class("mb-3")
				.child(chip(login))
				.child(" in a terminal, where ")
				.child(chip("lk"))
				.child(" is short for the ")
				.child(chip("leptoskit"))
				.child(" command line.")
				.into_node(),
			fine(WAITLIST_SAFETY).into_node(),
		]),
	);

	Mail {
		to,
		subject,
		text,
		html: Some(render_html(&document)),
	}
}

/// The command that signs a terminal in to the cloud at `origin`: the
/// hosted one needs no `--url`.
fn login_command(origin: &str) -> String {
	let origin = origin.trim_end_matches('/');

	if origin == "https://cloud.leptoskit.dev" {
		"lk cloud login".to_owned()
	} else {
		format!("lk cloud login --url {origin}")
	}
}

/// The invitation's fine print, in its HTML and plain text alike.
const INVITATION_SAFETY: &str = "The link works once. If you weren't expecting this, you can ignore \
                                 it.";

/// What the waitlist email says first, in its HTML and plain text alike.
const WAITLIST_LEAD: &str = "You're off the LeptosKit Cloud waitlist: your account is in, and \
                             your personal organisation is ready.";
/// Why the waitlist email came, and what to do if it shouldn't have.
const WAITLIST_SAFETY: &str = "You joined the waitlist with this address; if you didn't, you can \
                               ignore this email.";

/// Renders an account security notification email for `LeptosKit` Cloud (HTML +
/// plain text fallback).
#[must_use]
pub fn render_security_notice(info: &SecurityNoticeEmail<'_>) -> RenderedMail {
	let app = info.app_name;
	let subject = format!("{app}: {}", info.title);
	let message = in_console_words(info.message);
	let is_alert = is_security_alert(info.title);
	let stamp_tone = if is_alert {
		StampTone::Alert
	} else {
		StampTone::Neutral
	};

	let stamp_label = if is_alert {
		"Security alert"
	} else {
		"Security update"
	};

	let (summary, advice) = split_security_guidance(&message);

	// What to do if it wasn't them: a well, its label after a drawn ! in
	// `warn` (the ! is a warning's mark) when the notice is an alert, the
	// advice itself in ink.
	let guidance = advice.map(|advice| {
		let label = if is_alert {
			marked_label("!", ADVICE_LABEL, WARN, WARN_EDGE)
		} else {
			label_heading(ADVICE_LABEL, INK_2)
		};

		well()
			.class("my-5")
			.child(label.class("mb-1"))
			.child(breaking(
				Text("")
					.class(format!("m-0 text-[15px] leading-relaxed {INK}"))
					.child(timed(advice)),
			))
	});

	let account_url = info
		.origin
		.map(|origin| format!("{}/account", origin.trim_end_matches('/')));
	let account_cta = account_url.as_deref().map(|account_url| {
		primary("Open your account", account_url).class(if guidance.is_some() {
			"mt-1 mb-0"
		} else {
			"mt-6 mb-0"
		})
	});
	// Locked, a new sign-in is refused until the lock ends: the account
	// opens on a device that's still signed in.
	const LOCKED: &str = "Open it on a device you're still signed in on: signing in again waits \
	                      for the lock to end.";
	let is_locked = info.origin.is_some() && info.title.to_ascii_lowercase().contains("locked");
	let locked = is_locked.then(|| fine(LOCKED).class("mt-4"));

	// The plain text says what the HTML says, in its order.
	let mut text = format!("{}\n\n{summary}\n", info.title);

	if let Some(advice) = advice {
		let _ = write!(text, "\n{ADVICE_LABEL}\n{advice}\n");
	}

	if let Some(account_url) = &account_url {
		let _ = write!(text, "\nOpen your account: {account_url}\n");
	}

	if is_locked {
		let _ = write!(text, "\n{LOCKED}\n");
	}

	// The preview says what happened; the advice is the email's to say.
	let document = cloud_shell(
		&subject,
		summary,
		stamp_label,
		stamp_tone,
		info.origin,
		info.recipient,
		Fragment([
			heading(info.title).into_node(),
			breaking(
				Text("")
					.class(format!("m-0 text-[15px] leading-relaxed {INK_2}"))
					.child(timed(summary)),
			)
			.into_node(),
			guidance.into_node(),
			account_cta.into_node(),
			locked.into_node(),
		]),
	);

	RenderedMail {
		subject,
		text,
		html: Some(render_html(&document)),
	}
}

/// Auth's notices say "sign out everywhere"; the console's Account names
/// that button "Sign out other devices", so Cloud's emails say what the
/// button says, and what it does to whoever made the change. Each advice
/// says only what the action it names really does.
fn in_console_words(message: &str) -> Cow<'_, str> {
	// Turned on by someone else, the authenticator is theirs, so its codes
	// can't confirm it's you: a passkey signs in at the second step, and
	// turning it off signs out every other device by itself. Without one,
	// nothing the person holds gets past the second step, so the way on is
	// the people who run the cloud.
	const TWO_STEP_ON: &str = "If you didn't turn this on, sign in and turn it off, then sign out \
	                           everywhere.";
	// Removing a passkey signs out every other device by itself (an email
	// address's removal doesn't, so this is a passkey's advice only).
	const REMOVE_PASSKEY: &str = "sign in, remove it, and sign out everywhere.";
	// The device that made the change is the one left signed in.
	const OTHERS_OUT: &str = "every other device was signed out";

	let mut words = message.to_owned();

	if words.contains(TWO_STEP_ON) {
		words = words.replace(
			TWO_STEP_ON,
			"If you didn't turn this on, the authenticator app is someone else's: sign in with a \
			 passkey and turn it off, which signs out every other device. With no passkey, \
			 contact this cloud's operators.",
		);
	}

	if words.contains("passkey") {
		words = words.replace(
			REMOVE_PASSKEY,
			"sign in and remove it, which signs out every other device.",
		);
	}

	words = words
		.replace(
			OTHERS_OUT,
			"every device but the one that did it was signed out",
		)
		.replace(
			"sign out everywhere",
			"sign out other devices, which signs out whoever did this",
		)
		.replace("contact support", "contact this cloud's operators");

	if words == message {
		Cow::Borrowed(message)
	} else {
		Cow::Owned(words)
	}
}

/// `text` as words, each date and time auth writes (`2026-12-10 14:05
/// UTC`) one figure in the mono, its zone a word after it, the two in one
/// box that moves to the next line whole and breaks inside only where a
/// line can't hold it; its last two words held together.
fn timed(text: &str) -> Element {
	let mut words = Span("");
	let mut plain = String::new();
	let mut rest = text;

	while let Some(next) = rest.chars().next() {
		let length = time_stamp_at(rest.as_bytes());

		if length > 0 {
			if !plain.is_empty() {
				words = words.child(std::mem::take(&mut plain));
			}

			let written = &rest[..length];
			let (figures, zone) = written
				.strip_suffix(" UTC")
				.map_or((written, ""), |figures| (figures, "UTC"));
			let mut stamp = Span("")
				.style("display", "inline-block")
				.style("max-width", "100%")
				.child(figure(figures));

			if !zone.is_empty() {
				stamp = stamp.child(format!("\u{a0}{zone}"));
			}

			words = words.child(stamp);
			rest = &rest[length..];
		} else {
			plain.push(next);
			rest = &rest[next.len_utf8()..];
		}
	}

	if !plain.is_empty() {
		words = words.child(held(&plain));
	}

	words
}

/// The length of the date and time auth writes (`2026-12-10 14:05`, with
/// ` UTC` if it follows) at the start of `bytes`, or 0.
fn time_stamp_at(bytes: &[u8]) -> usize {
	let shape = b"dddd-dd-dd dd:dd";
	let fits = bytes.len() >= shape.len()
		&& shape.iter().zip(bytes).all(|(want, got)| match want {
			b'd' => got.is_ascii_digit(),
			other => other == got,
		});

	match (fits, bytes.get(shape.len()..shape.len() + 4)) {
		(false, _) => 0,
		(true, Some(b" UTC")) => shape.len() + 4,
		(true, _) => shape.len(),
	}
}

/// How a tracked control-plane environment variable changed relative to the
/// previous recorded startup snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnvironmentVariableChangeKind {
	/// The variable was not present previously and is now set.
	Added,
	/// The variable's value changed.
	Changed,
	/// The variable was present previously and is no longer set.
	Removed,
}

impl EnvironmentVariableChangeKind {
	const fn badge_label(self) -> &'static str {
		match self {
			Self::Added => "Added",
			Self::Changed => "Changed",
			Self::Removed => "Removed",
		}
	}

	const fn plain_label(self) -> &'static str {
		match self {
			Self::Added => "added",
			Self::Changed => "changed",
			Self::Removed => "removed",
		}
	}
}

/// One control-plane environment variable change. Carries only the variable's
/// name and change kind, never its value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvironmentVariableChange {
	/// Variable name, such as `LEPTOSKIT_CLOUD_MAIL_FROM`.
	pub name: String,
	/// Whether the variable was added, changed, or removed.
	pub kind: EnvironmentVariableChangeKind,
}

/// Inputs for [`environment_variables_changed_mail`].
#[derive(Clone, Copy, Debug)]
pub struct EnvironmentVariablesChangedEmail<'a> {
	/// Admin (operator) email address receiving this alert.
	pub to: &'a str,
	/// Control plane public origin, such as `https://cloud.leptoskit.com`.
	pub origin: &'a str,
	/// UTC timestamp when the change was detected.
	pub detected_at: leptoskit_db::Timestamp,
	/// Changed variables (non-empty). Never contains values.
	pub changes: &'a [EnvironmentVariableChange],
	/// True when the previous vault fingerprint key was retired without being
	/// retained in the key ring, so other variable values could not be
	/// cryptographically re-verified.
	pub key_rotated_without_previous_key: bool,
}

/// Renders the `LeptosKit` Cloud system alert email sent to all cloud admins
/// (operators) whenever control-plane environment variables change (HTML +
/// plain-text fallback).
///
/// Never includes variable values. Includes a prominent warning in case the
/// deployment was not expecting the change.
#[must_use]
pub fn environment_variables_changed_mail(info: &EnvironmentVariablesChangedEmail<'_>) -> Mail {
	let detected = info.detected_at.format("%-d %B %Y, %H:%M UTC").to_string();
	let origin_display = info
		.origin
		.trim_start_matches("https://")
		.trim_start_matches("http://")
		.trim_end_matches('/');

	let count = info.changes.len();
	let subject = if count == 1 {
		let only = &info.changes[0];
		format!(
			"LeptosKit Cloud: Environment variable {} ({})",
			only.kind.plain_label(),
			only.name
		)
	} else {
		format!("LeptosKit Cloud: {count} environment variables changed")
	};

	let title = if count == 1 {
		"An environment variable changed"
	} else {
		"Environment variables changed"
	};

	let preheader = if count == 1 {
		let only = &info.changes[0];
		format!(
			"{} was {} on {origin_display}. Didn't recognise this? Look into it now.",
			only.name,
			only.kind.plain_label()
		)
	} else {
		format!(
			"{count} environment variables changed on {origin_display}. Didn't recognise this? \
			 Look into it now."
		)
	};

	let summary_counts = summarize_change_counts(info.changes);
	let text = format_env_changes_plain_text(info, title, &detected, &summary_counts);

	// What changed, under a heading of its own, so a reader moving by
	// headings finds the facts apart from the advice: where, when, how
	// many, then each variable in the count's order.
	let details = well()
		.class("mb-5")
		.child(label_heading(CHANGES_LABEL, INK_2).class("mb-1"))
		.child(detail_row(
			"Cloud",
			host(origin_display).class(format!("font-mono {INK}")),
		))
		.child(detail_divider())
		.child(detail_row("Detected", date_and_time_text(&detected)))
		.child(detail_divider())
		.child(detail_row("Changes", counted(info.changes)))
		.children(changes_rows(info.changes));

	let key_rotation_note = info.key_rotated_without_previous_key.then(|| {
		well()
			.class("mb-5")
			// A fact about the check, so its label is quiet: the alert's one
			// action is the advice's.
			.child(label_heading(KEY_LABEL, INK_2).class("mb-1"))
			.child(breaking(
				Text(held(KEY_NOTE)).class(format!("m-0 text-[15px] leading-relaxed {INK}")),
			))
	});

	let warning = well()
		.class("mb-6")
		.child(marked_label("!", ADVICE_LABEL, WARN, WARN_EDGE).class("mb-1"))
		.child(breaking(
			Text(held(CONFIG_ADVICE)).class(format!("m-0 text-[15px] leading-relaxed {INK}")),
		));

	// Nothing in the console shows the cloud's own setup, so the email
	// offers no button: what to do is in the cluster, as its advice says.
	let document = cloud_shell(
		&subject,
		&preheader,
		"Configuration alert",
		StampTone::Alert,
		Some(info.origin),
		info.to,
		Fragment([
			heading(title).into_node(),
			sentence(CONFIG_SUMMARY).class("mb-5").into_node(),
			details.into_node(),
			key_rotation_note.into_node(),
			warning.into_node(),
			fine(VALUES_NOTE).into_node(),
		]),
	);

	Mail {
		to: info.to.to_owned(),
		subject,
		text,
		html: Some(render_html(&document)),
	}
}

/// What the configuration alert says, in its HTML and its plain text
/// alike.
const CONFIG_SUMMARY: &str = "The LeptosKit Cloud control plane found changes to its runtime \
                              environment variables as it started. Every operator of this cloud \
                              gets this email whenever those variables change.";
const CHANGES_LABEL: &str = "What changed";
const KEY_LABEL: &str = "Vault key retired";
const KEY_NOTE: &str = "The previous vault key used to fingerprint environment variables is no \
                        longer in the active key ring, so the other variables' values couldn't \
                        be checked against the last snapshot.";
const ADVICE_LABEL: &str = "Didn't recognise this?";
const CONFIG_ADVICE: &str = "If your team or deployment pipeline didn't make this change, treat \
                             it as unauthorised: inspect your cluster's Kubernetes Secrets, its \
                             Deployment spec, and your secret store's and CI's audit logs now, \
                             and rotate any credentials it touches.";
const VALUES_NOTE: &str = "Variable values are never in this email, nor stored in the control \
                           plane's database.";

fn format_env_changes_plain_text(
	info: &EnvironmentVariablesChangedEmail<'_>,
	title: &str,
	detected: &str,
	summary_counts: &str,
) -> String {
	let mut ordered: Vec<&EnvironmentVariableChange> = info.changes.iter().collect();
	ordered.sort_by_key(|change| match change.kind {
		EnvironmentVariableChangeKind::Added => 0,
		EnvironmentVariableChangeKind::Changed => 1,
		EnvironmentVariableChangeKind::Removed => 2,
	});

	let mut text = String::new();
	let _ = writeln!(text, "{title}");
	let _ = writeln!(text);
	let _ = writeln!(text, "{CONFIG_SUMMARY}");
	let _ = writeln!(text);
	let _ = writeln!(text, "{CHANGES_LABEL}");
	let _ = writeln!(text, "Cloud: {}", info.origin);
	let _ = writeln!(text, "Detected: {detected}");
	let _ = writeln!(text, "Changes: {summary_counts}");

	for change in ordered {
		let _ = writeln!(text, "{}: {}", change.kind.badge_label(), change.name);
	}

	if info.key_rotated_without_previous_key {
		let _ = writeln!(text);
		let _ = writeln!(text, "{KEY_LABEL}");
		let _ = writeln!(text, "{KEY_NOTE}");
	}

	let _ = writeln!(text);
	let _ = writeln!(text, "{ADVICE_LABEL}");
	let _ = writeln!(text, "{CONFIG_ADVICE}");
	let _ = writeln!(text);
	let _ = writeln!(text, "{VALUES_NOTE}");
	text
}

/// The changes in the order their count says them (added, changed,
/// removed), each its kind over its name, as a detail is: its name over
/// its value at the value's size, breaking only after an underscore.
fn changes_rows(changes: &[EnvironmentVariableChange]) -> Vec<Element> {
	let mut ordered: Vec<&EnvironmentVariableChange> = changes.iter().collect();
	ordered.sort_by_key(|change| match change.kind {
		EnvironmentVariableChangeKind::Added => 0,
		EnvironmentVariableChangeKind::Changed => 1,
		EnvironmentVariableChangeKind::Removed => 2,
	});

	ordered
		.into_iter()
		.flat_map(|change| {
			[
				detail_divider(),
				detail_row(
					change.kind.badge_label(),
					seams(&change.name, &['_'], &[]).class(format!("font-mono {INK}")),
				),
			]
		})
		.collect()
}

/// The counts of a set of changes, their figures in the mono: "1 added, 2
/// changed".
fn counted(changes: &[EnvironmentVariableChange]) -> Element {
	let mut words = Span("").class(INK);

	for (index, part) in summarize_change_counts(changes).split(", ").enumerate() {
		if index > 0 {
			words = words.child(", ");
		}

		let (count, kind) = part.split_once(' ').unwrap_or((part, ""));
		words = words.child(figure(count)).child(format!("\u{a0}{kind}"));
	}

	words
}

fn summarize_change_counts(changes: &[EnvironmentVariableChange]) -> String {
	let mut added = 0usize;
	let mut modified = 0usize;
	let mut removed = 0usize;

	for change in changes {
		match change.kind {
			EnvironmentVariableChangeKind::Added => added += 1,
			EnvironmentVariableChangeKind::Changed => modified += 1,
			EnvironmentVariableChangeKind::Removed => removed += 1,
		}
	}

	let mut parts = Vec::new();

	if added > 0 {
		parts.push(format!("{added} added"));
	}

	if modified > 0 {
		parts.push(format!("{modified} changed"));
	}

	if removed > 0 {
		parts.push(format!("{removed} removed"));
	}

	parts.join(", ")
}

fn cloud_shell(
	title: &str,
	preheader: &str,
	stamp_label: &str,
	tone: StampTone,
	origin: Option<&str>,
	recipient: &str,
	content: Node,
) -> Element {
	let origin_display = origin.map_or("cloud.leptoskit.dev", |url| {
		url.trim_start_matches("https://")
			.trim_start_matches("http://")
			.trim_end_matches('/')
	});
	let origin_href = origin.unwrap_or("https://cloud.leptoskit.dev");

	// The masthead is the lockup, as a console sheet's is.
	let header = Row().class("mb-6").child(
		Column().valign("middle").child(
			Row()
				.style("width", "auto")
				.align("left")
				.child(
					Column()
						.valign("middle")
						.style("padding-right", "12px")
						.child(brand_mark()),
				)
				.child(
					Column().valign("middle").child(
						Span("LeptosKit Cloud")
							.class(format!("text-base font-normal whitespace-nowrap {INK}")),
					),
				),
		),
	);

	let footer = Section()
		.class("pt-6 px-2 text-center")
		.child(
			breaking(Text("").class(format!("m-0 mb-1 text-[13px] leading-relaxed {INK_3}")))
				.child("Sent to ")
				.child(whole(recipient).class(INK_2))
				.child(" by ")
				.child(
					// Its tap reaches past its words, as a thumb needs.
					Link("LeptosKit\u{a0}Cloud", origin_href)
						.class(format!("{INK} {LINK_LINE}"))
						.style("padding", "4px 0"),
				)
				.child("."),
		)
		.child(breaking(
			Text("")
				.class(format!("m-0 font-mono text-[13px] {INK_3}"))
				.child(host(origin_display)),
		));

	Html()
		.lang("en-GB")
		.child(Head().title(title))
		.child(Preview(previewed(preheader)))
		.child(
			// The body's language reaches the cell that mirrors it, which is
			// all some clients keep.
			Body()
				.attr("lang", "en-GB")
				.class(format!(
					"bg-[#fef0fc] dark:bg-[#181232] font-sans {INK} py-6 px-3 sm:py-10 sm:px-4 \
					 antialiased"
				))
				.child(
					Container()
						.class("max-w-[580px]")
						.child(
							// The sheet: a 1px ink edge and its offset block, as the
							// console's sheets lie on the desk; a client that draws
							// no shadow (Outlook) keeps the edge.
							Section()
								.class(
									"bg-[#ffffff] dark:bg-[#211a41] border border-solid \
									 border-[#2a1a40] dark:border-[#ffffff] rounded-md \
									 shadow-[4px_4px_0_#2a1a40] dark:shadow-[4px_4px_0_#ffffff]",
								)
								.child(
									Section()
										.class("px-5 pt-6 pb-6 sm:px-8 sm:pt-7 sm:pb-8")
										.child(header)
										.child(
											Hr().class("mt-0 mb-6 dark:border-[#474266]")
												.style("border-top", "1px solid #dfcde3")
												.attr("aria-hidden", "true"),
										)
										// The stamp says what kind of email this is, over
										// its title.
										.child(
											Section().class("mb-3").child(stamp(stamp_label, tone)),
										)
										.child(content),
								),
						)
						.child(footer),
				),
		)
}

/// Email-client-safe geometric `LeptosKit` three-box mark (an ember bar, an
/// ember block under a tilted mint one, as `docs/src/assets/mark.svg` draws
/// it, its gradients too where a client draws them) built from presentation
/// tables so it renders sharply in Gmail, Apple Mail, and Outlook without
/// external image blocking.
fn brand_mark() -> Element {
	const EMBER: &str = "#f0553f";
	const EMBER_RUN: &str = "linear-gradient(160deg,#ff7a45,#e5304f)";

	let ember_bar = Element::new("div")
		.style("width", "10px")
		.style("height", "24px")
		.style("border-radius", "3px")
		.style("background-color", EMBER)
		.style("background-image", EMBER_RUN)
		.style("line-height", "24px")
		.style("font-size", "1px")
		.child("\u{00A0}");

	let mint_box = Element::new("div")
		.style("width", "10px")
		.style("height", "10px")
		.style("border-radius", "3px")
		.style("background-color", "#14bf9b")
		.style(
			"background-image",
			"linear-gradient(135deg,#5ef2c2,#14bf9b)",
		)
		.style("line-height", "10px")
		.style("font-size", "1px")
		.style("transform", "rotate(-12deg)")
		.style("margin-bottom", "4px")
		.child("\u{00A0}");

	let ember_box = Element::new("div")
		.style("width", "10px")
		.style("height", "10px")
		.style("border-radius", "3px")
		.style("background-color", EMBER)
		.style("background-image", EMBER_RUN)
		.style("line-height", "10px")
		.style("font-size", "1px")
		.child("\u{00A0}");

	Row()
		.skip_in_text()
		.style("width", "24px")
		.align("left")
		.child(
			Column()
				.valign("bottom")
				.style("width", "10px")
				.style("padding-right", "3px")
				.child(ember_bar),
		)
		.child(
			Column()
				.valign("bottom")
				.style("width", "11px")
				.child(mint_box)
				.child(ember_box),
		)
}

/// `text` with its last two words held together by a no-break space when
/// they're short enough to share a phone's line (16 characters), so no
/// line ends with one word.
fn held(text: &str) -> String {
	let trimmed = text.trim_end();

	match trimmed.rsplit_once(' ') {
		Some((rest, last)) => {
			let before = rest.rsplit(' ').next().unwrap_or_default();
			if before.chars().count() + 1 + last.chars().count() <= 16 {
				format!("{rest}\u{a0}{last}{}", &text[trimmed.len()..])
			} else {
				text.to_owned()
			}
		}
		None => text.to_owned(),
	}
}

/// The email's title: the reading weight, a step up in size, in ink.
fn heading(text: impl Into<String>) -> Element {
	breaking(
		Heading(held(&text.into()))
			.class(format!("m-0 mb-3 text-2xl font-normal leading-tight {INK}")),
	)
}

/// `element`, whose long words (an address, a name with no spaces) break
/// anywhere rather than widen the sheet past a phone: a table sizes its
/// cells by their longest word unless a word may break.
fn breaking(element: Element) -> Element {
	element
		.style("overflow-wrap", "anywhere")
		.style("word-break", "break-word")
}

/// A sentence of the body: 15px, the console's reading size, in the
/// secondary ink, a clear step over the fine print.
fn sentence(text: impl Into<String>) -> Element {
	breaking(Text(held(&text.into())).class(format!("m-0 text-[15px] leading-relaxed {INK_2}")))
}

/// Fine print: 13px, the shared floor for words, in the quiet ink.
fn fine(text: impl Into<String>) -> Element {
	breaking(Text(held(&text.into())).class(format!("m-0 text-[13px] leading-relaxed {INK_3}")))
}

/// The label's look: mono capitals, 13px on a phone and 12px from 640px
/// (a client that reads no `<style>` keeps a phone's), tracked 0.08em, set
/// in capitals by the class so its words stay in sentence case.
const LABEL: &str = "m-0 font-mono text-[13px] leading-[18px] font-normal uppercase \
                     tracking-[0.08em] sm:text-xs";

/// A label that heads a well ("Didn't recognise this?"), so a reader can
/// move to it: an `h2` in the label's look.
fn label_heading(text: impl Into<String>, ink: &str) -> Element {
	Heading(text)
		.level(HeadingLevel::H2)
		.class(format!("{LABEL} {ink}"))
}

/// [`label_heading`] after a drawn mark in its ink, the label's lines
/// starting after the mark, so a second line lines up under the words.
fn marked_label(glyph: &str, text: &str, ink: &str, edge: &str) -> Element {
	Row()
		.child(
			Column()
				.valign("top")
				.style("width", "20px")
				.child(state_mark(glyph, ink, edge)),
		)
		.child(Column().valign("top").child(label_heading(text, ink)))
}

/// `text` with places to break offered by `<wbr>`: after each of `after`
/// and before each of `before` ("…@example.com" breaks before the `@`,
/// a `.` and a `-`), but never so that five characters or fewer stand
/// alone on either side (".com", "_FROM", "lkinv"). Each run between is
/// an inline block no wider than its line, so it moves to the next line
/// whole (no break after a hyphen of the browser's own) and still breaks
/// inside where a line can't hold it, as under enlarged text.
fn seams(text: &str, after: &[char], before: &[char]) -> Element {
	seams_as(text, after, before, "")
}

/// [`seams`] with `look` on each run, for a link: a line under a link
/// isn't drawn under the inline blocks inside it.
fn seams_as(text: &str, after: &[char], before: &[char], look: &str) -> Element {
	const SHORTEST: usize = 5;
	let characters: Vec<char> = text.chars().collect();
	let mut runs: Vec<String> = Vec::new();
	let mut run = String::new();

	for (index, &character) in characters.iter().enumerate() {
		let rest = characters.len() - index;

		if before.contains(&character) && run.chars().count() > SHORTEST && rest > SHORTEST {
			runs.push(std::mem::take(&mut run));
		}

		run.push(character);

		if after.contains(&character) && run.chars().count() > SHORTEST && rest - 1 > SHORTEST {
			runs.push(std::mem::take(&mut run));
		}
	}

	if !run.is_empty() {
		runs.push(run);
	}

	let mut words = Span("");

	for (index, run) in runs.into_iter().enumerate() {
		if index > 0 {
			words = words.child(Element::void("wbr"));
		}

		let run = Span(run)
			.style("display", "inline-block")
			.style("max-width", "100%");
		words = words.child(if look.is_empty() {
			run
		} else {
			run.class(look)
		});
	}

	words
}

/// A host and its path ("cloud.example.com/acme"), breaking before a `.`
/// or a `/`, never inside a word.
fn host(text: &str) -> Element {
	url(text)
}

/// The seams print breaks a web address at, after its `//`: before a
/// `/`, `.`, `-`, `_`, `?`, `#` or `%`, after an `=` or `&`.
const URL_AFTER: &[char] = &['=', '&'];
const URL_BEFORE: &[char] = &['/', '.', '-', '_', '?', '#', '%'];

/// A web address after its `//`, with the seams print breaks one at.
fn url(text: &str) -> Element {
	seams(text, URL_AFTER, URL_BEFORE)
}

/// A preview line under the subject: whole sentences up to the 200
/// characters a client shows, or whole words and an ellipsis.
fn previewed(text: &str) -> String {
	const MOST: usize = 200;

	if text.chars().count() <= MOST {
		return text.to_owned();
	}

	let cut: String = text.chars().take(MOST - 1).collect();

	if let Some(stop) = cut.rfind(". ") {
		return cut[..=stop].to_owned();
	}

	match cut.rsplit_once(' ') {
		Some((words, _)) => format!("{}…", words.trim_end_matches([',', ':', ';'])),
		None => cut,
	}
}

/// The drawn mark before a state's word: its glyph in a ring of its ink,
/// hidden from reading, as the console's marks are (the word says it). A
/// block, so it sits where its cell puts it, centred on the label's
/// capitals, rather than on a line of the cell's own.
fn state_mark(glyph: &str, ink: &str, edge: &str) -> Element {
	Span(glyph)
		.class(format!(
			"inline-block font-mono text-[12px] leading-[14px] text-center rounded-full border \
			 border-solid {ink} {edge}"
		))
		.attr("aria-hidden", "true")
		.style("display", "block")
		.style("width", "14px")
		.style("height", "14px")
}

/// A borderless sunken well for what an email is about (its code, its
/// details, its link), as the console's wells lie on a card's paper.
fn well() -> Element {
	Section().class(format!("{SUNKEN} rounded-lg px-4 py-4 sm:px-5"))
}

/// A name in a sentence or a detail (a person, an organisation, a role,
/// an address), a step darker than the words around it, as [`whole`]
/// keeps it.
fn named(text: impl Into<String>) -> Element {
	whole(&text.into()).class(INK)
}

/// The most characters a name or an address keeps on one line: what a
/// 320px phone's line holds at 15px, a sentence's size.
const WHOLE_UP_TO: usize = 24;

/// `text` as a name: one that fits a phone's line ("ana@example.com",
/// "Acme Corp") moves to the next line whole; a longer one breaks at its
/// spaces, each word kept whole as a short name is, and a word too long
/// for a line breaks only at its seams, before an `@`, a `.` or a `-`, so
/// a line never ends on what reads as a stop or a hyphen and the next
/// line reads as going on.
fn whole(text: &str) -> Element {
	// A long address is its name and its `@domain`, each kept whole the
	// same way, so it breaks at its `@` first and inside a part only
	// where the part can't fit a line of its own.
	if text.chars().count() > WHOLE_UP_TO
		&& !text.contains(' ')
		&& let Some(at) = text.find('@').filter(|at| *at > 0)
	{
		let part = |part: &str| {
			if part.chars().count() <= WHOLE_UP_TO {
				whole(part)
			} else {
				seams(part, &[], &['.', '-'])
					.style("display", "inline-block")
					.style("max-width", "100%")
			}
		};

		return Span("")
			.child(part(&text[..at]))
			.child(Element::void("wbr"))
			.child(part(&text[at..]));
	}

	if text.chars().count() > WHOLE_UP_TO && text.contains(' ') {
		let mut words = Span("");

		for (index, word) in text.split(' ').filter(|word| !word.is_empty()).enumerate() {
			if index > 0 {
				words = words.child(" ");
			}

			words = words.child(whole(word));
		}

		return words;
	}

	if text.chars().count() <= WHOLE_UP_TO {
		// One box in the line: it moves to the next line whole, and breaks
		// inside only where even a line of its own can't hold it (a narrow
		// well, larger text), so it never runs past the sheet.
		Span(text.replace(' ', "\u{a0}"))
			.style("display", "inline-block")
			.style("max-width", "100%")
	} else {
		seams(text, &[], &['@', '.', '-'])
	}
}

/// A figure among words, in the mono at their size and ink.
fn figure(text: impl Into<String>) -> Element {
	Span(text).class("font-mono")
}

/// A command in a sentence: the mono on the sunken fill.
fn chip(text: impl Into<String>) -> Element {
	const WHOLE_CODE_UP_TO: usize = 20;
	let text = text.into();
	let chip = Span("")
		.class(format!("font-mono {SUNKEN} {INK} rounded"))
		.style("padding", "1px 3px");
	// Code of up to 20 characters is one word; longer code with spaces
	// wraps at them, each piece of the fill drawn whole, as the shared
	// language sets inline code (`lk cloud login --url https://…` on a
	// phone).
	if text.chars().count() <= WHOLE_CODE_UP_TO || !text.contains(' ') {
		return chip.child(code_word(&text));
	}

	let mut chip = chip
		.style("box-decoration-break", "clone")
		.style("-webkit-box-decoration-break", "clone");

	for (index, word) in text.split(' ').enumerate() {
		if index > 0 {
			chip = chip.child(" ");
		}

		chip = chip.child(code_word(word));
	}

	chip
}

/// The seams code breaks at in a chip, as the shared Inline code rule
/// breaks it: after a `/`, the `-` of a hyphenated word, an `=` or an `&`,
/// before a `?` or `#`, never at a `.`, so no line of a command starts
/// with what reads as a flag or an extension.
const CODE_AFTER: &[char] = &['/', '-', '=', '&'];
const CODE_BEFORE: &[char] = &['?', '#'];

/// A word of code: one box that moves to the next line whole and breaks
/// inside only where a line can't hold it. A web address in it breaks
/// after its `//`, then where code breaks ([`CODE_AFTER`]).
fn code_word(word: &str) -> Element {
	match word.split_once("//") {
		Some((scheme, rest)) if !rest.is_empty() => Span("")
			.child(
				Span(format!("{scheme}//"))
					.style("display", "inline-block")
					.style("max-width", "100%"),
			)
			.child(Element::void("wbr"))
			.child(seams(rest, CODE_AFTER, CODE_BEFORE)),
		_ => Span(word.to_owned())
			.style("display", "inline-block")
			.style("max-width", "100%"),
	}
}

/// The one sun button, on a 2px ink edge with its offset block, as the
/// console's primary, 46px tall.
fn primary(label: &str, href: &str) -> Element {
	Section().class("mb-6").child(Button(label, href).class(
		"bg-[#fadb2c] text-[#2a1a40] dark:text-[#181232] border-2 \
		 border-solid border-[#2a1a40] dark:border-[#ffffff] px-6 py-3 rounded-lg text-[15px] \
		 leading-[18px] shadow-[4px_4px_0_#2a1a40] dark:shadow-[4px_4px_0_#ffffff]",
	))
}

/// The link again, for a client whose button doesn't open: in a well, in
/// the mono, ink over a coral line as every link is, breaking only where
/// print breaks a web address: after its `//`, before a `/`, `.`, `-`,
/// `_`, `?`, `#` or `%`, and after an `=` or `&`, so no line ends on what
/// reads as a stop or a hyphen.
fn link_well(link: &str) -> Element {
	let (scheme, rest) = link
		.split_once("//")
		.map_or(("", link), |(scheme, rest)| (scheme, rest));
	let mut words = breaking(Link("", link).class(format!(
		"font-mono text-[13px] leading-relaxed {INK} {LINK_LINE}"
	)));

	if !scheme.is_empty() {
		words = words
			.child(Span(format!("{scheme}//")).style("white-space", "nowrap"))
			.child(Element::void("wbr"));
	}

	// The host whole, as an address's parts are: it fits a phone's line
	// in the mono, so the address breaks at its path first.
	let look = format!("{INK} {LINK_LINE}");
	let (host, path) = rest.find('/').map_or((rest, ""), |at| rest.split_at(at));
	let words = words.child(
		Span(host.to_owned())
			.class(look.clone())
			.style("display", "inline-block")
			.style("max-width", "100%"),
	);
	let words = if path.is_empty() {
		words
	} else {
		words
			.child(Element::void("wbr"))
			.child(seams_as(path, URL_AFTER, URL_BEFORE, &look))
	};

	well()
		.class("mb-5 py-3")
		.child(fine("Or open this link in your browser:").class("mb-1"))
		.child(words)
}

/// A date in words and its time in the mono, as the console writes one.
fn date_and_time(at: leptoskit_db::Timestamp) -> Element {
	date_and_time_text(&at.format("%-d %B %Y, %H:%M UTC").to_string())
}

/// [`date_and_time`] for a date already written: the words up to the last
/// comma, then the time in the mono and its zone in words.
fn date_and_time_text(written: &str) -> Element {
	let (date, time) = written.rsplit_once(", ").unwrap_or(("", written));
	let (clock, zone) = time.split_once(' ').unwrap_or((time, ""));
	let words = Span("").class(INK);
	let words = if date.is_empty() {
		words
	} else {
		words.child(format!("{date}, "))
	};

	let words = words.child(figure(clock).class("whitespace-nowrap"));

	if zone.is_empty() {
		words
	} else {
		words.child(format!("\u{a0}{zone}"))
	}
}

/// `word` with its first letter in capitals, for a value that starts its
/// cell: "Viewer", "Pro".
fn capitalised(word: &str) -> String {
	let mut letters = word.chars();
	letters.next().map_or_else(String::new, |first| {
		first.to_uppercase().chain(letters).collect()
	})
}

/// The stamp over an email's title: mono capitals in a 4px box with a 2px
/// edge, as the console's stamps are (untilted: an email client may not
/// turn it).
fn stamp(label: &str, tone: StampTone) -> Element {
	// An alert is a warning to act on, as its advice's ! is: `warn`, never
	// a refusal's `bad`.
	let (ink, edge) = match tone {
		StampTone::Neutral => (INK, INK_EDGE),
		StampTone::Alert => (WARN, WARN_EDGE),
	};

	Badge(label)
		.style("font-weight", "400")
		.style("font-size", "13px")
		.style("letter-spacing", "0.08em")
		.style("border-radius", "4px")
		.style("padding", "2px 8px")
		.class(format!(
			"{ink} border-2 border-solid {edge} font-mono uppercase sm:text-xs"
		))
		.style("max-width", "100%")
}

/// A detail in a well: its name over its value, at every width, so no
/// client needs a phone's rule to fit it.
fn detail_row(label: &str, value: impl IntoNode) -> Element {
	Section()
		.class("py-2")
		.child(Text(label).class(format!("m-0 mb-1 text-[13px] leading-[20px] {INK_2}")))
		.child(breaking(
			Text("")
				.class(format!("m-0 text-[15px] leading-[22px] {INK}"))
				.child(value),
		))
}

fn detail_divider() -> Element {
	Hr().class("my-1 dark:border-[#474266]")
		.style("border-top", "1px solid #dfcde3")
		.attr("aria-hidden", "true")
}

fn format_code_display(code: &str) -> String {
	if code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit()) {
		format!("{} {}", &code[..3], &code[3..])
	} else {
		code.to_owned()
	}
}

/// Whether a notice is an alert: anything that adds, removes, resets,
/// merges or locks a way into the account is what a takeover does, so only
/// a notice that the account got harder to reach (two-step verification
/// turned on) is a quiet update.
fn is_security_alert(title: &str) -> bool {
	!title.to_ascii_lowercase().contains("verification is on")
}

/// Splits a notice into what happened and what to do if it wasn't them, at
/// the first sentence that starts the advice, in any case: "If you
/// didn't…", "If it wasn't you…", "If that wasn't you…", or a lockout's
/// "That needed a code…: if it wasn't you…".
fn split_security_guidance(message: &str) -> (&str, Option<&str>) {
	let lower = message.to_ascii_lowercase();
	[
		". if you didn't",
		". if it wasn't you",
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

#[cfg(test)]
mod tests {
	use super::*;
	use crate::access::ProjectRole;

	#[test]
	fn turned_on_by_someone_else_the_advice_needs_no_code_from_their_app() {
		let words = in_console_words(
			"An authenticator app now guards your account: signing in asks for a code from it \
			 after the emailed one. If you didn't turn this on, sign in and turn it off, then \
			 sign out everywhere.",
		);
		assert!(words.contains("sign in with a passkey and turn it off"));
		assert!(words.contains("With no passkey, contact this cloud's operators."));
		assert!(!words.contains("sign out everywhere"));
		// Removing a passkey signs out every other device by itself, and
		// the device that made a change is the one left signed in.
		let added = in_console_words(
			"A new passkey can now sign in to your account. If you didn't add it, sign in, \
			 remove it, and sign out everywhere.",
		);
		assert!(added.ends_with("sign in and remove it, which signs out every other device."));
		// Removing an address signs nobody out, so its advice keeps the
		// sign-out.
		let address = in_console_words(
			"ana@work.example was added to your account. If you didn't add it, sign in, remove \
			 it, and sign out everywhere.",
		);
		assert!(address.ends_with(
			"sign in, remove it, and sign out other devices, which signs out whoever did this."
		));

		let removed = in_console_words(
			"A passkey can no longer sign in to your account, and every other device was signed \
			 out. If you didn't do this, sign in and sign out everywhere.",
		);
		assert!(removed.contains("every device but the one that did it was signed out."));
		assert_eq!(
			previewed(&"word ".repeat(60)).chars().last(),
			Some('…'),
			"a preview ends on a whole word"
		);
	}

	/// `html` as it reads: its words without tags (offered breaks and held
	/// runs), and plain spaces.
	fn read(html: &str) -> String {
		let mut words = String::with_capacity(html.len());
		let mut in_tag = false;

		for character in html.chars() {
			match character {
				'<' => in_tag = true,
				'>' => in_tag = false,

				other if !in_tag => words.push(other),
				_ => {}
			}
		}

		words.replace('\u{a0}', " ").replace("&nbsp;", " ")
	}

	#[test]
	fn sign_in_code_email_renders_html_and_plain_text() {
		let rendered = render_sign_in_code(&SignInCodeEmail {
			app_name: "LeptosKit Cloud",
			origin: Some("https://cloud.leptoskit.dev"),
			recipient: "ada@example.com",
			code: "842917",
			expires_minutes: 10,
		});
		assert_eq!(
			rendered.subject,
			"Your LeptosKit Cloud sign-in code: 842917"
		);
		assert!(rendered.text.contains("842917"));
		assert!(rendered.text.contains("10 minutes"));
		let html = rendered.html.expect("HTML version");
		assert!(html.starts_with("<!DOCTYPE html"));
		assert!(html.contains("842 917"));
		assert!(html.contains("LeptosKit Cloud"));

		assert!(html.contains("#fef0fc"));
		assert!(html.contains("@media (prefers-color-scheme: dark)"));
	}

	#[test]
	fn confirmation_code_email_says_what_the_code_adds() {
		let rendered = render_confirm_email_code(&SignInCodeEmail {
			app_name: "LeptosKit Cloud",
			origin: Some("https://cloud.leptoskit.dev"),
			recipient: "ada@example.com",
			code: "842917",
			expires_minutes: 10,
		});
		assert_eq!(
			rendered.subject,
			"Your LeptosKit Cloud confirmation code: 842917"
		);
		assert!(
			rendered
				.text
				.contains("to add ada@example.com to your account.\n\nCode: 842917")
		);
		let html = rendered.html.expect("HTML version");
		assert!(html.contains("Confirm your email"));
		assert!(html.contains("842 917"));
		assert!(read(&html).contains("to your account."));
	}

	#[test]
	fn invitations_from_auths_routes_read_as_the_clouds_own() {
		let mail = CloudEmailRenderer.organization_invitation(&InvitationEmail {
			app_name: "LeptosKit Cloud",
			recipient: "cara@example.com",
			organization: "Acme Corp",
			inviter: Some("ana@example.com"),
			role: "member",
			link: "https://cloud.leptoskit.dev/organizations/join?invitation=abc123",
			expires_days: 7,
		});
		assert_eq!(mail.subject, "Join Acme Corp on LeptosKit Cloud");
		assert!(mail.text.contains(
			"ana@example.com invited you to join Acme Corp on LeptosKit Cloud as a viewer."
		));
		let html = mail.html.expect("HTML version");
		assert!(html.contains("https://cloud.leptoskit.dev/organizations/join?invitation=abc123"));
		assert!(html.contains("viewer"));
		assert_eq!(
			origin_of("https://cloud.leptoskit.dev/organizations/join?invitation=abc123"),
			"https://cloud.leptoskit.dev"
		);
		assert_eq!(origin_of("http://localhost:8080"), "http://localhost:8080");
	}

	#[test]
	fn setup_links_from_auths_routes_read_as_the_clouds_own() {
		let mail = CloudEmailRenderer.setup_link(&SetupLinkEmail {
			app_name: "LeptosKit Cloud",
			recipient: Some("it@acme.example"),
			organization: "Acme Corp",
			inviter: Some("ana@example.com"),
			parts: "single sign-on and directory sync",
			link: "https://cloud.leptoskit.dev/organizations/setup?setup=lksetup_abc123",
			expires_days: 7,
		});
		assert_eq!(mail.subject, "Set up Acme Corp on LeptosKit Cloud");
		assert!(mail.text.contains(
			"ana@example.com asked you to set up single sign-on and directory sync for Acme Corp \
			 on LeptosKit Cloud."
		));
		assert!(mail.text.contains("Works for: "));
		assert!(mail.text.contains("you don't join Acme Corp."));
		let html = mail.html.expect("HTML version");
		assert!(html.contains("Start setting up"));
		assert!(
			html.contains("https://cloud.leptoskit.dev/organizations/setup?setup=lksetup_abc123")
		);

		assert!(html.contains("Setup"));
		assert!(html.contains(">7</span> days"));
		assert!(read(&html).contains("it@acme.example"));
	}

	#[test]
	fn invitation_email_renders_html_and_plain_text() {
		let expires = chrono::DateTime::parse_from_rfc3339("2026-12-09T14:30:00Z")
			.unwrap()
			.to_utc();
		let mail = organization_invitation_mail(
			"bob@example.com".to_owned(),
			&OrganizationInvitation {
				inviter: Some("ana@example.com"),
				organization: "Acme Corp",
				role: Role::Developer,
				projects: &[],
				origin: "https://cloud.leptoskit.dev",
				link: "https://cloud.leptoskit.dev/organizations/join?invitation=abc123",
				expires_at: expires,
			},
		);
		assert_eq!(mail.subject, "Join Acme Corp on LeptosKit Cloud");
		assert!(!mail.text.contains("Projects:"), "{}", mail.text);
		assert!(mail.text.contains("ana@example.com invited you"));
		assert!(
			mail.text
				.contains("https://cloud.leptoskit.dev/organizations/join?invitation=abc123")
		);
		let html = mail.html.expect("HTML version");
		assert!(html.contains("Accept invitation"));
		assert!(html.contains("https://cloud.leptoskit.dev/organizations/join?invitation=abc123"));

		assert!(html.contains("Acme Corp"));
		assert!(html.contains("developer"));
	}

	/// A contributor's says which projects it's for, which is all they'll
	/// see, and counts the ones past the first few.
	#[test]
	fn invitation_email_names_its_projects() {
		let mail = |count: usize| {
			let projects: Vec<ProjectGrant> = (1..=count)
				.map(|number| ProjectGrant {
					project: format!("app-{number}"),
					role: ProjectRole::Developer,
				})
				.collect();
			organization_invitation_mail(
				"cy@example.com".to_owned(),
				&OrganizationInvitation {
					inviter: Some("ana@example.com"),
					organization: "Acme Corp",
					role: Role::Contributor,
					projects: &projects,
					origin: "https://cloud.leptoskit.dev",
					link: "https://cloud.leptoskit.dev/organizations/join?invitation=abc123",
					expires_at: leptoskit_db::now(),
				},
			)
		};
		let two = mail(2);
		let named = "app-1 (developer), app-2 (developer)";
		assert!(
			two.text
				.contains(&format!("\nProjects: {named}\nWorks until: ")),
			"{}",
			two.text
		);
		let html = two.html.expect("HTML version");
		assert!(read(&html).contains(named), "{html}");
		let many = mail(12).text;
		assert!(
			many.contains("app-10 (developer) and 2 more\n") && !many.contains("app-11"),
			"{many}"
		);
	}

	#[test]
	fn waitlist_admission_email_renders_html_and_plain_text() {
		let mail = waitlist_admission_mail(
			"dave@example.com".to_owned(),
			"dave",
			"pro",
			None,
			"https://cloud.leptoskit.dev",
		);
		assert_eq!(mail.subject, "You're in: LeptosKit Cloud");
		assert!(
			mail.text
				.contains("Organisation: dave\nPlan: Pro\nSign in as: dave@example.com")
		);
		assert!(mail.text.contains("https://cloud.leptoskit.dev"));
		let html = mail.html.expect("HTML version");
		assert!(html.contains("Welcome"));
		assert!(html.contains("Pro"));
		assert!(html.contains("dave@example.com"));

		// A plan with an end says it after the plan's name, in the preview
		// line too.
		let ends = chrono::DateTime::parse_from_rfc3339("2027-01-09T12:00:00Z")
			.unwrap()
			.to_utc();
		let mail = waitlist_admission_mail(
			"dave@example.com".to_owned(),
			"dave",
			"pro",
			Some(ends),
			"https://cloud.leptoskit.dev",
		);
		assert!(mail.text.contains("Plan: Pro, until 9 January 2027\n"));
		let html = mail.html.expect("HTML version");
		assert!(
			html.contains("Your organisation dave is ready on the Pro plan, until 9 January 2027.")
		);
	}

	#[test]
	fn security_notice_classifies_update_and_alert_tones() {
		let update = render_security_notice(&SecurityNoticeEmail {
			app_name: "LeptosKit Cloud",
			origin: Some("https://cloud.leptoskit.dev"),
			recipient: "ada@example.com",
			title: "Two-step verification is on",
			message: "An authenticator app now guards your account: signing in asks for a code \
			          from it after the emailed one. If you didn't turn this on, sign in and turn \
			          it off.",
		});
		let update_html = update.html.expect("HTML");
		assert!(update_html.contains("Security update"));
		assert!(update_html.contains("https://cloud.leptoskit.dev/account"));

		let alert = render_security_notice(&SecurityNoticeEmail {
			app_name: "LeptosKit Cloud",
			origin: Some("https://cloud.leptoskit.dev"),
			recipient: "ada@example.com",
			title: "Sign-in is locked for a while",
			message: "Someone entered too many wrong codes. If it wasn't you, review your account.",
		});
		let alert_html = alert.html.expect("HTML");
		assert!(alert_html.contains("Security alert"));
		assert!(
			alert_html.contains("Didn&#x27;t recognise this?")
				|| alert_html.contains("Didn't recognise this?")
		);
	}

	#[test]
	#[expect(
		clippy::too_many_lines,
		reason = "one sample of each email, and the same checks for all of them"
	)]
	fn all_cloud_emails_render_html_and_plain_text() {
		let origin = "https://cloud.leptoskit.dev";
		let expires = chrono::DateTime::parse_from_rfc3339("2026-12-09T14:30:00Z")
			.unwrap()
			.to_utc();

		let sign_in = render_sign_in_code(&SignInCodeEmail {
			app_name: "LeptosKit Cloud",
			origin: Some(origin),
			recipient: "ada@acme.dev",
			code: "842917",
			expires_minutes: 10,
		});
		let invite = organization_invitation_mail(
			"bob@acme.dev".to_owned(),
			&OrganizationInvitation {
				inviter: Some("ana@acme.dev"),
				organization: "Acme Corp",
				role: Role::Contributor,
				projects: &[ProjectGrant {
					project: "storefront".to_owned(),
					role: ProjectRole::Developer,
				}],
				origin,
				link: "https://cloud.leptoskit.dev/organizations/join?invitation=9f3c2a7d1e8b405a9f3c2a7d1e8b405a9f3c2a7d1e8b405a9f3c2a7d1e8b405a",
				expires_at: expires,
			},
		);
		let passkey_added = render_security_notice(&SecurityNoticeEmail {
			app_name: "LeptosKit Cloud",
			origin: Some(origin),
			recipient: "ada@acme.dev",
			title: "A passkey was added",
			message: "A new passkey can now sign in to your account. If you didn't add it, sign \
			          in, remove it, and sign out everywhere.",
		});
		let wallet_linked = render_security_notice(&SecurityNoticeEmail {
			app_name: "LeptosKit Cloud",
			origin: Some(origin),
			recipient: "ada@acme.dev",
			title: "A wallet was linked",
			message: "The Solana wallet 7xKXtg2CW87d97TXJSDpbD5jBkheTqA83TZRuJosgAsU was linked \
			          to your account. It can't sign in unless you turn that on. If you didn't \
			          link it, sign in, unlink it, and sign out everywhere.",
		});
		let provider_connected = render_security_notice(&SecurityNoticeEmail {
			app_name: "LeptosKit Cloud",
			origin: Some(origin),
			recipient: "ada@acme.dev",
			title: "GitHub was connected",
			message: "Your GitHub account can now sign in to your account. If you didn't connect \
			          it, sign in, disconnect it, and sign out everywhere.",
		});
		let two_step_enabled = render_security_notice(&SecurityNoticeEmail {
			app_name: "LeptosKit Cloud",
			origin: Some(origin),
			recipient: "ada@acme.dev",
			title: "Two-step verification is on",
			message: "An authenticator app now guards your account: signing in asks for a code \
			          from it after the emailed one. If you didn't turn this on, sign in and turn \
			          it off, then sign out everywhere.",
		});
		let recovery_used = render_security_notice(&SecurityNoticeEmail {
			app_name: "LeptosKit Cloud",
			origin: Some(origin),
			recipient: "ada@acme.dev",
			title: "A recovery code was used",
			message: "Someone signed in to your account with one of its recovery codes, and every \
			          other device was signed out. If it wasn't you, sign in, turn two-step \
			          verification off and on again, and make new recovery codes.",
		});
		let signin_locked = render_security_notice(&SecurityNoticeEmail {
			app_name: "LeptosKit Cloud",
			origin: Some(origin),
			recipient: "ada@acme.dev",
			title: "Sign-in is locked for a while",
			message: "Someone who got past the first step of signing in to your account entered \
			          too many wrong codes or passkeys, so signing in is locked until 2026-12-02 \
			          19:45 UTC. That needed access to your first sign-in method, so secure it.",
		});

		let env_changed = environment_variables_changed_mail(&EnvironmentVariablesChangedEmail {
			to: "ops@acme.dev",
			origin,
			detected_at: expires,
			changes: &[
				EnvironmentVariableChange {
					name: "LEPTOSKIT_CLOUD_INVITE_ONLY".to_owned(),
					kind: EnvironmentVariableChangeKind::Added,
				},
				EnvironmentVariableChange {
					name: "LEPTOSKIT_CLOUD_MAIL_FROM".to_owned(),
					kind: EnvironmentVariableChangeKind::Changed,
				},
				EnvironmentVariableChange {
					name: "LEPTOSKIT_CLOUD_STRIPE_TEST_MODE".to_owned(),
					kind: EnvironmentVariableChangeKind::Removed,
				},
			],
			key_rotated_without_previous_key: false,
		});

		let confirm = render_confirm_email_code(&SignInCodeEmail {
			app_name: "LeptosKit Cloud",
			origin: Some(origin),
			recipient: "ada@acme.dev",
			code: "842917",
			expires_minutes: 10,
		});
		let waitlist = waitlist_admission_mail(
			"dave@acme.dev".to_owned(),
			"dave",
			"pro",
			Some(
				chrono::DateTime::parse_from_rfc3339("2027-01-09T12:00:00Z")
					.unwrap()
					.to_utc(),
			),
			"https://cloud.example.com",
		);

		let samples: &[(&str, &str, Option<&str>)] = &[
			("01_sign_in_code", &sign_in.text, sign_in.html.as_deref()),
			(
				"10_confirmation_code",
				&confirm.text,
				confirm.html.as_deref(),
			),
			(
				"11_waitlist_welcome",
				&waitlist.text,
				waitlist.html.as_deref(),
			),
			(
				"02_organization_invitation",
				&invite.text,
				invite.html.as_deref(),
			),
			(
				"03_security_passkey_added",
				&passkey_added.text,
				passkey_added.html.as_deref(),
			),
			(
				"04_security_wallet_linked",
				&wallet_linked.text,
				wallet_linked.html.as_deref(),
			),
			(
				"05_security_github_connected",
				&provider_connected.text,
				provider_connected.html.as_deref(),
			),
			(
				"06_security_2fa_enabled",
				&two_step_enabled.text,
				two_step_enabled.html.as_deref(),
			),
			(
				"07_security_recovery_code_used",
				&recovery_used.text,
				recovery_used.html.as_deref(),
			),
			(
				"08_security_signin_locked",
				&signin_locked.text,
				signin_locked.html.as_deref(),
			),
			(
				"09_environment_variables_changed",
				&env_changed.text,
				env_changed.html.as_deref(),
			),
		];

		let export_dir = std::env::var_os("LEPTOSKIT_EMAIL_PREVIEW_DIR");

		if let Some(dir) = &export_dir {
			std::fs::create_dir_all(dir).unwrap();
		}

		for (name, text, html) in samples {
			let html = html.expect("HTML version");
			assert!(!text.is_empty(), "{name} has plain-text fallback");
			assert!(html.starts_with("<!DOCTYPE html"), "{name} has DOCTYPE");
			// Code in the HTML is a chip: a backtick there is markup
			// that wasn't drawn.
			assert!(!read(html).contains('`'), "{name} draws its code as chips");

			if let Some(dir) = &export_dir {
				let path = std::path::Path::new(dir);
				std::fs::write(path.join(format!("{name}.html")), html).unwrap();

				std::fs::write(path.join(format!("{name}.txt")), text).unwrap();
			}
		}
	}

	#[test]
	fn environment_variables_changed_email_renders_warning_html_and_plain_text() {
		let detected_at = chrono::DateTime::parse_from_rfc3339("2026-12-02T12:30:00Z")
			.unwrap()
			.to_utc();
		let single = environment_variables_changed_mail(&EnvironmentVariablesChangedEmail {
			to: "admin@leptoskit.com",
			origin: "https://cloud.leptoskit.com",
			detected_at,
			changes: &[EnvironmentVariableChange {
				name: "LEPTOSKIT_CLOUD_MAIL_FROM".to_owned(),
				kind: EnvironmentVariableChangeKind::Changed,
			}],
			key_rotated_without_previous_key: false,
		});
		assert_eq!(
			single.subject,
			"LeptosKit Cloud: Environment variable changed (LEPTOSKIT_CLOUD_MAIL_FROM)"
		);
		assert!(single.text.contains("LEPTOSKIT_CLOUD_MAIL_FROM"));
		assert!(single.text.contains("Didn't recognise this?"));
		let html = single.html.expect("HTML version");
		assert!(html.starts_with("<!DOCTYPE html"));
		assert!(html.contains("Configuration alert"));

		assert!(read(&html).contains("LEPTOSKIT_CLOUD_MAIL_FROM"));
		assert!(html.contains("Changed"));
		assert!(
			html.contains("Didn&#x27;t recognise this?") || html.contains("Didn't recognise this?")
		);
		// Every word under one language, the mirrored cell included.
		assert!(!html.contains("lang=\"en\""));
		assert!(html.contains("lang=\"en-GB\""));
		assert!(html.contains("@media (prefers-color-scheme: dark)"));

		let rotated = environment_variables_changed_mail(&EnvironmentVariablesChangedEmail {
			to: "admin@leptoskit.com",
			origin: "https://cloud.leptoskit.com",
			detected_at,
			changes: &[
				EnvironmentVariableChange {
					name: "LEPTOSKIT_CLOUD_VAULT_KEYS".to_owned(),
					kind: EnvironmentVariableChangeKind::Changed,
				},
				EnvironmentVariableChange {
					name: "HTTPS_PROXY".to_owned(),
					kind: EnvironmentVariableChangeKind::Added,
				},
			],
			key_rotated_without_previous_key: true,
		});
		assert_eq!(
			rotated.subject,
			"LeptosKit Cloud: 2 environment variables changed"
		);
		assert!(rotated.text.contains("previous vault key"));
		let rotated_html = rotated.html.expect("HTML version");
		assert!(rotated_html.contains("Vault key retired"));
		assert!(read(&rotated_html).contains("HTTPS_PROXY"));
		assert!(rotated_html.contains("Added"));
	}

	#[test]
	fn notices_split_at_the_advice_in_any_case_and_name_the_accounts_button() {
		let lockout = "Someone who got past the first step of signing in to your account entered \
		               too many wrong codes or passkeys, so signing in is locked until 2026-12-10 \
		               14:05 UTC. That needed a code emailed to you, or access to a device you're \
		               signed in on: if it wasn't you, secure your email and sign out everywhere.";
		let words = in_console_words(lockout);
		let (summary, advice) = split_security_guidance(&words);
		assert!(summary.ends_with("locked until 2026-12-10 14:05 UTC."));
		assert_eq!(
			advice,
			Some(
				"That needed a code emailed to you, or access to a device you're signed in on: if \
				 it wasn't you, secure your email and sign out other devices, which signs out \
				 whoever did this."
			)
		);
		let (_, advice) =
			split_security_guidance("A passkey was added. If that wasn't you, sign in.");
		assert_eq!(advice, Some("If that wasn't you, sign in."));

		assert_eq!(
			split_security_guidance("Nothing to do."),
			("Nothing to do.", None)
		);

		let rendered = render_security_notice(&SecurityNoticeEmail {
			app_name: "LeptosKit Cloud",
			origin: Some("https://cloud.leptoskit.dev"),
			recipient: "ana@example.com",
			title: "Sign-in is locked for a while",
			message: lockout,
		});
		assert!(rendered.text.contains("sign out other devices"));
		assert!(!rendered.text.contains("everywhere"));
		let html = rendered.html.expect("HTML version");
		assert!(html.contains("Open your account"));
		// The date and time is one figure in the mono, its zone a word held
		// to it.
		assert!(html.contains("2026-12-10 14:05</span>\u{a0}UTC"));
		assert!(html.contains("still signed in on"));
		assert!(
			html.contains("Didn&#x27;t recognise this?") || html.contains("Didn't recognise this?")
		);
	}
}
