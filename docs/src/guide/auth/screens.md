# Build the sign-in screen

The sign-in screen is yours to design; `leptoskit::auth::client` supplies the behaviour, as [query and mutation scopes](../11-fetching-data.md). They are the same functions, taking the same arguments, on the web and in native apps on iOS, Android, macOS, Windows, and Linux. One screen works everywhere, and your code never asks which platform it's on.

First, tell the client where your server is. Call `configure` once, when the app starts, on every platform:

```rust
use leptoskit::auth::client::ClientConfig;
use leptoskit::auth::client::configure;

configure(
	ClientConfig::new()
		.origin("https://myapp.com")                 // where the server is
		.device_name("Ada's iPhone"),                // optional: this device in the device list
);
```

- **On the web**, the origin can be left out: the client talks to the page's own origin. If you set it, it must be that origin, because the session cookie belongs to it. Browsers are named in the device list from their user agent, so the device name is ignored.
- **In a native app**, the origin is required. Without it, every call fails with the error code `config`. The app also needs the `http`, `secure-store`, `passkeys`, and `web-auth` [plugins](../../platforms/plugins.md), with the same origin in the HTTP plugin's `origins`. `leptoskit new --auth` and `leptoskit generate auth` grant them; add your site's origin before you ship:

  ```toml
  [native]
  plugins = ["http", "secure-store", "passkeys", "web-auth"]

  [native.plugin-options.http]
  origins = ["https://myapp.com", "http://localhost:3000"]
  ```

  The generated iOS, Android, macOS, and Linux hosts register the plugins; Linux leaves out `passkeys`, which it doesn't have. The Windows and terminal runners can't host plugins yet: they build without them, with a warning, and the client answers `config` there. An app with its own Windows host can register them by hand; see the [plugin support matrix](../../platforms/plugin-inventory.md#storage-and-networking).

Then build the screen:

```rust
use leptoskit::auth::client::EmailCode;
use leptoskit::auth::client::send_code;
use leptoskit::auth::client::sign_out_mutation;
use leptoskit::auth::client::use_auth;
use leptoskit::auth::client::verify_code;
use leptoskit::query::use_mutation;

let auth = use_auth();                          // the session query
let send = use_mutation(send_code());
let verify = use_mutation(verify_code());
let sign_out = use_mutation(sign_out_mutation());

send.mutate(email.clone());                     // step 1: email a code
verify.mutate(EmailCode { email, code });       // step 2: sign in, or SignInStep::SecondFactor
```

- `auth.data()` is `Some(Some(session))` when signed in, and `Some(None)` when signed out.
- Signing in and out update that query, so everything that reads `use_auth()` re-renders, with no refetch.
- A failed step's `error()` is an `ErrorResponse`. Show its `message`, or match on its `error` code: for example, after `rate_limited`, disable the button for `retry_after` seconds. `network` means the server couldn't be reached.

What happens underneath depends on the platform, and none of it is yours to handle:

- **In the browser**, the session lives in the `HttpOnly` cookie, which scripts can't read, including any injected into your page. The client keeps nothing itself; each call is a request to your own origin that carries the cookie.
- **While the server renders a page**, `use_auth()` and `use_devices()` read the request's own session directly, so the first page already shows who is signed in. Signing in and out happen in the browser once the page loads.
- **In a native app**, the client keeps the short-lived access token in memory, and the refresh token in the platform's secure store, such as the Keychain on Apple platforms, so the person stays signed in when the app restarts. When the access token runs out, the client trades the refresh token for new ones and repeats the request, one trade at a time. If the session has ended, for example because the person signed out everywhere from another device, the client forgets its tokens, and `use_auth()` reports signed out. Signing out forgets the tokens even when the server can't be reached.

## Remember how they signed in

People forget whether they used Google or an emailed code last time, and a second account is often the result. `use_last_sign_in()` says how this device signed in last, so the screen can put that way first and mark it "Last used":

```rust
use leptoskit::auth::client::SignInMethod;
use leptoskit::auth::client::use_last_sign_in;

let last = use_last_sign_in();

match last.data().flatten() {
	Some(SignInMethod::Provider(provider)) => { /* "google": its button goes first */ }
	Some(SignInMethod::Email | SignInMethod::Password | SignInMethod::Passkey) => { /* … */ }
	Some(SignInMethod::Wallet(app)) => { /* "Phantom" */ }
	_ => { /* never signed in here */ }
}
```

Every first step that works keeps its way: an emailed code, a password (also after resetting it), a passkey, a provider, or a wallet. Linking a provider to an account that's already signed in doesn't count. The way stays on the device, in the browser's `localStorage` or a native app's secure store, and is never sent to the server: it's a hint for this screen, and no one else learns how the person signs in. Signing out keeps it, because the next sign-in is when it helps.

## Show where they're signed in

A "where you're signed in" screen lists each device, and lets the person end any of them: a lost phone, a shared computer, or everything at once after a scare. It works the same on every platform.

```rust
use leptoskit::auth::client::revoke_device;
use leptoskit::auth::client::revoke_other_devices;
use leptoskit::auth::client::sign_out_everywhere_mutation;
use leptoskit::auth::client::use_devices;

let devices = use_devices();                    // Vec<Device>, most recently used first
let revoke = use_mutation(revoke_device());
let others = use_mutation(revoke_other_devices());
let everywhere = use_mutation(sign_out_everywhere_mutation());

revoke.mutate(device.session.id);               // end one device; `true` if it was still signed in
others.mutate(());                              // end every device but this one
everywhere.mutate(());                          // end them all, this one included
```

Each `Device` has what you need to tell devices apart:

| Field                                        | Example               |                                                                                                                     |
| -------------------------------------------- | --------------------- | ------------------------------------------------------------------------------------------------------------------- |
| `session.device`                             | "Chrome on macOS"     | A label: the browser and system, or the `device_name` a native app sent                                             |
| `browser`, `browser_version`                 | "Edge", "131.0.2903"  | From the `User-Agent`. Browsers built on Chrome, such as Edge, Opera, and Samsung Internet, are named as themselves |
| `os`                                         | "macOS"               | iOS, iPadOS, Android, ChromeOS, Windows, macOS, or Linux                                                            |
| `kind`                                       | `DeviceKind::Desktop` | `Desktop`, `Phone`, `Tablet`, `App` for a native app or extension, or `Unknown`                                     |
| `ip_address`                                 | "203.0.113.9"         | Where it was last used from                                                                                         |
| `place`                                      | Lagos, `NG`           | That address's city and country, when an [edge says](../23-sign-in.md#serve-sign-in)                                |
| `session.created_at`, `session.last_seen_at` |                       | When it signed in, and when it was last used                                                                        |
| `current`                                    | `true`                | The device you're on                                                                                                |

The details follow the device: once a minute at most, a request from a new address notes it and its place, so a laptop that moves from home to the office shows the office, and a browser that updates shows its new version. Ending a device ends its session at once: its next request is signed out, and a native app's refresh token stops working with it. Each mutation refreshes the list, and signing out everywhere also clears the session query.

## Tell them about new sign-ins

When someone signs in from a device the account hasn't used, on a network it hasn't used either, the account's primary address gets an email: "New sign-in from Chrome 131 on macOS", saying roughly where and when, and what to do if it wasn't them. Both have to be new, so a new laptop at home, or a phone that travels, stays quiet, while someone else's computer somewhere else doesn't.

- **The device** is a browser's device cookie (`__Host-device`): a random key it gets at its first sign-in, and keeps for 400 days. It's never sent anywhere else, and says nothing about the browser but that it signed in before. A native app keeps a key like it in the secure store, given at its first sign-in and sent as the `leptoskit-device` header; one that has none yet, such as an app built before it got one, is known by its device name and `User-Agent`.
- **The network** is the same /24 for IPv4, or /48 for IPv6, as any of the account's earlier sign-ins, or the same city when [an edge says](../23-sign-in.md#serve-sign-in).
- An account's first sign-in never sends one, nor does a request whose address the server doesn't know.

It's a security notice like the others, so an `EmailRenderer` passed to `.email_renderer(…)` styles it. Turn it off with `new_sign_in_email = false` under `[auth]`, or `.new_sign_in_notices(false)` on the builder.

## Manage their email addresses

An account can have several addresses. Each one signs in with its emailed codes, and one, the primary address, gets the account's mail, such as security notices. People add an address by typing the code sent to it, so no one can claim an address they don't receive mail at.

```rust
use leptoskit::auth::ConfirmEmail;
use leptoskit::auth::EmailConfirmed;
use leptoskit::auth::client::add_email;
use leptoskit::auth::client::confirm_email;
use leptoskit::auth::client::make_email_primary;
use leptoskit::auth::client::remove_email;
use leptoskit::auth::client::use_emails;

let emails = use_emails();                      // Vec<EmailInfo>, the primary one first
let add = use_mutation(add_email());
let confirm = use_mutation(confirm_email());
let primary = use_mutation(make_email_primary());
let remove = use_mutation(remove_email());

add.mutate("ada@work.example".into());          // emails it a code
confirm.mutate(ConfirmEmail { email: "ada@work.example".into(), code });
primary.mutate(email.id);                       // send the account's mail there
remove.mutate(email.id);
```

Adding, choosing the primary address, and removing one need a recent sign-in or step-up, as connecting a provider does, and the primary address hears about each change. The primary address can be removed only when it's the last, and the account must keep a way to sign in. A new address becomes the primary one when the account has none, as after signing up with a provider that didn't [vouch for](providers/readme.md#which-addresses-a-provider-vouches-for) its address.

When another account already has the address, the code proved the person receives its mail, which signs in to that account anyway. So `confirm_email()` answers `EmailConfirmed::Merge`, and the account can be merged into this one, as [connecting a provider](providers/readme.md#connecting-disconnecting-and-merging) does, with that account's second factor when it has one. Where emailed codes don't sign in (`[auth] methods` leaves out `email`), it answers `email_in_use` instead.

## Show what happened lately

A "recent activity" list shows the person what happened to their account: each sign-in, failed attempt, new passkey, changed password, connected app, and so on, newest first, with the browser and roughly where it came from. Something they don't recognise is their cue to sign that device out and change what they need to.

```rust
use leptoskit::auth::ActivityQuery;
use leptoskit::auth::client::activity;
use leptoskit::auth::client::use_activity;

let newest = use_activity();                    // Vec<Activity>, 50 at most, newest first
let older = use_query(activity(), move || ActivityQuery { before: Some(last.id) });
```

Each `Activity` has its `kind` (an `EventKind`, such as `SignedIn` or `PasskeyAdded`), `at`, and a `detail` for some kinds, such as the name of a connected app. Like a [`Device`](#show-where-theyre-signed-in), it has the `browser`, `browser_version`, `os`, `ip_address`, and `place`. Asking for the entries `before` the last one pages back through the rest. On the server it's `auth.activity(account, before)`, and over HTTP `GET /auth/activity?before=<id>`. Each person sees only their own account's entries, and never a credential.

## Let them delete their account

People can delete their own account. Apple's and Google's stores require it of apps that let people make one ([Apple](https://developer.apple.com/support/offering-account-deletion-in-your-app), [Google Play](https://support.google.com/googleplay/android-developer/answer/13327111)), so it's on by default.

```rust
use leptoskit::auth::client::delete_account;

let delete = use_mutation(delete_account());
delete.mutate(());                              // gone: every device signed out, the session query `None`
```

It asks for proof first, as the other dangerous changes do: a [step-up](two-step.md#sensitive-actions-step-up) when the account has a second factor, otherwise a sign-in within the last 10 minutes. Until then it answers `step_up_required` or `reauthenticate`. Then the account goes for good: its sign-in methods, sessions, and history, the provider tokens it kept (revoked first, where providers allow it), and every row of yours whose foreign key to the account says `on_delete = cascade`. One audit entry, which names only the account's ID, says it went, and the address its mail went to hears that it's gone. On the server it's `auth.delete_own_account(&me, &request)`, and over HTTP `POST /auth/account/delete`.

Rows you keep after someone leaves, such as posts others replied to, or an account that mustn't go yet, such as the last owner of a team others are in, are yours to deal with in `OnDeleteAccount`. It runs in the transaction that deletes the account, before the account goes, so an error there deletes nothing:

```rust
impl auth::OnDeleteAccount for User {
	async fn on_delete_account(tx: &Tx, account: Id<auth::Account>) -> auth::Result<()> {
		if Team::query().filter(|team| team.owner_id.eq(account.into())).exists(tx).await? {
			return Err(auth::AuthError::delete_refused("hand your teams to someone else first"));
		}
		Post::update()
			.filter(|post| post.author_id.eq(Some(account.into())))
			.set(|post| post.author_id, None)
			.run(tx)
			.await?;
		Ok(())
	}
}

let auth = Auth::from_config(&db, &config)?.on_sign_up::<User>().on_delete_account::<User>().build()?;
```

The person sees your reason, with the error `delete_refused`. Where accounts are closed some other way, such as by your support team, turn it off with `account_deletion = false` under `[auth]`, or `.account_deletion(false)` on the builder; `auth.delete_account(account, &request)` still deletes one, for an administrator.
