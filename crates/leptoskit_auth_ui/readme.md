<h1 align="center">leptoskit_auth_ui</h1>

<p align="center">
  <strong>leptoskit_auth_ui</strong> holds drop-in sign-in and account screens for leptoskit apps, restyled with Tailwind classes, on the web and natively.
</p>

<br>

<p align="center">
  <a href="#overview"><strong>Overview</strong></a> ·
  <a href="#use-it"><strong>Use it</strong></a> ·
  <a href="#learn-more"><strong>Learn more</strong></a> ·
  <a href="https://docs.rs/leptoskit_auth_ui"><strong>Docs</strong></a> ·
  <a href="https://github.com/leptoskit/leptoskit"><strong>Repository</strong></a>
</p>

<br>

<!-- {=crateBadges|replace:"CRATE_NAME":"leptoskit_auth_ui"} -->

<p align="center">
  <a href="https://crates.io/crates/leptoskit_auth_ui"><img alt="crates.io" src="https://img.shields.io/crates/v/leptoskit_auth_ui.svg"></a>
  <a href="https://docs.rs/leptoskit_auth_ui"><img alt="docs.rs" src="https://docs.rs/leptoskit_auth_ui/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/blob/main/Cargo.toml"><img alt="MSRV" src="https://img.shields.io/badge/MSRV-1.95.0-blue.svg"></a>
  <a href="https://opensource.org/license/unlicense"><img alt="License: Unlicense" src="https://img.shields.io/badge/license-Unlicense-blue.svg"></a>
</p>

<!-- {/crateBadges} -->

<!-- {=authUiSummary} -->

Drop-in cross-platform authentication and account management screens (`SignIn`, `SecondStep`, `Account`, `Consent`) styled with Tailwind classes and rendered identically across web, iOS, Android, macOS, Windows, and Linux.

<!-- {/authUiSummary} -->

<br>

## Overview

**`SignIn`** is the sign-in screen, like Clerk's `<SignIn />`:

- **An email address, then the code emailed to it.** The same steps sign up an address that has no account yet, so there's no separate sign-up screen. The code field offers the code from the email where the system can, and too many attempts count down on the button ("Try again in 30 s") instead of failing again.
- **"Continue with Google"** and a button for every provider the server set up, with its mark, above the address or below it as the `Layout` says, as buttons with words or, past three, a row of marks. All 20 built-in providers have one: Google's and Microsoft's in their colours, the rest in the button's text colour, so they read in light and dark. Coming back, the screen says how it ended, and when the provider's address belongs to another account it offers to sign in to that one or make a separate account.
- **A passkey**, from its button or, in a browser that offers them, from the email field's suggestions as soon as the screen opens. **A Solana wallet**, with its own icon, when the server lets wallets sign in.
- **A password**, when the server takes them, with fields password managers fill and save, and a forgotten one reset with an emailed code and a new password.
- **"Last used"** on the way this device signed in last time, which goes first, so the person doesn't make a second account by choosing another. The device keeps it and never sends it to the server.
- **The second step** for an account with two-step verification, after any of these: the authenticator app's code, a backup code, or its passkey, offering only what the account has and starting with the person's default, a passkey unless they chose the app, with "Use another method" for the rest. **`SecondStep`** shows that step on its own, for a page a provider sign-in comes back to that doesn't show `SignIn`.
- **The `Layout`'s** logo and app name ("Sign in to Acme") at the top, and its Help, Privacy and Terms links under the card. `SignIn::signed_in` shows the app's own screen once someone is signed in.

**`Account`** is the account page, like Clerk's `<UserProfile />`:

- **Profile:** the person's email addresses, with a Primary badge on the one their mail goes to; they add another with a code sent to it, make a confirmed one primary, or remove one. Then their connected accounts (Google, GitHub, any provider the server offers) to connect or disconnect, and their Solana wallets when the server takes them. When connecting finds another account of theirs, the page offers to merge it in, with or without its data. `Account::profile_details` adds the app's own name and picture fields at the top.
- **Security:** their password (set, change or remove, when the server takes passwords); their passkeys, named, with when each was created and last used, to add, rename or remove; two-step verification, with an authenticator app set up from a QR code drawn on the device, backup codes shown once, and which factor is asked for first ("Default", or "Make default"); then their active devices, each with its browser and version ("Chrome 131 on macOS"), where it was last used from, when it signed in and was last used, and a "This device" badge; signing out any of them, or every other one. Then their recent activity, newest first, and deleting the account once they type a phrase. `Account::on_deleted` says where to go once it's gone, such as a fresh sign-in page; `Account::delete_account(false)` hides it where the server's `[auth] account_deletion` is off.
- **Confirm it's you:** a change the server wants fresh proof for opens a dialog that offers the account's own factors (a passkey, the authenticator app, or a backup code), then goes through. When only a fresh sign-in will do, it says so.
- **The app's own pages**, such as Billing, after Security, with `Account::new().page("Billing", billing)`.

Every word comes from `Messages`, whose methods each have an English default. An app overrides the ones it changes, or answers all of them from `leptoskit_l10n`, and provides it with `provide_messages`.

Every screen draws with an `Appearance`:

- **Variables:** a light and a dark colour for each role (`primary`, `card`, `muted-foreground`, and the rest), the corner radii, and a typeface. Each colour is a CSS custom property with the appearance's colour as its fallback, so a stylesheet, or `Theme::set_color` in a native app, can recolour the screens too.
- **Elements:** more Tailwind classes for any part, such as `Element::PrimaryButton`. The keys are an enum, so a typo doesn't compile. A default class gives way to an app class that sets the same properties, so `bg-violet-600` replaces the default background in light and dark and on hover, with no `!important`.
- **Unstyled:** `Appearance::unstyled()` keeps only the classes each part needs to work, so the app's classes are the whole look.
- **Layout:** the app's logo and name, where the provider buttons go, and the footer's links.

