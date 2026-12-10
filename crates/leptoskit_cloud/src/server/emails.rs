//! Transactional emails sent from `LeptosKit` Cloud (`cloud@leptoskit.com`),
//! built with `leptoskit_email` in the shared design language's palette, as
//! the console has it (`style::TOKENS` in `leptoskit_cloud_app`), light and
//! dark: the sheet `#fffaf0` on a 1px ink edge over the desk `#fdf3e4`, ink
//! words, coral, sun and mint in the accent bar, borderless sunken wells for
//! what an email is about (the code under its coral-text rule, the details,
//! the link), the shared state inks for alerts, and sun for the one button.
//! Email clients draw no web fonts and no offset block, so the faces are the
//! reader's own and the button is sun on an ink edge
//! (`docs/agents/cloud-design.md` §4 "Where Cloud differs").
//!
//! Every email carries both a responsive cross-client HTML version (with dark
//! mode and Outlook MSO support) and a clean plain-text fallback.

use std::borrow::Cow;

use leptoskit_auth::EmailRenderer;
use leptoskit_auth::InvitationEmail;
use leptoskit_auth::Mail;
use leptoskit_auth::RenderedMail;
use leptoskit_auth::SecurityNoticeEmail;
use leptoskit_auth::SetupLinkEmail;
use leptoskit_auth::SignInCodeEmail;
use leptoskit_email::prelude::*;

use crate::access::Role;

/// The inks, light then dark, as `style::TOKENS` has them: ink, then the
/// secondary and the quiet ink.
const INK: &str = "text-[#34283f] dark:text-[#f3ebdf]";
const INK_2: &str = "text-[#584d60] dark:text-[#c3bbb5]";
const INK_3: &str = "text-[#6f6273] dark:text-[#b9adbd]";
/// The state inks: a state's word is coloured, its fact stays in ink.
const BAD: &str = "text-[#b8233f] dark:text-[#ff8a9e]";
const WARN: &str = "text-[#955800] dark:text-[#e3b341]";
const GOOD: &str = "text-[#1e7643] dark:text-[#5fd08a]";
/// The `bad` ink as an edge.
const BAD_EDGE: &str = "border-[#b8233f] dark:border-[#ff8a9e]";
/// A well's sunken fill, and the decorative hairline.
const SUNKEN: &str = "bg-[#f6e6d8] dark:bg-[#32283a]";
const LINE: &str = "border-[#d9cdc1] dark:border-[#463c4d]";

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
			info.inviter,
			info.organization,
			Role::from_auth_name(info.role),
			origin_of(info.link),
			info.link,
			expires_at,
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
	/// Quiet secondary ink on the sunken fill (e.g. `SIGN IN`).
	Neutral,
	/// The `bad` ink and edge, for lockouts, removals and recovery codes.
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
			text: format!(
				"Your code to sign in to {app} is {code}.\n\nIt works once, for the next \
				 {minutes} minutes. If you didn't ask for it, you can ignore this email."
			),
			preheader: format!(
				"Your {app} sign-in code is {code}. It works once, for the next {minutes} minutes."
			),
			stamp: "Sign in",
			label: "Sign-in code",
			heading: "Your sign-in code",
			lead: format!("Enter this sign-in code in {app} to finish signing in as "),
			tail: ".",
			safety: "If you didn't ask for this code, you can ignore this email: nobody can sign in \
			         without it.",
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
			text: format!(
				"Your code to add this address to your {app} account is {code}.\n\nIt works \
				 once, for the next {minutes} minutes. If you didn't ask for it, you can ignore \
				 this email: the address isn't added without it."
			),
			preheader: format!(
				"Your {app} confirmation code is {code}. It works once, for the next {minutes} \
				 minutes."
			),
			stamp: "Confirm",
			label: "Confirmation code",
			heading: "Confirm your email address",
			lead: format!("Enter this confirmation code in {app} to add "),
			tail: " to your account.",
			safety: "If you didn't ask for this code, you can ignore this email: the address isn't \
			         added without it.",
		},
	)
}

