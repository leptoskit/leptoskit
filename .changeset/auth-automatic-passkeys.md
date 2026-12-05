---
"leptoskit_auth": minor
"leptoskit_auth_ui": patch
"leptoskit_cli": patch
"leptoskit_config": minor
"leptoskit_cloud": patch
---

# Password managers save passkeys after password sign-ins

After someone signs in with a password, and its second step when the account has one, the browser client asks the password manager to save a passkey quietly with WebAuthn conditional create. Google Password Manager in Chrome and Apple Passwords in Safari 18 and later do, so the next sign-in can use the passkey instead.

- `POST /auth/passkey/upgrade/options` and `POST /auth/passkey/upgrade` (`Auth::begin_passkey_upgrade`, `Auth::finish_passkey_upgrade`) take the saved passkey for a session signed in within ten minutes. The passkey is named like any other and the account is emailed.
- Nobody confirms a passkey saved this way, so `Passkey::automatic` and `PasskeyInfo::automatic` mark it, and it turns on no two-step verification and brings no recovery codes until the person adds an authenticator or a passkey themselves. Signing in with it still checks the person, at `aal2`.
- `[auth] automatic_passkeys = false` (or `AuthBuilder::automatic_passkeys(false)`) turns it off; the routes then answer `unsupported`.
- The drop-in Security screen and the generated one say "Saved by your password manager" beside such a passkey.

The auth tables gain `auth_passkeys.automatic`: run `lk db migration create` in apps with their own migrations.
