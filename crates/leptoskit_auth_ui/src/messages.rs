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
use leptoskit_auth::ErrorResponse;
use leptoskit_auth::EventKind;
use leptoskit_db::Timestamp;
use leptoskit_reactive::provide_context;
use leptoskit_reactive::use_context;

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
	fn code_label(&self) -> String {
		"Code".to_owned()
	}
	fn confirm(&self) -> String {
		"Confirm".to_owned()
	}
	fn email_added(&self, email: &str) -> String {
		format!("{email} is added.")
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
	/// December 2026 · last used 5 December 2026".
	fn passkey_times(&self, created: &str, last_used: Option<&str>) -> String {
		match last_used {
			Some(last_used) => format!("Created {created} · last used {last_used}"),
			None => format!("Created {created} · not used yet"),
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
	fn rename(&self) -> String {
		"Rename".to_owned()
	}
	fn passkey_name_label(&self) -> String {
		"Passkey name".to_owned()
	}
	fn rename_passkey_label(&self, name: &str) -> String {
		format!("Rename {name}")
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
	fn turn_on(&self) -> String {
		"Turn on".to_owned()
	}
	fn turn_off(&self) -> String {
		"Turn off".to_owned()
	}
	fn turn_off_authenticator_label(&self) -> String {
		"Turn off the authenticator app".to_owned()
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
		"The old ones stop working.".to_owned()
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
		format!("Signed in {signed_in} · last used {last_used}")
	}
	fn sign_out_device(&self) -> String {
		"Sign out".to_owned()
	}
	fn sign_out_device_label(&self, device: &str) -> String {
		format!("Sign out {device}")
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
	fn step_up_code_label(&self) -> String {
		"Code from your authenticator app, or a backup code".to_owned()
	}
	fn sign_in_again(&self) -> String {
		"For your security, sign in again before you change this.".to_owned()
	}
	fn sign_out_to_sign_in_again(&self) -> String {
		"Sign out to sign in again".to_owned()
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
	}
}
