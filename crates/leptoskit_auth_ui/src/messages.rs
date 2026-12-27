//! Every word the screens show.
//!
//! The screens never spell a sentence themselves: they ask the [`Messages`]
//! in context. Every method has an English default, so an app that wants
//! other words implements only the ones it changes:
//!
//! ```
//! use leptoskit_auth_ui::Messages;
//!
//! struct Ours;
//!
//! impl Messages for Ours {
//! 	fn delete_account_title(&self) -> String {
//! 		"Close your account".to_owned()
//! 	}
//! }
//!
//! assert_eq!(Ours.delete_account_title(), "Close your account");
//! assert_eq!(Ours.devices_title(), "Active devices");
//! ```
//!
//! An app translated with `leptoskit_l10n` answers each method from its own
//! messages, such as `use_l10n::<AppTranslations>().account_title()`. The
//! screens read them while they render, so they follow a change of language
//! like the rest of the app.

use std::sync::Arc;
use std::sync::LazyLock;

use leptoskit_auth::DeviceKind;
use leptoskit_auth::DomainEnrollment;
use leptoskit_auth::ErrorResponse;
use leptoskit_auth::EventKind;
use leptoskit_auth::Factor;
use leptoskit_auth::MergeData;
use leptoskit_auth::MergeFate;
use leptoskit_auth::OrganizationNeed;
use leptoskit_auth::SamlBinding;
use leptoskit_auth::SetupParts;
use leptoskit_auth::SsoProtocol;
use leptoskit_db::Timestamp;
use leptoskit_reactive::provide_context;
use leptoskit_reactive::use_context;

use crate::FooterLink;

/// A part of an organization's setup a setup link covers, as
/// [`Messages::setup_part`] names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SetupPart {
	/// Its domains: adding and verifying them.
	Domains,
	/// Its single sign-on.
	Sso,
	/// Its directory sync.
	Directory,
}

impl SetupPart {
	/// Every part, in the order a page offers them.
	pub const ALL: [Self; 3] = [Self::Domains, Self::Sso, Self::Directory];

	/// Whether `parts` covers it.
	#[must_use]
	pub const fn covered_by(self, parts: SetupParts) -> bool {
		match self {
			Self::Domains => parts.domains,
			Self::Sso => parts.sso,
			Self::Directory => parts.directory,
		}
	}

	/// `parts` with it covered, or not.
	#[must_use]
	pub const fn set(self, parts: SetupParts, covered: bool) -> SetupParts {
		let mut parts = parts;

		match self {
			Self::Domains => parts.domains = covered,
			Self::Sso => parts.sso = covered,
			Self::Directory => parts.directory = covered,
		}

		parts
	}
}

