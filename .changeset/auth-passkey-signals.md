---
"leptoskit_auth": minor
"leptoskit_auth_ui": patch
"leptoskit_cli": patch
---

# Passkey managers drop removed passkeys

The browser client now keeps the person's passkey manager in step with the server, through the [WebAuthn Signal API](https://developer.chrome.com/docs/identity/webauthn-signal-api), where the browser has it (Chrome and Edge 132 and later, Safari 26).

- After each sign-in, each passkey added or removed, and each change of primary address, it reads the new `GET /auth/passkeys/signals` (`PasskeySignals`) and tells the passkey manager which passkeys the account still has, and the name they show. It stops offering removed ones. A browser without the API asks nothing.
- Signing in with a passkey no account has answers `404 unknown_passkey` (`AuthError::UnknownPasskey`) instead of `passkey_failed`, and the client tells the passkey manager to forget it.
- A passkey that came along when two accounts merged now signs in on its own. It carries the other account's user handle, which sign-in used to refuse.
- `ErrorResponse::passkey_was_chosen()` says whether a passkey sign-in failed after the person picked a passkey. The drop-in `SignIn`, the generated sign-in page, and Huddle now show such a failure when it began in the email field's suggestions, not only from the "Sign in with a passkey" button.
