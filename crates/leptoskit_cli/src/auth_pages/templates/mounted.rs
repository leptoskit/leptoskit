//! Sign-in, written by `leptoskit generate auth`: the drop-in screens from
//! `leptoskit::auth_ui`, which improve as leptoskit does. Restyle them in
//! [`appearance`] with Tailwind classes, and reword them with
//! `leptoskit::auth_ui::provide_messages`. To own every line instead, run
//! `leptoskit generate auth --eject`, which writes the screens' source here.
//!
//! They're built on `leptoskit::auth::client`, so the same screens work in
//! the browser and in native apps. Create them once when the app starts, in
//! the reactive owner that holds the app's `QueryClient`:
//!
//! ```ignore
//! leptoskit::query::QueryClient::new().provide();
//! auth::provide();
//! ```
//!
//! Then put [`Screens::gate`] in front of everything that needs someone
//! signed in, or show [`SignInScreen::screen`] and [`Screens::account`]
//! where you like.
// leptoskit: idp
//!
//! Apps, CLIs, and TVs sign in with yours through `/consent` and `/device`,
//! which mount `leptoskit::auth_ui::Consent` and `DeviceCode` in the same
//! look, and `/sign-in` takes `?return_to=` to go back to
//! `/oauth/authorize` once someone signs in.
// leptoskit: end idp
// leptoskit: organizations
//!
//! People work in organizations: the bar over the app has an
//! organization switcher, `/organization` manages the one they work in,
//! `/join` is where an invitation's link goes, and `/setup` is where an
//! organization's IT admin opens the setup link its owner sent.
// leptoskit: end organizations

use leptoskit::auth::ErrorResponse;
use leptoskit::auth::PublicSession;
use leptoskit::auth::client::use_auth;
use leptoskit::auth_ui::Account;
use leptoskit::auth_ui::Appearance;
// leptoskit: organizations
use leptoskit::auth_ui::JoinOrganization;
// leptoskit: end organizations
use leptoskit::auth_ui::Layout;
// leptoskit: organizations
use leptoskit::auth_ui::OrganizationProfile;
use leptoskit::auth_ui::OrganizationSetup;
use leptoskit::auth_ui::OrganizationSwitcher;
// leptoskit: end organizations
use leptoskit::auth_ui::SignIn;
use leptoskit::auth_ui::UserButton;
use leptoskit::prelude::*;
use leptoskit::query::QueryHandle;
use leptoskit::reactive::provide_context;
use leptoskit::reactive::use_context;

/// How the screens look: leptoskit's defaults, with the app's own on top.
/// Give the colours of your brand, more classes for any part, and the app's
/// logo and name:
///
/// ```ignore
/// use leptoskit::auth_ui::{Element, Role, Variables};
///
/// Appearance::default()
/// 	.variables(Variables::default().color(Role::Primary, "#6c47ff", "#8b6dff"))
/// 	.element(Element::PrimaryButton, "rounded-full")
/// 	.layout(Layout::default().app_name("Acme").logo("/logo.svg", "Acme"))
/// ```
pub fn appearance() -> Appearance {
	Appearance::default().layout(Layout::default())
}

/// The sign-in screens, shared through context by [`provide`].
#[derive(Clone, Copy)]
pub struct Screens {
	/// The sign-in screen, and who's signed in.
	pub sign_in: SignInScreen,
}

/// The sign-in screen: an emailed code, a passkey, a password when the
/// server takes them, and every provider the server set up.
#[derive(Clone, Copy)]
pub struct SignInScreen {
	session: QueryHandle<Option<PublicSession>, ErrorResponse>,
}

/// Creates the sign-in screens in the current reactive owner, which needs a
/// `QueryClient`, and shares them with everything rendered beneath it.
pub fn provide() -> Screens {
	leptoskit::auth_ui::provide(appearance());
	let screens = Screens {
		sign_in: SignInScreen {
			session: use_auth(),
		},
	};
	provide_context(screens);
	screens
}

/// The screens [`provide`] created.
///
/// # Panics
///
/// When [`provide`] hasn't run in a reactive owner above this one.
pub fn screens() -> Screens {
	use_context::<Screens>().expect("call `auth::provide()` when the app starts")
}

impl SignInScreen {
	/// The screen: signing in, or the second step for an account with
	/// two-step verification.
	pub fn screen(&self) -> Element {
		SignIn::new().into_view()
	}

	/// The signed-in session, if someone is signed in.
	pub fn session(&self) -> Option<PublicSession> {
		self.session.data().flatten()
	}

	/// Whether someone is signed in.
	pub fn is_signed_in(&self) -> bool {
		self.session().is_some()
	}
}

impl Screens {
	/// Shows `home` to someone signed in, under a bar with their account's
	/// button, and the sign-in screen to everyone else.
	// leptoskit: organizations
	///
	/// The bar starts with the organization switcher.
	// leptoskit: end organizations
	pub fn gate(&self, home: impl FnOnce() -> Element) -> Element {
		if !self.sign_in.is_signed_in() {
			return self.sign_in.screen().role(leptoskit::native::Role::Main);
		}

		View()
			.class("min-h-screen")
			.child(
				View()
					.class("flex-row items-center justify-end px-6 py-3")
					// leptoskit: organizations
					.child(OrganizationSwitcher::new().into_view())
					.child(View().class("flex-1"))
					// leptoskit: end organizations
					.child(UserButton::new().into_view()),
			)
			.child(View().class("flex-1 items-center").child(home()))
	}

	/// The signed-in person's account: their addresses and connected
	/// accounts, their password, passkeys, and two-step verification, where
	/// they're signed in, and what happened lately.
	// leptoskit: idp
	///
	/// The Security page lists the apps they let use their account too.
	/// With `developer_portal = true` in `[auth.idp]`, add
	/// `.developer_apps()` for a Developers page of the apps they register.
	// leptoskit: end idp
	pub fn account(&self) -> Element {
		Account::new().into_view()
	}
	// leptoskit: organizations

	/// The organization the session works in: its name and logo, its
	/// members and their roles, invitations, leaving it, and deleting it.
	pub fn organization(&self) -> Element {
		OrganizationProfile::new().into_view()
	}

	/// The page an invitation's link opens, with the link's `?invitation=`.
	pub fn join(&self, invitation: Option<&str>) -> Element {
		JoinOrganization::new(invitation).into_view()
	}

	/// The page a setup link opens, with the link's `?setup=`: an
	/// organization's IT admin sets up what the link covers without
	/// joining.
	pub fn setup(&self, setup: Option<&str>) -> Element {
		OrganizationSetup::new(setup).into_view()
	}
	// leptoskit: end organizations
}