/// The words of the sign-in and account screens. See the [module
/// notes](self).
#[allow(missing_docs, reason = "each default is its own documentation")]
pub trait Messages: Send + Sync + 'static {
	// Shared.
	fn loading(&self) -> String {
		"Loading…".to_owned()
	}
	fn try_again(&self) -> String {
		"Try again".to_owned()
	}
	fn cancel(&self) -> String {
		"Cancel".to_owned()
	}
	fn remove(&self) -> String {
		"Remove".to_owned()
	}
	fn working(&self) -> String {
		"Working…".to_owned()
	}
	/// What went wrong, from the server's refusal. The default puts the
	/// server's explanation as a sentence; translations can match on
	/// `error.error` instead.
	fn error(&self, error: &ErrorResponse) -> String {
		sentence(&error.message)
	}
	/// A day, such as "4 December 2026".
	fn date(&self, at: Timestamp) -> String {
		at.format("%-d %B %Y").to_string()
	}
	/// A day and time, such as "4 December 2026, 08:31 UTC".
	fn date_time(&self, at: Timestamp) -> String {
		at.format("%-d %B %Y, %H:%M UTC").to_string()
	}

	// The account page.
	fn account_title(&self) -> String {
		"Account".to_owned()
	}
	fn account_subtitle(&self) -> String {
		"Manage your account info.".to_owned()
	}
	fn profile_page(&self) -> String {
		"Profile".to_owned()
	}
	fn security_page(&self) -> String {
		"Security".to_owned()
	}
	fn signed_out(&self) -> String {
		"Sign in to manage your account.".to_owned()
	}

	// Email addresses.
	fn emails_title(&self) -> String {
		"Email addresses".to_owned()
	}
	fn emails_description(&self) -> String {
		"Codes and notices about your account go to the primary one.".to_owned()
	}
	fn primary_badge(&self) -> String {
		"Primary".to_owned()
	}
	fn unconfirmed_badge(&self) -> String {
		"Unconfirmed".to_owned()
	}
	fn add_email(&self) -> String {
		"Add an email address".to_owned()
	}
	fn email_label(&self) -> String {
		"Email address".to_owned()
	}
	fn send_code(&self) -> String {
		"Send a code".to_owned()
	}
	fn code_sent(&self, email: &str) -> String {
		format!("We sent a code to {email}. Enter it to add the address.")
	}
	/// Said for a press of "Send a new code" before another may go:
	/// "You can send a new one in 0:24."
	fn resend_wait(&self, seconds: u32) -> String {
		format!(
			"You can send a new one in {}:{:02}.",
			seconds / 60,
			seconds % 60
		)
	}
	/// [`resend_wait`](Self::resend_wait) as a press says it aloud: the
	/// time in words ("24 seconds"), since a reader says "0:24" as a ratio
	/// or a clock time.
	fn resend_wait_said(&self, seconds: u32) -> String {
		format!("You can send a new one in {}.", seconds_in_words(seconds))
	}
	/// Said once the wait between codes is over, to whoever pressed
	/// during it.
	fn resend_ready(&self) -> String {
		"You can send a new one now.".to_owned()
	}
	/// Said once another code goes to an address being added.
	fn new_code_sent(&self, email: &str) -> String {
		format!("We sent a new code to {email}. Enter the newest one.")
	}
	fn code_label(&self) -> String {
		"Code".to_owned()
	}
	fn confirm(&self) -> String {
		"Confirm".to_owned()
	}
	fn email_added(&self, email: &str) -> String {
		format!("{email} is added.")
	}
	fn email_made_primary(&self, email: &str) -> String {
		format!("{email} is your primary address now.")
	}
	fn email_removed(&self, email: &str) -> String {
		format!("{email} is removed.")
	}
	fn email_on_another_account(&self) -> String {
		"That address is on another account of yours, which you can merge into this one.".to_owned()
	}
	fn make_primary(&self) -> String {
		"Make primary".to_owned()
	}
	fn make_primary_label(&self, email: &str) -> String {
		format!("Make {email} primary")
	}
	fn remove_email_label(&self, email: &str) -> String {
		format!("Remove {email}")
	}

	// Connected accounts.
	fn connected_title(&self) -> String {
		"Connected accounts".to_owned()
	}
	fn connected_description(&self) -> String {
		"Sign in with these as well as your email address.".to_owned()
	}
	fn no_connected(&self) -> String {
		"No accounts connected yet.".to_owned()
	}
	fn connect_provider(&self, provider: &str) -> String {
		format!("Connect {provider}")
	}
	/// Who the person is there, and when it was connected, such as
	/// "ada@example.com, connected 4 December 2026": each part kept whole
	/// ([`whole`]), so a line breaks only between them.
	fn identity_detail(&self, who: Option<&str>, connected: &str) -> String {
		match who {
			Some(who) => format!("{who}, {}", whole(&format!("connected {connected}"))),
			None => format!("Connected {connected}"),
		}
	}
	fn disconnect(&self) -> String {
		"Disconnect".to_owned()
	}
	fn app_disconnected(&self, name: &str) -> String {
		format!("{name} can't use your account any more.")
	}
	fn disconnect_label(&self, provider: &str) -> String {
		format!("Disconnect {provider}")
	}
	/// Offers to add an address a provider gave but doesn't vouch for.
	fn add_provider_email(&self, email: &str) -> String {
		format!("Add {email}")
	}
	fn provider_linked(&self) -> String {
		"It's connected.".to_owned()
	}
	fn provider_disconnected(&self, name: &str) -> String {
		format!("{name} is disconnected: it no longer signs you in.")
	}
	fn provider_already_linked(&self) -> String {
		"That account was already connected.".to_owned()
	}
	/// Connecting a provider failed with the error code `code`.
	fn provider_failed(&self, code: &str) -> String {
		match code {
			"cancelled" | "access_denied" => "Connecting was cancelled.",
			"sign_in_expired" => "That took too long. Try again.",
			"unknown_provider" => "That sign-in isn't set up.",
			_ => "Connecting that account didn't work. Try again.",
		}
		.to_owned()
	}

	// Merging another account in.
	/// When connecting found another account; `wallet` when it was a
	/// wallet.
	fn merge_title(&self, wallet: bool) -> String {
		if wallet {
			"That wallet already has its own account"
		} else {
			"You already have another account here"
		}
		.to_owned()
	}

	/// When the other account was made, and what merging moves here.
	fn merge_description(&self, created: &str, moves: &[String]) -> String {
		format!(
			"It was created on {created}. Merging moves its sign-in methods here ({}) and \
			 deletes it. This can't be undone.",
			moves.join(", ")
		)
	}
	fn merge_passkeys(&self, count: u32) -> String {
		match count {
			1 => "1 passkey".to_owned(),
			count => format!("{count} passkeys"),
		}
	}
	/// What names the choice between the ways to merge.
	fn merge_choice(&self) -> String {
		"How to merge".to_owned()
	}
	fn merge_bring_data(&self) -> String {
		"Bring its data here".to_owned()
	}
	fn merge_move_login(&self) -> String {
		"Move only how it signs in".to_owned()
	}
	fn merge_drops_data(&self) -> String {
		"Its data is deleted with it.".to_owned()
	}
	fn merge_no_data(&self) -> String {
		"It has no data here to bring.".to_owned()
	}
	/// What bringing its data does to one kind of thing, such as "Moves 12
	/// posts.".
	fn merge_data(&self, data: &MergeData) -> String {
		let what = format!("{} {}", data.count, data.label);

		match data.fate {
			MergeFate::Moves => format!("Moves {what}."),
			MergeFate::MovesUnlessDuplicate => {
				format!("Moves {what}, except what you already have.")
			}
			MergeFate::NewestStays => format!("Keeps the newer of the two {}.", data.label),
			MergeFate::Dropped => format!("Drops {what}, since yours stay."),
			MergeFate::AppDecides => format!("Combines {what} with yours."),
		}
	}
	fn merge_code_label(&self) -> String {
		"A code from the other account's authenticator app, or one of its backup codes".to_owned()
	}
	fn merge_use_passkey(&self) -> String {
		"Use its passkey".to_owned()
	}
	fn merge_accounts(&self) -> String {
		"Merge accounts".to_owned()
	}
	fn merge_needs_factor(&self) -> String {
		"Enter a code from the other account's authenticator app, or use its passkey.".to_owned()
	}
	fn merge_declined(&self) -> String {
		"The accounts stay apart.".to_owned()
	}
	fn merged(&self) -> String {
		"The accounts are merged.".to_owned()
	}

	// Wallets.
	fn wallets_title(&self) -> String {
		"Wallets".to_owned()
	}
	fn wallets_description(&self) -> String {
		"Link a Solana wallet to show it's yours. Your wallet signs a message for this site, and \
		 nothing is sent on-chain. Linked wallets stay private unless you show them."
			.to_owned()
	}
	fn wallet_public(&self, public: bool) -> String {
		if public { "Public" } else { "Private" }.to_owned()
	}
	fn wallet_can_sign_in(&self) -> String {
		"Can sign in".to_owned()
	}
	fn show_wallet(&self) -> String {
		"Show".to_owned()
	}
	fn hide_wallet(&self) -> String {
		"Hide".to_owned()
	}
	fn show_wallet_label(&self, wallet: &str, shown: bool) -> String {
		if shown {
			format!("Hide {wallet} from your profile")
		} else {
			format!("Show {wallet} on your profile")
		}
	}
	fn wallet_sign_in(&self, on: bool) -> String {
		if on {
			"Stop signing in"
		} else {
			"Sign in with it"
		}
		.to_owned()
	}

	fn wallet_sign_in_label(&self, wallet: &str, on: bool) -> String {
		if on {
			format!("Stop signing in with {wallet}")
		} else {
			format!("Sign in with {wallet}")
		}
	}
	fn unlink(&self) -> String {
		"Unlink".to_owned()
	}
	fn wallet_unlinked(&self, name: &str) -> String {
		format!("{name} is unlinked.")
	}
	fn unlink_label(&self, wallet: &str) -> String {
		format!("Unlink {wallet}")
	}
	fn link_wallet(&self, app: &str) -> String {
		format!("Link {app}")
	}
	fn waiting_for_wallet(&self) -> String {
		"Waiting for your wallet…".to_owned()
	}
	fn no_wallet_apps(&self) -> String {
		"Install a Solana wallet, such as Phantom or Solflare, to link one here.".to_owned()
	}
	fn wallets_unsupported(&self) -> String {
		"Linking a wallet works in the browser for now.".to_owned()
	}
	fn wallet_linked(&self, again: bool) -> String {
		if again {
			"That wallet was already linked."
		} else {
			"It's linked."
		}
		.to_owned()
	}

	// Password.
	fn password_title(&self) -> String {
		"Password".to_owned()
	}
	fn password_description(&self) -> String {
		"Sign in with your email address and a password, instead of a code.".to_owned()
	}
	fn password_on(&self) -> String {
		"Your password is set.".to_owned()
	}
	fn set_password(&self) -> String {
		"Set a password".to_owned()
	}
	fn change_password(&self) -> String {
		"Change password".to_owned()
	}
	fn remove_password(&self) -> String {
		"Remove password".to_owned()
	}
	/// The field's label, for a first password or a new one.
	fn password_label(&self, changing: bool) -> String {
		if changing { "New password" } else { "Password" }.to_owned()
	}
	/// What makes a good password, under the field.
	fn password_rules(&self, min_length: u32) -> String {
		format!(
			"Use at least {min_length} characters. A few unrelated words make a strong password \
			 that's easy to remember."
		)
	}
	fn password_missing(&self) -> String {
		"Enter a new password.".to_owned()
	}
	fn password_too_short(&self, min_length: u32) -> String {
		format!("Use at least {min_length} characters.")
	}
	fn password_too_long(&self, max_length: u32) -> String {
		format!("Use at most {max_length} characters.")
	}
	fn save(&self) -> String {
		"Save".to_owned()
	}
	/// After saving, for a first password or a new one.
	fn password_saved(&self, changed: bool) -> String {
		if changed {
			"Your password is changed, and your other devices are signed out."
		} else {
			"Your password is set."
		}
		.to_owned()
	}

	fn password_removed(&self) -> String {
		"Your password is removed.".to_owned()
	}

	// Passkeys.
	fn passkeys_title(&self) -> String {
		"Passkeys".to_owned()
	}
	fn passkeys_description(&self) -> String {
		"Sign in with your fingerprint, face, or screen lock. A passkey only works on this site, \
		 so it can't be phished."
			.to_owned()
	}
	fn no_passkeys(&self) -> String {
		"No passkeys yet.".to_owned()
	}
	fn add_passkey(&self) -> String {
		"Add a passkey".to_owned()
	}
	fn waiting_for_passkey(&self) -> String {
		"Waiting for your passkey…".to_owned()
	}
	/// When a passkey was added, and last used, such as "Created 4
	/// December 2026, last used 5 December 2026", each part kept whole.
	fn passkey_times(&self, created: &str, last_used: Option<&str>) -> String {
		let created = whole(&format!("Created {created}"));
		match last_used {
			Some(last_used) => format!("{created}, {}", whole(&format!("last used {last_used}"))),
			None => format!("{created}, {}", whole("not used yet")),
		}
	}
	/// Whether a passkey is synced, such as through a password manager.
	fn passkey_synced(&self, synced: bool) -> String {
		if synced {
			"Synced to your other devices"
		} else {
			"On one device"
		}
		.to_owned()
	}

	/// A passkey the password manager saved on its own, right after a
	/// password sign-in.
	fn passkey_saved_automatically(&self) -> String {
		"Saved by your password manager when you signed in with your password".to_owned()
	}
	fn rename(&self) -> String {
		"Rename".to_owned()
	}
	fn passkey_name_label(&self) -> String {
		"Passkey name".to_owned()
	}
	fn rename_passkey_label(&self, name: &str) -> String {
		format!("Rename {name}")
	}
	fn passkey_renamed(&self, name: &str) -> String {
		format!("It's called {name} now.")
	}
	fn passkey_removed(&self, name: &str) -> String {
		format!("{name} is removed.")
	}
	fn remove_passkey_label(&self, name: &str) -> String {
		format!("Remove {name}")
	}

	// Two-step verification.
	fn two_step_title(&self) -> String {
		"Two-step verification".to_owned()
	}
	fn two_step_description(&self) -> String {
		"A second step after your email or password, so a stolen password isn't enough.".to_owned()
	}
	fn authenticator_app(&self) -> String {
		"Authenticator app".to_owned()
	}
	fn authenticator_detail(&self) -> String {
		"Codes from an app such as 1Password, Google Authenticator, or Authy.".to_owned()
	}
	fn set_up_authenticator(&self) -> String {
		"Set up an authenticator app".to_owned()
	}
	fn scan_code(&self) -> String {
		"Scan this code with your authenticator app, or add an account in it and type the key \
		 below."
			.to_owned()
	}
	fn qr_code_label(&self) -> String {
		"QR code for your authenticator app".to_owned()
	}
	fn setup_key_label(&self) -> String {
		"Setup key".to_owned()
	}
	fn app_code_label(&self) -> String {
		"Code from the app".to_owned()
	}
	/// Said under the app's code field when the code it was given doesn't
	/// match: the app shows a new one every 30 seconds.
	fn app_code_wrong(&self) -> String {
		"That code didn't match. Enter the one the app shows now; if it keeps failing, check \
		 that your device's clock is right."
			.to_owned()
	}
	fn turn_on(&self) -> String {
		"Turn on".to_owned()
	}
	fn turn_off(&self) -> String {
		"Turn off".to_owned()
	}
	fn turn_off_authenticator_question(&self) -> String {
		"Turn it off? Signing in won't ask for a code from the app any more.".to_owned()
	}
	/// That the authenticator app went on (`true`) or off.
	fn authenticator_turned(&self, on: bool) -> String {
		if on {
			"The authenticator app is on.".to_owned()
		} else {
			"The authenticator app is off.".to_owned()
		}
	}
	fn turn_off_authenticator_label(&self) -> String {
		"Turn off the authenticator app".to_owned()
	}
	/// Marks the factor the second step of signing in starts with.
	fn default_badge(&self) -> String {
		"Default".to_owned()
	}
	fn make_default(&self) -> String {
		"Make default".to_owned()
	}
	/// What "Make default" does, for screen readers.
	fn make_default_label(&self, factor: Factor) -> String {
		match factor {
			Factor::Passkey => "Ask for a passkey first",
			Factor::Totp | Factor::RecoveryCode => "Ask for the authenticator app first",
		}
		.to_owned()
	}

	/// A passkey, as a second step, in two-step verification.
	fn passkey_factor(&self) -> String {
		"Passkey".to_owned()
	}
	/// Under "Passkey" in two-step verification.
	fn passkey_factor_detail(&self, passkeys: u32) -> String {
		match passkeys {
			1 => "Your passkey works as the second step too.".to_owned(),
			count => format!("Any of your {count} passkeys works as the second step too."),
		}
	}
	fn backup_codes(&self) -> String {
		"Backup codes".to_owned()
	}
	/// How many backup codes are left.
	fn backup_codes_left(&self, left: u32) -> String {
		match left {
			0 => "None left. Make new ones in case you lose your phone or passkey.".to_owned(),
			1 => "1 left. Each one works once.".to_owned(),
			left => format!("{left} left. Each one works once."),
		}
	}
	fn make_new_codes(&self) -> String {
		"Make new codes".to_owned()
	}
	fn make_new_codes_hint(&self) -> String {
		"Making new ones stops the old ones working.".to_owned()
	}
	fn save_codes(&self) -> String {
		"Save these backup codes somewhere safe, such as a password manager. Each one works once \
		 if you lose your phone or passkey. You won't see them again."
			.to_owned()
	}
	fn saved_codes(&self) -> String {
		"I've saved them".to_owned()
	}

	// Devices.
	fn devices_title(&self) -> String {
		"Active devices".to_owned()
	}
	fn devices_description(&self) -> String {
		"Where you're signed in. Sign out of any you don't recognise.".to_owned()
	}
	fn this_device(&self) -> String {
		"This device".to_owned()
	}
	/// A device's name, such as "Chrome 131 on macOS".
	fn device_name(&self, browser: &str, version: Option<&str>, os: &str) -> String {
		match version {
			Some(version) => format!("{browser} {version} on {os}"),
			None => format!("{browser} on {os}"),
		}
	}
	fn unknown_device(&self, kind: DeviceKind) -> String {
		match kind {
			DeviceKind::Phone => "A phone",
			DeviceKind::Tablet => "A tablet",
			DeviceKind::Desktop => "A computer",
			DeviceKind::App => "The app",
			DeviceKind::Unknown => "An unknown device",
		}
		.to_owned()
	}

	fn device_times(&self, signed_in: &str, last_used: &str) -> String {
		format!(
			"{}, {}",
			whole(&format!("Signed in {signed_in}")),
			whole(&format!("last used {last_used}"))
		)
	}
	fn sign_out_device(&self) -> String {
		"Sign out".to_owned()
	}
	fn sign_out_device_label(&self, device: &str) -> String {
		format!("Sign out {device}")
	}
	fn device_signed_out(&self, name: &str) -> String {
		format!("{name} is signed out.")
	}
	fn other_devices_signed_out(&self) -> String {
		"Every other device is signed out.".to_owned()
	}
	fn sign_out_others(&self) -> String {
		"Sign out of every other device".to_owned()
	}

	// Recent activity.
	fn activity_title(&self) -> String {
		"Recent activity".to_owned()
	}
	fn activity_description(&self) -> String {
		"Sign-ins and changes to your account, newest first.".to_owned()
	}
	fn no_activity(&self) -> String {
		"Nothing has happened yet.".to_owned()
	}
	fn older_activity(&self) -> String {
		"Show older activity".to_owned()
	}
	fn newest_activity(&self) -> String {
		"Back to the newest".to_owned()
	}
	/// What happened, such as "Signed in" or "Connected Acme".
	fn activity(&self, kind: EventKind, detail: Option<&str>) -> String {
		activity(kind, detail)
	}
	/// Beside something the app's support staff did, rather than the
	/// account's owner.
	fn by_operator(&self) -> String {
		"by support".to_owned()
	}
	/// Who did it, to an operator: one of them, or someone acting for the
	/// platform hosting the app, such as "LeptosKit Cloud: Ana Lima".
	fn by_named(&self, name: &str) -> String {
		format!("by {name}")
	}
	/// An activity entry's line under what happened: when, who did it if
	/// it wasn't the person, in which browser, and from where, such as
	/// "4 December 2026, 09:12 UTC, in Firefox 133 on macOS, from Lagos, NG
	/// (203.0.113.9)". Each part is kept whole, so a line breaks only
	/// between them.
	fn activity_detail(
		&self,
		when: &str,
		by: Option<&str>,
		browser: Option<&str>,
		from: Option<&str>,
	) -> String {
		[
			Some(whole(when)),
			by.map(whole),
			browser.map(|browser| whole(&format!("in {browser}"))),
			from.map(|from| whole(&format!("from {from}"))),
		]
		.into_iter()
		.flatten()
		.collect::<Vec<_>>()
		.join(", ")
	}

	// Delete account.
	fn delete_account_title(&self) -> String {
		"Delete account".to_owned()
	}
	fn delete_account_description(&self) -> String {
		"Deletes your account and everything in it, and signs out every device. This can't be \
		 undone."
			.to_owned()
	}
	fn delete_account(&self) -> String {
		"Delete account".to_owned()
	}
	/// What to type to confirm, compared without case.
	fn delete_account_phrase(&self) -> String {
		"delete my account".to_owned()
	}
	fn delete_account_prompt(&self, phrase: &str) -> String {
		format!("To confirm, type “{phrase}”.")
	}
	fn delete_account_confirm(&self) -> String {
		"Delete my account".to_owned()
	}

	// Confirming it's you.
	fn confirm_title(&self) -> String {
		"Confirm it's you".to_owned()
	}
	fn confirm_description(&self) -> String {
		"Before this change goes through, confirm it's you.".to_owned()
	}
	fn use_passkey(&self) -> String {
		"Use a passkey".to_owned()
	}
	/// Offers the codes when the second step, or "Confirm it's you", starts
	/// with a passkey.
	fn use_another_method(&self) -> String {
		"Use another method".to_owned()
	}
	fn step_up_code_label(&self) -> String {
		"Code from your authenticator app, or a backup code".to_owned()
	}
	/// Said under confirm-it's-you's code field when the code doesn't
	/// match: a backup code works once.
	fn step_up_code_wrong(&self) -> String {
		"That code didn't match. Enter the one your authenticator app shows now, or a backup \
		 code you haven't used."
			.to_owned()
	}
	fn sign_in_again(&self) -> String {
		"For your security, sign in again before you change this.".to_owned()
	}
	fn sign_out_to_sign_in_again(&self) -> String {
		"Sign out to sign in again".to_owned()
	}
	/// The button that signs in again the app's way, when it provides one
	/// ([`provide_sign_in_again`](crate::provide_sign_in_again)).
	fn sign_in_again_elsewhere(&self) -> String {
		"Sign in again".to_owned()
	}

	// Signing in.
	/// The sign-in screen's title, with the app's name when the
	/// [`Layout`](crate::Layout) has one.
	fn sign_in_title(&self, app: Option<&str>) -> String {
		match app {
			Some(app) => format!("Sign in to {app}"),
			None => "Sign in".to_owned(),
		}
	}
	fn sign_in_subtitle(&self) -> String {
		"Welcome back! Please sign in to continue.".to_owned()
	}
	fn checking_session(&self) -> String {
		"Checking whether you're signed in…".to_owned()
	}
	fn email_placeholder(&self) -> String {
		"you@example.com".to_owned()
	}
	fn email_hint(&self) -> String {
		"We'll email you a code. If you're new, this creates your account.".to_owned()
	}
	fn email_missing(&self) -> String {
		"Enter an email address, such as ada@example.com.".to_owned()
	}
	fn continue_button(&self) -> String {
		"Continue".to_owned()
	}
	fn sending_code(&self) -> String {
		"Sending a code…".to_owned()
	}
	/// A button's label while the server won't take another try.
	fn try_again_in(&self, seconds: u64) -> String {
		format!("Try again in {seconds} s")
	}
	/// Between the providers and the email field.
	fn or(&self) -> String {
		"or".to_owned()
	}
	fn continue_with(&self, provider: &str) -> String {
		format!("Continue with {provider}")
	}
	fn sign_in_with_passkey(&self) -> String {
		"Sign in with a passkey".to_owned()
	}
	fn sign_in_with_wallet(&self, app: &str) -> String {
		format!("Sign in with {app}")
	}
	fn check_email_title(&self) -> String {
		"Check your email".to_owned()
	}
	fn check_email(&self, email: &str) -> String {
		format!("We sent a code to {email}. It works for 10 minutes.")
	}
	/// Above the code a password asked for, on a device the account
	/// hasn't used.
	fn confirm_new_device(&self, email: &str) -> String {
		format!(
			"This device is new to your account, so we sent a code to {email} to confirm it's \
			 you."
		)
	}
	fn code_placeholder(&self) -> String {
		"ABCD-EFGH".to_owned()
	}
	fn code_missing(&self) -> String {
		"Enter the code from the email.".to_owned()
	}
	fn sign_in(&self) -> String {
		"Sign in".to_owned()
	}
	fn signing_in(&self) -> String {
		"Signing in…".to_owned()
	}
	fn send_new_code(&self) -> String {
		"Send a new code".to_owned()
	}
	/// On the sign-in screen, for an address at a domain with single
	/// sign-on.
	fn sso_found(&self, organization: &str, provider: &str) -> String {
		format!("{organization} signs you in with {provider}.")
	}
	fn use_another_address(&self) -> String {
		"Use a different address".to_owned()
	}
	fn second_step_title(&self) -> String {
		"Two-step verification".to_owned()
	}
	/// What the second step asks for, from the factors the account has.
	fn second_step_hint(&self, factors: &[Factor]) -> String {
		let app = factors.contains(&Factor::Totp);
		let backup = factors.contains(&Factor::RecoveryCode);
		let passkey = factors.contains(&Factor::Passkey);

		match (app, backup, passkey) {
			(true, true, _) => {
				"Enter the 6-digit code from your authenticator app. Lost your phone? Enter one \
				 of your backup codes instead."
			}
			(true, false, _) => "Enter the 6-digit code from your authenticator app.",
			(false, true, true) => "Use your passkey, or enter one of your backup codes.",
			(false, true, false) => "Enter one of your backup codes.",
			(false, false, _) => "Use your passkey.",
		}
		.to_owned()
	}

	fn app_code_missing(&self) -> String {
		"Enter the code from your authenticator app.".to_owned()
	}
	fn checking(&self) -> String {
		"Checking…".to_owned()
	}
	fn start_again(&self) -> String {
		"Start again".to_owned()
	}
	fn second_step_expired(&self) -> String {
		"That took too long. Enter your email address to start again.".to_owned()
	}
	fn signed_in(&self) -> String {
		"You're signed in.".to_owned()
	}
	fn sign_out(&self) -> String {
		"Sign out".to_owned()
	}
	fn signing_out(&self) -> String {
		"Signing out…".to_owned()
	}
	/// A provider's address belongs to an account the person didn't sign
	/// in with.
	fn email_in_use(&self) -> String {
		"An account with that email address already exists. Sign in to it with your email to \
		 connect this sign-in from its profile, or continue with a separate account."
			.to_owned()
	}
	fn sign_in_with_email(&self) -> String {
		"Sign in with my email".to_owned()
	}
	fn separate_account(&self) -> String {
		"Continue with a separate account".to_owned()
	}
	fn creating_account(&self) -> String {
		"Creating…".to_owned()
	}
	/// Signing in with a provider came back failed with the error code
	/// `code`.
	fn sign_in_failed(&self, code: &str) -> String {
		match code {
			"cancelled" | "access_denied" => "Signing in was cancelled.",
			"sign_in_expired" => "That took too long. Try again.",
			"disabled" => "This account is disabled.",
			"locked" => "This account is locked for a while after too many attempts.",
			"unknown_provider" => "That sign-in isn't set up.",
			"address_not_allowed" => "That account's email address can't be used here.",
			_ => "Signing in with that account didn't work. Try again.",
		}
		.to_owned()
	}

	/// Signing in with a passkey, or starting a provider's sign-in, failed.
	fn passkey_failed(&self, error: &ErrorResponse) -> String {
		match error.error.as_str() {
			"cancelled" => "No passkey was used.".to_owned(),
			"unsupported" => "This device can't use that yet. Use your email instead.".to_owned(),
			_ => self.error(error),
		}
	}
	/// Signing in with a wallet failed.
	fn wallet_failed(&self, error: &ErrorResponse) -> String {
		match error.error.as_str() {
			"cancelled" => "Nothing was signed.".to_owned(),
			"unknown_wallet" => "That wallet can't sign in here. Sign in another way, then let \
			                     it sign in from your profile."
				.to_owned(),
			"wallet_failed" => "That wallet's signature didn't work. Try again.".to_owned(),
			"no_wallet" => "That wallet isn't available here anymore.".to_owned(),
			_ => self.passkey_failed(error),
		}
	}
	fn sign_in_with_password(&self) -> String {
		"Sign in with a password".to_owned()
	}
	fn email_code_instead(&self) -> String {
		"Email me a code instead".to_owned()
	}
	fn forgot_password(&self) -> String {
		"Forgot your password?".to_owned()
	}
	fn enter_password(&self) -> String {
		"Enter your password.".to_owned()
	}
	fn reset_password_title(&self) -> String {
		"Reset your password".to_owned()
	}
	fn reset_code_sent(&self, email: &str) -> String {
		format!("We sent a code to {email}. Enter it with a new password.")
	}
	fn save_and_sign_in(&self) -> String {
		"Save and sign in".to_owned()
	}
	fn saving(&self) -> String {
		"Saving…".to_owned()
	}
	fn back_to_sign_in(&self) -> String {
		"Back to signing in".to_owned()
	}
	/// A badge on the way this device signed in last.
	fn last_used(&self) -> String {
		"Last used".to_owned()
	}
	/// A link under the card.
	fn footer_link(&self, link: FooterLink) -> String {
		match link {
			FooterLink::Help => "Help",
			FooterLink::Privacy => "Privacy",
			FooterLink::Terms => "Terms",
		}
		.to_owned()
	}

	// The user button.
	/// What the button that opens the account menu is called to a screen
	/// reader, and the menu itself.
	fn account_menu(&self) -> String {
		"Account menu".to_owned()
	}
	fn manage_account(&self) -> String {
		"Manage account".to_owned()
	}
	fn close(&self) -> String {
		"Close".to_owned()
	}

	// The organization switcher.
	/// What the button that opens the organization menu is called to a
	/// screen reader, and the menu itself.
	fn organization_menu(&self) -> String {
		"Organization menu".to_owned()
	}
	/// Working in no organization: the person's own things.
	fn personal_account(&self) -> String {
		"Personal account".to_owned()
	}
	/// The switcher's button when the app has no personal account and none
	/// is chosen yet.
	fn choose_organization(&self) -> String {
		"Choose an organization".to_owned()
	}
	/// A role's name, such as "Admin" for `admin`. The app's own roles are
	/// shown as they're named, with a capital.
	fn organization_role(&self, role: &str) -> String {
		sentence(&role.replace(['_', '-'], " "))
			.trim_end_matches('.')
			.to_owned()
	}
	fn create_organization(&self) -> String {
		"Create organization".to_owned()
	}
	fn create_organization_description(&self) -> String {
		"A place to work together. You'll be its owner, and can invite others.".to_owned()
	}
	fn organization_name_label(&self) -> String {
		"Name".to_owned()
	}
	fn organization_slug_label(&self) -> String {
		"Short name".to_owned()
	}
	/// What's wrong with `slug`, typed as an organization's new short name,
	/// said under its field before it's sent; `None` when it's one. An app
	/// whose own rule is narrower than auth's says its rule here.
	fn organization_slug_problem(&self, slug: &str) -> Option<String> {
		let shaped = (2..=48).contains(&slug.len())
			&& slug
				.chars()
				.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
			&& !slug.starts_with('-')
			&& !slug.ends_with('-')
			&& !slug.contains("--");
		(!shaped).then(|| {
			"Use 2 to 48 lowercase letters, digits and single dashes, starting and ending with a \
			 letter or digit, such as acme-labs."
				.to_owned()
		})
	}
	fn organization_slug_hint(&self) -> String {
		"Lowercase letters, digits and dashes, used in links. Leave it empty to make one from \
		 the name."
			.to_owned()
	}
	fn create(&self) -> String {
		"Create".to_owned()
	}
	fn manage_organization(&self) -> String {
		"Manage organization".to_owned()
	}
	/// Invitations waiting for the person, in the organization menu.
	fn my_invitations_title(&self) -> String {
		"Invitations".to_owned()
	}
	/// An invitation in the menu: the organization and the role it gives.
	fn invited_as(&self, role: &str) -> String {
		format!("As {}", article_with(&self.organization_role(role)))
	}
	fn join(&self) -> String {
		"Join".to_owned()
	}
	/// Organizations the person may join, or ask to, by their address at a
	/// domain it verified, in the organization menu.
	fn suggestions_title(&self) -> String {
		"Suggestions".to_owned()
	}
	/// Why an organization is suggested: the domain of the person's
	/// address.
	fn suggested_for(&self, domain: &str) -> String {
		format!("For people at {domain}")
	}
	fn request_to_join(&self) -> String {
		"Request to join".to_owned()
	}
	/// A suggestion the person asked to join, waiting for an answer.
	fn requested_badge(&self) -> String {
		"Requested".to_owned()
	}
	/// What asking to join did.
	fn join_requested(&self, organization: &str) -> String {
		format!("You asked to join {organization}. Someone there will answer.")
	}
	/// Under an organization in the menu, when the session's sign-in isn't
	/// the one its policy asks for.
	fn organization_need(&self, need: &OrganizationNeed) -> String {
		match need {
			OrganizationNeed::SingleSignOn { name, .. } => format!("Sign in with {name} to switch"),
			OrganizationNeed::SecondStep { enrolled: true } => {
				"Confirm it's you to switch".to_owned()
			}
			OrganizationNeed::SecondStep { enrolled: false } => {
				"Asks for two-step verification".to_owned()
			}
			OrganizationNeed::SignInAgain { .. } => "Sign in again to switch".to_owned(),
			_ => "Asks for another sign-in".to_owned(),
		}
	}
	/// What `organization` asks of the session before it works there, in
	/// the dialog that asks for it, or said when it can't be given here.
	fn organization_asks(&self, organization: &str, need: &OrganizationNeed) -> String {
		match need {
			OrganizationNeed::SingleSignOn { name, .. } => {
				format!("{organization} asks you to sign in with {name}.")
			}
			OrganizationNeed::SecondStep { enrolled: true } => format!(
				"{organization} asks for two-step verification. Confirm it's you to work in it."
			),
			OrganizationNeed::SecondStep { enrolled: false } => format!(
				"{organization} asks for two-step verification. Set it up in your account, then \
				 switch to it."
			),
			OrganizationNeed::SignInAgain { hours: 1 } => {
				format!("{organization} asks you to sign in again every hour.")
			}
			OrganizationNeed::SignInAgain { hours } => {
				format!("{organization} asks you to sign in again every {hours} hours.")
			}
			_ => format!("{organization} asks you to sign in another way."),
		}
	}
	/// Joining went through, but the session doesn't work in the
	/// organization until it does what the organization asks.
	fn joined_but(&self, organization: &str, need: &OrganizationNeed) -> String {
		format!(
			"You joined {organization}. {}",
			self.organization_asks(organization, need)
		)
	}

	// The organization page.
	fn organization_title(&self) -> String {
		"Organization".to_owned()
	}
	fn general_page(&self) -> String {
		"General".to_owned()
	}
	fn members_page(&self) -> String {
		"Members".to_owned()
	}
	/// The organization page while the session works in none.
	fn no_organization(&self) -> String {
		"Choose an organization to manage it.".to_owned()
	}
	fn organization_profile_title(&self) -> String {
		"Organization profile".to_owned()
	}
	fn organization_profile_description(&self) -> String {
		"Its name, short name and logo, which everyone in it sees.".to_owned()
	}
	fn organization_logo_label(&self) -> String {
		"Logo".to_owned()
	}
	fn organization_logo_hint(&self) -> String {
		"The https address of a square picture. Leave it empty to show its initials.".to_owned()
	}
	fn organization_saved(&self) -> String {
		"Saved.".to_owned()
	}
	fn leave_organization_title(&self) -> String {
		"Leave organization".to_owned()
	}
	fn leave_organization_description(&self, organization: &str) -> String {
		format!("You'll lose access to {organization} until someone invites you again.")
	}
	/// In place of Leave, for its only owner, whom the server won't let go.
	fn leave_organization_only_owner(&self) -> String {
		"You're its only owner: make someone else an owner in Members first, or delete it."
			.to_owned()
	}
	fn leave_organization(&self) -> String {
		"Leave organization".to_owned()
	}
	fn leave_organization_confirm(&self, organization: &str) -> String {
		format!("Leave {organization}")
	}
	fn delete_organization_title(&self) -> String {
		"Delete organization".to_owned()
	}
	fn delete_organization_description(&self) -> String {
		"Deletes the organization, with its members and invitations. This can't be undone."
			.to_owned()
	}
	fn delete_organization(&self) -> String {
		"Delete organization".to_owned()
	}
	/// What to type to delete an organization: its name.
	fn delete_organization_prompt(&self, organization: &str) -> String {
		format!("To confirm, type “{organization}”.")
	}
	fn delete_organization_confirm(&self) -> String {
		"Delete this organization".to_owned()
	}
	fn members_title(&self) -> String {
		"Members".to_owned()
	}
	fn members_description(&self) -> String {
		"Who's in the organization, and what their role lets them do.".to_owned()
	}
	/// The signed-in person, in the members list.
	fn you_badge(&self) -> String {
		"You".to_owned()
	}
	/// A member whose account has no address left.
	fn member_without_email(&self) -> String {
		"No email address".to_owned()
	}
	fn joined_on(&self, date: &str) -> String {
		format!("Joined {date}")
	}
	/// The button that opens a member's role menu.
	fn role_of(&self, who: &str) -> String {
		format!("Role of {who}")
	}
	fn remove_member_label(&self, who: &str) -> String {
		format!("Remove {who}")
	}
	fn invite_title(&self) -> String {
		"Invite members".to_owned()
	}
	fn invite_description(&self) -> String {
		"They'll get an email with a link to join, which works for a few days.".to_owned()
	}
	fn role_label(&self) -> String {
		"Role".to_owned()
	}
	fn send_invitation(&self) -> String {
		"Send invitation".to_owned()
	}
	fn invitation_sent(&self, email: &str) -> String {
		format!("Invitation sent to {email}.")
	}
	/// Said once a member's role changes; `role` is worded by
	/// [`Messages::organization_role`].
	fn member_role_changed(&self, who: &str, role: &str) -> String {
		format!("{who}'s role is {role} now.")
	}
	fn member_removed(&self, who: &str) -> String {
		format!("{who} is no longer a member.")
	}
	fn request_accepted(&self, who: &str) -> String {
		format!("{who} is a member now.")
	}
	fn request_declined(&self, who: &str) -> String {
		format!("You declined {who}'s request to join.")
	}
	fn invitation_revoked(&self, email: &str) -> String {
		format!("The invitation to {email} is revoked: its link no longer works.")
	}
	fn pending_invitations_title(&self) -> String {
		"Pending invitations".to_owned()
	}
	fn pending_invitations_description(&self) -> String {
		"Invitations no one has answered yet.".to_owned()
	}
	fn no_pending_invitations(&self) -> String {
		"No invitations are waiting.".to_owned()
	}
	/// An invitation's role and when its link stops working.
	fn invitation_detail(&self, role: &str, expires: &str) -> String {
		format!(
			"{}, {}",
			whole(&self.organization_role(role)),
			whole(&format!("expires {expires}"))
		)
	}
	fn revoke(&self) -> String {
		"Revoke".to_owned()
	}
	fn revoke_invitation_label(&self, email: &str) -> String {
		format!("Revoke the invitation to {email}")
	}
	fn requests_title(&self) -> String {
		"Requests".to_owned()
	}
	fn requests_description(&self) -> String {
		"People at your verified domains who asked to join. Accepting gives them the default role."
			.to_owned()
	}
	/// When someone asked to join.
	fn requested_on(&self, date: &str) -> String {
		format!("Asked {date}")
	}
	fn accept(&self) -> String {
		"Accept".to_owned()
	}
	fn accept_request_label(&self, who: &str) -> String {
		format!("Accept the request from {who}")
	}
	fn decline_request_label(&self, who: &str) -> String {
		format!("Decline the request from {who}")
	}

	// An organization's verified domains, on its General page.
	fn domains_title(&self) -> String {
		"Verified domains".to_owned()
	}
	fn domains_description(&self) -> String {
		"People with a confirmed address at these domains can join, or ask to, without an \
		 invitation. Verify each one with an address there or a DNS record."
			.to_owned()
	}
	fn no_domains(&self) -> String {
		"No domains yet.".to_owned()
	}
	fn verified_badge(&self) -> String {
		"Verified".to_owned()
	}
	fn unverified_badge(&self) -> String {
		"Unverified".to_owned()
	}
	/// A domain someone proved they get mail at.
	fn domain_verified_by_email(&self, date: &str) -> String {
		format!("Verified by email on {date}")
	}
	/// A domain a DNS record proved the organization controls.
	fn domain_verified_by_dns(&self, date: &str) -> String {
		format!("Verified by DNS on {date}")
	}
	/// A domain another organization proved by DNS, whose settings win.
	fn domain_owned_elsewhere(&self) -> String {
		"Another organization verified this domain by DNS, so its setting applies until you \
		 verify it by DNS too."
			.to_owned()
	}
	/// How people with an address at a domain join, as its menu shows it.
	fn enrollment(&self, enrollment: DomainEnrollment) -> String {
		match enrollment {
			DomainEnrollment::Manual => "Invitation only",
			DomainEnrollment::AutomaticInvitation => "Anyone there can join",
			DomainEnrollment::AutomaticSuggestion => "Anyone there can ask to join",
		}
		.to_owned()
	}

	/// The button that opens a domain's enrollment menu.
	fn enrollment_of(&self, domain: &str) -> String {
		format!("How people at {domain} join")
	}
	fn add_domain(&self) -> String {
		"Add domain".to_owned()
	}
	fn domain_label(&self) -> String {
		"Domain".to_owned()
	}
	fn domain_hint(&self) -> String {
		"Your organization's email domain, such as acme.com. Public ones like gmail.com can't \
		 be added."
			.to_owned()
	}
	fn add(&self) -> String {
		"Add".to_owned()
	}
	fn verify(&self) -> String {
		"Verify".to_owned()
	}
	fn verify_by_dns(&self) -> String {
		"Verify by DNS".to_owned()
	}
	fn verify_domain_label(&self, domain: &str) -> String {
		format!("Verify {domain}")
	}
	fn remove_domain_label(&self, domain: &str) -> String {
		format!("Remove {domain}")
	}
	/// The first way to verify a domain: a code at an address there.
	fn domain_email_hint(&self, domain: &str) -> String {
		format!("Get a code at an address at {domain}.")
	}
	fn domain_code_sent(&self, email: &str) -> String {
		format!("We sent a code to {email}. Enter it to verify the domain.")
	}
	/// The other way: a DNS record. `verified` when an address there
	/// verified it already, and DNS would make its setting win.
	fn domain_dns_hint(&self, domain: &str, verified: bool) -> String {
		if verified {
			format!(
				"Add this TXT record to {domain}'s DNS, then check it. Verifying by DNS has \
				 your setting win over any other organization's."
			)
		} else {
			format!(
				"Or add this TXT record to {domain}'s DNS, then check it. It can take a few \
				 minutes to show."
			)
		}
	}
	fn dns_record_type(&self) -> String {
		"Type".to_owned()
	}
	fn dns_record_name(&self) -> String {
		"Name".to_owned()
	}
	fn dns_record_value(&self) -> String {
		"Value".to_owned()
	}
	fn check_dns_record(&self) -> String {
		"Check DNS record".to_owned()
	}
	fn domain_verified(&self, domain: &str) -> String {
		format!("{domain} is verified.")
	}
	fn domain_removed(&self, domain: &str) -> String {
		format!("{domain} is removed: people there join only by invitation now.")
	}
	/// Said once a domain's enrollment changes; `how` is worded by
	/// [`Messages::enrollment`].
	fn enrollment_changed(&self, domain: &str, how: &str) -> String {
		format!("People at {domain}: {}.", how.to_lowercase())
	}

	// An organization's single sign-on.
	fn sso_title(&self) -> String {
		"Single sign-on".to_owned()
	}
	fn sso_description(&self) -> String {
		"People at your verified domains sign in with your company's identity provider, such as \
		 Okta, Microsoft Entra ID, or Google Workspace, and join the organization the first time."
			.to_owned()
	}
	/// Said while the organization has no domain verified by DNS.
	fn sso_needs_domain(&self) -> String {
		"It signs in only people at domains verified by DNS: verify one above first.".to_owned()
	}
	fn sso_redirect_uri(&self) -> String {
		"Redirect URI".to_owned()
	}
	fn sso_redirect_uri_hint(&self) -> String {
		"Register this as the sign-in redirect URI of the app you create at your identity \
		 provider, then enter what it gives you here."
			.to_owned()
	}
	fn sso_set_up(&self) -> String {
		"Set up single sign-on".to_owned()
	}
	fn sso_on_badge(&self) -> String {
		"On".to_owned()
	}
	fn sso_off_badge(&self) -> String {
		"Off".to_owned()
	}
	fn sso_client_id(&self, client_id: &str) -> String {
		format!("Client ID {client_id}")
	}
	fn sso_trusts_provider_mfa(&self) -> String {
		"The provider's two-step verification counts".to_owned()
	}
	fn sso_asks_own_second_step(&self) -> String {
		"People's own two-step verification is asked for too".to_owned()
	}
	/// The domains it signs people in for, joined with commas.
	fn sso_domains(&self, domains: &str) -> String {
		format!("For {domains}")
	}
	fn sso_turn_on(&self) -> String {
		"Turn on".to_owned()
	}
	fn sso_turn_off(&self) -> String {
		"Turn off".to_owned()
	}
	/// What a screen reader says for "Turn on" or "Turn off".
	fn sso_turn_label(&self, on: bool) -> String {
		if on {
			"Turn on single sign-on".to_owned()
		} else {
			"Turn off single sign-on".to_owned()
		}
	}
	fn sso_edit(&self) -> String {
		"Edit".to_owned()
	}
	/// What a screen reader says for "Edit".
	fn sso_edit_label(&self) -> String {
		"Edit single sign-on".to_owned()
	}
	/// What a screen reader says for "Save" in the form.
	fn sso_save_label(&self) -> String {
		"Save single sign-on".to_owned()
	}
	/// What removing it does, said before it's confirmed.
	fn sso_remove_warning(&self) -> String {
		"People at your domains sign in another way after this, such as an emailed code.".to_owned()
	}
	fn sso_remove_confirm(&self) -> String {
		"Remove single sign-on".to_owned()
	}
	fn sso_name(&self) -> String {
		"Provider name".to_owned()
	}
	fn sso_issuer(&self) -> String {
		"Issuer URL".to_owned()
	}
	fn sso_client_id_label(&self) -> String {
		"Client ID".to_owned()
	}
	fn sso_client_secret(&self) -> String {
		"Client secret".to_owned()
	}
	/// Under the secret: whether leaving it empty keeps one already saved.
	fn sso_client_secret_hint(&self, saved: bool) -> String {
		if saved {
			"Leave it empty to keep the secret saved.".to_owned()
		} else {
			"Leave it empty for a public client, which PKCE protects.".to_owned()
		}
	}
	fn sso_second_step_label(&self) -> String {
		"Two-step verification".to_owned()
	}
	/// Whether the provider's own second step counts, or people's own is
	/// asked for too.
	fn sso_second_step(&self, trust_provider: bool) -> String {
		if trust_provider {
			"Trust the provider's".to_owned()
		} else {
			"Ask for their own too".to_owned()
		}
	}
	fn sso_second_step_hint(&self) -> String {
		"The provider's counts only when its sign-in says it asked for a second factor.".to_owned()
	}
	fn sso_protocol_label(&self) -> String {
		"Protocol".to_owned()
	}
	fn sso_protocol(&self, protocol: SsoProtocol) -> String {
		match protocol {
			SsoProtocol::Oidc => "OpenID Connect".to_owned(),
			SsoProtocol::Saml => "SAML".to_owned(),
		}
	}
	/// The app's entity ID, to enter at a SAML identity provider.
	fn sso_entity_id(&self) -> String {
		"Entity ID (audience)".to_owned()
	}
	/// Where a SAML identity provider posts its response, to enter there.
	fn sso_acs_url(&self) -> String {
		"ACS URL (reply URL)".to_owned()
	}
	fn sso_saml_hint(&self) -> String {
		"Enter these in the SAML app you create at your identity provider. One that reads \
		 metadata can take them from the entity ID, which is where the app's metadata is."
			.to_owned()
	}
	fn sso_metadata(&self) -> String {
		"Identity provider metadata".to_owned()
	}
	fn sso_metadata_hint(&self) -> String {
		"Its metadata URL, or the XML itself. Filled in, it sets the four fields below.".to_owned()
	}
	/// A SAML identity provider's entity ID, which names it as the issuer
	/// of its responses.
	fn sso_saml_issuer(&self) -> String {
		"Identity provider issuer (entity ID)".to_owned()
	}
	/// Where a SAML identity provider takes sign-in requests.
	fn sso_saml_url(&self) -> String {
		"Identity provider SSO URL".to_owned()
	}
	/// How a SAML identity provider takes sign-in requests.
	fn sso_binding_label(&self) -> String {
		"Sign-in requests".to_owned()
	}
	fn sso_binding(&self, binding: SamlBinding) -> String {
		match binding {
			SamlBinding::Redirect => "By redirect".to_owned(),
			SamlBinding::Post => "By form post (HTTP POST)".to_owned(),
		}
	}
	fn sso_binding_hint(&self) -> String {
		"Every identity provider takes them by redirect. Choose form post only for one whose \
		 metadata offers nothing else."
			.to_owned()
	}
	/// In a SAML connection's details, when its requests go by form post.
	fn sso_requests_posted(&self) -> String {
		"Sign-in requests go by form post".to_owned()
	}
	fn sso_certificates(&self) -> String {
		"Signing certificate".to_owned()
	}
	/// Under the certificate: whether leaving it empty keeps those already
	/// saved.
	fn sso_certificates_hint(&self, saved: bool) -> String {
		if saved {
			"Leave it empty to keep the certificates saved. When the provider changes keys, \
			 give its old and new certificates together."
				.to_owned()
		} else {
			"Paste it as PEM, from the provider's setup page. When it changes keys, give its \
			 old and new certificates together."
				.to_owned()
		}
	}
	/// A certificate a SAML identity provider signs with: its subject,
	/// SHA-256 fingerprint, and [`Messages::sso_certificate_expiry`].
	fn sso_certificate(&self, subject: &str, sha256: &str, expiry: &str) -> String {
		format!("{subject}, SHA-256 {sha256}. {expiry}")
	}
	/// When a certificate expires, on `date`, and whether it has or soon
	/// will.
	fn sso_certificate_expiry(&self, date: &str, expired: bool, soon: bool) -> String {
		if expired {
			format!("Expired {date}: add the provider's new certificate.")
		} else if soon {
			format!("Expires {date}: add the provider's next certificate soon.")
		} else {
			format!("Expires {date}.")
		}
	}
	fn sso_saved(&self) -> String {
		"Single sign-on is saved.".to_owned()
	}
	fn sso_turned_on(&self) -> String {
		"Single sign-on is on.".to_owned()
	}
	fn sso_turned_off(&self) -> String {
		"Single sign-on is off.".to_owned()
	}
	fn sso_removed(&self) -> String {
		"Single sign-on is removed.".to_owned()
	}
	fn sso_test(&self) -> String {
		"Test".to_owned()
	}
	/// What a screen reader says for "Test".
	fn sso_test_label(&self) -> String {
		"Test single sign-on".to_owned()
	}
	/// Before it's been tested, while it's off.
	fn sso_test_first(&self, provider: &str) -> String {
		format!(
			"Test it before you turn it on: you'll sign in at {provider}, as anyone, and come back \
			 here. No one is signed in to this app, and it stays off."
		)
	}
	/// The last test worked: the provider vouched for `email`, if it said
	/// one.
	fn sso_test_worked(&self, date: &str, email: Option<&str>) -> String {
		match email {
			Some(email) => format!("Tested {date}: it worked, and signed in {email}."),
			None => format!("Tested {date}: it worked."),
		}
	}
	/// The last test failed, for `why`, as the server says it.
	fn sso_test_failed(&self, date: &str, why: &str) -> String {
		format!("Tested {date}: it didn't work, because {why}.")
	}
	/// The address the last test signed in isn't at a verified domain.
	fn sso_test_unverified(&self, domain: &str) -> String {
		format!(
			"{domain} isn't a domain this organization verified, so addresses there don't sign \
			 in through it."
		)
	}
	/// The provider said it asked for a second factor in the last test.
	fn sso_test_mfa(&self) -> String {
		"The provider asked for a second factor.".to_owned()
	}
	/// The claims, or SAML attributes, the provider sent, joined with
	/// commas.
	fn sso_test_claims(&self, claims: &str) -> String {
		format!("It sent {claims}.")
	}

	// How an organization's members sign in, on its General page.
	fn policy_title(&self) -> String {
		"Sign-in policy".to_owned()
	}
	fn policy_description(&self) -> String {
		"How members must have signed in to work in the organization. Someone who signed in \
		 another way stays a member, and is asked for what's missing when they switch to it."
			.to_owned()
	}
	fn policy_sso_label(&self) -> String {
		"Sign in through".to_owned()
	}
	/// Whether members must sign in through `provider`.
	fn policy_sso(&self, required: bool, provider: &str) -> String {
		if required {
			format!("{provider} only")
		} else {
			"Any way the app offers".to_owned()
		}
	}
	fn policy_sso_hint(&self) -> String {
		"Owners can still come in another way with two-step verification, so an identity provider \
		 that breaks can't lock everyone out."
			.to_owned()
	}
	/// Under the choice while single sign-on is off.
	fn policy_sso_off(&self) -> String {
		"Single sign-on is off, so this asks nothing until it's on again.".to_owned()
	}
	fn policy_second_step_label(&self) -> String {
		"Members' two-step verification".to_owned()
	}
	/// Whether members must have used a second step.
	fn policy_second_step(&self, required: bool) -> String {
		if required {
			"Required".to_owned()
		} else {
			"Optional".to_owned()
		}
	}
	fn policy_second_step_hint(&self) -> String {
		"A second step at the identity provider counts when single sign-on trusts it.".to_owned()
	}
	fn policy_hours_label(&self) -> String {
		"Sign in again".to_owned()
	}
	/// How often members sign in again, in hours, or `None` for as long as
	/// a session lasts.
	fn policy_hours(&self, hours: Option<u32>) -> String {
		match hours {
			None => "Not asked".to_owned(),
			Some(1) => "Every hour".to_owned(),
			Some(24) => "Every day".to_owned(),
			Some(168) => "Every week".to_owned(),

			Some(hours) if hours % 24 == 0 => format!("Every {} days", hours / 24),
			Some(hours) => format!("Every {hours} hours"),
		}
	}
	fn policy_hours_hint(&self) -> String {
		"Counted from when they last signed in.".to_owned()
	}
	fn policy_saved(&self) -> String {
		"Sign-in policy saved.".to_owned()
	}

	// An organization's directory sync.
	fn directory_title(&self) -> String {
		"Directory sync".to_owned()
	}
	fn directory_description(&self) -> String {
		"Your identity provider, such as Okta or Microsoft Entra ID, adds people at your verified \
		 domains over SCIM, keeps their details up to date, and turns them away when they leave."
			.to_owned()
	}
	/// Said while the organization has no domain verified by DNS.
	fn directory_needs_domain(&self) -> String {
		"It adds only people at domains verified by DNS: verify one above first.".to_owned()
	}
	fn directory_base_url(&self) -> String {
		"SCIM base URL".to_owned()
	}
	fn directory_base_url_hint(&self) -> String {
		"Enter this at your identity provider, which may call it the tenant URL, with a token \
		 from here."
			.to_owned()
	}
	fn directory_set_up(&self) -> String {
		"Make a token".to_owned()
	}
	/// Said over the token just made.
	fn directory_token_once(&self) -> String {
		"Copy the token now: it won't be shown again. Enter it at your identity provider as the \
		 bearer or API token."
			.to_owned()
	}
	fn directory_token_label(&self) -> String {
		"Token".to_owned()
	}
	/// The heading of the directory's row.
	fn directory_token_title(&self) -> String {
		"SCIM token".to_owned()
	}
	/// The token's last characters, and the date it was made.
	fn directory_token(&self, hint: &str, made: &str) -> String {
		format!(
			"{}, {}",
			whole(&format!("Ends in {hint}")),
			whole(&format!("made {made}"))
		)
	}
	/// When the identity provider last called, or that it hasn't yet.
	fn directory_last_synced(&self, at: Option<&str>) -> String {
		match at {
			Some(at) => format!("Last synced {at}"),
			None => "Not synced yet".to_owned(),
		}
	}
	/// How many people it keeps, and how many of them are active.
	fn directory_people(&self, people: u64, active: u64) -> String {
		match people {
			0 => "No one synced yet".to_owned(),
			1 => format!("1 person, {active} active"),
			people => format!("{people} people, {active} active"),
		}
	}
	fn directory_new_token(&self) -> String {
		"New token".to_owned()
	}
	/// What a screen reader says for "New token".
	fn directory_new_token_label(&self) -> String {
		"Make a new SCIM token".to_owned()
	}
	/// What a new token does, said before it's made.
	fn directory_new_token_warning(&self) -> String {
		"The token your identity provider has now stops working as soon as there's a new one: \
		 enter the new one there."
			.to_owned()
	}
	fn directory_turn_off(&self) -> String {
		"Turn off".to_owned()
	}
	/// What a screen reader says for "Turn off", and the button that's sure.
	fn directory_turn_off_label(&self) -> String {
		"Turn off directory sync".to_owned()
	}
	/// What turning it off does, said before it's confirmed.
	fn directory_turn_off_warning(&self) -> String {
		"Your identity provider can't add or remove anyone after this. Those it added keep their \
		 accounts and their place here."
			.to_owned()
	}
	fn directory_turned_off(&self) -> String {
		"Directory sync is off.".to_owned()
	}

	// An organization's setup link, for its IT admin.
	fn setup_link_title(&self) -> String {
		"IT admin setup".to_owned()
	}
	fn setup_link_description(&self) -> String {
		"Send your IT admin a link to set up what you choose here without joining. It works for \
		 7 days, until they say they're done, or until you end it."
			.to_owned()
	}
	/// The domains, single sign-on, or directory sync, as one thing to
	/// choose.
	fn setup_part(&self, part: SetupPart) -> String {
		match part {
			SetupPart::Domains => "Domains",
			SetupPart::Sso => "Single sign-on",
			SetupPart::Directory => "Directory sync",
		}
		.to_owned()
	}

	/// What choosing a part lets the IT admin do.
	fn setup_part_detail(&self, part: SetupPart) -> String {
		match part {
			SetupPart::Domains => {
				"Add and verify domains. Only members remove them or choose who joins."
			}
			SetupPart::Sso => "Set up sign-in through your identity provider.",
			SetupPart::Directory => "Connect your identity provider's directory over SCIM.",
		}
		.to_owned()
	}

	/// What a link sets up, in a sentence, such as "single sign-on and
	/// directory sync".
	fn setup_parts(&self, parts: SetupParts) -> String {
		let named: Vec<&str> = [
			(parts.domains, "domains"),
			(parts.sso, "single sign-on"),
			(parts.directory, "directory sync"),
		]
		.into_iter()
		.filter_map(|(wanted, name)| wanted.then_some(name))
		.collect();

		match named.as_slice() {
			[] => String::new(),
			[one] => (*one).to_owned(),
			[rest @ .., last] => format!("{} and {last}", rest.join(", ")),
		}
	}
	fn setup_link_email(&self) -> String {
		"IT admin's email (optional)".to_owned()
	}
	fn setup_link_email_hint(&self) -> String {
		"We'll email them the link, and only someone with this address can open it. Without one, \
		 whoever opens the link first may use it."
			.to_owned()
	}
	fn setup_link_make(&self) -> String {
		"Make a link".to_owned()
	}
	/// Said above the link just made, `emailed` to this address or not.
	fn setup_link_once(&self, emailed: Option<&str>) -> String {
		match emailed {
			Some(address) => {
				format!("We emailed this link to {address}. You'll only see it here this once.")
			}
			None => {
				"Send this link to your IT admin. You'll only see it here this once.".to_owned()
			}
		}
	}
	fn setup_link_label(&self) -> String {
		"Setup link".to_owned()
	}
	/// The badge of a link someone opened.
	fn setup_link_opened_badge(&self) -> String {
		"Opened".to_owned()
	}
	/// Who a link is for, while no one has opened it.
	fn setup_link_for(&self, email: Option<&str>) -> String {
		match email {
			Some(email) => format!("For {email}, who hasn't opened it yet"),
			None => "For whoever opens it first".to_owned(),
		}
	}
	/// Who opened a link, and when.
	fn setup_link_opened(&self, by: Option<&str>, at: &str) -> String {
		match by {
			Some(by) => format!("Opened by {by} on {at}"),
			None => format!("Opened on {at}"),
		}
	}
	/// What a link sets up, and until when.
	fn setup_link_covers(&self, parts: &str, until: &str) -> String {
		format!(
			"Sets up {parts}; {}",
			whole(&format!("works until {until}"))
		)
	}
	fn setup_link_end(&self) -> String {
		"End".to_owned()
	}
	/// What a screen reader says for "End".
	fn setup_link_end_label(&self) -> String {
		"End the setup link".to_owned()
	}
	fn setup_link_ended(&self) -> String {
		"The setup link has ended.".to_owned()
	}

	// The page a setup link opens, for the IT admin.
	/// The setup page's title, once it knows the organization.
	fn setup_title(&self, organization: Option<&str>) -> String {
		match organization {
			Some(organization) => format!("Set up {organization}"),
			None => "Set up an organization".to_owned(),
		}
	}
	/// Who asked the IT admin, to set up what.
	fn setup_invited(&self, invited_by: Option<&str>, organization: &str, parts: &str) -> String {
		match invited_by {
			Some(who) => format!("{who} asked you to set up {parts} for {organization}."),
			None => format!("You're asked to set up {parts} for {organization}."),
		}
	}
	/// What opening the link does, and doesn't.
	fn setup_not_joining(&self, organization: &str, until: &str) -> String {
		format!(
			"You won't join {organization}: you'll set up only what the link covers, until {until} \
			 or until you say you're done."
		)
	}
	/// Said to someone signed out, with the address the link is for.
	fn setup_sign_in(&self, email: Option<&str>) -> String {
		match email {
			Some(email) => format!("Sign in as {email} to start."),
			None => "Sign in, or sign up, to start.".to_owned(),
		}
	}
	fn setup_start(&self) -> String {
		"Start".to_owned()
	}
	fn setup_missing(&self) -> String {
		"This page needs the setup link you were sent. Open it again from there.".to_owned()
	}
	/// Said when the link has ended, expired, or never was.
	fn setup_ended(&self) -> String {
		"This setup link has ended or expired. Ask whoever sent it for a new one.".to_owned()
	}
	/// Said to someone the link isn't theirs to use.
	fn setup_taken(&self) -> String {
		"Someone else opened this setup link. Ask whoever sent it for a new one.".to_owned()
	}
	/// Under the title while setting up.
	fn setup_until(&self, until: &str) -> String {
		format!("You can set things up until {until}.")
	}
	fn setup_done_title(&self) -> String {
		"When you're done".to_owned()
	}
	fn setup_done_description(&self) -> String {
		"Say so, and the link stops working.".to_owned()
	}
	fn setup_done(&self) -> String {
		"I'm done".to_owned()
	}
	fn setup_finished(&self, organization: &str) -> String {
		format!("You're done setting up {organization}. The link has stopped working.")
	}

	// The page an invitation's link opens.
	/// The join page's title, once it knows the organization.
	fn join_title(&self, organization: Option<&str>) -> String {
		match organization {
			Some(organization) => format!("Join {organization}"),
			None => "Join an organization".to_owned(),
		}
	}
	/// Who invited the person, to what, and as what.
	fn join_invited(&self, invited_by: Option<&str>, organization: &str, role: &str) -> String {
		let role = article_with(&self.organization_role(role));

		match invited_by {
			Some(who) => format!("{who} invited you to join {organization} as {role}."),
			None => format!("You're invited to join {organization} as {role}."),
		}
	}
	fn join_sign_in(&self, email: &str) -> String {
		format!("Sign in as {email} to join.")
	}
	fn join_missing(&self) -> String {
		"This page needs the link from your invitation email. Open it again from there.".to_owned()
	}
	fn joined(&self, organization: &str) -> String {
		format!("You've joined {organization}.")
	}
	fn decline(&self) -> String {
		"Decline".to_owned()
	}
	fn invitation_declined(&self) -> String {
		"You declined the invitation.".to_owned()
	}

	// Another app asking to use the account (the `idp` feature).
	/// The consent page's title before it knows which app is asking: the
	/// app's name, from the layout.
	fn consent_page_title(&self, app: Option<&str>) -> String {
		match app {
			Some(app) => format!("Sign in with {app}"),
			None => "Sign in with your account".to_owned(),
		}
	}
	fn consent_page_subtitle(&self) -> String {
		"Another app is asking to use your account.".to_owned()
	}
	fn consent_title(&self, app: &str) -> String {
		format!("{app} wants to use your account")
	}
	/// The host an app that names itself by a URL is served from: all that
	/// vouches for its name.
	fn app_from(&self, site: &str) -> String {
		format!("From {site}")
	}
	/// For an app that sends people back to their own device, where any
	/// app could be listening.
	fn consent_on_device(&self, app: &str) -> String {
		format!(
			"Only allow this if you just started signing in from {app} on this device: another \
			 app here could be pretending to be it."
		)
	}
	fn app_can(&self) -> String {
		"It will be able to:".to_owned()
	}
	fn consent_returns_to(&self, host: &str) -> String {
		format!("Either way, you'll go back to {host}.")
	}
	fn allow(&self) -> String {
		"Allow".to_owned()
	}
	fn allowing(&self) -> String {
		"Allowing…".to_owned()
	}
	fn consent_missing(&self) -> String {
		"This page needs the request an app sent you here with. Go back to the app and start \
		 again."
			.to_owned()
	}
	fn consent_expired(&self) -> String {
		"This request has expired or was already answered. Go back to the app and start again."
			.to_owned()
	}
	fn going_back(&self, host: &str) -> String {
		format!("Going back to {host}…")
	}
	/// The link back to the app, for when going back didn't start by
	/// itself.
	fn go_back(&self, host: &str) -> String {
		format!("Continue to {host}")
	}
	fn go_back_hint(&self) -> String {
		"If nothing happens, use the button below.".to_owned()
	}

	// A device's code (the `idp` feature).
	fn device_title(&self) -> String {
		"Connect a device".to_owned()
	}
	fn device_subtitle(&self) -> String {
		"Enter the code your device shows.".to_owned()
	}
	fn device_code_label(&self) -> String {
		"Code".to_owned()
	}
	fn device_code_missing(&self) -> String {
		"Enter the code your device shows.".to_owned()
	}
	fn device_code_wrong(&self) -> String {
		"That code didn't work. Check it, or start again on your device.".to_owned()
	}
	fn device_looking_up(&self) -> String {
		"Looking up the code…".to_owned()
	}
	fn device_ask_title(&self, app: &str) -> String {
		format!("Let {app} use your account?")
	}
	fn device_check(&self, code: &str) -> String {
		format!("Check that your device shows {code}.")
	}
	fn device_allowed(&self) -> String {
		"Done. You can go back to your device.".to_owned()
	}
	fn device_refused(&self) -> String {
		"Cancelled. Your device won't be signed in.".to_owned()
	}
	/// Why allowing a device waits for a step-up: it asked for a recent
	/// sign-in.
	fn device_confirm(&self, app: &str) -> String {
		format!("{app} asks for a recent sign-in. Confirm it's you to let it in.")
	}
	/// Why allowing a device waits for a new sign-in, when the account has
	/// no second factor to step up with.
	fn device_sign_in_again(&self, app: &str) -> String {
		format!("{app} asks for a recent sign-in. Sign in again, then allow it.")
	}

	// The apps that use the account, on the Security page (the `idp`
	// feature).
	fn connected_apps_title(&self) -> String {
		"Connected apps".to_owned()
	}
	fn connected_apps_description(&self) -> String {
		"Apps you let use your account. Disconnect one and it's signed out straight away."
			.to_owned()
	}
	fn no_connected_apps(&self) -> String {
		"No apps use your account. Apps you sign in to with it appear here.".to_owned()
	}
	/// What an app may do, from each scope's description, such as "See
	/// your email address."
	fn connected_app_permissions(&self, permissions: &[String]) -> String {
		permissions.join(" ")
	}
	fn connected_app_used(&self, date: &str) -> String {
		format!("Last used {date}")
	}
	fn connected_app_since(&self, date: &str) -> String {
		format!("Connected {date}")
	}

	// The apps the person registered, on the Developers page (the `idp`
	// feature, with the server's developer portal on).
	fn developers_page(&self) -> String {
		"Developers".to_owned()
	}
	fn developer_apps_title(&self) -> String {
		"Your apps".to_owned()
	}
	fn developer_apps_description(&self) -> String {
		"Apps of yours that sign people in with their account here. Each person decides what \
		 one may do."
			.to_owned()
	}
	fn no_developer_apps(&self) -> String {
		"You haven't registered an app.".to_owned()
	}
	fn client_id_detail(&self, client_id: &str) -> String {
		format!("Client ID: {client_id}")
	}
	/// Where an app's sign-in comes back to: one of its redirect URIs.
	fn app_redirects_to(&self, uri: &str) -> String {
		format!("Comes back to {uri}")
	}
	fn app_may_ask_for(&self, scopes: &str) -> String {
		format!("May ask for: {scopes}")
	}
	fn new_secret(&self) -> String {
		"New secret".to_owned()
	}
	fn new_secret_label(&self, app: &str) -> String {
		format!("New secret for {app}")
	}
	fn delete_app(&self) -> String {
		"Delete".to_owned()
	}
	fn developer_app_deleted(&self, name: &str) -> String {
		format!("{name} is deleted.")
	}
	fn delete_app_label(&self, app: &str) -> String {
		format!("Delete {app}")
	}
	fn confirm_new_secret(&self, app: &str) -> String {
		format!("The secret {app} has now stops working as soon as there's a new one.")
	}
	fn confirm_delete_app(&self, app: &str) -> String {
		format!(
			"Delete {app}? Everyone signed in with it is signed out, and it can't sign anyone in again."
		)
	}
	fn app_secret_once(&self, app: &str) -> String {
		format!("Copy the secret for {app} now: it won't be shown again.")
	}
	fn client_id_label(&self) -> String {
		"Client ID".to_owned()
	}
	fn client_secret_label(&self) -> String {
		"Client secret".to_owned()
	}
	fn copied_secret(&self) -> String {
		"I've copied it".to_owned()
	}
	fn register_app_title(&self) -> String {
		"Register an app".to_owned()
	}
	fn register_app_description(&self) -> String {
		"Sign people in to an app of yours with their account here.".to_owned()
	}
	fn app_name_label(&self) -> String {
		"App name".to_owned()
	}
	fn redirect_uri_label(&self) -> String {
		"Redirect URI".to_owned()
	}
	fn app_scopes_label(&self) -> String {
		"Scopes".to_owned()
	}
	fn register_app_hint(&self) -> String {
		"Separate scopes with spaces. An app on a server keeps a secret; one in a browser or on \
		 a phone can't, so it registers without one and uses PKCE."
			.to_owned()
	}
	fn app_name_missing(&self) -> String {
		"Give the app a name.".to_owned()
	}
	fn redirect_uri_missing(&self) -> String {
		"Add the address the app's sign-in comes back to.".to_owned()
	}
	fn register_with_secret(&self) -> String {
		"Register with a secret".to_owned()
	}
	fn register_without_secret(&self) -> String {
		"Register without a secret".to_owned()
	}

	// The operator screens: the app's support staff, or the platform
	// hosting it, finding people's accounts and helping them.
	fn operator_users_title(&self) -> String {
		"Users".to_owned()
	}
	fn operator_search_accounts(&self) -> String {
		"Search accounts".to_owned()
	}
	fn operator_search(&self) -> String {
		"Search".to_owned()
	}
	fn operator_accounts_title(&self) -> String {
		"Accounts".to_owned()
	}
	/// Under the list: what it shows.
	fn operator_accounts_description(&self, searched: Option<&str>) -> String {
		match searched {
			Some(searched) => format!("Matching \u{201c}{searched}\u{201d}, newest first."),
			None => "The newest accounts first, 50 at a time.".to_owned(),
		}
	}
	fn operator_no_accounts(&self) -> String {
		"No accounts yet.".to_owned()
	}
	fn operator_no_matches(&self) -> String {
		"Nothing matches.".to_owned()
	}
	/// The button that shows the next 50.
	fn operator_next_page(&self) -> String {
		"Show more".to_owned()
	}
	/// The button that goes back to the first 50.
	fn operator_first_page(&self) -> String {
		"Back to the first page".to_owned()
	}
	fn operator_open(&self) -> String {
		"Open".to_owned()
	}
	/// The button that opens `name`'s page, to a screen reader.
	fn operator_open_label(&self, name: &str) -> String {
		format!("Open {name}")
	}
	fn disabled_badge(&self) -> String {
		"Disabled".to_owned()
	}
	fn locked_badge(&self) -> String {
		"Locked".to_owned()
	}
	fn operator_badge(&self) -> String {
		"Operator".to_owned()
	}
	/// When an account or an organization was made.
	fn made_on(&self, date: &str) -> String {
		format!("Made {date}")
	}
	/// An account's or an organization's ID.
	fn id_detail(&self, id: &str) -> String {
		format!("ID {id}")
	}

	// One account, to an operator.
	fn operator_account_title(&self) -> String {
		"Account".to_owned()
	}
	fn operator_account_description(&self) -> String {
		"Its state, and what support can do. Each change needs a recent sign-in, and its \
		 activity names who made it."
			.to_owned()
	}
	/// Why and until when an operator disabled it.
	fn operator_disabled_detail(
		&self,
		at: &str,
		reason: Option<&str>,
		until: Option<&str>,
	) -> String {
		let mut detail = format!("Disabled {at}");

		if let Some(reason) = reason {
			detail.push_str(": ");
			detail.push_str(reason.trim_end_matches('.'));
		}

		detail.push('.');

		if let Some(until) = until {
			detail.push_str(" It may sign in again ");
			detail.push_str(until);
			detail.push('.');
		}

		detail
	}
	fn operator_locked_until(&self, until: &str) -> String {
		format!("Too many failed attempts locked it until {until}.")
	}
	fn operator_account_note(&self) -> String {
		"It's an operator's account: operators can't change each other's accounts.".to_owned()
	}
	fn operator_disable(&self) -> String {
		"Disable".to_owned()
	}
	fn operator_enable(&self) -> String {
		"Enable".to_owned()
	}
	fn operator_unlock(&self) -> String {
		"Unlock".to_owned()
	}
	fn operator_sign_out(&self) -> String {
		"Sign out everywhere".to_owned()
	}
	fn operator_reset_two_step(&self) -> String {
		"Reset two-step verification".to_owned()
	}
	fn operator_impersonate(&self) -> String {
		"Sign in as them".to_owned()
	}
	fn operator_delete(&self) -> String {
		"Delete account".to_owned()
	}
	fn operator_disable_explained(&self) -> String {
		"Ends every session it has, and it can't sign in until you enable it or the time you \
		 choose runs out. Its owner is told it's disabled, but not why."
			.to_owned()
	}
	fn operator_disable_reason(&self) -> String {
		"Why, for other operators".to_owned()
	}
	fn operator_disable_for(&self) -> String {
		"For how long".to_owned()
	}
	/// One of the lengths a disable may last: `None` until enabled.
	fn operator_disable_days(&self, days: Option<u32>) -> String {
		match days {
			None => "Until it's enabled".to_owned(),
			Some(1) => "A day".to_owned(),
			Some(7) => "A week".to_owned(),
			Some(days) => format!("{days} days"),
		}
	}
	fn operator_sign_out_explained(&self) -> String {
		"Ends every session it has, on every device. It can sign in again.".to_owned()
	}
	fn operator_reset_explained(&self) -> String {
		"Removes its authenticator app, recovery codes and passkeys, and ends every session, \
		 for someone who lost them. Be sure it's them asking: whoever signs in next with the \
		 address gets in with no second step."
			.to_owned()
	}
	fn operator_reset(&self) -> String {
		"Reset".to_owned()
	}
	fn operator_impersonate_explained(&self) -> String {
		"Opens the app signed in as them, in this browser, for an hour, to see what they see. \
		 It can't change how they sign in or delete the account, and their activity shows what \
		 it does as done by support."
			.to_owned()
	}
	/// The field for why an operator signs in as someone, where the routes
	/// keep a reason.
	fn operator_impersonate_reason(&self) -> String {
		"Why are you signing in as them?".to_owned()
	}
	/// Under that field: who keeps the reason, and whether it may be left
	/// out.
	fn operator_impersonate_reason_hint(&self, required: bool) -> String {
		if required {
			"Their activity and the audit log keep what you write.".to_owned()
		} else {
			"Optional. Their activity and the audit log keep what you write.".to_owned()
		}
	}
	/// What to type to delete the account called `name`.
	fn operator_delete_prompt(&self, name: &str) -> String {
		format!("Type {name} to delete the account and everything the app keeps with it, for good.")
	}
	fn operator_disabled(&self) -> String {
		"Disabled. Its sessions ended.".to_owned()
	}
	fn operator_enabled(&self) -> String {
		"Enabled. It can sign in again.".to_owned()
	}
	fn operator_unlocked(&self) -> String {
		"Unlocked.".to_owned()
	}
	fn operator_signed_out(&self) -> String {
		"Signed out everywhere.".to_owned()
	}
	fn operator_was_reset(&self) -> String {
		"Two-step verification reset. Its sessions ended.".to_owned()
	}
	fn operator_deleted(&self) -> String {
		"Deleted, with everything the app kept with it.".to_owned()
	}
	fn operator_emails_description(&self) -> String {
		"Codes and notices go to the primary one.".to_owned()
	}
	fn operator_methods_title(&self) -> String {
		"Signs in with".to_owned()
	}
	fn operator_methods_description(&self) -> String {
		"Its password, second factors, passkeys, connected accounts and wallets.".to_owned()
	}
	/// Whether it has a password.
	fn operator_password(&self, set: bool) -> String {
		if set { "Set" } else { "Not set" }.to_owned()
	}
	/// Whether it has the authenticator app, and its recovery codes.
	fn operator_totp(&self, on: bool, recovery_codes: u32) -> String {
		match (on, recovery_codes) {
			(false, _) => "Off".to_owned(),
			(true, 1) => "On, with 1 recovery code left".to_owned(),
			(true, codes) => format!("On, with {codes} recovery codes left"),
		}
	}
	fn passkey_badge(&self) -> String {
		"Passkey".to_owned()
	}
	fn wallet_badge(&self) -> String {
		"Wallet".to_owned()
	}
	/// When something was added, and last used.
	fn added_and_used(&self, added: &str, used: Option<&str>) -> String {
		match used {
			Some(used) => format!(
				"{}, {}",
				whole(&format!("Added {added}")),
				whole(&format!("last used {used}"))
			),
			None => format!(
				"{}, {}",
				whole(&format!("Added {added}")),
				whole("never used")
			),
		}
	}
	fn operator_devices_description(&self) -> String {
		"Where it's signed in now.".to_owned()
	}
	fn operator_no_devices(&self) -> String {
		"Signed in nowhere.".to_owned()
	}
	fn operator_organizations_title(&self) -> String {
		"Organizations".to_owned()
	}
	fn operator_account_organizations_description(&self) -> String {
		"The organizations it's in, and its role in each.".to_owned()
	}
	fn operator_activity_description(&self) -> String {
		"Sign-ins and changes, newest first, with who made them.".to_owned()
	}

	// The operators' list of organizations, and one organization.
	fn operator_all_organizations(&self) -> String {
		"All organizations".to_owned()
	}
	/// Under the list: what it shows.
	fn operator_organizations_description(&self, searched: Option<&str>) -> String {
		match searched {
			Some(searched) => format!("Matching \u{201c}{searched}\u{201d}, newest first."),
			None => "The newest organizations first, 50 at a time.".to_owned(),
		}
	}
	fn operator_search_organizations(&self) -> String {
		"Search organizations".to_owned()
	}
	fn operator_no_organizations(&self) -> String {
		"No organizations yet.".to_owned()
	}
	/// How many people are in an organization.
	fn operator_members_count(&self, members: u64) -> String {
		match members {
			1 => "1 member".to_owned(),
			members => format!("{members} members"),
		}
	}
	fn operator_organization_title(&self) -> String {
		"Organization".to_owned()
	}
	fn operator_organization_description(&self) -> String {
		"Its name and address, and what support can do. Each change needs a recent sign-in, and \
		 its members' activity names who made it."
			.to_owned()
	}
	fn operator_delete_organization(&self) -> String {
		"Delete organization".to_owned()
	}
	/// What to type to delete the organization whose address is `slug`.
	fn operator_delete_organization_prompt(&self, slug: &str) -> String {
		format!(
			"Type {slug} to delete the organization with its memberships, invitations, domains and \
			 connections, for good. Its people keep their accounts."
		)
	}
	fn operator_organization_deleted(&self) -> String {
		"Deleted. Its people keep their accounts.".to_owned()
	}
	fn operator_members_description(&self) -> String {
		"Who's in it, and their roles. Support can make someone an owner, such as after the last \
		 one left, or take them out."
			.to_owned()
	}
	fn operator_make_owner(&self) -> String {
		"Make owner".to_owned()
	}
	/// The button that makes `who` an owner, to a screen reader.
	fn operator_make_owner_label(&self, who: &str) -> String {
		format!("Make {who} an owner")
	}
	/// What making `who` an owner of `organization` does.
	fn operator_make_owner_explained(&self, who: &str, organization: &str) -> String {
		format!(
			"{who} becomes an owner of {organization}, who may change anything in it, delete it included."
		)
	}
	/// What taking `who` out of `organization` does.
	fn operator_remove_explained(&self, who: &str, organization: &str) -> String {
		format!("{who} leaves {organization}, and what it let them do. Their account stays.")
	}
	fn operator_made_owner(&self, who: &str) -> String {
		format!("{who} is an owner now.")
	}
	fn operator_removed(&self, who: &str) -> String {
		format!("{who} isn't in it any more.")
	}
	fn operator_no_members(&self) -> String {
		"No one is in it.".to_owned()
	}
	/// Who sent an invitation, when someone did.
	fn operator_invited_by(&self, by: &str) -> String {
		format!("Invited by {by}")
	}
	fn operator_domains_description(&self) -> String {
		"The domains its people's addresses are at, and how it proved them.".to_owned()
	}
	fn operator_sign_in_title(&self) -> String {
		"Sign-in".to_owned()
	}
	fn operator_sign_in_description(&self) -> String {
		"How its people sign in. Its owners change it on its own page, or its IT admin with a \
		 setup link."
			.to_owned()
	}
	/// Whether its members must use a second step, as a line under the
	/// policy.
	fn operator_policy_second_step(&self, required: bool) -> String {
		format!(
			"{}: {}",
			self.policy_second_step_label(),
			self.policy_second_step(required)
		)
	}
	/// How often its members sign in again, as a line under the policy.
	fn operator_policy_hours(&self, hours: Option<u32>) -> String {
		format!(
			"{}: {}",
			self.policy_hours_label(),
			self.policy_hours(hours)
		)
	}
	/// Whether its members must sign in through single sign-on, as a line
	/// under the policy.
	fn operator_policy_sso(&self, required: bool, provider: &str) -> String {
		format!(
			"{}: {}",
			self.policy_sso_label(),
			self.policy_sso(required, provider)
		)
	}
	fn operator_setup_link_description(&self) -> String {
		"A link that lets its IT admin set up its domains, single sign-on or directory sync \
		 without joining it. Its email names the app, not you."
			.to_owned()
	}

	// The sign-in screen, when it was opened to go somewhere afterwards,
	// such as back to an app signing in with this one.
	fn continue_signed_in(&self) -> String {
		"You're signed in. Continue, or sign in as someone else.".to_owned()
	}
	fn sign_in_as_someone_else(&self) -> String {
		"Sign in as someone else".to_owned()
	}
}

