# Passwords

Some people expect a password, and some apps have audiences that do. Passwords are off unless you turn them on: passkeys and emailed codes sign people in just as well, with nothing on your server worth stealing. When you do turn them on, a password is one more way to sign in with the account's email address; it never replaces the others.

```toml
[auth.passwords]
enabled = true
min_length = 15 # the default; 8 is only enough when everyone has two-step verification
breach_check = false # the default; see below
confirm_new_devices = true # the default; see "On a new device"
```

Turn on the `auth-passwords` feature on your server's `leptoskit` dependency. `AuthBuilder::passwords(auth::PasswordOptions { … })` does the same in code.

## Setting one, and signing in

Someone signs up with an emailed code, as always, then sets a password while their sign-in is fresh (within ten minutes, or after step-up):

```rust
auth.set_password(&me, "correct horse battery staple", &request).await?;
let step = auth
	.sign_in_with_password(
		"ada@example.com",
		"correct horse battery staple",
		&request,
	)
	.await?;
```

`sign_in_with_password` answers like an emailed code: a session, or the second step when the account has two-step verification. On a device the account hasn't used, it may ask for an emailed code too: see [On a new device](#on-a-new-device). A password is one factor, so two-step verification and step-up work as they do after an emailed code. `remove_password(&me, …)` turns it off again; the account keeps its other ways to sign in. The routes are `POST /auth/password/sign-in`, `POST /auth/password` (set or change), `POST /auth/password/remove`, `POST /auth/password/reset`, and `GET /auth/password/config`, which says whether passwords are on and how long they must be.

## From the app

The client has the same functions on every platform:

```rust
use leptoskit::auth::client::EmailPassword;
use leptoskit::auth::client::sign_in_with_password;
use leptoskit::auth::client::use_password_settings;

let settings = use_password_settings(); // PasswordSettings { enabled, min_length, max_length }
let sign_in = use_mutation(sign_in_with_password());
sign_in.mutate(EmailPassword { email, password }); // SignInStep, as `verify_code()` answers
```

`set_password()` and `remove_password()` change the signed-in person's password, answering `step_up_required` or `reauthenticate` when their sign-in isn't fresh, as turning on an authenticator does; `reset_password()` takes a `PasswordReset { email, code, password }`, with the code from `send_code()`. Errors are `invalid_password`, `new_device` (below), `weak_password` (its message says what's wrong), and `rate_limited`.

| Platform                 | Passwords                                                                                                                                           |
| ------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------- |
| Web                      | Everything above, with the session in the `HttpOnly` cookie                                                                                         |
| iOS, Android, and macOS  | Everything above, with the session's tokens in the secure store                                                                                     |
| Linux                    | Everything above                                                                                                                                    |
| Windows                  | Everything above, for a host that registers the `http` and `secure-store` plugins; the generated runner can't host plugins yet and answers `config` |
| HarmonyOS (experimental) | Everything above, as for emailed codes                                                                                                              |
| Server rendering         | `password_settings()` reads in process; the others run in the browser and answer `server`                                                           |

When `[auth.passwords] enabled` is set, `leptoskit generate auth` turns on `auth-passwords` for your server and gives its screens password fields. The sign-in screen offers **Sign in with a password**, and **Forgot your password?** resets one with an emailed code. The security screen sets, changes, and removes the password, with the server's minimum length beside the field. The fields are `PasswordInput` elements, which hide what's typed on the web and in every native app, marked `current-password` or `new-password` so the browser's or the system's password manager fills and saves them. If you turn passwords on after generating the screens, run `leptoskit generate auth` again: it adds the fields to screens you haven't changed, and leaves the ones you have alone unless you pass `--force`.

## On a new device

Passwords get reused, phished, and leaked from other sites, and a leaked list gets tried against every app at once. So when the right password signs in on a device that hasn't signed in to the account before, and the account has no second step, the server emails the address a code and answers `AuthError::NewDevice` (`new_device`, "this device is new to your account, so we emailed you a code to confirm it's you"), as [Clerk](https://clerk.com/docs/guides/secure/device-trust) does. The code is an ordinary sign-in code: `verify_email_code` (or the client's `verify_code()`) with it signs in, and the device is known from then on, signed in or not. The email names the device and roughly where it was, such as "Chrome 133 on Windows near Lagos, NG", so someone who didn't sign in learns their password is known and is told to change it.

A device is known when one of the account's sessions, current or ended, came from it:

- A browser is known by its device cookie (`__Host-device`), which it's given at its first sign-in and keeps after signing out. A private window, or a browser whose cookies were cleared, is new each time.
- A native app is given a device key at its first sign-in, in `Tokens::device_key`. The client keeps it in the secure store beside the refresh token, past signing out, and sends it with each request as the `leptoskit-device` header.

An account with two-step verification is asked for that instead, so nothing is emailed; passkeys, providers, and emailed codes are never asked. The drop-in and generated sign-in screens move to the code by themselves, saying why. To let a password sign in alone anywhere, set `confirm_new_devices = false`, or `PasswordOptions { confirm_new_devices: false, … }`.

## The rules

They follow NIST SP 800-63B:

- at least `min_length` characters (15 by default) and at most 256, counted as characters, not bytes, with any characters at all, spaces and emoji included;
- no rules about mixing upper case, digits, or symbols, which make passwords harder to remember without making them harder to guess;
- not one of the most common passwords, from a list built into leptoskit, and not the email address, its name, or your app's name with a few digits added;
- with `breach_check = true`, not a password that has appeared in a data breach, as [Have I Been Pwned](https://haveibeenpwned.com/Passwords) knows. It's off by default because it's a request to another service. What's sent is the first 5 characters of the password's SHA-1 hash, never the password, and the answer is padded, so its size says nothing either. If the service can't be reached, the password is allowed on the other rules.

A refused password fails with `AuthError::WeakPassword`, naming the problem: too short, too long, too common, too close to the address or the app's name, or breached.

## Forgotten passwords

A reset is an emailed code plus a new password: send a code with `send_email_code` (the one sign-in uses), then

```rust
let step = auth
	.reset_password(
		"ada@example.com",
		&code,
		"a new and longer phrase",
		&request,
	)
	.await?;
```

The new password is checked before the code is used, so a refused one leaves the code working. A reset ends every session the account has, and starts a new one. When the account has two-step verification, it gets the second step first, and nothing changes until that succeeds, so someone who gets into the inbox still can't reset their way past an authenticator app or a passkey.

## How it's kept safe

- Passwords are hashed with Argon2id at OWASP's settings (19 MiB of memory, two passes), off your server's async threads. Each hash records its settings, so when they change, the hash is replaced the next time the person signs in.
- Passwords are compared after Unicode normalization (NFKC), so the same password typed on two keyboards matches.
- A wrong password and an address without an account or a password answer the same, `invalid_password`, in the same time.
- Each address gets 10 tries every 15 minutes. After 20 wrong passwords in a day, signing in with a password is paused for an hour for that address, whether or not it has an account, and the account's owner is emailed. Emailed codes, passkeys, and providers keep working, so nobody can lock someone out by guessing.
- Changing a password ends the account's other sessions; a reset ends all of them. Each change emails the account.
- A password signs in alone only on a device the account knows, unless the account has two-step verification or the app turns that off. Elsewhere it emails a code, within the same limits as sign-in codes, and only for the right password, so a guess emails nothing.
