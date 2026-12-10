//! Transactional emails sent from `LeptosKit` Cloud (`cloud@leptoskit.com`),
//! built with `leptoskit_email` in the shared design language's palette, as
//! the console has it (`style::TOKENS` in `leptoskit_cloud_app`): the desk
//! `#fdf3e4`, the sheet `#fffaf0`, ink `#34283f`, coral, sun for the one
//! button, mint, and their dark values. Email clients draw no web fonts and
//! no offset block, so the faces are the reader's own and the button is sun
//! on an ink edge (`docs/agents/cloud-design.md` §4 "Where Cloud differs").
//!
//! Every email carries both a responsive cross-client HTML version (with dark
//! mode and Outlook MSO support) and a clean plain-text fallback.

use leptoskit_auth::EmailRenderer;
use leptoskit_auth::InvitationEmail;
use leptoskit_auth::Mail;
use leptoskit_auth::RenderedMail;
use leptoskit_auth::SecurityNoticeEmail;
use leptoskit_auth::SetupLinkEmail;
use leptoskit_auth::SignInCodeEmail;
use leptoskit_email::prelude::*;

use crate::access::Role;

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

/// Visual tone for a transactional email stamp badge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StampTone {
	/// Quiet ink-on-sunken stamp (e.g. `SIGN IN`).
	Neutral,
	/// Mint stamp for invitations and positive security confirmations.
	Mint,
	/// Ember/red alert stamp for lockouts, removals, and recovery code usage.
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
			preheader: format!("Your {app} sign-in code is {code} — valid for {minutes} minutes."),
			stamp: "Sign in",
			label: "One-time sign-in code",
			heading: "Your sign-in code",
			lead: format!("Enter this verification code in {app} to finish signing in as "),
			tail: ".",
			safety: "If you didn't ask for this code, you can safely ignore this email — nobody can \
			         sign in without it.",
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
				"Your {app} confirmation code is {code} — valid for {minutes} minutes."
			),
			stamp: "Confirm",
			label: "One-time confirmation code",
			heading: "Confirm your email address",
			lead: format!("Enter this verification code in {app} to add "),
			tail: " to your account.",
			safety: "If you didn't ask for this code, you can safely ignore this email — the \
			         address isn't added without it.",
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

	let code_sheet = Section()
		.class(
			"bg-[#fffaf0] dark:bg-[#241e2b] border border-[#d9cdc1] dark:border-[#463c4d] \
			 rounded-xl overflow-hidden my-6",
		)
		.style("border-top", "3px solid #b2412a")
		.child(
			Section()
				.class("px-6 pt-5 pb-6 text-center")
				.child(Text(words.label).class(
					"m-0 mb-2 text-xs uppercase tracking-[0.12em] text-[#6f6273] \
					 dark:text-[#b9adbd]",
				))
				.child(
					Text(spaced_code)
						.class(
							"m-0 font-mono text-[34px] leading-[42px] tracking-[0.22em] \
							 tabular-nums text-[#34283f] dark:text-[#f3ebdf]",
						)
						.style("padding-left", "0.22em"),
				),
		);

	let meta_strip = Row()
		.class("mb-6")
		.child(
			Column()
				.stack_on_mobile()
				.width("50%")
				.class("pr-2 max-sm:pr-0 max-sm:pb-2 align-top")
				.child(meta_tile("Expires in", &format!("{minutes} minutes"))),
		)
		.child(
			Column()
				.stack_on_mobile()
				.width("50%")
				.class("pl-2 max-sm:pl-0 align-top")
				.child(meta_tile("Validity", "Single use")),
		);

	let safety_note =
		Text(words.safety).class("m-0 text-xs leading-relaxed text-[#6f6273] dark:text-[#b9adbd]");

	let document = cloud_shell(
		&subject,
		&preheader,
		words.stamp,
		StampTone::Neutral,
		info.origin,
		info.recipient,
		Fragment([
			Heading(words.heading)
				.class(
					"m-0 mb-3 text-2xl font-normal leading-tight tracking-tight text-[#34283f] \
					 dark:text-[#f3ebdf]",
				)
				.into_node(),
			Text(&words.lead)
				.class("m-0 text-sm leading-relaxed text-[#584d60] dark:text-[#c3bbb5]")
				.child(Span(info.recipient).class("text-[#34283f] dark:text-[#f3ebdf]"))
				.child(words.tail)
				.into_node(),
			code_sheet.into_node(),
			meta_strip.into_node(),
			safety_note.into_node(),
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

	let details_sheet = Section()
		.class(
			"bg-[#fffaf0] dark:bg-[#241e2b] border border-[#d9cdc1] dark:border-[#463c4d] \
			 rounded-xl my-6 px-5 py-4",
		)
		.style("border-left", "3px solid #3fb3a4")
		.child(detail_row(
			"Organisation",
			Span(organization).class("text-[#34283f] dark:text-[#f3ebdf]"),
		))
		.child(detail_divider())
		.child(detail_row(
			"Role",
			badge(role.to_string())
				.class("bg-[#e0ede2] dark:bg-[#293338] text-[#1e7643] dark:text-[#5fd08a] font-normal text-xs uppercase"),
		))
		.child(detail_divider())
		.child(detail_row(
			"Invited by",
			Span(who).class("text-[#34283f] dark:text-[#f3ebdf]"),
		))
		.child(detail_divider())
		.child(detail_row(
			"Valid until",
			Span(&expires).class("font-mono text-xs text-[#584d60] dark:text-[#c3bbb5]"),
		));

	let cta = Section()
		.class("mb-6")
		.child(Button("Accept invitation", link).class(
			"bg-[#ffcc4d] dark:bg-[#f2c14e] text-[#2a2033] dark:text-[#1d1722] border border-solid border-[#34283f] dark:border-[#f3ebdf] px-6 py-3 \
			 rounded-lg text-sm",
		));

	let fallback_link = Section()
		.class(
			"bg-[#f6e6d8] dark:bg-[#32283a] rounded-lg px-4 py-3 mb-5 border border-[#d9cdc1] \
			 dark:border-[#463c4d]",
		)
		.child(
			Text("Or open this link in your browser:")
				.class("m-0 mb-1 text-xs text-[#6f6273] dark:text-[#b9adbd]"),
		)
		.child(Link(link, link).class(
			"font-mono text-xs leading-relaxed text-[#27348b] dark:text-[#a9b4ff] break-all \
			 underline",
		));

	let note = Text(
		"Sign in with this email address to accept. The invitation link works once. If you \
		 weren't expecting this invitation, you can safely ignore it.",
	)
	.class("m-0 text-xs leading-relaxed text-[#6f6273] dark:text-[#b9adbd]");

	let document = cloud_shell(
		&subject,
		&preheader,
		"Invitation",
		StampTone::Mint,
		Some(origin),
		&to,
		Fragment([
			Heading(format!("Join {organization}"))
				.class(
					"m-0 mb-3 text-2xl font-normal leading-tight tracking-tight text-[#34283f] \
					 dark:text-[#f3ebdf]",
				)
				.into_node(),
			Text("")
				.class("m-0 text-sm leading-relaxed text-[#584d60] dark:text-[#c3bbb5]")
				.child(Span(who).class("text-[#34283f] dark:text-[#f3ebdf]"))
				.child(" invited you to collaborate on ")
				.child(Span(organization).class("text-[#34283f] dark:text-[#f3ebdf]"))
				.child(format!(" on LeptosKit Cloud as {article} {role}."))
				.into_node(),
			details_sheet.into_node(),
			cta.into_node(),
			fallback_link.into_node(),
			note.into_node(),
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

	let details_sheet = Section()
		.class(
			"bg-[#fffaf0] dark:bg-[#241e2b] border border-[#d9cdc1] dark:border-[#463c4d] \
			 rounded-xl my-6 px-5 py-4",
		)
		.style("border-left", "3px solid #3fb3a4")
		.child(detail_row(
			"Organisation",
			Span(organization).class("text-[#34283f] dark:text-[#f3ebdf]"),
		))
		.child(detail_divider())
		.child(detail_row(
			"Sets up",
			Span(parts).class("text-[#34283f] dark:text-[#f3ebdf]"),
		))
		.child(detail_divider())
		.child(detail_row(
			"Asked by",
			Span(who).class("text-[#34283f] dark:text-[#f3ebdf]"),
		))
		.child(detail_divider())
		.child(detail_row(
			"Works for",
			Span(format!("{days} days"))
				.class("font-mono text-xs text-[#584d60] dark:text-[#c3bbb5]"),
		));

	let cta = Section()
		.class("mb-6")
		.child(Button("Start setting up", info.link).class(
			"bg-[#ffcc4d] dark:bg-[#f2c14e] text-[#2a2033] dark:text-[#1d1722] border border-solid border-[#34283f] dark:border-[#f3ebdf] px-6 py-3 \
			 rounded-lg text-sm",
		));

	let fallback_link = Section()
		.class(
			"bg-[#f6e6d8] dark:bg-[#32283a] rounded-lg px-4 py-3 mb-5 border border-[#d9cdc1] \
			 dark:border-[#463c4d]",
		)
		.child(
			Text("Or open this link in your browser:")
				.class("m-0 mb-1 text-xs text-[#6f6273] dark:text-[#b9adbd]"),
		)
		.child(Link(info.link, info.link).class(
			"font-mono text-xs leading-relaxed text-[#27348b] dark:text-[#a9b4ff] break-all \
			 underline",
		));

	let note = Text(format!(
		"You set up only what the link covers, and you don't join {organization}. If you weren't \
		 expecting this, you can safely ignore it: nothing changes without you."
	))
	.class("m-0 text-xs leading-relaxed text-[#6f6273] dark:text-[#b9adbd]");

	let document = cloud_shell(
		&subject,
		&preheader,
		"Setup",
		StampTone::Mint,
		Some(origin_of(info.link)),
		info.recipient.unwrap_or_default(),
		Fragment([
			Heading(format!("Set up {organization}"))
				.class(
					"m-0 mb-3 text-2xl font-normal leading-tight tracking-tight text-[#34283f] \
					 dark:text-[#f3ebdf]",
				)
				.into_node(),
			Text("")
				.class("m-0 text-sm leading-relaxed text-[#584d60] dark:text-[#c3bbb5]")
				.child(Span(who).class("text-[#34283f] dark:text-[#f3ebdf]"))
				.child(format!(" asked you to set up {parts} for "))
				.child(Span(organization).class("text-[#34283f] dark:text-[#f3ebdf]"))
				.child(" on LeptosKit Cloud.")
				.into_node(),
			details_sheet.into_node(),
			cta.into_node(),
			fallback_link.into_node(),
			note.into_node(),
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

	let details_sheet = Section()
		.class(
			"bg-[#fffaf0] dark:bg-[#241e2b] border border-[#d9cdc1] dark:border-[#463c4d] \
			 rounded-xl my-6 px-5 py-4",
		)
		.style("border-left", "3px solid #3fb3a4")
		.child(detail_row(
			"Organisation",
			Span(organization).class("text-[#34283f] dark:text-[#f3ebdf]"),
		))
		.child(detail_divider())
		.child(detail_row(
			"Plan",
			badge(plan.to_owned())
				.class("bg-[#e0ede2] dark:bg-[#293338] text-[#1e7643] dark:text-[#5fd08a] font-normal text-xs uppercase"),
		));

	let cta = Section()
		.class("mb-6")
		.child(Button("Sign in", origin).class(
			"bg-[#ffcc4d] dark:bg-[#f2c14e] text-[#2a2033] dark:text-[#1d1722] border border-solid border-[#34283f] dark:border-[#f3ebdf] px-6 py-3 \
			 rounded-lg text-sm",
		));

	let note = Text(
		"Sign in with this email address, or run lk cloud login in a terminal. You joined the \
		 waitlist with this address; if you didn't, you can ignore this email.",
	)
	.class("m-0 text-xs leading-relaxed text-[#6f6273] dark:text-[#b9adbd]");

	let document = cloud_shell(
		&subject,
		&preheader,
		"Welcome",
		StampTone::Mint,
		Some(origin),
		&to,
		Fragment([
			Heading("You're in")
				.class(
					"m-0 mb-3 text-2xl font-normal leading-tight tracking-tight text-[#34283f] \
					 dark:text-[#f3ebdf]",
				)
				.into_node(),
			Text("You're off the LeptosKit Cloud waitlist. Your account is in, and ")
				.class("m-0 text-sm leading-relaxed text-[#584d60] dark:text-[#c3bbb5]")
				.child(Span(organization).class("text-[#34283f] dark:text-[#f3ebdf]"))
				.child(" is ready.")
				.into_node(),
			details_sheet.into_node(),
			cta.into_node(),
			note.into_node(),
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
	let text = info.message.to_owned();
	let is_alert = is_security_alert(info.title);
	let (stamp_label, stamp_tone) = if is_alert {
		("Security alert", StampTone::Alert)
	} else {
		("Security update", StampTone::Mint)
	};

	let (summary, guidance) = split_security_guidance(info.message);

	let guidance_box = guidance.map(|(heading, advice)| {
		let (bg, border, accent, heading_color) = if is_alert {
			(
				"bg-[#fdecef] dark:bg-[#331822]",
				"border-[#f5c2cc] dark:border-[#5c2636]",
				"#b8233f",
				"text-[#b8233f] dark:text-[#ff8a9e]",
			)
		} else {
			(
				"bg-[#f6e6d8] dark:bg-[#32283a]",
				"border-[#d9cdc1] dark:border-[#463c4d]",
				"#6f6273",
				"text-[#34283f] dark:text-[#f3ebdf]",
			)
		};
		Section()
			.class(format!("{bg} {border} border rounded-lg px-4 py-3 my-5"))
			.style("border-left", format!("3px solid {accent}"))
			.child(Text(heading).class(format!(
				"m-0 mb-1 text-xs uppercase tracking-[0.08em] {heading_color}"
			)))
			.child(
				Text(advice)
					.class("m-0 text-sm leading-relaxed text-[#584d60] dark:text-[#c3bbb5]"),
			)
	});

	let cta_padding = if guidance_box.is_some() {
		"pt-1 pb-2"
	} else {
		"pt-5 pb-2"
	};
	let account_cta = info.origin.map(|origin| {
		let account_url = format!("{}/account", origin.trim_end_matches('/'));
		Section()
			.class(cta_padding)
			.child(Button("Review account security", &account_url).class(
				"bg-[#ffcc4d] dark:bg-[#f2c14e] text-[#2a2033] dark:text-[#1d1722] border border-solid border-[#34283f] dark:border-[#f3ebdf] px-5 py-3 \
				 rounded-lg text-sm",
			))
	});

	let document = cloud_shell(
		&subject,
		info.message,
		stamp_label,
		stamp_tone,
		info.origin,
		info.recipient,
		Fragment([
			Heading(info.title)
				.class(
					"m-0 mb-3 text-2xl font-normal leading-tight tracking-tight text-[#34283f] \
					 dark:text-[#f3ebdf]",
				)
				.into_node(),
			Text(summary)
				.class("m-0 text-sm leading-relaxed break-words text-[#584d60] dark:text-[#c3bbb5]")
				.into_node(),
			guidance_box.into_node(),
			account_cta.into_node(),
		]),
	);

	RenderedMail {
		subject,
		text,
		html: Some(render_html(&document)),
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

	let heading = if count == 1 {
		"An environment variable changed"
	} else {
		"Environment variables changed"
	};

	let preheader = if count == 1 {
		let only = &info.changes[0];
		format!(
			"{} was {} on {origin_display}. Review immediately if you weren't expecting this \
			 change.",
			only.name,
			only.kind.plain_label()
		)
	} else {
		format!(
			"{count} environment variables changed on {origin_display}. Review immediately if you \
			 weren't expecting this change."
		)
	};

	let summary_counts = summarize_change_counts(info.changes);
	let text = format_env_changes_plain_text(info, &detected, &summary_counts);

	let meta_sheet = Section()
		.class(
			"bg-[#fffaf0] dark:bg-[#241e2b] border border-[#d9cdc1] dark:border-[#463c4d] \
			 rounded-xl mt-6 mb-5 px-5 py-4",
		)
		.style("border-left", "3px solid #b8233f")
		.child(detail_row(
			"Deployment",
			Span(origin_display).class("font-mono text-xs text-[#34283f] dark:text-[#f3ebdf]"),
		))
		.child(detail_divider())
		.child(detail_row(
			"Detected at",
			Span(&detected).class("font-mono text-xs text-[#584d60] dark:text-[#c3bbb5]"),
		))
		.child(detail_divider())
		.child(detail_row(
			"Changes",
			Span(&summary_counts).class("text-[#34283f] dark:text-[#f3ebdf]"),
		));

	let vars_sheet = render_env_changes_sheet(info.changes);

	let key_rotation_note = info.key_rotated_without_previous_key.then(|| {
		Section()
			.class(
				"bg-[#f6e6d8] dark:bg-[#32283a] border border-[#d9cdc1] dark:border-[#463c4d] \
				 rounded-lg px-4 py-3 mb-5",
			)
			.style("border-left", "3px solid #955800")
			.child(Text("Vault key retired").class(
				"m-0 mb-1 text-xs uppercase tracking-[0.08em] text-[#955800] \
				 dark:text-[#e3b341]",
			))
			.child(
				Text(
					"The previous vault key used to fingerprint environment variables is no \
					 longer present in the active key ring, so other variable values could not be \
					 re-verified against the prior snapshot.",
				)
				.class("m-0 text-xs leading-relaxed text-[#584d60] dark:text-[#c3bbb5]"),
			)
	});

	let warning_box = Section()
		.class(
			"bg-[#fdecef] dark:bg-[#331822] border border-[#f5c2cc] dark:border-[#5c2636] \
			 rounded-lg px-4 py-3 my-5",
		)
		.style("border-left", "3px solid #b8233f")
		.child(Text("WASN'T EXPECTING THIS CHANGE?").class(
			"m-0 mb-1 text-xs uppercase tracking-[0.08em] text-[#b8233f] \
			 dark:text-[#ff8a9e]",
		))
		.child(
			Text(
				"If your team or deployment pipeline did not expect this change, treat it as \
				 unauthorized. Inspect your cluster's Kubernetes Secrets, Deployment spec, and \
				 1Password or CI audit logs immediately, verify the active configuration, and \
				 rotate any affected credentials.",
			)
			.class("m-0 text-sm leading-relaxed text-[#584d60] dark:text-[#c3bbb5]"),
		);

	let console_cta =
		Section()
			.class("pt-1 pb-2")
			.child(Button("Open cloud console", info.origin).class(
				"bg-[#ffcc4d] dark:bg-[#f2c14e] text-[#2a2033] dark:text-[#1d1722] border border-solid border-[#34283f] dark:border-[#f3ebdf] px-5 py-3 \
				 rounded-lg text-sm",
			));

	let privacy_note = Text(
		"Variable values are never included in this email or stored in the control-plane database.",
	)
	.class("m-0 pt-3 text-xs leading-relaxed text-[#6f6273] dark:text-[#b9adbd]");

	let document = cloud_shell(
		&subject,
		&preheader,
		"Config alert",
		StampTone::Alert,
		Some(info.origin),
		info.to,
		Fragment([
			Heading(heading)
				.class(
					"m-0 mb-3 text-2xl font-normal leading-tight tracking-tight text-[#34283f] \
					 dark:text-[#f3ebdf]",
				)
				.into_node(),
			Text(
				"The LeptosKit Cloud control plane detected changes to its runtime environment \
				 variables on startup. All cloud administrators are notified whenever deployment \
				 environment variables change.",
			)
			.class("m-0 text-sm leading-relaxed text-[#584d60] dark:text-[#c3bbb5]")
			.into_node(),
			meta_sheet.into_node(),
			vars_sheet.into_node(),
			key_rotation_note.into_node(),
			warning_box.into_node(),
			console_cta.into_node(),
			privacy_note.into_node(),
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
		"LeptosKit Cloud detected changes to its deployment environment variables on startup."
	);
	let _ = writeln!(text);
	let _ = writeln!(text, "Deployment:  {}", info.origin);
	let _ = writeln!(text, "Detected at: {detected}");
	let _ = writeln!(text, "Summary:     {summary_counts}");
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
			"Note: The previous vault key used to fingerprint environment variables is no longer \
			 present in the active key ring, so unchanged variable values could not be \
			 cryptographically re-verified."
		);
	}
	let _ = writeln!(text);
	let _ = writeln!(text, "WARNING — WASN'T EXPECTING THIS CHANGE?");
	let _ = writeln!(
		text,
		"If your team or deployment pipeline did not expect this change, treat it as \
		 unauthorized. Inspect your cluster's Kubernetes Secrets, Deployment manifest, and \
		 1Password or CI audit logs immediately, verify the active configuration, and rotate any \
		 affected credentials."
	);
	text
}

fn render_env_changes_sheet(changes: &[EnvironmentVariableChange]) -> Element {
	let mut vars_sheet = Section()
		.class(
			"bg-[#fffaf0] dark:bg-[#241e2b] border border-[#d9cdc1] dark:border-[#463c4d] \
			 rounded-xl mb-5 px-5 py-4",
		)
		.child(Text("Affected environment variables").class(
			"m-0 mb-3 text-xs uppercase tracking-[0.08em] text-[#6f6273] \
			 dark:text-[#b9adbd]",
		));

	for (index, change) in changes.iter().enumerate() {
		if index > 0 {
			vars_sheet = vars_sheet.child(detail_divider());
		}
		let badge_classes = match change.kind {
			EnvironmentVariableChangeKind::Added => {
				"bg-[#e0ede2] dark:bg-[#293338] text-[#1e7643] dark:text-[#5fd08a] border \
				 border-[#c3dcc8] dark:border-[#463c4d]"
			}
			EnvironmentVariableChangeKind::Changed => {
				"bg-[#fff3e0] dark:bg-[#332614] text-[#955800] dark:text-[#e3b341] border \
				 border-[#f5d5a8] dark:border-[#5c431f]"
			}
			EnvironmentVariableChangeKind::Removed => {
				"bg-[#fdecef] dark:bg-[#331822] text-[#b8233f] dark:text-[#ff8a9e] border \
				 border-[#f5c2cc] dark:border-[#5c2636]"
			}
		};
		vars_sheet = vars_sheet.child(
			Row()
				.class("py-2")
				.child(
					Column()
						.stack_on_mobile()
						.width("74%")
						.valign("middle")
						.class("pr-2 max-sm:pr-0 max-sm:pb-1")
						.child(Span(&change.name).class(
							"font-mono text-xs break-all text-[#34283f] \
							 dark:text-[#f3ebdf]",
						)),
				)
				.child(
					Column()
						.stack_on_mobile()
						.width("26%")
						.valign("middle")
						.align("right")
						.class("max-sm:text-left")
						.child(
							badge(change.kind.badge_label()).class(format!("{badge_classes} font-normal text-xs uppercase")),
						),
				),
		);
	}

	vars_sheet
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
	stamp: &str,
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

	let stamp_classes = match tone {
		StampTone::Neutral => {
			"bg-[#f6e6d8] dark:bg-[#32283a] text-[#584d60] dark:text-[#c3bbb5] border \
			 border-[#d9cdc1] dark:border-[#463c4d]"
		}
		StampTone::Mint => {
			"bg-[#e0ede2] dark:bg-[#293338] text-[#1e7643] dark:text-[#5fd08a] border \
			 border-[#c3dcc8] dark:border-[#463c4d]"
		}
		StampTone::Alert => {
			"bg-[#fdecef] dark:bg-[#331822] text-[#b8233f] dark:text-[#ff8a9e] border \
			 border-[#f5c2cc] dark:border-[#5c2636]"
		}
	};

	// Three-segment accent bar across the top edge of the card: coral, sun,
	// mint, the shared palette's warm-to-cool run.
	let accent_bar = Row()
		.skip_in_text()
		.child(
			Column()
				.width("54%")
				.style("height", "4px")
				.style("line-height", "4px")
				.style("font-size", "1px")
				.style("background-color", "#e2674d")
				.child("\u{00A0}"),
		)
		.child(
			Column()
				.width("26%")
				.style("height", "4px")
				.style("line-height", "4px")
				.style("font-size", "1px")
				.style("background-color", "#ffcc4d")
				.child("\u{00A0}"),
		)
		.child(
			Column()
				.width("20%")
				.style("height", "4px")
				.style("line-height", "4px")
				.style("font-size", "1px")
				.style("background-color", "#3fb3a4")
				.child("\u{00A0}"),
		);

	let header = Row()
		.class("mb-6")
		.child(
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
						Column()
							.valign("middle")
							.child(Span("LeptosKit Cloud").class(
								"text-base font-normal tracking-tight text-[#34283f] \
								 dark:text-[#f3ebdf]",
							)),
					),
			),
		)
		.child(
			Column()
				.valign("middle")
				.align("right")
				.child(badge(stamp).class(format!("{stamp_classes} font-normal text-xs uppercase"))),
		);

	let footer = Section()
		.class("pt-6 px-2 text-center")
		.child(
			Text("")
				.class("m-0 mb-1 text-xs leading-relaxed text-[#6f6273] dark:text-[#b9adbd]")
				.child("Sent to ")
				.child(Span(recipient).class("text-[#584d60] dark:text-[#c3bbb5]"))
				.child(" by ")
				.child(
					Link("LeptosKit Cloud", origin_href)
						.class("text-[#584d60] dark:text-[#c3bbb5] underline"),
				)
				.child("."),
		)
		.child(
			Text(origin_display)
				.class("m-0 font-mono text-xs text-[#6f6273] dark:text-[#b9adbd]"),
		);

	Html()
		.child(Head().title(title))
		.child(Preview(preheader))
		.child(
			Body()
				.class(
					"bg-[#fdf3e4] dark:bg-[#1b1720] font-sans text-[#34283f] dark:text-[#f3ebdf] \
					 py-10 px-4 max-sm:py-6 max-sm:px-3 antialiased",
				)
				.child(
					Container()
						.class("max-w-[580px]")
						.child(
							Section()
								.class(
									"bg-[#fffaf0] dark:bg-[#241e2b] border border-[#d9cdc1] \
									 dark:border-[#463c4d] rounded-2xl overflow-hidden",
								)
								.child(accent_bar)
								.child(
									Section()
										.class("px-8 pt-7 pb-8 max-sm:px-5 max-sm:pt-6 max-sm:pb-6")
										.child(header)
										.child(Hr().class(
											"mt-0 mb-6 border-[#d9cdc1] dark:border-[#463c4d]",
										))
										.child(content),
								),
						)
						.child(footer),
				),
		)
}

/// Email-client-safe geometric `LeptosKit` three-box mark (ember vertical bar,
/// ember-warm lower block, tilted mint upper block) built from presentation
/// tables so it renders sharply in Gmail, Apple Mail, and Outlook without
/// external image blocking.
fn brand_mark() -> Element {
	let ember_bar = Element::new("div")
		.style("width", "10px")
		.style("height", "24px")
		.style("border-radius", "3px")
		.style("background-color", "#e5304f")
		.style("line-height", "24px")
		.style("font-size", "1px")
		.child("\u{00A0}");

	let mint_box = Element::new("div")
		.style("width", "10px")
		.style("height", "10px")
		.style("border-radius", "3px")
		.style("background-color", "#14bf9b")
		.style("line-height", "10px")
		.style("font-size", "1px")
		.style("transform", "rotate(-12deg)")
		.style("margin-bottom", "4px")
		.child("\u{00A0}");

	let ember_warm_box = Element::new("div")
		.style("width", "10px")
		.style("height", "10px")
		.style("border-radius", "3px")
		.style("background-color", "#ff7a45")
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
				.child(ember_warm_box),
		)
}

/// A pill label, at the shared 12px least for labels and the reading
/// weight: hierarchy is size and ink, never bold.
fn badge(label: impl Into<String>) -> Element {
	Badge(label)
		.style("font-weight", "400")
		.style("font-size", "12px")
}

fn meta_tile(label: &str, value: &str) -> Element {
	Section()
		.class(
			"bg-[#f6e6d8] dark:bg-[#32283a] border border-[#d9cdc1] dark:border-[#463c4d] \
			 rounded-lg px-4 py-3",
		)
		.child(Text(label).class(
			"m-0 mb-1 text-xs uppercase tracking-[0.08em] text-[#6f6273] \
			 dark:text-[#b9adbd]",
		))
		.child(Text(value).class("m-0 text-sm text-[#34283f] dark:text-[#f3ebdf]"))
}

fn detail_row(label: &str, value: impl IntoNode) -> Element {
	Row()
		.class("py-2")
		.child(
			Column()
				.stack_on_mobile()
				.width("36%")
				.valign("middle")
				.class("text-xs text-[#6f6273] dark:text-[#b9adbd] max-sm:pb-1")
				.child(label),
		)
		.child(
			Column()
				.stack_on_mobile()
				.width("64%")
				.valign("middle")
				.align("right")
				.class("text-sm max-sm:text-left")
				.child(value),
		)
}

fn detail_divider() -> Element {
	Hr().class("my-1 border-[#d9cdc1] dark:border-[#463c4d]")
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

fn split_security_guidance(message: &str) -> (&str, Option<(&'static str, &str)>) {
	for marker in [" If you didn't", " If it wasn't you"] {
		if let Some(pos) = message.find(marker) {
			let main = message[..pos].trim();
			let advice = message[pos..].trim();
			return (main, Some(("Didn't recognise this?", advice)));
		}
	}
	if let Some(pos) = message.find(" That needed access") {
		let main = message[..pos].trim();
		let advice = message[pos..].trim();
		return (main, Some(("Recommended action", advice)));
	}
	(message, None)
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
		assert!(html.contains("Confirm your email address"));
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
		assert!(html.contains("7 days"));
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
			html.contains("WASN&#x27;T EXPECTING THIS CHANGE?")
				|| html.contains("WASN'T EXPECTING THIS CHANGE?")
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
}
