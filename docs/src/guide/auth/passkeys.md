# Passkeys

An emailed code can be phished: a fake site asks for it and passes it on. A passkey can't. It's a key pair the person's device makes for your site alone, unlocked with their fingerprint, face, or screen lock, and the browser only lets your origin use it. It's also faster than a code: one tap.

Passkeys need the `auth-passkeys` feature on your server's `leptoskit` dependency, and `[auth] origin`: its host is the relying party, so `https://myapp.com` makes passkeys that work on `myapp.com` and nowhere else. The feature builds OpenSSL from source the first time, which adds a minute or two to a clean build. Without it, the functions below still exist, and the server answers `unsupported`.

## Add one

From the security screen, after a recent sign-in (or step-up, once the account has a second factor):

```rust
use leptoskit::auth::client::add_passkey;

let add = use_mutation(add_passkey());
add.mutate(Some("Work laptop".into()));        // PasskeyAdded { passkey, session, recovery_codes }
```

The browser asks the person to confirm with their fingerprint, face, or screen lock. The passkey is named as given, or after the passkey provider that saved it, such as "1Password", "Apple Passwords", or "Google Password Manager", so the list matches what the person sees in their password manager. When the device doesn't say which provider it is, the passkey is named after the device, such as "Passkey on Safari on macOS". Like turning on an authenticator, adding one emails the account, moves the session to `aal2` with a new token, and gives an account without recovery codes ten of them, shown once.

## Sign in with one

```rust
use leptoskit::auth::client::PasskeyMode;
use leptoskit::auth::client::passkey_sign_in;

let passkey = use_mutation(passkey_sign_in());
passkey.mutate(PasskeyMode::Prompt);           // "Sign in with a passkey"
passkey.mutate(PasskeyMode::Autofill);         // offered in the email field's suggestions
```

No email address is needed: the device offers the person's passkeys for your site. `Autofill` waits for them to pick one from the email field's suggestions, so start it when the screen opens, and give the field `.autocomplete("username webauthn")`. `cancel_passkey_sign_in()` stops it when they choose another way. A passkey that checks who's holding the device is two factors at once, so passkey sign-in starts an `aal2` session, with no second step.

Once an account has a passkey, signing in with an emailed code asks for it as the second step, with `Factor::Passkey` first in the prompt's factors, unless the person [chose the authenticator app](two-step.md#choose-which-comes-first). `complete_sign_in_with_passkey()` finishes, and `step_up_with_passkey()` answers `step_up_required`. Recovery codes stand in for a lost passkey, as they do for a lost phone.

## Manage them

`use_passkeys()` lists them, newest first: each one's name, whether it's synced to the person's other devices, when it was added, and when it was last used. `rename_passkey()` renames one; `remove_passkey()` removes one after step-up, and signs out every other device.

## Keep the passkey manager in step

A passkey removed here stays in the person's passkey manager, which goes on offering it. Where the browser has the [WebAuthn Signal API](https://developer.chrome.com/docs/identity/webauthn-signal-api) (Chrome and Edge 132 and later, and [Safari 26](https://web-platform-dx.github.io/web-features-explorer/features/webauthn-signals/)), the client keeps the two in step for you:

- After each sign-in, each passkey added or removed, and each change of primary address, it asks `GET /auth/passkeys/signals` which passkeys the account still has, and tells the passkey manager. It stops offering the others, and shows the primary address on each one.
- Signing in with a passkey no account has answers `unknown_passkey`, "That passkey no longer signs in here", and the client tells the passkey manager to forget it.

A browser without the API isn't asked anything, so this costs the server nothing there, and native apps don't do it yet. Passkeys that came along when [two accounts merged](providers/readme.md#connecting-disconnecting-and-merging) keep the other account's user handle, so the passkey manager hears about both. Google Password Manager hides a passkey it's told is gone, and shows it again if a later list includes it. Apple's Passwords deletes it, keeping it in Recently Deleted for 30 days, and [a reported WebKit bug](https://www.corbado.com/blog/signal-api-ios-passkey-deletion-bug) can delete another account's passkey for the same site with it.

## Saved after a password sign-in

Where [passwords](passwords.md) are on, someone who signs in with one can come away with a passkey without being asked. Once the password, and the second step when the account has one, is done, the client asks the browser to let the password manager save a passkey quietly, with [conditional create](https://developer.chrome.com/docs/identity/webauthn-conditional-create). Google Password Manager in [Chrome on desktop](https://developer.chrome.com/blog/passkey-automatic-upgrades) and [on Android](https://developer.chrome.com/blog/automatic-passkey-creation-android), and [Apple Passwords in Safari 18 and later](https://www.corbado.com/blog/ios-18-passkeys-automatic-passkey-upgrades), do; other passkey managers decide for themselves, and a browser without it isn't asked. The password manager tells the person it saved one, and next time they can sign in with it instead.

The passkey is named as any other, appears in `use_passkeys()` with `automatic: true`, and the account is emailed, as when one is added by hand. Because nobody confirmed it with a fingerprint or screen lock when it was saved, it doesn't turn on two-step verification and brings no recovery codes: the account stays as it was until the person adds an authenticator or a passkey themselves. After that, it counts as a second step like any other passkey. Signing in with it later does check the person, so it signs in at `aal2` on its own.

The routes are `POST /auth/passkey/upgrade/options` and `POST /auth/passkey/upgrade`, for a session signed in within the last ten minutes. To keep password managers from saving passkeys on their own:

```toml
[auth]
automatic_passkeys = false # the routes then answer `unsupported`
```

## On every platform

| Platform                 | Passkeys                                                                                                                                                                     |
| ------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Web                      | Everything above; `Autofill` where the browser offers passkeys in suggestions, and saving after a password sign-in where the browser offers it                               |
| iOS and macOS apps       | Everything above with the system's passkey sheet, once your site vouches for the app; `Autofill` answers `unsupported`, and no passkey is saved after a password sign-in yet |
| Android apps             | Everything above with Credential Manager, once your site vouches for the app; `Autofill` answers `unsupported`, and no passkey is saved after a password sign-in yet         |
| Windows and Linux apps   | The same functions answer `unsupported`; listing, renaming, and removing still work                                                                                          |
| HarmonyOS (experimental) | As Windows and Linux                                                                                                                                                         |

The same passkey works on your site and in your apps, because they share the relying party: your site's host. A native app's text fields offer no passkey suggestions, so start `Autofill` anyway and let it fail quietly, as the generated screen does; the "Sign in with a passkey" button uses the sheet. [Native apps](../23-sign-in.md#native-apps) says how your site vouches for its apps.

## How it's kept safe

- The server stores only public keys. A copy of the database signs no one in.
- Each ceremony's challenge is kept on the server, encrypted, for five minutes, and works once, even when the answer is wrong. The browser holds only a random token in an `HttpOnly` cookie.
- Passkeys must verify their user when they sign in, and a signature counter that goes backwards, which can mean a cloned key, is refused. Only one a password manager saves on its own, right after a password sign-in, is accepted without the person present; it signs nobody in until it verifies them, and it isn't trusted as a second step until the person has chosen one themselves.
- A passkey from another site, or registered to another account, is refused, and the attempt recorded. One registered to an account since merged into this one signs in as this one.
