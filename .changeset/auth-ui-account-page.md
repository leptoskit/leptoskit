---
"leptoskit_auth_ui": minor
"leptoskit": minor
---

# Drop in an account page with `Account`

`leptoskit_auth_ui::Account` is a drop-in account page, like Clerk's `<UserProfile />`, on the web and natively. Call `leptoskit_auth_ui::provide(appearance)` once when the app starts, then draw `Account::new()` wherever the app keeps its settings.

- **Profile** lists the person's email addresses with Primary and Unconfirmed badges. They add another with a code sent to it, make a confirmed one primary, or remove one.
- **Security** lists their active devices ("Firefox 133 on macOS", "Lagos, NG · 203.0.113.9", "This device") with a sign-out button for each and for every other device, then their recent activity a page at a time, then deleting the account once they type "delete my account". `Account::delete_account(false)` hides that for apps that turn `[auth] account_deletion` off.
- A change the server wants fresh proof for opens a "Confirm it's you" dialog that offers only the factors the account has: a passkey, the authenticator app, or a backup code. Then the change goes through. When the server wants a fresh sign-in instead, the dialog says so and offers to sign out.
- `Account::page("Billing", billing)` adds the app's own pages after Security.

Every word comes from the new `Messages` trait, with English defaults for each method. Override the ones you change, or answer them from `leptoskit_l10n`, and pass yours to `provide_messages`. Each page's queries run only while it's shown. New `Element` parts (`Sidebar`, `SidebarHeader`, `Overlay`, `RowText`, `RowHeading`, `RowActions`) take classes like the rest.
