//! <!-- {=authUiSummary|trim|linePrefix:"//! ":true} -->
//!
//! Drop-in cross-platform authentication and account management screens (`SignIn`,
//! `SecondStep`, `Account`, `Consent`) styled with Tailwind classes and rendered
//! identically across web, iOS, Android, macOS, Windows, and Linux.
//!
//! <!-- {/authUiSummary} -->
//!
//! Drop-in sign-in and account screens for leptoskit apps, restyled with
//! Tailwind classes. One screen renders in the browser and as native
//! widgets on iOS, Android, macOS, Windows, and Linux.
//!
//! - **[`SignIn`]**: the sign-in screen, like Clerk's `<SignIn />`. An
//!   email address and the code emailed to it, which also signs up a new
//!   address; a passkey; "Continue with …" for each provider; a Solana
//!   wallet; and the second step for an account with two-step
//!   verification. [`SecondStep`] shows that step on its own.
//! - **[`Account`]**: the account page, like Clerk's `<UserProfile />`. A
//!   Profile page with the person's email addresses, and a Security page
//!   with their active devices, recent activity, and deleting the account,
//!   beside any pages the app adds. A change that needs fresh proof asks
//!   for it ("Confirm it's you", with a passkey or the authenticator app)
//!   and then goes through.
//! - **[`UserButton`]**: the signed-in person's picture, or initials, like
//!   Clerk's `<UserButton />`. Its menu shows their name and address,
//!   "Manage account", which opens [`Account`] in a dialog or goes where the
//!   app says, the app's own entries, and "Sign out".
//! - **[`OrganizationSwitcher`]**: the organization the session works in,
//!   like Clerk's `<OrganizationSwitcher />`. Its menu switches to another
//!   of the person's organizations or to their personal account, joins one
//!   they were invited to or one their address's domain lets them into (or
//!   asks to), and makes a new one.
//! - **[`OrganizationProfile`]**: the organization page, like Clerk's
//!   `<OrganizationProfile />`. Its name, short name and logo, its verified
//!   domains, its members and their roles, requests to join, inviting
//!   people by email, leaving it, and deleting it, as far as the person's
//!   role lets them.
//! - **[`JoinOrganization`]**: the page an invitation's link opens: who
//!   invited them to what, then Join or Decline, after signing in.
//! - **`Consent`** and **`DeviceCode`**, with the `idp` feature: the
//!   screens "Sign in with your app" needs. Another app asks to use the
//!   person's account, or a CLI or a TV shows a code to type here, and
//!   they allow it or not.
//! - **[`operator::Users`]** and **[`operator::User`]**: the screens an
//!   app's support staff use, like the Users pages of Clerk's and
//!   Supabase's dashboards. Find an account by its address or ID, then see
//!   it whole, and disable, enable, unlock, sign out everywhere, reset its
//!   two-step verification, sign in as its owner, or delete it.
//!   **[`operator::Organizations`]** and **[`operator::Organization`]** do
//!   the same for organizations: make a member an owner, take one out,
//!   make or end the setup link for its IT admin, or delete it.
//! - **[`Messages`]**: every word the screens show, in English unless the
//!   app provides its own, such as from `leptoskit_l10n`.
//!
//! Call [`provide`] once when the app starts, in the owner that holds the
//! `QueryClient`:
//!
//! ```ignore
//! leptoskit::query::QueryClient::new().provide();
//! leptoskit::auth_ui::provide(Appearance::default());
//! ```
//!
//! Every screen draws with an [`Appearance`]:
//!
//! - **[`Variables`]**: a light and a dark colour for each [`Role`] (such as
//!   [`Role::Primary`]), the corner radii, and a typeface.
//! - **[`Element`]s**: more classes for any part of a screen, such as
//!   [`Element::PrimaryButton`]. The keys are an enum, so a typo doesn't
//!   compile. A default class gives way to an app class that sets the same
//!   properties, so `bg-violet-600` just works, in light and dark.
//! - **[`Appearance::unstyled`]**: none of the default look, so the app's
//!   classes are the whole of it.
//! - **[`Layout`]**: the app's logo and name, where the provider buttons go,
//!   and the footer's links.
//!
//! ```
//! use leptoskit_auth_ui::Appearance;
//! use leptoskit_auth_ui::Element;
//! use leptoskit_auth_ui::Role;
//! use leptoskit_auth_ui::Variables;
//!
//! let appearance = Appearance::default()
//! 	.variables(Variables::default().color(Role::Primary, "#6c47ff", "#8b6dff"))
//! 	.element(Element::Card, "max-w-[440px]");
//!
//! // Near the app's root, before the screens render:
//! // leptoskit_auth_ui::provide_appearance(appearance);
//! # let _ = appearance;
//! ```
//!
//! The classes are read when a screen renders, on every platform, so nothing
//! scans the app for them. Colours are CSS custom properties with this
//! appearance's colours as fallbacks (`--lk-auth-primary`, and
//! `--lk-auth-primary-dark` for the dark appearance), so a stylesheet, or
//! `Theme::set_color` in a native app, can recolour the screens too.

mod account;
mod appearance;
mod element;
#[cfg(feature = "idp")]
mod idp;
mod layout;
mod marks;
mod merge;

mod messages;
pub mod operator;
mod organizations;
mod parts;
mod proof;
mod screens;
mod sign_in;
mod user_button;
mod variables;

pub use account::Account;
pub use appearance::Appearance;
pub use appearance::provide_appearance;
pub use appearance::use_appearance;
pub use element::Element;
#[cfg(feature = "idp")]
pub use idp::Consent;
#[cfg(feature = "idp")]
pub use idp::ConsentAccessLevel;
#[cfg(feature = "idp")]
pub use idp::DeviceCode;
pub use layout::FooterLink;
pub use layout::Layout;
pub use layout::Logo;
pub use layout::ProviderPlacement;
pub use layout::ProviderStyle;
pub use messages::English;
pub use messages::Messages;
pub use messages::SetupPart;
pub use messages::provide_messages;
pub use messages::seconds_in_words;
pub use messages::sentence;
pub use messages::use_messages;
pub use organizations::JoinOrganization;
pub use organizations::OrganizationProfile;
pub use organizations::OrganizationSetup;
pub use organizations::OrganizationSwitcher;
pub use proof::ConfirmItsYou;
pub use proof::provide_sign_in_again;
pub use screens::provide;
pub use sign_in::SecondStep;
pub use sign_in::SignIn;
pub use user_button::UserButton;
pub use variables::IntoColor;
pub use variables::Role;
pub use variables::Variables;

#[cfg(test)]
mod tests;
