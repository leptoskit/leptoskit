//! Host-owned verification chrome for Linux GTK4 desktop hosts.
//!
//! Renders an immutable verification banner and window title derived strictly
//! from [`HostVerificationStatus`] outside the Wasm guest's widget tree so a
//! guest module can never forge, hide, or mutate the verification indicator.

use leptoskit_codepush::verify::HostVerificationStatus;

/// Host-owned banner tone derived strictly from [`HostVerificationStatus`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerificationTone {
	/// Guest passed cryptographic bundle, publisher, and provenance checks.
	Verified,
	/// Guest has not completed verification.
	Unverified,
	/// Guest failed verification and was rejected.
	Rejected,
}

/// Pure host-owned view model for native verification chrome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerificationChrome {
	/// Window title combining the app display name and immutable status badge.
	pub window_title: String,
	/// Short host-owned badge label.
	pub badge: &'static str,
	/// Detailed human-readable verification summary.
	pub detail: String,
	/// Visual severity tone.
	pub tone: VerificationTone,
}

impl VerificationChrome {
	/// Derives immutable host chrome from the application display name and
	/// host-verified [`HostVerificationStatus`].
	#[must_use]
	pub fn from_status(app_name: &str, status: &HostVerificationStatus) -> Self {
		let tone = match status {
			HostVerificationStatus::Verified { .. } => VerificationTone::Verified,
			HostVerificationStatus::Unverified => VerificationTone::Unverified,
			HostVerificationStatus::Rejected { .. } => VerificationTone::Rejected,
		};

		let badge = status.badge_label();
		let window_title = format!("{app_name} — [{badge}]");
		let detail = status.summary();

		Self {
			window_title,
			badge,
			detail,
			tone,
		}
	}
}

/// Builds a GTK4 host-owned verification status bar outside the Wasm guest's
/// widget hierarchy.
///
/// Must be called on the GTK main thread after `gtk::init()`.
#[cfg(all(target_os = "linux", not(target_env = "ohos")))]
#[must_use]
pub fn build_verification_bar(app_name: &str, status: &HostVerificationStatus) -> gtk::Box {
	use gtk::prelude::*;

	let chrome = VerificationChrome::from_status(app_name, status);
	let container = gtk::Box::new(gtk::Orientation::Horizontal, 8);
	container.set_margin_start(10);
	container.set_margin_end(10);
	container.set_margin_top(6);
	container.set_margin_bottom(6);
	container.set_widget_name("leptoskit-host-verification-bar");

	let badge_label = gtk::Label::new(Some(chrome.badge));
	badge_label.set_selectable(false);
	let detail_label = gtk::Label::new(Some(&chrome.detail));
	detail_label.set_selectable(true);
	detail_label.set_hexpand(true);
	detail_label.set_xalign(0.0);

	container.append(&badge_label);
	container.append(&detail_label);
	container
}

#[cfg(test)]
mod tests {
	use leptoskit_codepush::verify::TrustLevel;

	use super::*;

	#[test]
	fn host_chrome_reflects_every_verification_state_honestly() {
		let unverified =
			VerificationChrome::from_status("Notes", &HostVerificationStatus::Unverified);
		assert_eq!(unverified.tone, VerificationTone::Unverified);
		assert_eq!(unverified.window_title, "Notes — [Unverified Guest]");

		let verified = VerificationChrome::from_status(
			"Notes",
			&HostVerificationStatus::Verified {
				repository: "https://github.com/acme/notes".to_owned(),
				commit: "a".repeat(40),
				bundle_sha256: "b".repeat(64),
				approver_count: 2,
				allowed_plugin_count: 3,
				trust_level: TrustLevel::Level4EnforcedClient,
				verified_at: 1_700_000_000,
			},
		);
		assert_eq!(verified.tone, VerificationTone::Verified);
		assert_eq!(verified.window_title, "Notes — [Verified Source]");
		assert!(verified.detail.contains("https://github.com/acme/notes"));
		assert!(verified.detail.contains("2 independent approver(s)"));

		let rejected = VerificationChrome::from_status(
			"Notes",
			&HostVerificationStatus::Rejected {
				reason: "publisher self-approval".to_owned(),
			},
		);
		assert_eq!(rejected.tone, VerificationTone::Rejected);
		assert_eq!(rejected.window_title, "Notes — [Verification Failed]");
		assert!(rejected.detail.contains("publisher self-approval"));
	}
}