/// What a code email says around its code.
struct CodeWords {
	subject: String,
	text: String,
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
	let text = words.text.clone();
	let spaced_code = format_code_display(info.code);
	let preheader = words.preheader.clone();

	// The code is the one thing this email is about: a sunken well under
	// the coral-text rule, the code on one line at every width (a phone
	// sets it smaller and tracks it less, so `K7QM-R2XD` fits 320px).
	let code_well = Section()
		.class(format!("{SUNKEN} rounded-lg overflow-hidden my-6"))
		.child(rule("bg-[#b2412a] dark:bg-[#f08e76]", 3))
		.child(
			Section()
				.class("px-6 pt-4 pb-5 text-center max-sm:px-3")
				.child(eyebrow(words.label, INK_3).class("mb-2"))
				.child(
					Text(spaced_code)
						.class(format!(
							"m-0 font-mono text-[34px] leading-[42px] tracking-[0.22em] \
							 tabular-nums whitespace-nowrap {INK} max-sm:text-[26px] \
							 max-sm:leading-[34px] max-sm:tracking-[0.12em] max-sm:pl-[0.12em]"
						))
						.style("padding-left", "0.22em"),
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
				.child(words.tail)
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

/// Renders an organization invitation email for `LeptosKit` Cloud (HTML + plain
/// text fallback).
#[must_use]
pub fn organization_invitation_mail(
	to: String,
	inviter: Option<&str>,
	organization: &str,
	role: Role,
	origin: &str,
	link: &str,
	expires_at: leptoskit_db::Timestamp,
) -> Mail {
	let who = inviter.unwrap_or("Someone");
	let article = if matches!(role, Role::Owner | Role::Admin) {
		"an"
	} else {
		"a"
	};
	let expires = expires_at.format("%-d %B %Y, %H:%M UTC").to_string();
	let subject = format!("Join {organization} on LeptosKit Cloud");
	let text = format!(
		"{who} invited you to join {organization} on LeptosKit Cloud as {article} {role}.\n\nTo \
		 accept, open this link and sign in with this address:\n\n{link}\n\nThe link works once, \
		 until {expires}. If you weren't expecting this, you can ignore it.\n"
	);
	let preheader =
		format!("{who} invited you to join {organization} on LeptosKit Cloud as {article} {role}.");

	let details = well()
		.class("my-6")
		.child(detail_row("Organisation", named(organization)))
		.child(detail_divider())
		.child(detail_row("Role", named(capitalised(&role.to_string()))))
		.child(detail_divider())
		.child(detail_row("Invited by", named(who)))
		.child(detail_divider())
		.child(detail_row("Works until", date_and_time(expires_at)));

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
				.child(format!(" on LeptosKit Cloud as {article} {role}."))
				.into_node(),
			details.into_node(),
			primary("Accept invitation", link).into_node(),
			link_well(link).into_node(),
			fine(
				"Sign in with this email address to accept. The link works once. If you weren't \
				 expecting this, you can ignore it.",
			)
			.into_node(),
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
	let with_address = if info.recipient.is_some() {
		", once you sign in with this address"
	} else {
		""
	};
	let subject = format!("Set up {organization} on LeptosKit Cloud");
	let text = format!(
		"{who} asked you to set up {parts} for {organization} on LeptosKit Cloud.\n\nOpen this \
		 link to start{with_address}:\n\n{}\n\nIt works for {days} days, until you say you're \
		 done, or until they end it. You don't join {organization} by using it. If you weren't \
		 expecting this, you can ignore it: nothing changes without you.\n",
		info.link
	);
	let preheader =
		format!("{who} asked you to set up {parts} for {organization} on LeptosKit Cloud.");

	let details = well()
		.class("my-6")
		.child(detail_row("Organisation", named(organization)))
		.child(detail_divider())
		.child(detail_row("Sets up", named(capitalised(parts))))
		.child(detail_divider())
		.child(detail_row("Asked by", named(who)))
		.child(detail_divider())
		.child(detail_row(
			"Works for",
			Span("")
				.class(INK)
				.child(figure(days.to_string()))
				.child(" days"),
		));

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
				.child(" on LeptosKit Cloud.")
				.into_node(),
			details.into_node(),
			primary("Start setting up", info.link).into_node(),
			link_well(info.link).into_node(),
			fine(format!(
				"You set up only what the link covers, and you don't join {organization}. If you \
				 weren't expecting this, you can ignore it: nothing changes without you."
			))
			.into_node(),
		]),
	);