leptoskit's Tailwind compiler reads classes when a screen renders, on every platform, so a class an app passes at run time works without a build step scanning for it. The default colours reach WCAG's 4.5:1 for text and 3:1 for field edges in light and dark, and a test keeps them there.

**`UserButton`** is the signed-in person's picture, or their initials, like Clerk's `<UserButton />`:

- **A menu** with their name and primary address at the top, then "Manage account", the app's own entries (`.item("Billing", go_to_billing)` or `.link("Help", url)`), and "Sign out".
- **"Manage account"** opens `Account` in a dialog, with the app's pages and profile details, or runs the app's own `.manage_account(..)`, such as going to a settings route, which reads better on a phone.
- **The app's** name and picture for the person, with `.name(..)` and `.picture(..)`, since they live in the app's tables; `.show_name(true)` shows the name beside the picture. It shows nothing while no one is signed in.

**`OrganizationSwitcher`** is the organization the session works in, like Clerk's `<OrganizationSwitcher />`, when the server has organizations:

- **A menu** with the organization and the person's role at the top, then "Manage organization", which opens `OrganizationProfile` in a dialog or runs the app's own `.manage_organization(..)`, their other organizations, their personal account, the invitations waiting for them with "Join", and "Create organization", which asks for a name in a dialog.
- **Switching** has the server keep the choice for the session and their next sign-in; `.on_switch(..)` runs after, to go to the organization's home, say. `.personal_account(false)` and `.create_organization(false)` take those entries away.

**`OrganizationProfile`** is the organization's page, like Clerk's `<OrganizationProfile />`: General, with its name, short name and logo, leaving it, and deleting it (owners only, after "Confirm it's you"), and Members, with everyone's roles, inviting people by email, and the invitations no one has answered. Each person sees what their role lets them change, and `.page(..)` adds the app's own pages. **`JoinOrganization`** is the page an invitation's link opens: who invited them to what, then Join or Decline, with the sign-in screen first for someone signed out. **`OrganizationSetup`** is the page a setup link opens, where an organization's IT admin sets up its domains, single sign-on, or directory sync without joining it, then says they're done.

For the app's support staff, its operators, two screens in `operator` work like the Users pages of Clerk's and Supabase's dashboards. **`operator::Users`** lists the accounts, searched by address, part of one, or ID, 50 at a time, with whether each is disabled or locked, and Open. **`operator::User`** shows one account whole, from its addresses and how it signs in to its devices, organizations, and activity naming who made each change, with Disable (asking why and for how long), Enable, Unlock, Sign out everywhere, Reset two-step verification, Sign in as them, and Delete account. **`operator::Organizations`** and **`operator::Organization`** do the same for organizations, with Make owner, Remove, the setup link for its IT admin, and Delete organization. Each asks before it acts, and `.routes(..)` reads the operator routes through another path, such as an admin site's.

With the `idp` feature, when the app lets other apps sign in with it, two more screens draw its side of that:

- **`Consent`** names the app that asks, the host it's served from when it names itself by a URL, what it may do, and where the person goes back to. It warns when the answer goes back to their own device, where any app could be listening, and allowing or cancelling sends them back.
- **`DeviceCode`** takes the code a CLI or a TV shows, or reads it from the link, then names the app and asks the person to check that the device shows the same code.

`Account` then lists the apps the person let use their account on its Security page, with Disconnect, and, with `.developer_apps()` when the server's developer portal is on, the apps they registered themselves on a Developers page. `SignIn::return_to` takes the sign-in page's `?return_to=`, to go back to `/oauth/authorize` once someone signs in.

## Use it

```rust
use leptoskit_auth_ui::Appearance;
use leptoskit_auth_ui::Element;
use leptoskit_auth_ui::Layout;
use leptoskit_auth_ui::Role;
use leptoskit_auth_ui::Variables;

let appearance = Appearance::default()
    .variables(
        Variables::default()
            .color(Role::Primary, "#6c47ff", "#8b6dff")
            .radius("0.75rem"),
    )
    .element(Element::PrimaryButton, "rounded-full")
    .layout(Layout::default().app_name("Acme").logo("/logo.svg", "Acme"));

// When the app starts, in the owner that holds the `QueryClient`:
leptoskit_auth_ui::provide(appearance);
```

Then draw the sign-in screen, the account page wherever the app keeps its settings, and the user button in the app's header:

```rust
use leptoskit_auth_ui::Account;
use leptoskit_auth_ui::OrganizationSwitcher;
use leptoskit_auth_ui::SignIn;
use leptoskit_auth_ui::UserButton;
use leptoskit_native::Element;
use leptoskit_native::IntoView;

fn sign_in() -> Element {
    SignIn::new().redirect_to("/sign-in").into_view()
}

fn settings() -> Element {
    Account::new().into_view()
}

fn header() -> Element {
    View()
        .class("flex-row items-center justify-between")
        .child(OrganizationSwitcher::new().into_view())
        .child(UserButton::new().name("Ada Lovelace").into_view())
}
```

With the `leptoskit` crate, turn on its `auth-ui` feature and use `leptoskit::auth_ui`.

## Learn more

- [Crate documentation](https://docs.rs/leptoskit_auth_ui)
- [leptoskit documentation](https://leptoskit.dev/docs/)
- [Repository](https://github.com/leptoskit/leptoskit)
- [Sign-in](https://leptoskit.dev/docs/guide/23-sign-in.html)