/// The English defaults.
#[derive(Debug, Clone, Copy, Default)]
pub struct English;

impl Messages for English {}

/// The messages in context, shared.
#[derive(Clone)]
struct Shared(Arc<dyn Messages>);

static ENGLISH: LazyLock<Shared> = LazyLock::new(|| Shared(Arc::new(English)));

/// Makes `messages` the words of every screen below the current component.
pub fn provide_messages(messages: impl Messages) {
	provide_context(Shared(Arc::new(messages)));
}

/// The words a screen shows: the nearest [`Messages`] an ancestor provided
/// with [`provide_messages`], or [`English`].
#[must_use]
pub fn use_messages() -> Arc<dyn Messages> {
	use_context::<Shared>().unwrap_or_else(|| ENGLISH.clone()).0
}

/// `message` as a sentence: a capital first letter and a full stop.
#[must_use]
pub fn sentence(message: &str) -> String {
	let message = message.trim();
	let mut characters = message.chars();
	let Some(first) = characters.next() else {
		return String::new();
	};
	let mut sentence: String = first.to_uppercase().collect();
	sentence.push_str(characters.as_str());

	if !sentence.ends_with(['.', '!', '?']) {
		sentence.push('.');
	}

	sentence
}

/// "a member", or "an admin".
/// `text` held together: its spaces are no-break spaces, so a line that
/// joins it to others with commas breaks only between them, never inside
/// a date or a name.
pub(crate) fn whole(text: &str) -> String {
	text.replace(' ', "\u{a0}")
}