	RenderedMail {
		subject,
		text,
		html: Some(render_html(&document)),
	}
}

/// Renders the email someone gets when an operator lets them in from the
/// waitlist: their personal organisation and its plan (HTML + plain text
/// fallback).
#[must_use]
pub fn waitlist_admission_mail(to: String, organization: &str, plan: &str, origin: &str) -> Mail {
	let subject = "You're in: LeptosKit Cloud".to_owned();
	let text = format!(
		"You're off the LeptosKit Cloud waitlist: your account is in, and your organisation \
		 {organization} is ready on the {plan} plan.\n\nSign in with this address at {origin}, or \
		 run `lk cloud login`.\n"
	);
	let preheader = format!("Your organisation {organization} is ready on the {plan} plan.");

	let details = well()
		.class("my-6")
		.child(detail_row("Organisation", named(organization)))
		.child(detail_divider())
		.child(detail_row("Plan", named(capitalised(plan))));

	let document = cloud_shell(
		&subject,
		&preheader,
		"Welcome",
		StampTone::Neutral,
		Some(origin),
		&to,
		Fragment([
			heading("You're in").into_node(),
			sentence("You're off the LeptosKit Cloud waitlist. Your account is in, and ")
				.child(named(organization))
				.child(" is ready.")
				.into_node(),
			details.into_node(),
			primary("Sign in", origin).into_node(),
			fine("Sign in with this email address, or run ")
				.child(chip("lk cloud login"))
				.child(
					" in a terminal. You joined the waitlist with this address; if you didn't, you \
					 can ignore this email.",
				)
				.into_node(),
		]),
	);

	Mail {
		to,
		subject,
		text,
		html: Some(render_html(&document)),
	}
}

