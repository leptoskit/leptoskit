//! Drop-in sign-in and account screens for leptoskit apps, restyled with
//! Tailwind classes. One screen renders in the browser and as native
//! widgets on iOS, Android, macOS, Windows, and Linux.
//!
//! This first part is the [`Appearance`] every screen draws with:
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

mod appearance;
mod element;
mod layout;
mod merge;
mod variables;

pub use appearance::Appearance;
pub use appearance::provide_appearance;
pub use appearance::use_appearance;
pub use element::Element;
pub use layout::FooterLink;
pub use layout::Layout;
pub use layout::Logo;
pub use layout::ProviderPlacement;
pub use layout::ProviderStyle;
pub use variables::IntoColor;
pub use variables::Role;
pub use variables::Variables;

#[cfg(test)]
mod tests;
