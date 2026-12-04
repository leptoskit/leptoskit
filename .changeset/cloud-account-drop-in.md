---
"leptoskit_cloud_app": minor
"leptoskit_auth_ui": patch
---

# Cloud's account page is the drop-in Account

LeptosKit Cloud's `/account` is now `leptoskit::auth_ui::Account` in the console's own look, so the console gains what apps get from `lk generate auth`: email addresses with a primary one, connected accounts, passkeys named after their provider, an authenticator app and backup codes, devices with their browser and version, and recent activity. The username stays first on Profile, Sign out stays under the panel, and deleting the account stays off until it can hand over the person's organisations. The panel's colours are the console's tokens (`--lk-auth-<role>: var(--cloud-<token>)`), and while focus is in it, `/` and `W` stay in its fields.

`Account` no longer claims the `main` landmark (its page is a labelled region, since the app's page or a dialog holds it), and it's as tall as what it shows: stacked under its navigation on a phone, or in a scrolling page, it no longer grows to the window's height.