/// Renders an account security notification email for `LeptosKit` Cloud (HTML +
/// plain text fallback).
#[must_use]
pub fn render_security_notice(info: &SecurityNoticeEmail<'_>) -> RenderedMail {
	let app = info.app_name;
	let subject = format!("{app}: {}", info.title);
	let message = in_console_words(info.message);
	let text = message.clone().into_owned();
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

	// What to do if it wasn't them: a well, its label in `bad` after a
	// drawn ! when the notice is an alert, the advice itself in ink.
	let guidance = advice.map(|advice| {
		let label = if is_alert {
			eyebrow("", BAD)
				.child(state_mark("!", BAD, BAD_EDGE))
				.child("Didn't recognise this?")
		} else {
			eyebrow("Didn't recognise this?", INK_3)
		};
		well()
			.class("my-5")
			.child(label.class("mb-1"))
			.child(Text(advice).class(format!("m-0 text-sm leading-relaxed {INK}")))
	});

	let account_cta = info.origin.map(|origin| {
		let account_url = format!("{}/account", origin.trim_end_matches('/'));
		primary("Open your account", &account_url).class(if guidance.is_some() {
			"mt-1 mb-0"
		} else {
			"mt-6 mb-0"
		})
	});

	let document = cloud_shell(
		&subject,
		&message,
		stamp_label,
		stamp_tone,
		info.origin,
		info.recipient,
		Fragment([
			heading(info.title).into_node(),
			sentence(summary).class("break-words").into_node(),
			guidance.into_node(),
			account_cta.into_node(),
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
/// button says.
fn in_console_words(message: &str) -> Cow<'_, str> {
	if message.contains("sign out everywhere") {
		Cow::Owned(message.replace("sign out everywhere", "sign out other devices"))
	} else {
		Cow::Borrowed(message)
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

	/// The state ink its word takes.
	const fn ink(self) -> &'static str {
		match self {
			Self::Added => GOOD,
			Self::Changed => WARN,
			Self::Removed => BAD,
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
	let detected = info
		.detected_at
		.format("%-d %B %Y, %H:%M:%S UTC")
		.to_string();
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
			"{} was {} on {origin_display}. If you weren't expecting this change, look into it \
			 now.",
			only.name,
			only.kind.plain_label()
		)
	} else {
		format!(
			"{count} environment variables changed on {origin_display}. If you weren't \
			 expecting this change, look into it now."
		)
	};

	let summary_counts = summarize_change_counts(info.changes);
	let text = format_env_changes_plain_text(info, &detected, &summary_counts);

	let details = well()
		.class("mt-6 mb-5")
		.child(detail_row(
			"Deployment",
			Span(origin_display).class(format!("font-mono break-all {INK}")),
		))
		.child(detail_divider())
		.child(detail_row("Detected", date_and_time_text(&detected)))
		.child(detail_divider())
		.child(detail_row("Changes", named(summary_counts.as_str())));

	let vars = render_env_changes_sheet(info.changes);

	let key_rotation_note = info.key_rotated_without_previous_key.then(|| {
		well()
			.class("mb-5")
			.child(
				eyebrow("", WARN)
					.class("mb-1")
					.child(state_mark("!", WARN, "border-[#955800] dark:border-[#e3b341]"))
					.child("Vault key retired"),
			)
			.child(
				Text(
					"The previous vault key used to fingerprint environment variables is no \
					 longer in the active key ring, so the other variables' values couldn't be \
					 checked against the last snapshot.",
				)
				.class(format!("m-0 text-sm leading-relaxed {INK}")),
			)
	});

	let warning = well()
		.class("my-5")
		.child(
			eyebrow("", BAD)
				.class("mb-1")
				.child(state_mark("!", BAD, BAD_EDGE))
				.child("Weren't expecting this change?"),
		)
		.child(
			Text(
				"If your team or deployment pipeline didn't make this change, treat it as \
				 unauthorised: inspect your cluster's Kubernetes Secrets, its Deployment spec, \
				 and your 1Password or CI audit logs now, check the active configuration, and \
				 rotate any credentials it touches.",
			)
			.class(format!("m-0 text-sm leading-relaxed {INK}")),
		);

	let document = cloud_shell(
		&subject,
		&preheader,
		"Config alert",
		StampTone::Alert,
		Some(info.origin),
		info.to,
		Fragment([
			heading(title).into_node(),
			sentence(
				"The LeptosKit Cloud control plane found changes to its runtime environment \
				 variables as it started. Every operator of this cloud gets this email whenever \
				 they change.",
			)
			.into_node(),
			details.into_node(),
			vars.into_node(),
			key_rotation_note.into_node(),
			warning.into_node(),
			primary("Open the console", info.origin)
				.class("mt-1")
				.into_node(),
			fine(
				"Variable values are never in this email, nor stored in the control plane's \
				 database.",
			)
			.into_node(),
		]),
	);

	Mail {
		to: info.to.to_owned(),
		subject,
		text,
		html: Some(render_html(&document)),
	}
}

fn format_env_changes_plain_text(
	info: &EnvironmentVariablesChangedEmail<'_>,
	detected: &str,
	summary_counts: &str,
) -> String {
	use std::fmt::Write as _;

	let mut text = String::new();
	let _ = writeln!(
		text,
		"LeptosKit Cloud found changes to its deployment environment variables as it started."
	);
	let _ = writeln!(text);
	let _ = writeln!(text, "Deployment:  {}", info.origin);
	let _ = writeln!(text, "Detected:    {detected}");
	let _ = writeln!(text, "Changes:     {summary_counts}");
	let _ = writeln!(text);
	let _ = writeln!(
		text,
		"Affected environment variables (names only, no values):"
	);
	for change in info.changes {
		let _ = writeln!(text, "  - [{}] {}", change.kind.badge_label(), change.name);
	}
	if info.key_rotated_without_previous_key {
		let _ = writeln!(text);
		let _ = writeln!(
			text,
			"Vault key retired: the previous vault key used to fingerprint environment variables \
			 is no longer in the active key ring, so the other variables' values couldn't be \
			 checked against the last snapshot."
		);
	}
	let _ = writeln!(text);
	let _ = writeln!(text, "WARNING: weren't expecting this change?");
	let _ = writeln!(
		text,
		"If your team or deployment pipeline didn't make this change, treat it as unauthorised: \
		 inspect your cluster's Kubernetes Secrets, its Deployment spec, and your 1Password or CI \
		 audit logs now, check the active configuration, and rotate any credentials it touches."
	);
	text
}

fn render_env_changes_sheet(changes: &[EnvironmentVariableChange]) -> Element {
	let mut sheet = well()
		.class("mb-5")
		.child(eyebrow("Affected environment variables", INK_3).class("mb-2"));

	for (index, change) in changes.iter().enumerate() {
		if index > 0 {
			sheet = sheet.child(detail_divider());
		}
		sheet = sheet.child(
			Row()
				.class("py-2")
				.child(
					Column()
						.stack_on_mobile()
						.width("74%")
						.valign("middle")
						.class("pr-2 max-sm:pr-0 max-sm:pb-1")
						.child(Span(&change.name).class(format!(
							"font-mono text-[13px] break-all {INK}"
						))),
				)
				.child(
					Column()
						.stack_on_mobile()
						.width("26%")
						.valign("middle")
						.align("right")
						.class("max-sm:text-left")
						.child(Span(change.kind.badge_label()).class(format!(
							"font-mono text-xs uppercase tracking-[0.08em] whitespace-nowrap {}",
							change.kind.ink()
						))),
				),
		);
	}

	sheet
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

	// Three-segment accent bar across the top edge of the sheet: coral, sun,
	// mint, the shared palette's warm-to-cool run, each in its dark value
	// too.
	let accent_bar = Row()
		.skip_in_text()
		.child(bar_segment("54%", "bg-[#e2674d] dark:bg-[#f08e76]"))
		.child(bar_segment("26%", "bg-[#ffcc4d] dark:bg-[#f2c14e]"))
		.child(bar_segment("20%", "bg-[#3fb3a4] dark:bg-[#5cc8b8]"));

	// The lockup at the left, the stamp at the right; on a phone the stamp
	// goes under the lockup, so neither squeezes the other.
	let header = Row()
		.class("mb-6")
		.child(
			Column().stack_on_mobile().valign("middle").child(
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
						Column()
							.valign("middle")
							.child(Span("LeptosKit Cloud").class(format!(
								"text-base font-normal whitespace-nowrap {INK}"
							))),
					),
			),
		)
		.child(
			Column()
				.stack_on_mobile()
				.valign("middle")
				.align("right")
				.class("max-sm:text-left max-sm:pt-3")
				// The lockup's table is aligned left, so it floats once the
				// cells stack: the stamp clears it, rather than sitting
				// beside it.
				.style("clear", "both")
				.child(stamp(stamp_label, tone)),
		);

	let footer = Section()
		.class("pt-6 px-2 text-center")
		.child(
			Text("")
				.class(format!("m-0 mb-1 text-[13px] leading-relaxed {INK_3}"))
				.child("Sent to ")
				.child(Span(recipient).class(INK_2))
				.child(" by ")
				.child(Link("LeptosKit Cloud", origin_href).class(format!("{INK_2} underline")))
				.child("."),
		)
		.child(Text(origin_display).class(format!("m-0 font-mono text-[13px] {INK_3}")));

	Html()
		.child(Head().title(title))
		.child(Preview(preheader))
		.child(
			Body()
				.class(format!(
					"bg-[#fdf3e4] dark:bg-[#1b1720] font-sans {INK} py-10 px-4 max-sm:py-6 \
					 max-sm:px-3 antialiased"
				))
				.child(
					Container()
						.class("max-w-[580px]")
						.child(
							Section()
								.class(
									"bg-[#fffaf0] dark:bg-[#241e2b] border border-solid \
									 border-[#34283f] dark:border-[#f3ebdf] rounded-md \
									 overflow-hidden",
								)
								.child(accent_bar)
								.child(
									Section()
										.class("px-8 pt-7 pb-8 max-sm:px-5 max-sm:pt-6 max-sm:pb-6")
										.child(header)
										.child(Hr().class("mt-0 mb-6").style(
											"border-top",
											"1px solid #d9cdc1",
										).class("dark:border-[#463c4d]"))
										.child(content),
								),
						)
						.child(footer),
				),
		)
}

/// One segment of the accent bar: 4px of a palette colour.
fn bar_segment(width: &str, fill: &str) -> Element {
	Column()
		.width(width)
		.class(fill)
		.style("height", "4px")
		.style("line-height", "4px")
		.style("font-size", "1px")
		.child("\u{00A0}")
}

/// A rule `height` pixels thick in `fill` (light and dark classes), drawn
/// as a filled row so a dark client keeps its colour, where an edge's
/// colour would give way to the dark hairline's.
fn rule(fill: &str, height: u8) -> Element {
	Row().skip_in_text().child(
		Column()
			.class(fill)
			.style("height", format!("{height}px"))
			.style("line-height", format!("{height}px"))
			.style("font-size", "1px")
			.child("\u{00A0}"),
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
		.style("background-image", "linear-gradient(135deg,#5ef2c2,#14bf9b)")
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

/// The email's title: the reading weight, a step up in size, in ink.
fn heading(text: impl Into<String>) -> Element {
	let text = text.into();
	// Its last two words held together, so no line ends with one word.
	let held = text
		.rsplit_once(' ')
		.map_or_else(|| text.clone(), |(rest, last)| format!("{rest}\u{a0}{last}"));
	Heading(held).class(format!("m-0 mb-3 text-2xl font-normal leading-tight {INK}"))
}

/// A sentence of the body, in the secondary ink.
fn sentence(text: impl Into<String>) -> Element {
	Text(text).class(format!("m-0 text-sm leading-relaxed {INK_2}"))
}

/// Fine print: 13px, the shared floor for words, in the quiet ink.
fn fine(text: impl Into<String>) -> Element {
	Text(text).class(format!("m-0 text-[13px] leading-relaxed {INK_3}"))
}

/// A label over what it names: 12px mono capitals, tracked 0.08em, set in
/// capitals by the class so its words stay in sentence case.
fn eyebrow(text: impl Into<String>, ink: &str) -> Element {
	Text(text).class(format!(
		"m-0 font-mono text-xs leading-[18px] uppercase tracking-[0.08em] {ink}"
	))
}

/// The drawn mark before a state's word: its glyph in a ring of its ink.
fn state_mark(glyph: &str, ink: &str, edge: &str) -> Element {
	Span(glyph)
		.class(format!(
			"inline-block font-mono text-[11px] leading-[14px] text-center rounded-full border \
			 border-solid {ink} {edge}"
		))
		.style("width", "14px")
		.style("height", "14px")
		.style("margin-right", "6px")
		.style("vertical-align", "1px")
}

/// A borderless sunken well for what an email is about (its code, its
/// details, its link), as the console's wells lie on a card's paper.
fn well() -> Element {
	Section().class(format!("{SUNKEN} rounded-lg px-5 py-4 max-sm:px-4"))
}

/// A name in a sentence or a detail (a person, an organisation, a role),
/// a step darker than the words around it.
fn named(text: impl Into<String>) -> Element {
	Span(text).class(INK)
}

/// A figure among words, in the mono at their size and ink.
fn figure(text: impl Into<String>) -> Element {
	Span(text).class("font-mono")
}

/// A command in a sentence: the mono on the sunken fill.
fn chip(text: impl Into<String>) -> Element {
	Span(text)
		.class(format!("font-mono {SUNKEN} {INK} rounded whitespace-nowrap"))
		.style("padding", "1px 3px")
}

/// The one sun button, on a 1px ink edge, 44px tall.
fn primary(label: &str, href: &str) -> Element {
	Section().class("mb-6").child(Button(label, href).class(
		"bg-[#ffcc4d] dark:bg-[#f2c14e] text-[#2a2033] dark:text-[#1d1722] border border-solid \
		 border-[#34283f] dark:border-[#f3ebdf] px-6 py-[13px] rounded-lg text-sm leading-[18px]",
	))
}

/// The link again, for a client whose button doesn't open: in a well, in
/// the mono, ink and underlined as every link is.
fn link_well(link: &str) -> Element {
	well()
		.class("mb-5 py-3")
		.child(fine("Or open this link in your browser:").class("mb-1"))
		.child(Link(link, link).class(format!(
			"font-mono text-[13px] leading-relaxed break-all underline {INK}"
		)))
}

/// A date in words and its time in the mono, as the console writes one.
fn date_and_time(at: leptoskit_db::Timestamp) -> Element {
	date_and_time_text(&at.format("%-d %B %Y, %H:%M UTC").to_string())
}

/// [`date_and_time`] for a date already written: the words up to the last
/// comma, then the time.
fn date_and_time_text(written: &str) -> Element {
	let (date, time) = written.rsplit_once(", ").unwrap_or(("", written));
	let words = Span("").class(INK);
	let words = if date.is_empty() {
		words
	} else {
		words.child(format!("{date}, "))
	};
	words.child(figure(time).class("whitespace-nowrap"))
}

/// `word` with its first letter in capitals, for a value that starts its
/// cell: "Viewer", "Pro".
fn capitalised(word: &str) -> String {
	let mut letters = word.chars();
	letters.next().map_or_else(String::new, |first| {
		first.to_uppercase().chain(letters).collect()
	})
}

/// The stamp at the head of an email: mono capitals on the sunken fill.
fn stamp(label: &str, tone: StampTone) -> Element {
	let (ink, edge) = match tone {
		StampTone::Neutral => (INK_2, LINE),
		StampTone::Alert => (BAD, BAD_EDGE),
	};
	Badge(label)
		.style("font-weight", "400")
		.style("font-size", "12px")
		.style("letter-spacing", "0.08em")
		.class(format!(
			"{SUNKEN} {ink} border border-solid {edge} font-mono uppercase whitespace-nowrap"
		))
}

fn detail_row(label: &str, value: impl IntoNode) -> Element {
	Row()
		.class("py-2")
		.child(
			Column()
				.stack_on_mobile()
				.width("36%")
				.valign("top")
				.class(format!("text-[13px] leading-[20px] {INK_2} max-sm:pb-1"))
				.child(label),
		)
		.child(
			Column()
				.stack_on_mobile()
				.width("64%")
				.valign("top")
				.align("right")
				.class(format!("text-sm leading-[20px] {INK} max-sm:text-left"))
				.child(value),
		)
}

fn detail_divider() -> Element {
	Hr().class("my-1 dark:border-[#463c4d]")
		.style("border-top", "1px solid #d9cdc1")
}

fn format_code_display(code: &str) -> String {
	if code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit()) {
		format!("{} {}", &code[..3], &code[3..])
	} else {
		code.to_owned()
	}
}

fn is_security_alert(title: &str) -> bool {
	let lower = title.to_ascii_lowercase();
	lower.contains("locked")
		|| lower.contains("reset")
		|| lower.contains("removed")
		|| lower.contains("recovery code")
		|| lower.contains("is off")
		|| lower.contains("paused")
		|| lower.contains("disconnected")
		|| lower.contains("unlinked")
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
		assert!(html.contains("#fdf3e4"));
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
		assert!(rendered.text.contains("add this address"));
		let html = rendered.html.expect("HTML version");
		assert!(html.contains("Confirm your email"));
		assert!(html.contains("842 917"));
		assert!(html.contains("to your account."));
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
		assert!(mail.text.contains("once you sign in with this address"));
		assert!(mail.text.contains("You don't join Acme Corp by using it."));
		let html = mail.html.expect("HTML version");
		assert!(html.contains("Start setting up"));
		assert!(
			html.contains("https://cloud.leptoskit.dev/organizations/setup?setup=lksetup_abc123")
		);
		assert!(html.contains("Setup"));
		assert!(html.contains(">7</span> days"));
		assert!(html.contains("it@acme.example"));
	}

	#[test]
	fn invitation_email_renders_html_and_plain_text() {
		let expires = chrono::DateTime::parse_from_rfc3339("2026-12-09T14:30:00Z")
			.unwrap()
			.to_utc();
		let mail = organization_invitation_mail(
			"bob@example.com".to_owned(),
			Some("ana@example.com"),
			"Acme Corp",
			Role::Developer,
			"https://cloud.leptoskit.dev",
			"https://cloud.leptoskit.dev/organizations/join?invitation=abc123",
			expires,
		);
		assert_eq!(mail.subject, "Join Acme Corp on LeptosKit Cloud");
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

	#[test]
	fn waitlist_admission_email_renders_html_and_plain_text() {
		let mail = waitlist_admission_mail(
			"dave@example.com".to_owned(),
			"dave",
			"pro",
			"https://cloud.leptoskit.dev",
		);
		assert_eq!(mail.subject, "You're in: LeptosKit Cloud");
		assert!(mail.text.contains("dave is ready on the pro plan"));
		assert!(mail.text.contains("https://cloud.leptoskit.dev"));
		let html = mail.html.expect("HTML version");
		assert!(html.contains("Welcome"));
		assert!(html.contains("pro"));
		assert!(html.contains("dave@example.com"));
	}

	#[test]
	fn security_notice_classifies_update_and_alert_tones() {
		let update = render_security_notice(&SecurityNoticeEmail {
			app_name: "LeptosKit Cloud",
			origin: Some("https://cloud.leptoskit.dev"),
			recipient: "ada@example.com",
			title: "A passkey was added",
			message: "A new passkey can now sign in to your account. If you didn't add it, sign \
			          in, remove it, and sign out everywhere.",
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
			Some("ana@acme.dev"),
			"Acme Corp",
			Role::Developer,
			origin,
			"https://cloud.leptoskit.dev/organizations/join?invitation=9f3c2a7d1e8b405a9f3c2a7d1e8b405a9f3c2a7d1e8b405a9f3c2a7d1e8b405a",
			expires,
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

		let samples: &[(&str, &str, Option<&str>)] = &[
			("01_sign_in_code", &sign_in.text, sign_in.html.as_deref()),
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
		assert!(single.text.contains("WARNING"));
		let html = single.html.expect("HTML version");
		assert!(html.starts_with("<!DOCTYPE html"));
		assert!(html.contains("Config alert"));
		assert!(html.contains("LEPTOSKIT_CLOUD_MAIL_FROM"));
		assert!(html.contains("Changed"));
		assert!(
			html.contains("Weren&#x27;t expecting this change?")
				|| html.contains("Weren't expecting this change?")
		);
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
		assert!(rotated_html.contains("HTTPS_PROXY"));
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
				 it wasn't you, secure your email and sign out other devices."
			)
		);
		let (_, advice) = split_security_guidance("A passkey was added. If that wasn't you, sign in.");
		assert_eq!(advice, Some("If that wasn't you, sign in."));
		assert_eq!(split_security_guidance("Nothing to do."), ("Nothing to do.", None));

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
		assert!(html.contains("Didn&#x27;t recognise this?") || html.contains("Didn't recognise this?"));
	}
}
