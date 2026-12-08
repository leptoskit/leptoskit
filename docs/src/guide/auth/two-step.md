# Two-step verification

An emailed code proves someone can read the inbox, so whoever gets into a person's email can also get into their account. Two-step verification closes that gap: the person turns on an authenticator app, such as 1Password, Google Authenticator, or the iPhone's Passwords app, and from then on signing in asks for the six-digit code it shows after the emailed one.

It's optional unless you [require it](#require-it), and each person turns it on for themselves. The generated security screen does all of it; this page explains what that screen calls.

## Turn it on

```rust
use leptoskit::auth::client::confirm_totp;
use leptoskit::auth::client::enroll_totp;
use leptoskit::auth::client::use_mfa;

let status = use_mfa();                         // MfaStatus { totp, recovery_codes }
let enroll = use_mutation(enroll_totp());
let confirm = use_mutation(confirm_totp());

enroll.mutate(());                              // TotpSetup { secret, uri }
confirm.mutate(code_from_the_app);              // TotpConfirmation { session, recovery_codes }
```

1. `enroll_totp()` makes a new secret. Show its `uri` as a QR code for the phone's camera, and its `secret`, grouped for typing. `auth::client::qr_code(&setup.uri)` makes the code on the device, so the secret never goes to another service; draw its `path()` in a `Vector` (every platform but HarmonyOS draws one), or use its `svg()` on the web.
2. They add it to their app, and type the code it shows. `confirm_totp()` turns the authenticator on only if that code matches, so a mistyped secret never locks anyone out.
3. The first time, they also get ten **recovery codes**, such as `K7QMR-2XDPA`. Each signs in once, in place of the app, if the phone is lost. Show them once and ask the person to save them; the server keeps only their hashes.

Turning it on also emails the account, so the owner hears about it if it wasn't them.

Starting needs a recent sign-in, within ten minutes, so a session left open on a shared computer can't turn on an authenticator that locks the owner out. Otherwise it answers `reauthenticate`, and the screen asks the person to sign in again.

## Signing in with it

Once it's on, `verify_code()` answers `SignInStep::SecondFactor` instead of signing in. Finish with the code from the app, or a recovery code:

```rust
use leptoskit::auth::client::SignInStep;
use leptoskit::auth::client::complete_sign_in;

let finish = use_mutation(complete_sign_in());

// after verify answered SignInStep::SecondFactor(prompt):
finish.mutate(code);                            // the session query now holds the session
```

- The second step lasts five minutes and allows five attempts; then it answers `sign_in_expired`, and the person starts again from the email.
- An authenticator code works once, even within its 30 seconds, and codes from a phone whose clock is up to 30 seconds off still work.
- Using a recovery code signs out every other device and emails the account, since it usually means a lost phone.
- In the browser, the step is held in an `HttpOnly` cookie for its five minutes; in a native app, the client holds it in memory. Either way your code only passes the code.

## Sensitive actions: step-up

Some actions should need more than a session that was opened days ago: changing how someone signs in, deleting the account, or moving money. Guard them with step-up, which asks for a code from the authenticator again:

```rust
#[server]
pub async fn delete_account() -> Result<(), ServerFnError> {
	let me = auth::require_step_up(auth::STEP_UP_WINDOW)?;   // a code within the last ten minutes
	// …
	Ok(())
}
```

Without a recent code it fails with `step_up_required`. The screen then asks for a code, calls `step_up()`, and tries the action again:

```rust
use leptoskit::auth::client::step_up;

let confirm = use_mutation(step_up());
confirm.mutate(code);                           // then retry what asked for it
```

Step-up gives the session a new token, so one copied before stops working. In handlers outside server functions, `signed_in.require_step_up(auth::STEP_UP_WINDOW)?` does the same check.

## Turn it off, or make new codes

`disable_totp()` turns the authenticator off and deletes the recovery codes; `regenerate_recovery_codes()` replaces the codes, and the old ones stop working. Both need step-up first. Turning it off also signs out every other device and emails the account.

## Choose which comes first

An account with both an authenticator app and a passkey is asked for the passkey first, since a passkey can't be phished, and the screens keep the codes behind "Use another method". The person can choose the app instead: `set_default_factor()` takes `Factor::Totp` or `Factor::Passkey`, and from then on the second step and step-up start with it. The others still work. `use_mfa()` says which comes first in `default_factor`, and `Account` marks it "Default", with "Make default" on the other. Choosing a factor the account doesn't have, or recovery codes, which only stand in for the others, answers `unavailable_factor`. On the server it's `auth.set_default_factor(&me, factor)`. When the chosen factor is removed, the passkey comes first again.

## On every platform

Authenticator codes and recovery codes work the same in the browser and in native apps: the same functions, the same screens, and the same error codes. The only difference is where the session lives, which the client handles.

## How it's kept safe

- The authenticator's secret is encrypted in the database with AES-256-GCM-SIV under your `AUTH_ENCRYPTION_KEYS`, and bound to its account, so a copy of the database can't produce codes.
- Recovery codes are stored as keyed hashes, and every code is compared in constant time.
- Attempts are limited per account and per IP address, on top of the second step's own five.
- Every change, failed code, and recovery code use is recorded in the audit trail, and the account is emailed about changes.

## Require it

`mfa` in `[auth]` decides who must use two-step verification:

```toml
[auth]
mfa = "required" # everyone; the default is "optional"
required_for = ["Admin"] # or only people with these roles
```

For `required_for`, tell sign-in how to read an account's roles:

```rust
impl auth::Roles for User {
	async fn roles(db: &db::Db, account: db::Id<auth::Account>) -> auth::Result<Vec<String>> {
		let user = User::get(db, account.into()).await?;
		Ok(vec![user.role.to_string()])
	}
}

let auth = auth::Auth::from_config(&db, &config)?
	.on_sign_up::<User>()
	.roles::<User>()
	.build()?;
```

Someone who must use it, and hasn't, still signs in with their emailed code, but their session can only set up a passkey or an authenticator app, read its own status, and sign out. Everything else answers `mfa_required`, and your policies see no one. `use_mfa()` reports `required: true`, so the generated screens send them to the security screen; once a factor is on, the session works normally. The last passkey or authenticator of an account that must have one can't be removed (`last_sign_in_method`).

## Locked accounts

After 20 wrong second factors in a day (authenticator codes, recovery codes, or passkeys, at sign-in or step-up), the account is locked for an hour, and its owner is emailed: getting that far needed their emailed code, or a device they're signed in on. Signing in answers `locked` until then. Wrong emailed codes don't count, since anyone who knows an address can get those wrong. `Limits::failures_before_lock` and `Limits::lock_for` change this, and `auth.unlock(account, &request)` lifts a lock early.

When someone is locked out of their own two-step verification, such as after losing both their phone and their recovery codes, an administrator can check who they are another way and call `auth.reset_mfa(account, &request)`. It removes the account's authenticator, recovery codes, and passkeys, lifts any lock, signs out every device, and emails the account. The emailed code alone then signs them in.