fn article_with(role: &str) -> String {
	let lower = role.to_lowercase();
	let vowel = lower.starts_with(['a', 'e', 'i', 'o', 'u']);

	format!("{} {lower}", if vowel { "an" } else { "a" })
}

#[allow(
	clippy::too_many_lines,
	reason = "a line of words for each kind of event"
)]
fn activity(kind: EventKind, detail: Option<&str>) -> String {
	let detail = detail.filter(|detail| !detail.trim().is_empty());
	// Words without the detail, or with it.
	let either = |without: &str, with: &dyn Fn(&str) -> String| match detail {
		Some(detail) => with(detail),
		None => without.to_owned(),
	};

	match kind {
		EventKind::SignedUp => "Created the account".to_owned(),
		EventKind::SignedIn => "Signed in".to_owned(),
		EventKind::SignInFailed => "A sign-in failed".to_owned(),
		EventKind::SignedOut => "Signed out".to_owned(),
		EventKind::SessionRevoked => "Signed a device out".to_owned(),
		EventKind::RefreshReused => "Signed a device out after its token was reused".to_owned(),
		EventKind::CodeSent => "Sent a sign-in code".to_owned(),
		EventKind::TotpEnabled => "Turned on the authenticator app".to_owned(),
		EventKind::TotpDisabled => "Turned off the authenticator app".to_owned(),
		EventKind::SecondFactorFailed => "A second step failed".to_owned(),
		EventKind::SteppedUp => "Confirmed it was you".to_owned(),
		EventKind::RecoveryCodeUsed => "Used a backup code".to_owned(),
		EventKind::RecoveryCodesRegenerated => "Made new backup codes".to_owned(),
		EventKind::PasskeyAdded => either("Added a passkey", &|name| {
			format!("Added the passkey {name}")
		}),
		EventKind::PasskeyRemoved => either("Removed a passkey", &|name| {
			format!("Removed the passkey {name}")
		}),
		EventKind::PasskeyFailed => "A passkey didn't work".to_owned(),
		EventKind::Locked => "Locked the account after too many tries".to_owned(),
		EventKind::Unlocked => "Unlocked the account".to_owned(),
		EventKind::MfaReset => "Reset two-step verification".to_owned(),
		EventKind::IdentityLinked => {
			either("Connected an account", &|name| format!("Connected {name}"))
		}
		EventKind::IdentityUnlinked => either("Disconnected an account", &|name| {
			format!("Disconnected {name}")
		}),
		EventKind::AccountMerged => "Merged another account into this one".to_owned(),
		EventKind::WalletLinked => "Linked a wallet".to_owned(),
		EventKind::WalletUnlinked => "Unlinked a wallet".to_owned(),
		EventKind::WalletProved => "Proved a wallet is yours".to_owned(),
		EventKind::WalletSignInChanged => "Changed which wallets can sign in".to_owned(),
		EventKind::WalletFailed => "A wallet didn't sign".to_owned(),
		EventKind::AppConnected => either("Connected an app", &|app| format!("Connected {app}")),
		EventKind::AppDisconnected => {
			either("Disconnected an app", &|app| format!("Disconnected {app}"))
		}
		EventKind::AppTokenReused => {
			either("Signed an app out after its token was reused", &|app| {
				format!("Signed {app} out after its token was reused")
			})
		}
		EventKind::AppRegistered => either("Registered an app", &|app| format!("Registered {app}")),
		EventKind::AppChanged => either("Changed an app", &|app| format!("Changed {app}")),
		EventKind::AppDeleted => either("Deleted an app", &|app| format!("Deleted {app}")),
		EventKind::AccountDeleted => "Deleted the account".to_owned(),
		EventKind::PasswordSet => "Set a password".to_owned(),
		EventKind::PasswordChanged => "Changed the password".to_owned(),
		EventKind::PasswordRemoved => "Removed the password".to_owned(),
		EventKind::PasswordReset => "Reset the password".to_owned(),
		EventKind::PasswordPaused => "Paused the password after a breach check".to_owned(),
		EventKind::EmailAdded => {
			either("Added an email address", &|email| format!("Added {email}"))
		}
		EventKind::EmailRemoved => either("Removed an email address", &|email| {
			format!("Removed {email}")
		}),
		EventKind::PrimaryEmailChanged => either("Changed the primary email address", &|email| {
			format!("Made {email} the primary address")
		}),
		EventKind::Disabled => "Disabled the account".to_owned(),
		EventKind::Enabled => "Enabled the account again".to_owned(),
		EventKind::Impersonated => "Signed in as you to help".to_owned(),
		EventKind::OrganizationCreated => {
			either("Made an organization", &|name| format!("Made {name}"))
		}
		EventKind::OrganizationDeleted => {
			either("Deleted an organization", &|name| format!("Deleted {name}"))
		}
		EventKind::OrganizationJoined => {
			either("Joined an organization", &|name| format!("Joined {name}"))
		}
		EventKind::OrganizationLeft => {
			either("Left an organization", &|name| format!("Left {name}"))
		}
		EventKind::OrganizationRemoved => either("Removed from an organization", &|name| {
			format!("Removed from {name}")
		}),
		EventKind::OrganizationRoleChanged => either("Role changed in an organization", &|role| {
			format!("Role changed in {role}")
		}),
		EventKind::OrganizationInvited => either("Invited someone to an organization", &|name| {
			format!("Invited someone to {name}")
		}),
		EventKind::OrganizationDomainVerified => {
			either("Verified an organization's domain", &|domain| {
				format!("Verified {domain}")
			})
		}
		EventKind::OrganizationDomainRemoved => {
			either("Removed an organization's domain", &|domain| {
				format!("Removed {domain}")
			})
		}
		EventKind::OrganizationJoinRequested => either("Asked to join an organization", &|name| {
			format!("Asked to join {name}")
		}),
		EventKind::SsoConnectionSaved => {
			either("Set up an organization's single sign-on", &|name| {
				format!("Set up single sign-on for {name}")
			})
		}
		EventKind::SsoConnectionRemoved => {
			either("Removed an organization's single sign-on", &|name| {
				format!("Removed single sign-on from {name}")
			})
		}
		EventKind::DirectoryTokenCreated => {
			either("Made an organization's directory sync token", &|name| {
				format!("Made a directory sync token for {name}")
			})
		}
		EventKind::DirectoryRemoved => {
			either("Turned off an organization's directory sync", &|name| {
				format!("Turned off directory sync for {name}")
			})
		}
		EventKind::Deprovisioned => either("Turned off by an organization's directory", &|name| {
			format!("Turned off by the directory of {name}")
		}),
		EventKind::Reprovisioned => {
			either("Turned back on by an organization's directory", &|name| {
				format!("Turned back on by the directory of {name}")
			})
		}
		EventKind::SetupLinkCreated => either("Made a setup link for an organization", &|name| {
			format!("Made a setup link for {name}")
		}),
		EventKind::SetupLinkRevoked => either("Ended an organization's setup link", &|name| {
			format!("Ended the setup link for {name}")
		}),
		EventKind::SetupLinkClaimed => either("Opened a setup link for an organization", &|name| {
			format!("Opened the setup link for {name}")
		}),
		EventKind::SetupFinished => either("Finished setting up an organization", &|name| {
			format!("Finished setting up {name}")
		}),
		EventKind::SsoTested => either("Tested an organization's single sign-on", &|name| {
			format!("Tested single sign-on for {name}")
		}),
		EventKind::OrganizationPolicyChanged => {
			either("Changed how an organization's members sign in", &|name| {
				format!("Changed how members of {name} sign in")
			})
		}
		EventKind::TestAccountCreated => "Created a synthetic test account".to_owned(),
		EventKind::TestAccountSignedIn => "Signed in as a synthetic test account".to_owned(),
		EventKind::TestAccountDeleted => "Deleted a synthetic test account".to_owned(),
	}
}

/// `seconds` in words, as a reader says a wait: "24 seconds", "1 minute",
/// "1 minute 5 seconds".
#[must_use]
pub fn seconds_in_words(seconds: u32) -> String {
	let (minutes, seconds) = (seconds / 60, seconds % 60);
	let unit = |count: u32, one: &str| {
		if count == 1 {
			format!("1 {one}")
		} else {
			format!("{count} {one}s")
		}
	};
	match (minutes, seconds) {
		(0, seconds) => unit(seconds, "second"),
		(minutes, 0) => unit(minutes, "minute"),
		(minutes, seconds) => format!("{} {}", unit(minutes, "minute"), unit(seconds, "second")),
	}
}
