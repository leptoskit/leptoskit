# Sign-in

Use [Monosecret](secrets.md) to manage the server and deployment credentials in this guide. New projects resolve their secret manifest automatically during development.

Sign-in is the part of an app where small mistakes are the most expensive. Session tokens get stored as they are, so a leaked database backup signs everyone in. A form says "no account with that email", which tells an attacker whose accounts exist. A code can be guessed because nothing counts the guesses. And one server function forgets to check who is asking.

`leptoskit::auth` handles all of these in one place, in your app's own database. It keeps only hashes of tokens and codes, gives the same answer for every address, and limits every attempt. It also tells your access policies who is signed in, so each table's rules apply on every query.

## Start from a template

Wiring sign-in by hand means a config table, a user table, server routes, and two screens, before anyone can sign in at all. leptoskit writes all of it for you, and the rest of this page explains each piece.

For a new app, pass `--auth`:

```sh
leptoskit new my_app --auth
cd my_app
leptoskit db migration create init
export AUTH_ENCRYPTION_KEYS="$(date +%Y-%m):$(openssl rand 32 | basenc --base64url | tr -d =)"
leptoskit dev
```

The app opens on a sign-in screen. Type any address, then open `/_leptoskit/mail` to read the code, which a debug build keeps instead of sending. Once you're signed in, the button at the top shows your initials and opens a menu: "Manage account" opens the account page, with your email addresses, [connected accounts](#sign-in-with-other-sites), [passkeys](#passkeys), [two-step verification](#two-step-verification), where you're signed in, and what happened lately, and "Sign out" signs you out. The home screen under it is a notes screen that calls the shared `Notes` and `AddNote` operations: it shows loading, empty, failed, and loaded states, validates the body, and reports the save result. Signing out drops it, and signing in as someone else clears the previous account's cached list before loading theirs; each account sees only its own notes because the server runs every operation as the caller. The browser keeps the list current over `/live`; native apps use the HTTP plugin and Refresh, and the Windows and terminal hosts report that they can't reach the server because they don't host plugins yet. The project has a SQLite database unless `--db postgres` picks Postgres, a `User` table that gets a row for each new account, and the server's routes and layer.

For an app you already have, generate the screens:

```sh
leptoskit generate auth
```

It mounts leptoskit's drop-in screens from `leptoskit::auth_ui`, in one module in an `auth/` folder beside your client crate's root source file (normally `src/auth/mod.rs`):

- **`SignIn`**: an emailed code, a passkey button and the email field's passkey suggestions, a "Continue with …" button with its mark for each provider, a password when the server takes them, an organization's [single sign-on](#single-sign-on) for an address at its domains, the second step when an account has one, and "Last used" on the way this device signed in before.
- **`Account`**: the account page, with email addresses, connected accounts, the password, passkeys, the authenticator app with its QR code and backup codes, where they're signed in, recent activity, and deleting the account.
- **`UserButton`**: the signed-in person's initials or picture, with a menu to manage the account or sign out.

The screens improve as leptoskit does. Restyle them in the module's `appearance()` with your colours and more Tailwind classes for any part, and reword them with `provide_messages`; the [`leptoskit_auth_ui` readme](https://docs.rs/leptoskit_auth_ui) shows how. To own every line instead, run `leptoskit generate auth --eject`, which writes the screens' source into `src/auth/`: a sign-in screen, a "where you're signed in" screen, and a security screen. A later run without `--eject` keeps ejected screens.

It also adds what they need:

- the `[auth]` table in `leptoskit.toml`, and the `auth`, `auth-ui`, and `query` features of `leptoskit` (ejected screens don't need `auth-ui`);
- `/sign-in` and `/account` routes, if your app uses the [file router](10-file-routes.md), or `/sign-in`, `/devices`, and `/security` for ejected screens;
- a `sign_in.rs` module beside the backend binary's root source file, if your app has a server and a database;
- for an app with iOS, Android, or macOS hosts, the `http` and `secure-store` plugins those hosts need, granted in `leptoskit.toml` and added to each host's `Cargo.toml`.

Run the command from the application directory containing `leptoskit.toml`. In a monorepo, select the application configuration before generating its sign-in files. In a Cargo workspace it follows `build.client_package` for the client and `build.server_package` for the backend (`app.name` by default), including globbed members, inherited dependencies, and custom `[lib]` or `[[bin]]` paths. The configuration can live in a nested app directory without its own `Cargo.toml`; the generated server still embeds that app's configuration. Set `build.backend = false` when sign-in is served elsewhere. If multiple packages could be the client, name one with `build.client_package` before generating.

Then it lists the few lines it can't add for you, such as putting the sign-in screen in front of your app. Running it again changes nothing, and a screen you've edited is kept unless you pass `--force`. With `--idp`, it also mounts the screens for [other apps signing in with yours](25-sign-in-with-your-app.md#build-the-consent-page): the consent and device pages, a sign-in page that goes back to the app that asked, and the person's connected apps on the account page. With `--eject` too, it writes their source.

Existing `mod auth;` and `mod sign_in;` declarations keep their formatting and visibility. An inline module or a `#[path]` override needs manual integration; the command stops before writing files, including with `--force`. Its setup reminders look for direct calls in the crate roots. Comments, example strings, and function references do not count. Calls hidden behind macros, aliases, or helper modules can still need a manual review. Finding calls does not prove that your startup path runs them, that the router serves sign-in, or that your database policies protect each account's rows. Check those separately on every platform you ship.

The screens are built from leptoskit's own components and Tailwind classes, on the [sign-in client](#build-the-sign-in-screen), so the same screens build and render in the browser and in native apps on every platform. They show a message while they load, show the server's error messages, and after too many attempts count down on the button until the server will take another.

In a native app the screens reach the server through the `http` plugin, keep the session with `secure-store`, and sign in with passkeys and other sites through `passkeys` and `web-auth` (see [native apps](#native-apps)). A project made with `--auth` grants all four, lets the HTTP plugin reach the development server, and looks for its server at the `SERVER` address in `my_app_app/src/lib.rs`, `http://localhost:3000` until you change it. Before you ship, set `SERVER` to your site and list it in the HTTP plugin's `origins`, as [Build the sign-in screen](#build-the-sign-in-screen) shows.

What happens on each platform:

- **Web:** signing in works as soon as the server runs.
- **iOS, Android, and macOS:** the generated apps register the plugins, so signing in works once the app can reach `SERVER`.
- **Linux:** the generated app registers `http`, `secure-store`, and `web-auth`, so signing in works once the app can reach `SERVER`. Sessions are kept in the desktop's Secret Service keyring, such as GNOME Keyring or KWallet. Linux has no platform passkeys, so passkey calls answer `unsupported` and people sign in with an emailed code or a provider.
- **Windows and the terminal:** these runners can't host plugins yet. They build without them, `leptoskit build` says so, and the screens show that sign-in isn't set up: every client call answers the error code `config`.

## Add the auth tables

Sign-in keeps its tables in your database as a [schema pack](22-database.md#tables-that-come-from-a-library). Turn on the `auth` feature next to your database feature, then add the pack in the crate that declares your tables:

```toml
leptoskit = { version = "…", features = ["auth", "db-postgres"] }
```

```rust
leptoskit::db::packs!(leptoskit_auth);
```

Your next `leptoskit db migration create` adds the tables, in the `auth` namespace:

| Table            | What it holds                                                                    |
| ---------------- | -------------------------------------------------------------------------------- |
| `accounts`       | One row per person: when they joined, and whether the account is disabled.       |
| `emails`         | The addresses each account has proved it receives mail at.                       |
| `sessions`       | Signed-in devices: hashes of their tokens, their lifetimes, and where they were. |
| `challenges`     | Codes in flight, as keyed hashes. They expire and work once.                     |
| `events`         | The audit trail: sign-ups, sign-ins, failures, and revocations, with IP address. |
| `rate_limits`    | Attempt counters, keyed by a hash, so the table holds no addresses.              |
| `totp`           | Each account's authenticator app secret, encrypted with the server's keys.       |
| `recovery_codes` | Each account's recovery codes, as keyed hashes. Each works once.                 |

## Connect your user table

Give your user table the account's key, so `Id<auth::Account>` names the user too. Deleting an account then deletes its user:

```rust
#[db::table(name = "users", public)]
pub struct User {
	#[db(on_delete = cascade)]
	pub id: Id<auth::Account>,
	pub name: String,
}
```

Create the user's row when the account is created, with `OnSignUp`. It runs inside the transaction that creates the account, so if it fails, nothing is created:

```rust
impl auth::OnSignUp for User {
	async fn on_sign_up(tx: &db::Tx, account: Id<auth::Account>, profile: &auth::Profile) -> auth::Result<()> {
		let name = profile.name.clone().unwrap_or_else(|| "New user".into());
		NewUser { id: account, name }.insert(tx).await?;
		Ok(())
	}
}
```

## Start the service

Describe sign-in in `leptoskit.toml`. Secrets never go in the file; each setting that needs one names the environment variable that holds it:

```toml
[auth]
origin = "https://myapp.com"
keys_env = "AUTH_ENCRYPTION_KEYS" # the default
idle_days = 14 # the default
absolute_days = 90 # the default
access_minutes = 15 # the default: how long a native app's access token works

[auth.mail]
from = "My App <hello@myapp.com>"
smtp_url_env = "SMTP_URL"
```

Build one `Auth` from it when the server starts, add your sign-up hook, and share it:

```rust
// Embedded, so the server needs no file at runtime.
let config = leptoskit::config::LeptoskitConfig::from_toml(
	include_str!("../../leptoskit.toml"),
	std::path::Path::new("my_app"),
)?;
let auth = auth::Auth::from_config(&db, &config)?
	.on_sign_up::<User>()
	.build()?;
```

`AUTH_ENCRYPTION_KEYS` holds the server's keys, newest first, as `id:key` pairs, where each key is 32 random bytes in base64url:

```sh
echo "AUTH_ENCRYPTION_KEYS=$(date +%Y-%m):$(openssl rand 32 | basenc --base64url | tr -d =)"
```

The newest key hashes new codes and encrypts new authenticator secrets, and any listed key checks or decrypts one. To rotate, put a new key first, keep the old one listed, and run `leptoskit auth rotate-keys` to re-encrypt what's stored. Recovery codes hashed with a removed key stop working, so ask people to make new ones before you remove it. Keep the variable in your secret store.

`Auth::builder(&db, keys)` configures the same things in code, for tests and for apps without a `leptoskit.toml`.

### Send email

`[auth.mail]` picks one way to send:

- **SMTP** (the `auth-smtp` feature): `smtp_url_env` names a variable holding a URL such as `smtps://user:password@smtp.example.com`, and `from` is who email comes from.
- **A webhook** (the `auth-webhook` feature): `webhook_url_env` and `webhook_secret_env` name a URL you control and its signing secret. Each email arrives there as JSON, `{ "type": "email", "from", "to", "subject", "text" }`, signed the way [Standard Webhooks](https://www.standardwebhooks.com) describes, and your endpoint sends it through any provider. Check the `webhook-signature` header before you trust a request.

With neither, a debug build keeps the newest 500 emails in the development mailbox, and a release build refuses to start rather than silently send nothing. Any other provider takes a few lines: implement `auth::Mailer`, and pass it to `.mailer(…)`.

## Sign in with an emailed code

One flow both signs in and signs up. Ask for a code, and the person receives one by email:

```rust
auth.send_email_code(&address, &request).await?;
```

The answer is the same for every valid address, whether or not it has an account, so the form can't be used to find out who has signed up. When the person types the code, check it:

```rust
match auth.verify_email_code(&address, &code, &request).await? {
	auth::SignInStep::SignedIn(sign_in) => {
		// sign_in.token goes to the device; sign_in.signed_up says whether the account is new
	}
	auth::SignInStep::SecondFactor(step) => {
		// the account has two-step verification: see below
	}
}
```

A code proves the address. If the address has an account, this signs in to it. If it doesn't, this creates the account and runs your `OnSignUp`. The rules on codes:

- A code is eight letters and digits, such as `K7QM-R2XD`. Case, spaces, and the dash don't matter.
- It works once, for 10 minutes, for its own address only. Asking for a new code retires the old one.
- After five wrong guesses it stops working. A wrong code, an expired code, and an address with no code all fail the same way, with `AuthError::InvalidCode`.

`request` is an `auth::RequestInfo`: the client's IP address and user agent. They're used for rate limits, the audit trail, and the device's label in a list of sessions, such as "Firefox on macOS".

## Serve sign-in

With the `server` feature, `Auth` serves the whole flow over HTTP. Add its routes, and its layer last, so that it wraps every route:

```rust
let auth = auth::Auth::builder(&db, keys)
	.origin("https://myapp.com")
	.mailer(my_mailer)
	.on_sign_up::<User>()
	.build()?;

let app = my_app_backend::router()
	.merge(auth.router())
	.leptos_routes(&options, routes, move || shell(app_options.clone()))
	.layer(auth.layer());
```

The layer resolves each request's session before any handler runs. Handlers then ask for what they need:

```rust
async fn drafts(me: auth::SignedIn, Extension(db): Extension<Db>) -> Result<Json<Vec<PublicPost>>, StatusCode> {
	// `db` acts for this request: its policies see `me`
	…
}
```

- `auth::SignedIn` answers `401` for a signed-out request, and `Option<auth::SignedIn>` accepts both.
- `Extension<Db>` is the database, acting for the request. Don't add your own `Extension(db)` as well.
- In a leptos server function, `auth::require_signed_in()?` and `auth::request_db()?` do the same.

The routes take and return JSON:

| Route                               | Body                  | Does                                                        |
| ----------------------------------- | --------------------- | ----------------------------------------------------------- |
| `POST /auth/email/send`             | `{ "email" }`         | Emails a code.                                              |
| `POST /auth/email/verify`           | `{ "email", "code" }` | Signs in, and sets the session cookie.                      |
| `POST /auth/refresh`                | `{ "refresh_token" }` | Trades a native app's refresh token for new tokens.         |
| `GET /auth/session`                 |                       | The current session, or `null`.                             |
| `POST /auth/sign-out`               |                       | Ends the current session, and clears the cookie.            |
| `GET /auth/sessions`                |                       | The person's signed-in devices, this one marked `current`.  |
| `POST /auth/sessions/revoke`        | `{ "id" }`            | Ends one of them.                                           |
| `POST /auth/sessions/revoke-others` |                       | Ends all but the current one.                               |
| `POST /auth/sessions/revoke-all`    |                       | Ends every one, this one included, and clears the cookie.   |
| `POST /auth/second-factor`          | `{ "code" }`          | Finishes signing in with an authenticator or recovery code. |
| `GET /auth/mfa`                     |                       | Whether an authenticator is on, and recovery codes left.    |
| `POST /auth/mfa/default`            | `{ "factor" }`        | Which second factor is asked for first.                     |
| `POST /auth/step-up`                | `{ "code" }`          | Confirms it's still the signed-in person.                   |
| `POST /auth/totp`                   |                       | Starts turning an authenticator app on.                     |
| `POST /auth/totp/confirm`           | `{ "code" }`          | Turns it on with a code from it.                            |
| `POST /auth/totp/disable`           |                       | Turns it off, after step-up.                                |
| `POST /auth/recovery-codes`         |                       | Replaces the recovery codes, after step-up.                 |

A failure answers with a status and `{ "error", "message" }`. `error` is a code to match on, such as `invalid_code` or `rate_limited`, and a rate-limited answer also says `retry_after`. The server's own failures, such as a database outage, say only that something went wrong.

**On the web,** the session lives in a cookie that scripts can't read: `HttpOnly`, `SameSite=Lax`, and over HTTPS, a `__Host-` cookie that only your exact origin can set. On plain `http://localhost` in development it is a plain `session` cookie, since browsers refuse `Secure` cookies there.

**In a native app** on iOS, Android, macOS, Windows, or Linux there are no cookies to lean on, so the app holds two tokens instead. The [sign-in client](#build-the-sign-in-screen) does all of the following for you; it matters only to code that calls the routes itself. Send `"transport": "bearer"` with the code, and optionally a `"device_name"` such as "Ada's iPhone" for the list of devices. The answer carries `tokens`:

```json
{ "access_token": "…", "refresh_token": "…", "expires_in": 900 }
```

- Send the **access token** with each request as `Authorization: Bearer …`. It works for 15 minutes; `access_minutes` changes that, up to an hour.
- Keep the **refresh token** in the platform's secure store, never in plain storage. Before the access token runs out, or after a `401`, trade it at `POST /auth/refresh` for a new pair. It works once: the old access token stops working at the same moment.
- Refresh one request at a time. If a refresh's response is lost, retrying with the same refresh token works for 30 seconds. After that, the server takes a second use as a sign that someone copied it, ends the session for every holder, and records a `refresh_reused` event; the app has to sign in again.

**Requests from other sites** that would change something are refused with `403`. A browser's `POST` must carry your origin in `Origin`, or `Sec-Fetch-Site: same-origin`. A request that has neither is allowed only if it has no session cookie, which is how native apps and scripts call. A request with `Authorization: Bearer` and no session cookie is allowed from any origin, because browsers never send that header on their own. Another origin may also ask for a code and sign in with `"transport": "bearer"`, which sets no cookie; only signing in for a cookie must come from your own site. That is how a [browser extension](../platforms/extension.md) signs in and calls from its own origin. Set `origin` to your site's URL; without it, a request must come from the host it was sent to.

The client's IP address, for rate limits, the audit trail, and the list of devices, is the connection's peer address. Behind a proxy, name the header it sets, such as `.client_ip_header("fly-client-ip")`. Only name a header your proxy always overwrites, since anyone can send one.

The list of devices can also say roughly where each one is, to the city. An edge network in front of the server can tell you, in headers it sets on each request:

```toml
[auth]
client_ip_header = "cf-connecting-ip"
location_headers = "cloudflare" # or "vercel", or "cloudfront"
```

| `location_headers` | Headers read                                          | Turn them on                                                                                                                                                                       |
| ------------------ | ----------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `"cloudflare"`     | `cf-ipcity`, `cf-ipcountry`                           | The ["Add visitor location headers"](https://developers.cloudflare.com/rules/transform/managed-transforms/reference/#add-visitor-location-headers) managed transform, for the city |
| `"vercel"`         | `x-vercel-ip-city`, `x-vercel-ip-country`             | Always [sent](https://vercel.com/docs/headers/request-headers#x-vercel-ip-city)                                                                                                    |
| `"cloudfront"`     | `cloudfront-viewer-city`, `cloudfront-viewer-country` | An [origin request policy](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/adding-cloudfront-headers.html) that includes them                                   |

As with `client_ip_header`, only name an edge that every request passes through, since anyone can send these headers to a server reachable directly. `.locate(EdgeHeaders::cloudflare())` does the same in code. Without an edge, look the address up yourself, such as in a GeoIP database you ship with the server:

```rust
auth::Auth::builder(&db, keys).locate(move |ip: Option<IpAddr>, _: &HeaderMap| {
	let city = cities.lookup(ip?)?;
	auth::Place::new(city.name.as_deref(), city.country_code.as_deref())
})
```

Only the city and the country are kept, never anything finer.

### In development

Two builder options make sign-in easy to try. Release builds don't have either, so they can't ship by accident:

- `.dev_mailbox()` keeps the newest 500 emails instead of sending them, and shows them at `/_leptoskit/mail`.
- `.dev_sign_in()` adds `POST /auth/dev/sign-in`, which takes `{ "email" }` and signs in to that address without a code, creating its account if needed.

## Build the sign-in screen

The sign-in screen is yours to design; `leptoskit::auth::client` supplies the behaviour, as [query and mutation scopes](11-fetching-data.md). They are the same functions, taking the same arguments, on the web and in native apps on iOS, Android, macOS, Windows, and Linux. One screen works everywhere, and your code never asks which platform it's on.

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
- **In a native app**, the origin is required. Without it, every call fails with the error code `config`. The app also needs the `http`, `secure-store`, `passkeys`, and `web-auth` [plugins](../platforms/plugins.md), with the same origin in the HTTP plugin's `origins`. `leptoskit new --auth` and `leptoskit generate auth` grant them; add your site's origin before you ship:

  ```toml
  [native]
  plugins = ["http", "secure-store", "passkeys", "web-auth"]

  [native.plugin-options.http]
  origins = ["https://myapp.com", "http://localhost:3000"]
  ```

  The generated iOS, Android, macOS, and Linux hosts register the plugins; Linux leaves out `passkeys`, which it doesn't have. The Windows and terminal runners can't host plugins yet: they build without them, with a warning, and the client answers `config` there. An app with its own Windows host can register them by hand; see the [plugin support matrix](../platforms/plugin-inventory.md#storage-and-networking).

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

### Remember how they signed in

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

### Show where they're signed in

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
| `place`                                      | Lagos, `NG`           | That address's city and country, when an [edge says](#serve-sign-in)                                                |
| `session.created_at`, `session.last_seen_at` |                       | When it signed in, and when it was last used                                                                        |
| `current`                                    | `true`                | The device you're on                                                                                                |

The details follow the device: once a minute at most, a request from a new address notes it and its place, so a laptop that moves from home to the office shows the office, and a browser that updates shows its new version. Ending a device ends its session at once: its next request is signed out, and a native app's refresh token stops working with it. Each mutation refreshes the list, and signing out everywhere also clears the session query.

### Tell them about new sign-ins

When someone signs in from a device the account hasn't used, on a network it hasn't used either, the account's primary address gets an email: "New sign-in from Chrome 131 on macOS", saying roughly where and when, and what to do if it wasn't them. Both have to be new, so a new laptop at home, or a phone that travels, stays quiet, while someone else's computer somewhere else doesn't.

- **The device** is a browser's device cookie (`__Host-device`): a random key it gets at its first sign-in, and keeps for 400 days. It's never sent anywhere else, and says nothing about the browser but that it signed in before. A native app keeps a key like it in the secure store, given at its first sign-in and sent as the `leptoskit-device` header; one that has none yet, such as an app built before it got one, is known by its device name and `User-Agent`.
- **The network** is the same /24 for IPv4, or /48 for IPv6, as any of the account's earlier sign-ins, or the same city when [an edge says](#serve-sign-in).
- An account's first sign-in never sends one, nor does a request whose address the server doesn't know.

It's a security notice like the others, so an `EmailRenderer` passed to `.email_renderer(…)` styles it. Turn it off with `new_sign_in_email = false` under `[auth]`, or `.new_sign_in_notices(false)` on the builder.

### Manage their email addresses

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

Adding, choosing the primary address, and removing one need a recent sign-in or step-up, as connecting a provider does, and the primary address hears about each change. The primary address can be removed only when it's the last, and the account must keep a way to sign in. A new address becomes the primary one when the account has none, as after signing up with a provider that didn't [vouch for](#which-addresses-a-provider-vouches-for) its address.

When another account already has the address, the code proved the person receives its mail, which signs in to that account anyway. So `confirm_email()` answers `EmailConfirmed::Merge`, and the account can be merged into this one, as [connecting a provider](#connecting-disconnecting-and-merging) does, with that account's second factor when it has one. Where emailed codes don't sign in (`[auth] methods` leaves out `email`), it answers `email_in_use` instead.

### Show what happened lately

A "recent activity" list shows the person what happened to their account: each sign-in, failed attempt, new passkey, changed password, connected app, and so on, newest first, with the browser and roughly where it came from. Something they don't recognise is their cue to sign that device out and change what they need to.

```rust
use leptoskit::auth::ActivityQuery;
use leptoskit::auth::client::activity;
use leptoskit::auth::client::use_activity;

let newest = use_activity();                    // Vec<Activity>, 50 at most, newest first
let older = use_query(activity(), move || ActivityQuery { before: Some(last.id) });
```

Each `Activity` has its `kind` (an `EventKind`, such as `SignedIn` or `PasskeyAdded`), `at`, and a `detail` for some kinds, such as the name of a connected app. Like a [`Device`](#show-where-theyre-signed-in), it has the `browser`, `browser_version`, `os`, `ip_address`, and `place`. Asking for the entries `before` the last one pages back through the rest. On the server it's `auth.activity(account, before)`, and over HTTP `GET /auth/activity?before=<id>`. Each person sees only their own account's entries, and never a credential.

### Let them delete their account

People can delete their own account. Apple's and Google's stores require it of apps that let people make one ([Apple](https://developer.apple.com/support/offering-account-deletion-in-your-app), [Google Play](https://support.google.com/googleplay/android-developer/answer/13327111)), so it's on by default.

```rust
use leptoskit::auth::client::delete_account;

let delete = use_mutation(delete_account());
delete.mutate(());                              // gone: every device signed out, the session query `None`
```

It asks for proof first, as the other dangerous changes do: a [step-up](#sensitive-actions-step-up) when the account has a second factor, otherwise a sign-in within the last 10 minutes. Until then it answers `step_up_required` or `reauthenticate`. Then the account goes for good: its sign-in methods, sessions, and history, the provider tokens it kept (revoked first, where providers allow it), and every row of yours whose foreign key to the account says `on_delete = cascade`. One audit entry, which names only the account's ID, says it went, and the address its mail went to hears that it's gone. On the server it's `auth.delete_own_account(&me, &request)`, and over HTTP `POST /auth/account/delete`.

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

## Two-step verification

An emailed code proves someone can read the inbox, so whoever gets into a person's email can also get into their account. Two-step verification closes that gap: the person turns on an authenticator app, such as 1Password, Google Authenticator, or the iPhone's Passwords app, and from then on signing in asks for the six-digit code it shows after the emailed one.

It's optional unless you [require it](#require-it), and each person turns it on for themselves. The generated security screen does all of it; this section explains what that screen calls.

### Turn it on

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

### Signing in with it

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

### Sensitive actions: step-up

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

### Turn it off, or make new codes

`disable_totp()` turns the authenticator off and deletes the recovery codes; `regenerate_recovery_codes()` replaces the codes, and the old ones stop working. Both need step-up first. Turning it off also signs out every other device and emails the account.

### Choose which comes first

An account with both an authenticator app and a passkey is asked for the passkey first, since a passkey can't be phished, and the screens keep the codes behind "Use another method". The person can choose the app instead: `set_default_factor()` takes `Factor::Totp` or `Factor::Passkey`, and from then on the second step and step-up start with it. The others still work. `use_mfa()` says which comes first in `default_factor`, and `Account` marks it "Default", with "Make default" on the other. Choosing a factor the account doesn't have, or recovery codes, which only stand in for the others, answers `unavailable_factor`. On the server it's `auth.set_default_factor(&me, factor)`. When the chosen factor is removed, the passkey comes first again.

### On every platform

Authenticator codes and recovery codes work the same in the browser and in native apps: the same functions, the same screens, and the same error codes. The only difference is where the session lives, which the client handles.

### How it's kept safe

- The authenticator's secret is encrypted in the database with AES-256-GCM-SIV under your `AUTH_ENCRYPTION_KEYS`, and bound to its account, so a copy of the database can't produce codes.
- Recovery codes are stored as keyed hashes, and every code is compared in constant time.
- Attempts are limited per account and per IP address, on top of the second step's own five.
- Every change, failed code, and recovery code use is recorded in the audit trail, and the account is emailed about changes.

### Require it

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

### Locked accounts

After 20 wrong second factors in a day (authenticator codes, recovery codes, or passkeys, at sign-in or step-up), the account is locked for an hour, and its owner is emailed: getting that far needed their emailed code, or a device they're signed in on. Signing in answers `locked` until then. Wrong emailed codes don't count, since anyone who knows an address can get those wrong. `Limits::failures_before_lock` and `Limits::lock_for` change this, and `auth.unlock(account, &request)` lifts a lock early.

When someone is locked out of their own two-step verification, such as after losing both their phone and their recovery codes, an administrator can check who they are another way and call `auth.reset_mfa(account, &request)`. It removes the account's authenticator, recovery codes, and passkeys, lifts any lock, signs out every device, and emails the account. The emailed code alone then signs them in.

## Passkeys

An emailed code can be phished: a fake site asks for it and passes it on. A passkey can't. It's a key pair the person's device makes for your site alone, unlocked with their fingerprint, face, or screen lock, and the browser only lets your origin use it. It's also faster than a code: one tap.

Passkeys need the `auth-passkeys` feature on your server's `leptoskit` dependency, and `[auth] origin`: its host is the relying party, so `https://myapp.com` makes passkeys that work on `myapp.com` and nowhere else. The feature builds OpenSSL from source the first time, which adds a minute or two to a clean build. Without it, the functions below still exist, and the server answers `unsupported`.

### Add one

From the security screen, after a recent sign-in (or step-up, once the account has a second factor):

```rust
use leptoskit::auth::client::add_passkey;

let add = use_mutation(add_passkey());
add.mutate(Some("Work laptop".into()));        // PasskeyAdded { passkey, session, recovery_codes }
```

The browser asks the person to confirm with their fingerprint, face, or screen lock. The passkey is named as given, or after the passkey provider that saved it, such as "1Password", "Apple Passwords", or "Google Password Manager", so the list matches what the person sees in their password manager. When the device doesn't say which provider it is, the passkey is named after the device, such as "Passkey on Safari on macOS". Like turning on an authenticator, adding one emails the account, moves the session to `aal2` with a new token, and gives an account without recovery codes ten of them, shown once.

### Sign in with one

```rust
use leptoskit::auth::client::PasskeyMode;
use leptoskit::auth::client::passkey_sign_in;

let passkey = use_mutation(passkey_sign_in());
passkey.mutate(PasskeyMode::Prompt);           // "Sign in with a passkey"
passkey.mutate(PasskeyMode::Autofill);         // offered in the email field's suggestions
```

No email address is needed: the device offers the person's passkeys for your site. `Autofill` waits for them to pick one from the email field's suggestions, so start it when the screen opens, and give the field `.autocomplete("username webauthn")`. `cancel_passkey_sign_in()` stops it when they choose another way. A passkey that checks who's holding the device is two factors at once, so passkey sign-in starts an `aal2` session, with no second step.

Once an account has a passkey, signing in with an emailed code asks for it as the second step, with `Factor::Passkey` first in the prompt's factors, unless the person [chose the authenticator app](#choose-which-comes-first). `complete_sign_in_with_passkey()` finishes, and `step_up_with_passkey()` answers `step_up_required`. Recovery codes stand in for a lost passkey, as they do for a lost phone.

### Manage them

`use_passkeys()` lists them, newest first: each one's name, whether it's synced to the person's other devices, when it was added, and when it was last used. `rename_passkey()` renames one; `remove_passkey()` removes one after step-up, and signs out every other device.

### Keep the passkey manager in step

A passkey removed here stays in the person's passkey manager, which goes on offering it. Where the browser has the [WebAuthn Signal API](https://developer.chrome.com/docs/identity/webauthn-signal-api) (Chrome and Edge 132 and later, and [Safari 26](https://web-platform-dx.github.io/web-features-explorer/features/webauthn-signals/)), the client keeps the two in step for you:

- After each sign-in, each passkey added or removed, and each change of primary address, it asks `GET /auth/passkeys/signals` which passkeys the account still has, and tells the passkey manager. It stops offering the others, and shows the primary address on each one.
- Signing in with a passkey no account has answers `unknown_passkey`, "That passkey no longer signs in here", and the client tells the passkey manager to forget it.

A browser without the API isn't asked anything, so this costs the server nothing there, and native apps don't do it yet. Passkeys that came along when [two accounts merged](#connecting-disconnecting-and-merging) keep the other account's user handle, so the passkey manager hears about both. Google Password Manager hides a passkey it's told is gone, and shows it again if a later list includes it. Apple's Passwords deletes it, keeping it in Recently Deleted for 30 days, and [a reported WebKit bug](https://www.corbado.com/blog/signal-api-ios-passkey-deletion-bug) can delete another account's passkey for the same site with it.

### Saved after a password sign-in

Where [passwords](#passwords) are on, someone who signs in with one can come away with a passkey without being asked. Once the password, and the second step when the account has one, is done, the client asks the browser to let the password manager save a passkey quietly, with [conditional create](https://developer.chrome.com/docs/identity/webauthn-conditional-create). Google Password Manager in [Chrome on desktop](https://developer.chrome.com/blog/passkey-automatic-upgrades) and [on Android](https://developer.chrome.com/blog/automatic-passkey-creation-android), and [Apple Passwords in Safari 18 and later](https://www.corbado.com/blog/ios-18-passkeys-automatic-passkey-upgrades), do; other passkey managers decide for themselves, and a browser without it isn't asked. The password manager tells the person it saved one, and next time they can sign in with it instead.

The passkey is named as any other, appears in `use_passkeys()` with `automatic: true`, and the account is emailed, as when one is added by hand. Because nobody confirmed it with a fingerprint or screen lock when it was saved, it doesn't turn on two-step verification and brings no recovery codes: the account stays as it was until the person adds an authenticator or a passkey themselves. After that, it counts as a second step like any other passkey. Signing in with it later does check the person, so it signs in at `aal2` on its own.

The routes are `POST /auth/passkey/upgrade/options` and `POST /auth/passkey/upgrade`, for a session signed in within the last ten minutes. To keep password managers from saving passkeys on their own:

```toml
[auth]
automatic_passkeys = false # the routes then answer `unsupported`
```

### On every platform

| Platform                 | Passkeys                                                                                                                                                                     |
| ------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Web                      | Everything above; `Autofill` where the browser offers passkeys in suggestions, and saving after a password sign-in where the browser offers it                               |
| iOS and macOS apps       | Everything above with the system's passkey sheet, once your site vouches for the app; `Autofill` answers `unsupported`, and no passkey is saved after a password sign-in yet |
| Android apps             | Everything above with Credential Manager, once your site vouches for the app; `Autofill` answers `unsupported`, and no passkey is saved after a password sign-in yet         |
| Windows and Linux apps   | The same functions answer `unsupported`; listing, renaming, and removing still work                                                                                          |
| HarmonyOS (experimental) | As Windows and Linux                                                                                                                                                         |

The same passkey works on your site and in your apps, because they share the relying party: your site's host. A native app's text fields offer no passkey suggestions, so start `Autofill` anyway and let it fail quietly, as the generated screen does; the "Sign in with a passkey" button uses the sheet. [Native apps](#native-apps) says how your site vouches for its apps.

### How it's kept safe

- The server stores only public keys. A copy of the database signs no one in.
- Each ceremony's challenge is kept on the server, encrypted, for five minutes, and works once, even when the answer is wrong. The browser holds only a random token in an `HttpOnly` cookie.
- Passkeys must verify their user when they sign in, and a signature counter that goes backwards, which can mean a cloned key, is refused. Only one a password manager saves on its own, right after a password sign-in, is accepted without the person present; it signs nobody in until it verifies them, and it isn't trusted as a second step until the person has chosen one themselves.
- A passkey from another site, or registered to another account, is refused, and the attempt recorded. One registered to an account since merged into this one signs in as this one.

## Passwords

Some people expect a password, and some apps have audiences that do. Passwords are off unless you turn them on: passkeys and emailed codes sign people in just as well, with nothing on your server worth stealing. When you do turn them on, a password is one more way to sign in with the account's email address; it never replaces the others.

```toml
[auth.passwords]
enabled = true
min_length = 15 # the default; 8 is only enough when everyone has two-step verification
breach_check = false # the default; see below
confirm_new_devices = true # the default; see "On a new device"
```

Turn on the `auth-passwords` feature on your server's `leptoskit` dependency. `AuthBuilder::passwords(auth::PasswordOptions { … })` does the same in code.

### Setting one, and signing in

Someone signs up with an emailed code, as always, then sets a password while their sign-in is fresh (within ten minutes, or after step-up):

```rust
auth.set_password(&me, "correct horse battery staple", &request).await?;
let step = auth.sign_in_with_password("ada@example.com", "correct horse battery staple", &request).await?;
```

`sign_in_with_password` answers like an emailed code: a session, or the second step when the account has two-step verification. On a device the account hasn't used, it may ask for an emailed code too: see [On a new device](#on-a-new-device). A password is one factor, so two-step verification and step-up work as they do after an emailed code. `remove_password(&me, …)` turns it off again; the account keeps its other ways to sign in. The routes are `POST /auth/password/sign-in`, `POST /auth/password` (set or change), `POST /auth/password/remove`, `POST /auth/password/reset`, and `GET /auth/password/config`, which says whether passwords are on and how long they must be.

### From the app

The client has the same functions on every platform:

```rust
use leptoskit::auth::client::EmailPassword;
use leptoskit::auth::client::sign_in_with_password;
use leptoskit::auth::client::use_password_settings;

let settings = use_password_settings();              // PasswordSettings { enabled, min_length, max_length }
let sign_in = use_mutation(sign_in_with_password());
sign_in.mutate(EmailPassword { email, password });   // SignInStep, as `verify_code()` answers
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

When `[auth.passwords] enabled` is set, `leptoskit generate auth` turns on `auth-passwords` for your server and gives its screens password fields. The sign-in screen offers **Sign in with a password**, and **Forgot your password?** resets one with an emailed code. The security screen sets, changes, and removes the password, with the server's minimum length beside the field. The fields are `PasswordInput`s, which hide what's typed on the web and in every native app, marked `current-password` or `new-password` so the browser's or the system's password manager fills and saves them. If you turn passwords on after generating the screens, run `leptoskit generate auth` again: it adds the fields to screens you haven't changed, and leaves the ones you have alone unless you pass `--force`.

### On a new device

Passwords get reused, phished, and leaked from other sites, and a leaked list gets tried against every app at once. So when the right password signs in on a device that hasn't signed in to the account before, and the account has no second step, the server emails the address a code and answers `AuthError::NewDevice` (`new_device`, "this device is new to your account, so we emailed you a code to confirm it's you"), as [Clerk](https://clerk.com/docs/guides/secure/device-trust) does. The code is an ordinary sign-in code: `verify_email_code` (or the client's `verify_code()`) with it signs in, and the device is known from then on, signed in or not. The email names the device and roughly where it was, such as "Chrome 133 on Windows near Lagos, NG", so someone who didn't sign in learns their password is known and is told to change it.

A device is known when one of the account's sessions, current or ended, came from it:

- A browser is known by its device cookie (`__Host-device`), which it's given at its first sign-in and keeps after signing out. A private window, or a browser whose cookies were cleared, is new each time.
- A native app is given a device key at its first sign-in, in `Tokens::device_key`. The client keeps it in the secure store beside the refresh token, past signing out, and sends it with each request as the `leptoskit-device` header.

An account with two-step verification is asked for that instead, so nothing is emailed; passkeys, providers, and emailed codes are never asked. The drop-in and generated sign-in screens move to the code by themselves, saying why. To let a password sign in alone anywhere, set `confirm_new_devices = false`, or `PasswordOptions { confirm_new_devices: false, … }`.

### The rules

They follow NIST SP 800-63B:

- at least `min_length` characters (15 by default) and at most 256, counted as characters, not bytes, with any characters at all, spaces and emoji included;
- no rules about mixing upper case, digits, or symbols, which make passwords harder to remember without making them harder to guess;
- not one of the most common passwords, from a list built into leptoskit, and not the email address, its name, or your app's name with a few digits added;
- with `breach_check = true`, not a password that has appeared in a data breach, as [Have I Been Pwned](https://haveibeenpwned.com/Passwords) knows. It's off by default because it's a request to another service. What's sent is the first 5 characters of the password's SHA-1 hash, never the password, and the answer is padded, so its size says nothing either. If the service can't be reached, the password is allowed on the other rules.

A refused password fails with `AuthError::WeakPassword`, naming the problem: too short, too long, too common, too close to the address or the app's name, or breached.

### Forgotten passwords

A reset is an emailed code plus a new password: send a code with `send_email_code` (the one sign-in uses), then

```rust
let step = auth.reset_password("ada@example.com", &code, "a new and longer phrase", &request).await?;
```

The new password is checked before the code is used, so a refused one leaves the code working. A reset ends every session the account has, and starts a new one. When the account has two-step verification, it gets the second step first, and nothing changes until that succeeds, so someone who gets into the inbox still can't reset their way past an authenticator app or a passkey.

### How it's kept safe

- Passwords are hashed with Argon2id at OWASP's settings (19 MiB of memory, two passes), off your server's async threads. Each hash records its settings, so when they change, the hash is replaced the next time the person signs in.
- Passwords are compared after Unicode normalization (NFKC), so the same password typed on two keyboards matches.
- A wrong password and an address without an account or a password answer the same, `invalid_password`, in the same time.
- Each address gets 10 tries every 15 minutes. After 20 wrong passwords in a day, signing in with a password is paused for an hour for that address, whether or not it has an account, and the account's owner is emailed. Emailed codes, passkeys, and providers keep working, so nobody can lock someone out by guessing.
- Changing a password ends the account's other sessions; a reset ends all of them. Each change emails the account.
- A password signs in alone only on a device the account knows, unless the account has two-step verification or the app turns that off. Elsewhere it emails a code, within the same limits as sign-in codes, and only for the right password, so a guess emails nothing.

## Sign in with other sites

Many people would rather "Continue with Google" than wait for an email. leptoskit has built-in definitions for Google, Apple, Microsoft, GitHub, Facebook, X, Discord, LinkedIn, GitLab, Slack, Twitch, Spotify, Reddit, Amazon, Dropbox, Bitbucket, Notion, Zoom, TikTok, and Yahoo, and signs in with any OpenID Connect provider, such as Okta, Auth0, Keycloak, or your company's Entra tenant, and with [another leptoskit app](auth/providers/leptoskit.md) by its address alone. Each has a [setup page](auth/providers/google.md).

Add one from the command line, which writes its `[auth.providers.<id>]` table and prints its setup steps:

```sh
leptoskit auth provider add google
leptoskit auth provider add company --issuer https://sso.example.com
leptoskit auth provider add myapp --app https://myapp.com
```

```toml
[auth.providers.google]
client_id_env = "GOOGLE_CLIENT_ID"
client_secret_env = "GOOGLE_CLIENT_SECRET"

[auth.providers.company]
name = "Company SSO"
issuer = "https://sso.example.com"
client_id_env = "COMPANY_CLIENT_ID"
client_secret_env = "COMPANY_CLIENT_SECRET"
```

Then turn on the `auth-providers` feature on your server's `leptoskit` dependency. `Auth::from_config` reads each provider's secrets from the variables it names; `AuthBuilder::provider(auth::Provider::google(…))` does the same in code.

### Signing in

```rust
use leptoskit::auth::StartProvider;
use leptoskit::auth::client::provider_outcome;
use leptoskit::auth::client::sign_in_with_provider;
use leptoskit::auth::client::use_providers;

let providers = use_providers();               // [ProviderInfo { id: "google", name: "Google" }, …]
let start = use_mutation(sign_in_with_provider());
start.mutate(StartProvider { provider: "google".into(), redirect_to: Some("/notes".into()), prompt: None });
```

`prompt` asks the provider what to show before it answers. `Some(Prompt::Login)` signs the person in again even when someone is signed in there already, so they can switch accounts. `Some(Prompt::SelectAccount)` shows the provider's account picker. `None` lets the provider decide, which usually means it reuses whoever is signed in there. It is OpenID Connect's `prompt` parameter, and a provider that doesn't know it ignores it.

The page goes to the provider's sign-in page, and comes back to `redirect_to` (a path on your site; anything else is refused) with the outcome in its query, which `provider_outcome()` reads. A native app opens the provider's page in the system browser instead, or Sign in with Apple's own sheet for Apple on an Apple device; the mutation resolves once it's back, and then `provider_outcome()` says the same:

| Outcome            | Meaning                                                                                   |
| ------------------ | ----------------------------------------------------------------------------------------- |
| `SignedIn`         | Signed in, or signed up                                                                   |
| `SecondFactor(..)` | The account has two-step verification; finish with a code or a passkey, as after an email |
| `EmailInUse`       | Another account already has the provider's email address; see below                       |
| `Linked`           | Connected to the signed-in account                                                        |
| `AlreadyLinked`    | It was connected already                                                                  |
| `Merge`            | It belongs to another account here, which can be merged into this one                     |
| `Failed(code)`     | It didn't work: `cancelled`, `sign_in_expired`, `provider`, `locked`, …                   |

Who someone is at a provider is the provider's own ID for them, never their email address: some providers let people set any address, and trusting it is how accounts get taken over. So a provider sign-in never signs in to an account just because the email matches. When it does match, the outcome is `EmailInUse`: the person can sign in to that account with their email and connect the provider from its security screen, or `continue_provider_sign_up()` for a separate account without that address. Only an address the provider vouches for joins the account confirmed, or can match another account.

### Which addresses a provider vouches for

Most providers checked an address once, when the person made their account there, and still say so after the mailbox has changed hands; some let an administrator set any address. Believing them would let someone claim an address before its owner signs up. So each provider has an `email_trust`, which says which of its addresses it vouches for:

| `email_trust`     | Which addresses count                                                                                                             |
| ----------------- | --------------------------------------------------------------------------------------------------------------------------------- |
| `"authoritative"` | Only those it hosts itself and says it checked: Gmail and Google Workspace addresses at Google; iCloud and Hide My Email at Apple |
| `"verified"`      | Any it says it checked: the ID token's `email_verified`, its API's flag, or Microsoft's `xms_edov`                                |
| `"never"`         | None                                                                                                                              |

Google and Apple are `"authoritative"`, as [Google advises](https://developers.google.com/identity/gsi/web/guides/verify-google-id-token), and every other provider is `"never"`. To believe a provider's flag, such as your company's own sign-in or GitHub's, set it in its table, or with `Provider::email_trust(EmailTrust::Verified)` in code:

```toml
[auth.providers.github]
client_id_env = "GITHUB_CLIENT_ID"
client_secret_env = "GITHUB_CLIENT_SECRET"
email_trust = "verified"
```

Only Google and Apple host the addresses they vouch for, so `"authoritative"` on any other provider is a configuration error. Microsoft's ID tokens have no `email_verified`: with `"verified"`, its `xms_edov` claim counts, which says the person's organization verified the address's domain, and which Microsoft sends only when your app registration asks for it as an optional claim.

An address the provider doesn't vouch for is kept on the connected account, and the person adds it by typing a code sent to it, as in [managing addresses](#manage-their-email-addresses). `use_identities()` says which addresses are waiting: a connected account whose `email_confirmed` is false has one to offer.

```rust
let waiting = identities.iter().find(|identity| !identity.email_confirmed).and_then(|identity| identity.email.clone());

if let Some(address) = waiting {
    add.mutate(address);                        // "Add it to your account?": emails it a code
}
```

So signing up with GitHub stays one tap, and the address joins the account once the person shows they receive its mail. Addresses already on accounts stay there.

### A fresh sign-in for a dangerous action

Before something hard to undo, such as a message to everyone, an app can ask the provider to sign the person in again and to prove they did so recently. On the server, start the sign-in with `ProviderOptions::fresh`, which sends OpenID Connect's `prompt=login` and `max_age`:

```rust
use std::time::Duration;

use leptoskit::auth::ProviderOptions;

// In an axum handler: a 303 to the provider, with the cookie that binds the flow to this browser.
auth.provider_sign_in_redirect("main", Some("/danger"), ProviderOptions::fresh(Duration::from_mins(5)), &request).await
```

`Auth::start_provider_with` does the same and returns the URL and the binding, for a route that sets the cookie itself. `ProviderOptions::new().max_age(…)` asks for the maximum age without `prompt=login`.

When the provider sends the person back, the ID token must carry `auth_time`, and it must be no older than `max_age`, with a minute's leeway for clocks that disagree. A token without it, with one older, or with one in the future fails the sign-in with `Failed("provider")`, and the person stays signed in as they were. The `max_age` is kept with the flow on your server, beside its nonce, so a browser that removes it from the provider's address doesn't loosen it. Only providers that issue ID tokens can say when someone signed in, so asking another provider, such as GitHub, for a `max_age` is refused with `unsupported` before the sign-in starts.

A session that a fresh sign-in starts is dated by the provider's `auth_time`. Then `me.authenticated_within(window)` answers "did this person sign in within `window`?", and `SignedIn::authenticated_at` says when. To date every session from a provider that way, not only fresh ones, set `Provider::trust_auth_time(true)`. Every sign-in through it then needs an `auth_time`, and a session can start already older than the time since it began here. That's how the [admin](32-admin.md#a-fresh-sign-in-for-dangerous-actions) knows how long ago someone last signed in at your site. Without either, a session is dated by when it started here, as before, whatever the provider says. Only a provider that issues ID tokens has an `auth_time` to trust, so `build()` refuses `trust_auth_time(true)` on any other, such as GitHub. When the account has a second factor, the session that the code finishes is dated by the provider's `auth_time` too, not by when the code was typed.

**What `authenticated_within` proves.** It says when the session's owner last signed in, as far as this server knows, which is not always when they last proved who they are. A session is dated by the provider's `auth_time` only after a fresh sign-in, or with a provider set to `trust_auth_time`; every other session is dated by when it started here. So someone at a laptop its owner left open can start a session that counts as fresh without knowing any secret: with a provider the browser is still signed in to, which answers at once and never says when, or with a code sent to an inbox that's open in the next tab. A passkey, a password, or a provider with `trust_auth_time` does prove it. For an action that must not happen without its owner, ask for a second factor too, with `me.require_step_up(window)`, or turn off the ways to sign in that prove nothing for the accounts that matter.

**Signing in for an app that asked for a fresh sign-in.** When your site is a provider itself, with `leptoskit_idp`, and an app asks it for `prompt=login` or a `max_age`, `/oauth/authorize` sends the person to your sign-in page with `return_to` back to `/oauth/authorize`, saying the `max_age` and, when it asks them to sign in again, a `login_after`. A provider sign-in started with that `return_to` as its `redirect_to` passes the request on: the provider is asked for the same `max_age`, and with `login_after` for `prompt=login`, and the sign-in fails unless its ID token's `auth_time` says it happened that recently. The session is dated by that `auth_time`, so a sign-in from days ago at Google can't come back looking like one from now. A provider without ID tokens, such as GitHub, can't say when, so it's refused with `unsupported` for such a sign-in: the person signs in another way. Your sign-in page must pass `return_to` on to `sign_in_with_provider` as `redirect_to` for this, and it only covers sign-ins on their way back to the request: someone at an open laptop can still start an ordinary sign-in from another page and then go back, so the limits above still hold.

### Connecting, disconnecting, and merging

From the security screen, `link_provider()` connects a provider to the signed-in account, after a recent sign-in or step-up. `use_identities()` lists connected accounts, and `unlink_identity()` disconnects one, as long as the account keeps a way to sign in.

If the provider's account already has its own account here, say from signing up with GitHub months ago, the outcome is `Merge`. `use_merge_offer()` describes the other account, with a preview of its data, and `merge_accounts()` merges it after the person confirms, with `confirm: true`:

```rust
use leptoskit::auth::MergeMode;
use leptoskit::auth::client::MergeInput;
use leptoskit::auth::client::merge_accounts;

let merge = use_mutation(merge_accounts());
merge.mutate(MergeInput { mode: Some(MergeMode::BringData), confirm: true, code: Some(code_from_its_authenticator), ..MergeInput::default() });
```

Merging moves the other account's email addresses, connected accounts, passkeys, and wallets here, and either brings its data along, as your tables' `on_account_merge` strategies say, or deletes it. It can't be undone, and needs a recent sign-in or step-up on this account and the other account's second factor when it has one. [Merging accounts](auth/merging.md) covers both modes, the preview, and your own merge code.

### Call a provider's API

Signing in only needs to know who someone is, so leptoskit forgets a provider's tokens once sign-in is done. When your app also calls the provider's API for the person, such as listing their GitHub repositories, keep the tokens with `store_tokens`:

```toml
[auth.providers.github]
client_id_env = "GITHUB_CLIENT_ID"
client_secret_env = "GITHUB_CLIENT_SECRET"
scopes = ["read:user", "user:email", "repo"]
store_tokens = true
```

Then, on your server, ask for an access token whenever you need one:

```rust
let Some(github) = auth.provider_access_token(me.account, "github").await? else {
	// Not connected, or the grant ended: ask them to connect GitHub again with `link_provider()`.
	return Err(MyError::ConnectGitHub);
};
let repositories = client
	.get("https://api.github.com/user/repos")
	.bearer_auth(&github.access_token)
	.send()
	.await?;
```

- The tokens are encrypted with `AUTH_ENCRYPTION_KEYS` and tied to the connected account they came with, so a copy of the database calls no one's API. Nothing reads them directly, not even their owner; `leptoskit auth rotate-keys` re-encrypts them with the rest.
- An access token about to expire is refreshed first. Where a provider needs asking for a refresh token (Google's `access_type=offline`, the `offline_access` scope for Microsoft and OpenID Connect providers, X's `offline.access`, Dropbox's offline access, Reddit's permanent grant), sign-in asks for it when `store_tokens` is on. When the provider has ended the grant, the tokens are deleted and the answer is `None`.
- Disconnecting the provider, merging its account into another, or `auth.delete_account(account, &request)` deletes the tokens, and revokes them at providers that let apps do that: Google, Apple, X, Discord, LinkedIn, GitLab, Twitch, Reddit, Zoom, TikTok, Yahoo, and any OpenID Connect provider whose discovery document names a `revocation_endpoint`. Apple asks apps to revoke its tokens when someone deletes their account.
- It runs on the server only; the client functions never see the tokens, on any platform.

A provider configured with `userinfo = true` (OpenID Connect issuers only) fetches `/userinfo` with the access token right after the code exchange, checks its `sub` against the ID token's, and makes the merged claims available to your [`SignInGate`](#who-may-sign-in). For an issuer that releases roles or other claims about a person only there — such as your own site, signing an admin app in.

### Who may sign in

Some apps shouldn't take sign-ins except through your main site, and some shouldn't take them from everyone. `[auth] methods` names the ways people may sign in:

```toml
[auth]
methods = [
	"oidc:main",
] # or "email", "password", "passkey", "wallet", or a provider's id
```

Everything not named is off: its routes answer 404, and the sign-in pages read none of it. Leave `methods` out to keep every way on, which is the default.

To refuse people rather than methods — an admin app that only your admins may enter — register `AuthBuilder::gate(AdminGate)`, whose `SignInGate::check(&tx, &attempt)` sees the method, the provider's subject, and the provider's claims (`attempt.roles()` reads the `roles` claim your own site releases through `leptoskit_idp`), on the sign-in's own transaction. A refusal makes no session and no account, and the sign-in page gets the `not_allowed` error code. [An admin app that signs in through yours](25-sign-in-with-your-app.md#use-your-sites-sign-in-for-an-admin-app) puts all of this together.

For pages and functions only some roles may use, guard with `auth::require_role("admin")?` in a server function, extract `auth::WithRole<Admin>` in an axum handler, or call `auth.require_role(&me, "admin").await?`. Roles are read on every call through the `Roles` hook, so a role taken away applies at once.

### On every platform

| Platform                 | Third-party sign-in                                                                                                                                    |
| ------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Web                      | Everything above                                                                                                                                       |
| iOS and macOS apps       | Everything above, in an `ASWebAuthenticationSession`; Apple through Sign in with Apple's own sheet                                                     |
| Android apps             | Everything above, in Chrome's Auth Tab (Chrome 137 or later as the default browser); with another browser the outcome is `Failed("unsupported")`       |
| Linux apps               | Everything above in the default browser, which comes back to the app on a loopback address                                                             |
| Windows apps             | Everything above in the default browser, for a host that registers `web-auth` itself; the generated runner can't host plugins yet and answers `config` |
| HarmonyOS (experimental) | `sign_in_with_provider()` and `link_provider()` answer `config`; listing and disconnecting work                                                        |

Your providers need no extra setup for apps: the provider sends the browser back to your site's `/auth/callback/…` address, as for the web, and your site sends it on to the app.

### How it's kept safe

- Every flow uses PKCE (`S256`), except with Notion and TikTok, whose web sign-ins don't take it, a random `state`, and, for OpenID Connect, a `nonce`. They're kept on the server, encrypted, for ten minutes, and the browser keeps only a random token in an `HttpOnly` cookie, so a sign-in only finishes in the browser that started it.
- ID tokens must be signed by a key the provider publishes (RS256, PS256, ES256, ES384, or EdDSA; never `none` or a shared secret), for your client, from the right issuer (for Microsoft, the person's own tenant), unexpired, and with the flow's nonce. A flow that asked for a `max_age`, or a provider set to `trust_auth_time`, also needs a recent enough `auth_time`, checked against the `max_age` the server kept, not the one in the browser's address.
- An address joins an account, or makes a sign-up ask about another account, only when the provider vouches for it by its [`email_trust`](#which-addresses-a-provider-vouches-for); by default only Google and Apple do, for the addresses they host.
- Apple posts its answer from its own site, which `SameSite` cookies don't follow, so that post only gets a page that posts it again from your site; it never signs anyone in by itself.
- Provider secrets come from environment variables; Apple's client secret is signed for each request from your `.p8` key, so there's nothing to rotate.
- A native app signs in in the system browser, never a web view inside the app, so the app never sees the person's password at the provider. Your site sends the browser back to the app with the provider's answer, and the app finishes with a token that never left it: an answer intercepted on the way, or a sign-in link someone else started, signs no one in. The app's return address must be one of its own: `<package id>:/auth/native/return`, your site's `/auth/native/return`, or a loopback address on the device.
- Sign in with Apple on the device must return an ID token signed by Apple, for your app's bundle ID, with the nonce your server issued for that sign-in.

## Native apps

The apps sign in through two [plugins](../platforms/plugins.md), and your site vouches for them, so that their passkeys are your site's.

| Plugin     | What it does                                                      | iOS and macOS                | Android                       | Windows and Linux                |
| ---------- | ----------------------------------------------------------------- | ---------------------------- | ----------------------------- | -------------------------------- |
| `passkeys` | Makes and uses passkeys; Sign in with Apple                       | `ASAuthorization`            | Credential Manager; no Apple  | Unavailable                      |
| `web-auth` | Signs in with other sites in the system browser, never a web view | `ASWebAuthenticationSession` | Auth Tab, Chrome 137 or later | The default browser, on loopback |

`leptoskit new --auth` and `leptoskit generate auth` grant both. To make passkeys work in the apps, tell `[native]` who signs them, and serve what that generates from your site:

```toml
[native]
package_id = "com.example.notes" # the bundle ID and Android application ID
apple_team_id = "ABCDE12345" # the team that signs the iOS and macOS apps
android_certificates = [ # keytool -list -v prints these as SHA-256
	"AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89",
]
```

```rust
let app = backend::router()
	.merge(auth.router())
	.merge(sign_in::associations()?)          // the generated sign-in module's
	.layer(auth.layer());
```

With these, your site serves `/.well-known/apple-app-site-association` and `/.well-known/assetlinks.json`, made from the IDs above, so they can't fall out of step with the apps. `leptoskit::server::app_associations(&config.native)` does the same for a server written by hand. The sign-in service reads the same `[native]` table: it accepts passkeys from the Android app signed with those certificates, and Sign in with Apple ID tokens for that bundle ID.

On each platform:

- **iOS and macOS:** add the associated domain `webcredentials:myapp.com` (your site's host) to the app in Xcode, and the Sign in with Apple capability if you offer Apple. The generated Xcode projects don't add entitlements yet. Without the domain, passkey calls fail with `passkey_failed`; providers still work.
- **Android:** list the certificate of every key that signs the app: your upload key, and Google Play's app signing key if Play signs your releases. Provider sign-in needs Chrome 137 or later as the default browser; on another browser it ends with `Failed("unsupported")`, and people can still sign in with an emailed code or a passkey.
- **Linux:** the generated app signs in with providers in the default browser, which comes back to the app on a loopback address. There are no native passkeys: passkey calls answer `unsupported`.
- **Windows:** the generated runner can't host plugins yet, so sign-in answers `config`. A host that registers plugins itself can register `leptoskit_plugin_web_auth::desktop::WebAuth` on a worker thread, for providers in the default browser. There are no native passkeys there: passkey calls answer `unsupported`.

## Solana wallets

People can link a Solana wallet to their account with a message their wallet signs for your site, show it on their profile, require a fresh signature before a payout, and, if they choose, sign in with it. Rules can name a wallet's owner with `cx.wallets()`. In the browser, any wallet that supports the Wallet Standard works; native apps manage linked wallets, and answer `unsupported` for asking a wallet to sign until a native wallet adapter arrives. See [Solana wallets](auth/wallets.md).

## Check the configuration

`leptoskit auth doctor` checks `[auth]` against the environment it runs in, and never prints a secret:

- that each variable is set, and the keys parse;
- the origin, and the relying party passkeys belong to;
- where each provider sends people back, and whether its built-in definition was checked within the last year;
- that an iOS app with third-party sign-in also offers Sign in with Apple, as the App Store expects.

With `--release`, it fails on what a release build mustn't have: a plain `http` origin, the development mailbox, or a plain `http` origin in `[native.plugin-options.http]` origins, which would send a native app's tokens unencrypted. Run it in CI before you ship.

`leptoskit auth rotate-keys` re-encrypts stored authenticator secrets, and sign-ins in progress, under the newest key in `AUTH_ENCRYPTION_KEYS`, so you can retire an old key. It's safe to run while the app is running, and again. Recovery codes and emailed codes are hashes, which can't be re-encrypted: keep the old key listed until people have made new recovery codes, or accept that their old ones stop working.

## Sessions

Every token is 256 random bits. The device keeps it, and the database keeps only its SHA-256 hash, so a copy of the database signs no one in. Tokens aren't signed, and carry nothing a script could read or forge: the server looks each one up on every request, so ending a session takes effect immediately, with no lifetime to wait out. The layer turns the token back into the person on each request; outside a request, `auth.resolve(&token)` does the same.

A session ends after 14 days unused, or after 90 days however often it's used; `SessionLifetimes` changes both, and how long a native app's access token works. A token that is unknown, expired, or revoked, or whose account is disabled, is signed out.

To end sessions from server code:

- `auth.sign_out(&token, &request)` ends the current session.
- `auth.revoke(&signed_in, session_id, &request)` ends one of the person's other sessions, such as a lost phone's. It never touches anyone else's.
- `auth.revoke_others(&signed_in, &request)` ends every session but the current one.
- `auth.sign_out_everywhere(account, &request)` ends every session an account has, the current one included. Use it for a "sign out everywhere" button, or when an account is stolen.
- `auth.devices(&signed_in)` lists the person's live sessions, the current one marked.
- `auth.refresh(&refresh_token, &request)` trades a native app's refresh token, as `POST /auth/refresh` does.
- `auth.rotate(&signed_in, &request)` replaces the current token with a new one, so a token captured earlier stops working. Rotate whenever the person's privileges change.
- `auth.disable(account, &request)` stops an account from signing in and ends every session it has. `auth.enable(account)` lets it sign in again.

## Rules about the signed-in person

The layer gives each request a database handle that knows who it's for. Outside the layer, build one yourself:

```rust
let db = db.with_context(auth::context(signed_in));
```

Policies read the signed-in person through `cx.signed_in`, which matches nothing for a signed-out request:

```rust
use leptoskit::auth::AuthContext;

#[db::table(name = "posts")]
#[db::policy(all, |post, cx| cx.signed_in(|me| post.author_id.eq(me.user_id())))]
pub struct Post {
	pub id: Id<Post>,
	pub author_id: Id<User>,
	pub body: String,
}
```

`me.user_id()` is the person's ID in your user table, since it shares the account's key.

`cx.wallets()` is the addresses of the person's [linked wallets](auth/wallets.md), so a rule can say "whoever holds this wallet". It's empty for a signed-out request, so the rule matches nothing then:

```rust
#[db::table(name = "vaults")]
#[db::policy(update, |vault, cx| vault.treasury.in_list(cx.wallets()))]
pub struct Vault {
	pub id: Id<Vault>,
	pub treasury: Pubkey,
}
```

`auth.request_context(signed_in)` builds a context with both, as the layer does; `auth::context(signed_in)` has the person without their wallets.

The auth tables have policies of their own. A signed-in person reads only their own account, emails, sessions, and events, and nobody reads codes or rate-limit counters. Only `leptoskit_auth` writes any of them.

## Which addresses may sign up

By default any address may sign up. `[auth.addresses]` narrows that:

```toml
[auth.addresses]
allow = [
	"example.com",
	"*.example.org",
	"ada@gmail.com",
] # only these, when any are named
block = ["contractors.example.com"] # never these, even when allowed
block_disposable = true # no throwaway domains
block_subaddresses = true # no ada+trial2@example.com
```

Each entry is a domain (`example.com` itself), every domain under one (`*.example.org`), or one address, compared without case. A company's own app sets `allow` to its domain; a free trial that people sign up for again and again sets `block_disposable` and `block_subaddresses`. The throwaway domains are the 10,000-odd of the [disposable-email-domains](https://github.com/disposable-email-domains/disposable-email-domains) list (CC0), bundled with `leptoskit_auth`, and every domain under them. `AuthBuilder::addresses(auth::AddressRules { … })` does the same in code.

An address the rules refuse is refused with `AuthError::AddressNotAllowed` (`address_not_allowed`, saying why in words) wherever it enters: no code is emailed to it, no account is made for it, it can't be added to an account, and a provider's sign-up with it fails. With an allow list, a provider's sign-up needs an address the provider [vouched for](#which-addresses-a-provider-vouches-for), since an unchecked address proves nothing about its domain. The rules don't reach accounts that already exist: they keep signing in with passkeys, providers, and passwords, though a refused address gets no more codes. Every address gets the same answer whether or not it has an account, so the rules reveal nothing about who has one.

## Bot checks

Bots send emailed codes in bulk, to fill strangers' inboxes or make accounts, and try leaked passwords against every app at once. A bot check asks for proof a person is there before either: before a code is emailed (which signs in, signs up, and resets a password) and before a password is checked. [Cloudflare Turnstile](https://developers.cloudflare.com/turnstile/) is built in. Turn on `leptoskit`'s `auth-turnstile` feature in the server's crate (or `leptoskit_auth`'s `turnstile`), make a widget in the Cloudflare dashboard for your site's host, and add:

```toml
[auth.human_check]
kind = "turnstile"
site_key = "0x4AAAAAAA…" # public: the browser runs the widget with it
secret_env = "TURNSTILE_SECRET_KEY" # the default
native_apps = false # the default; see below
```

`leptoskit generate auth` turns `auth-turnstile` on for your server when the table is there, and `leptoskit auth doctor` checks that the secret is set.

Nothing else changes in the app. A request without proof is refused with `AuthError::NotHuman` (`human_check`), and the browser client then reads the check from `GET /auth/human-check`, runs Turnstile's widget in `interaction-only` mode, and sends the request again with the token in the `leptoskit-human` header. Most people never see the widget; the few Turnstile isn't sure about get its box over the page, as [Clerk's challenges](https://clerk.com/docs/guides/protect/bot-protection) show. After the first refusal the client runs the check before each guarded request, so it isn't refused again. The page's Content Security Policy must allow `https://challenges.cloudflare.com` as a script and frame source.

The server asks [`siteverify`](https://developers.cloudflare.com/turnstile/get-started/server-side-validation/) about each token, with the request's IP address. A token works once, for five minutes, only for the action it was made for (`send_code` or `password_sign_in`), and only on the host of `[auth] origin`. The check runs before rate limits count the request, so a bot's tries don't use up a person's. When Cloudflare can't be reached the request is refused, since letting it through would let every bot through.

Native apps can't run the widget yet. With `native_apps = false`, their emailed codes and passwords answer `human_check`, and they sign in with passkeys and providers; that suits an app that's only on the web. `native_apps = true` lets requests that say they come from a native app (the `leptoskit-client: native` header the native client sends) through without a token. Any client can say that, so it lets bots that do through too, as Clerk's native apps are let through; rate limits still apply.

For another check, such as hCaptcha or one that only asks unfamiliar networks, implement `auth::HumanCheck` and pass it to `AuthBuilder::human_check`. Its `check` sees the action, the proof, and the request; `challenge` is what `GET /auth/human-check` serves.

## Operators

Support staff need to look someone up, see what that person sees, and act: disable an account, let it in again, unlock it, reset two-step verification for someone who lost their phone, or delete it. Operators do that, and the admin's Users area is built on them. An operator is anyone with one of the `[auth] operator_roles` (`["admin"]` by default), as the app's [roles hook](#require-it) says:

```toml
[auth]
operator_roles = ["admin", "support"]
```

```rust
let operator = auth.operator(&me).await?; // `AuthError::NotAllowed` for anyone else
let found = operator.search("ada@").await?; // part of an address, or an account's ID
let ada = operator.overview(found[0].id).await?; // addresses, factors, passkeys, devices, activity
operator
	.disable(ada.id, "chargebacks", Some(next_week), &request)
	.await?;
```

A search lists 50 accounts, newest first; `operator.search_before(query, Some(last.id))` reads the next 50. `operator.summary()` gives the app at a glance (`auth::AuthSummary`): how many accounts it has, how many signed up and how many used a session in the last 30 days, and the ways in it offers.

`Operator` also enables, unlocks, resets two-step verification (`reset_two_step`), signs someone out on every device (`sign_out_everywhere`), deletes (through the app's [`OnDeleteAccount`](#let-them-delete-their-account), which may still refuse), and signs in as the account (below). Reading needs only the role. Each change also needs the operator to have stepped up in the last five minutes (`auth::OPERATOR_WINDOW`), or, without a second factor, to have signed in that recently; it never touches an operator's account, the operator's own included (`AuthError::OperatorRefused`); and the audit trail names the operator as the event's actor. The account's owner sees the entry marked `by_operator` in their [recent activity](#show-what-happened-lately), without the operator's device or whereabouts. A disabled account's sessions end at once and it can't sign in; `until` lets it in again by itself, and the reason is for other operators, not shown to its owner.

The same actions are routes, for an admin on another site: `GET /auth/operator/accounts?q=` (with `&before=` for the next page), `GET /auth/operator/accounts/{id}` (and `/activity`), `GET /auth/operator/summary`, and `POST /auth/operator/accounts/{id}/` + `disable`, `enable`, `unlock`, `reset-two-step`, `sign-out`, `delete`, or `impersonate`. They exist only while someone can be an operator. Called with the operator's own access token from [`leptoskit::idp`](./25-sign-in-with-your-app.md), the token needs the `operate` scope (`auth::OPERATE_SCOPE`), and a change needs its sign-in to be under five minutes old.

The drop-in screens put them on a page. `auth_ui::operator::Users` lists the accounts with a search field, whether each is disabled or locked, and Open; `auth_ui::operator::User` shows one account whole, with its addresses, how it signs in, where it's signed in, its organizations, and its activity naming who did each change, and the buttons for each action. Each asks before it acts, disabling asks why and for how long, deleting asks for the account's address to be typed, and a change the server wants fresh proof for opens "Confirm it's you". An operator's account only shows.

```rust
use leptoskit::auth_ui::operator::User;
use leptoskit::auth_ui::operator::Users;

let list = Users::new().on_open(|account| navigate(&format!("/support/{account}")));
let page = User::new(account)
	.on_deleted(|| navigate("/support"))
	.on_organization(|organization| navigate(&format!("/support/organizations/{organization}")));
```

Both read this site's `/auth/operator` routes. `.routes("/admin/api/operator")` reads them through another path instead, such as an admin site's that passes them on to the main site. In the client, `operator_accounts()`, `operator_account()`, `operator_activity()`, `operator_change()`, and `operator_impersonate()` call them, and take that path as their first part (`client::OPERATOR_ROUTES` for this site's own).

### Help an organization

With [organizations](#organizations), operators help them too, as [WorkOS's dashboard](https://workos.com/docs/admin-portal/a-setup-link-from-workos-dashboard) does. `operator.search_organizations(query, before)` finds them by part of a name or slug, or by ID, 50 at a time, newest first (`auth::OrganizationSummary`). `operator.organization_overview(id)` shows one's members, waiting invitations, domains, sign-in policy, single sign-on connection, directory, and setup link (`auth::OrganizationOverview`), and an account's overview lists the organizations it's in.

The changes are the ones an organization's people can't always make for themselves: `set_member_role`, such as making someone an owner after the last one left; `remove_member`; `create_setup_link` and `revoke_setup_link`, for its IT admin; and `delete_organization`. Each goes through the app's [`OnOrganization`](#keeping-your-own-rows-in-step), with the operator's account as `actor`. An organization keeps an owner, and operators can't change their own memberships (`AuthError::OperatorRefused`), so helping never makes them one. A setup link an operator makes names the app, not them, in its email and to the organization. The routes are `GET /auth/operator/organizations?q=` (with `&before=`), `GET /auth/operator/organizations/{id}`, and `POST /auth/operator/organizations/{id}/` + `members/{account}/role` (with `{"role": "owner"}`), `members/{account}/remove`, `setup-link` (with what `POST /auth/organizations/{id}/setup-link` takes), `setup-link/revoke`, or `delete`.

The drop-in `auth_ui::operator::Organizations` lists them with a search field, and `auth_ui::operator::Organization` shows one whole: its members with Open (`.on_account(..)`), Make owner and Remove, its waiting invitations, domains, sign-in policy, single sign-on and directory sync, and its setup link, made or ended there. Deleting it asks for its slug to be typed. The client calls are `operator_organizations()`, `operator_organization()`, `operator_organization_change()`, and `operator_create_setup_link()`; an overview's `offers` says what a setup link can cover in this app.

### Sign in as someone

To see exactly what a person sees, `operator.impersonate(account, &request)` (or `POST …/impersonate`) gives a link to this site's `/auth/impersonate` that works once, for a minute, in a browser already signed in here as that operator. Following it ends the operator's own session and starts one as the account that lasts an hour (`auth::IMPERSONATION_LIFETIME`) however it's used. `GET /auth/session` says `impersonated: true`, so the pages can show a banner, and every event the session causes names the operator. It never counts as a fresh sign-in or a second factor, so it can't change how the account signs in, its addresses, or delete it (`AuthError::OperatorRefused`). Signing out ends it.

### Let the platform hosting it help

When the app runs on a platform such as LeptosKit Cloud, the platform's team can find and help the app's people from its own console, as the Users pages of [Clerk's](https://clerk.com/docs/guides/users/impersonation) and [Supabase's](https://supabase.com/docs/guides/auth/managing-user-data) dashboards do, while the people stay in the app's own database. Turn on `leptoskit`'s `auth-platform` feature in the server's crate (or `leptoskit_auth`'s `platform`). `Auth::from_config` then trusts the platform that `LEPTOSKIT_PLATFORM_ISSUER` and `LEPTOSKIT_PLATFORM_AUDIENCE` name (and `LEPTOSKIT_PLATFORM_NAME`, or the issuer's host), which LeptosKit Cloud sets for each release. Elsewhere, name it yourself:

```rust
let auth = Auth::builder(&db, keys)
	.platform(auth::Platform {
		issuer: "https://cloud.leptoskit.dev".into(),
		audience: "env_01JH…".into(), // this deployment, as the platform names it
		name: "LeptosKit Cloud".into(),
	})
	.build()?;
```

The platform calls the same `/auth/operator` routes, with a token in the `leptoskit-platform` header (`auth::PLATFORM_HEADER`). The token is a JWS of type `lk-platform+jwt`, signed with a key the issuer's OpenID discovery document publishes. Its claims (`auth::PlatformClaims`) name this deployment as `aud`, one `operation` (`read`, `disable`, `enable`, `unlock`, `reset_two_step`, `sign_out`, `delete`, `impersonate`, and for organizations `manage_members`, `manage_setup_links`, or `delete_organization`), the person (`sub` and `name`), when they last signed in at the platform (`auth_time`), and, if they gave one, a `reason`. Each token works once and lives five minutes at most. One from another issuer, for another deployment or operation, used before, or out of time answers `401` with `platform_token`. The routes exist while the app trusts a platform, even with no operators of its own.

The person acting for the platform follows an operator's rules. A change needs them to have signed in at the platform in the last five minutes, never touches an operator's account, and goes through the app's own hooks, such as `OnDeleteAccount`. The audit trail names them as the platform does, such as "LeptosKit Cloud: Ana Lima", in `actor_name`, which operators see in an account's activity. The account's owner sees only `by_operator`. The platform's impersonation link needs no session here: it ends the browser's own session, if it has one, and keeps the reason as the event's detail.

## Organizations

Many apps are used by teams: a company's workspace, a club's shared notes. An organization is that group. People make one, invite others by email, and give each member a role; the app scopes what it shows by the organization a session works in. Turn on `leptoskit`'s `auth-organizations` feature in the server's crate (or `leptoskit_auth`'s `organizations`), and add:

```toml
[auth.organizations]
self_serve = true # people make their own; false: only the app's code does
max_owned = 10 # the most one person may make and own
invitation_days = 7 # how long an invitation's link works
invitation_page = "/join" # the page it opens, with ?invitation=<token>
setup_page = "/setup" # the page a setup link opens, with ?setup=<token>
default_role = "member" # what an invitation gives unless it names a role
dns_resolver = "https://cloudflare-dns.com/dns-query" # reads domains' DNS records

[auth.organizations.roles]
billing = ["billing:manage", "members:read"] # the app's own roles
member = ["projects:read"] # adds to a built-in role
```

`leptoskit generate auth` turns `auth-organizations` on for your server when the table is there, and mounts the [organization screens](#in-the-app): the switcher in the bar over the app, `/organization`, and `/join`.

Every organization has a name, a slug for its URLs (made from the name, or chosen), and an optional logo. Each member has one role, and a role is a set of permissions such as `projects:write`. Three are built in:

| Role     | May                                                                                                                                      |
| -------- | ---------------------------------------------------------------------------------------------------------------------------------------- |
| `owner`  | everything, including deleting the organization, making other owners, and setting up [single sign-on](#single-sign-on) (`sso:manage`)    |
| `admin`  | change the organization (`organization:update`), its members (`members:manage`), and its [domains](#verified-domains) (`domains:manage`) |
| `member` | see who else is there (`members:read`), and what `[auth.organizations.roles]` gives it                                                   |

Whoever makes one is its owner, and there's always at least one: the last owner can't leave, step down, or delete their account while anyone else is in it, and is told to make someone else an owner first. Only an owner makes someone an owner or changes an owner's role. The app checks its own permissions where it acts:

```rust
if !auth
	.organization_allows(me.account, project.organization_id, "projects:write")
	.await?
{
	return Err(AppError::Forbidden);
}
```

`OrganizationInfo::can` answers the same for the pages, from the permissions `GET /auth/organizations` lists. A [rule](#rules-about-the-signed-in-person) can keep an organization's rows to its members:

```rust
#[db::table(name = "projects")]
#[db::policy(select, |project, cx| cx.signed_in(|me| cx.exists(auth::Membership::query()
	.filter(|member| member.organization_id.eq(project.organization_id)
		& member.account_id.eq(me.account)))))]
pub struct Project {
	pub id: Id<Project>,
	#[db(on_delete = cascade)]
	pub organization_id: Id<auth::Organization>,
	pub name: String,
}
```

People read their own memberships and the organizations they're in; who else is in one comes from `auth.members`, since a rule on `memberships` that read `memberships` couldn't become Postgres row-level security.

### Keeping your own rows in step

An app often keeps its own row for each organization, such as its plan, or its own reasons to refuse a change, such as projects that must go before their organization does. `OnOrganization` hears every change auth makes to an organization or who's in it, wherever it comes from: a person on the pages, an [invitation](#invitations), a [domain](#verified-domains), [single sign-on](#single-sign-on), or a [directory](#directory-sync). It runs in the transaction that makes the change, so what it writes lands with it, and an error rolls all of it back; `AuthError::organization_refused` tells the person why:

```rust
impl auth::OnOrganization for Workspace {
	async fn on_organization(
		tx: &Tx,
		organization: Id<auth::Organization>,
		actor: Option<Id<auth::Account>>,
		change: auth::OrganizationChange<'_>,
	) -> auth::Result<()> {
		match change {
			auth::OrganizationChange::Create { .. } => {
				NewWorkspace { id: organization.into(), plan: "free".into() }.insert(tx).await?;
			}
			auth::OrganizationChange::Delete => {
				if Project::query().filter(|p| p.organization_id.eq(organization)).exists(tx).await? {
					return Err(auth::AuthError::organization_refused("delete its projects first"));
				}
			}
			auth::OrganizationChange::Leave { account, .. } => {
				ApiToken::query()
					.filter(|token| token.organization_id.eq(organization) & token.created_by.eq(account))
					.delete(tx)
					.await?;
			}
			_ => {}
		}
		Ok(())
	}
}

let auth = Auth::from_config(&db, &config)?.on_organization::<Workspace>().build()?;
```

Each change says the organization as it will be (`Update` its name, slug and logo, `Invite` the address and role, `Join` the account, role, and what let them in as `Joining`, `Role` the old and new role, `Leave` the role they had and why as `Leaving`), and runs before auth writes it, so the tables still say what was; `Create` runs once the organization and its first owner exist, so your rows can point at it. `actor` is who's making the change, an [operator](#help-an-organization) included, or `None` for an identity provider, a directory, or the [platform hosting the app](#let-the-platform-hosting-it-help). Your own code's changes to the tables don't come through here, and neither do memberships an account's deletion ends (that's `OnDeleteAccount`'s) or a [merge](#connecting-disconnecting-and-merging) moves (`OnMerge`'s).

### Changing them from your own code

An app with its own API for teams, as LeptosKit Cloud has for its command line, changes them from its own code with `auth::organization_rows`, which skips the checks people get, since the app has made its own, and keeps them in auth's tables, so [single sign-on](#single-sign-on), [directories](#directory-sync), and [domains](#verified-domains) work on them too. The tables' rules let a request read only its own memberships and write none, so this part of the request acts as the system, in the request's own transaction:

```rust
let tx = db.begin().await?;
let system = tx.system("teams made through the app's API")?;
let rows = auth::organization_rows(&system);
let team = rows.create("acme", "Acme", me.account).await?;
rows.add_member(team.id, colleague, "billing").await?;
rows.invite(auth::InvitationRow { organization: team.id, email: &address, role: "member", token_hash: &sha256(&token), expires_at, invited_by: Some(me.account) }).await?;
tx.commit().await?;
```

It also renames (`rename`), changes roles (`set_role`), takes people out (`remove_member`, which stops their sessions working there and their domains offering it again), closes invitations (`close_invitation`), and deletes. Nothing here records an event or tells your `OnOrganization`: your code keeps its own records. An invitation's token hashes as auth's own do, so `invitation_page` opens either.

### Invitations

`auth.invite(&me, organization, &InviteMember { email, role }, &request)` emails a link to the address, which works once, for `invitation_days`, and only for whoever signs in with that address: someone signed in with another one is asked to sign in with it, or add it to their account, first. A newer invitation to the same address replaces the older one, an admin can revoke one, and the invitee can decline. The page the link opens reads the invitation with `POST /auth/invitations/link` to say who invited them to what, has them sign in (or sign up) with the address, and joins with `POST /auth/invitations/accept`. People signed in see invitations to any of their confirmed addresses at `GET /auth/invitations`, and join or decline from there. The email is `EmailRenderer::organization_invitation`, in the same layout as the others. An organization may send 50 an hour.

### Verified domains

An organization can claim the email domain its people use, such as `acme.com`, so they join without an invitation each. Someone with `domains:manage` adds it with `auth.add_organization_domain(&me, organization, "acme.com", &request)`, then proves it one of two ways, as [Clerk](https://clerk.com/docs/guides/organizations/domain-verification) and [WorkOS](https://workos.com/docs/authkit/domain-verification) each do one of:

- **An address there.** Adding a domain they have a confirmed address at proves it at once. Otherwise `send_domain_code` emails a code to an address there (`EmailRenderer::domain_code`), and `confirm_domain` takes it. This shows someone at the domain added it.
- **A DNS record.** `DomainInfo::record` names a `TXT` record, such as `_notes-challenge.acme.com` holding `notes-domain-verification=…`, and `check_domain_record` looks for it. This shows the organization controls the domain, which single sign-on will need. The records are read over [DNS-over-HTTPS](https://www.rfc-editor.org/rfc/rfc8484), from Cloudflare's resolver unless `dns_resolver` names another; `AuthBuilder::domain_records` reads them your own way.

Once a domain is proven, its enrollment says what someone with a confirmed address at exactly that domain (not `eu.acme.com`) may do:

| Enrollment             | They                                                                                            |
| ---------------------- | ----------------------------------------------------------------------------------------------- |
| `manual` (the default) | need an invitation, as everyone else does                                                       |
| `automatic_invitation` | see it at `GET /auth/organizations/suggestions` and join at once, with the default role         |
| `automatic_suggestion` | see it, and ask to join; someone with `members:manage` accepts or declines at `…/{id}/requests` |

`POST /auth/organizations/{id}/join` (`auth.join_organization`) joins or asks, as the domain says. Someone declined, or removed from the organization, isn't offered it again by its domains; an invitation brings them back. Public email domains, such as `gmail.com`, and throwaway ones can't be claimed, and an organization may have ten domains.

Anyone at a company may set up their own organization with its domain, so several organizations may have the same one. Once one proves it by DNS, only that organization's enrollment applies, and the others see `owned_elsewhere`; if another later proves it by DNS too, DNS says who controls the domain now, and the latest proof wins.

### Single sign-on

With the `oauth` feature too, an organization can have its people sign in at their company's identity provider, such as Okta, Microsoft Entra ID, or Google Workspace, over [OpenID Connect](https://openid.net/specs/openid-connect-core-1_0.html), as [WorkOS](https://workos.com/docs/sso) and [Clerk's enterprise connections](https://clerk.com/docs/authentication/enterprise-connections/overview) do. Someone with `sso:manage`, which only owners have unless `[auth.organizations.roles]` gives it to another role, reads `auth.organization_sso(&me, organization)` for the redirect URI to register at the provider, then saves the issuer, client ID, and secret the provider gives, after a [fresh sign-in](#a-fresh-sign-in-for-a-dangerous-action):

```rust
let sso = auth
	.save_organization_sso(&me, organization, &SaveSsoConnection {
		name: "Okta".into(),
		issuer: "https://acme.okta.com".into(),
		client_id: "0oa…".into(),
		client_secret: Some(secret), // None keeps the one saved
		enabled: true,
		trust_idp_mfa: false,
		..SaveSsoConnection::default()
	}, &request)
	.await?;
```

Saving reads the issuer's discovery document, so a mistyped issuer fails at once with `sso_issuer`. A new issuer or client ID forgets the identities the old one gave, since another client's subjects may name other people; each person signs in again and joins the account with their address. The issuer is the organization's to choose, so the server reaches it only over `https`, at public addresses: never `localhost`, a private or link-local address (a cloud's metadata service among them), or a name that resolves to one. The secret is kept sealed with the server's keys.

It signs people in only for the domains the organization [proved by DNS](#verified-domains), since those are the ones it controls. `POST /auth/sso/lookup` (`auth.sso_for_email`) says where someone typing such an address signs in, and the provider flow starts with the provider it names, `sso-` and the organization's ID, as with any other provider. The drop-in `SignIn` asks before it sends a code: someone at such a domain sees that the organization signs them in with its provider, with "Continue with Okta", "Email me a code instead", and "Use a different address". In an app without single sign-on, the lookup's `404` sends the code without asking again. When they come back:

- The address the provider vouched for must be at one of those domains, or the sign-in is refused (`organization_refused`), so an organization's provider can't sign anyone in elsewhere.
- The identity it gave is kept; the first time, it joins the account with that address, confirmed, or a new account is made. Another account that named the address without proving it loses it, since the organization controls the domain.
- They join the organization with the default role if they weren't in it, and the session works in it.
- The account's own [second step](#two-step-verification) is still asked for. With `trust_idp_mfa`, the provider's word counts instead, when its ID token's `amr` ([RFC 8176](https://www.rfc-editor.org/rfc/rfc8176)) says `mfa` or two kinds of factor, such as `pwd` and `otp`; the session then has two.

Single sign-on only signs people in: it can't be connected to an account from Connected accounts. Turning it off (`enabled: false`) or removing it (`DELETE /auth/organizations/{id}/sso`) leaves its people to sign in the other ways the app offers.

#### Testing a connection

Before turning a connection on, test it, as [WorkOS](https://workos.com/docs/sso/test-sso) and [Clerk](https://clerk.com/changelog/2026-02-23-test-enterprise-connections) let you. `auth.test_organization_sso(&me, organization, Some("/settings/organization"), &request)` (`POST /auth/organizations/{id}/sso/test`) starts a sign-in through the connection, on or off, for anyone who may set it up, an IT admin with a [setup link](#setup-links) among them. The browser signs in at the identity provider, as anyone, and comes back to the page it started from with `auth=sso_tested` (`ProviderOutcome::SsoTested`). No one is signed in to the app, no account or identity is made, and nothing else changes. What happened is kept with the connection until its issuer, client, certificates, or protocol change, as `SsoConnectionInfo::last_test`:

- `error`: why it failed, for whoever is setting it up: what the provider refused (`access_denied` usually means the app isn't assigned to that person there), or what in its answer didn't check out, such as a signature, an audience, or a missing address.
- `email`, `subject`, and `domain_verified`: who the provider said signed in, its ID for them, and whether that address is at one of the organization's [verified domains](#verified-domains), read when the test is shown, so verifying the domain afterwards counts.
- `mfa`: whether it said it asked for a second factor, which counts with `trust_idp_mfa`.
- `claims`: the names of the claims or SAML attributes it sent (never their values), to see what it maps.

In the client, `test_organization_sso()` starts it and leaves the page. The drop-in single sign-on section has a Test button beside the connection, shows the last result, and asks for a test before a connection that's off is turned on. Each test is recorded on the account that ran it (`EventKind::SsoTested`).

#### Over SAML

Many companies' identity providers speak [SAML 2.0](https://docs.oasis-open.org/security/saml/v2.0/saml-core-2.0-os.pdf) rather than OpenID Connect, or only it, such as Active Directory Federation Services. With `leptoskit_auth`'s `saml` feature (`auth-saml` in `leptoskit`), a connection can be SAML instead. `organization_sso` then also says what to type in at the identity provider (`OrganizationSso::saml`):

- **Entity ID** (also called the audience or identifier): `https://notes.example/auth/sso/{organization}/metadata`. It's also where the app's metadata is, for a provider that reads it.
- **ACS URL** (also called the reply or single sign-on URL): the same `/auth/callback/sso-{organization}` an OpenID Connect provider returns to. The response is posted there.

Then save the identity provider's metadata, as its XML or the `https` URL it publishes it at. It gives the entity ID, where and how the provider takes sign-in requests, and the certificates it signs with. Or give those yourself:

```rust
let sso = auth
	.save_organization_sso(&me, organization, &SaveSsoConnection {
		name: "Okta".into(),
		protocol: SsoProtocol::Saml,
		metadata: Some("https://acme.okta.com/app/exk1/sso/saml/metadata".into()),
		enabled: true,
		..SaveSsoConnection::default()
	}, &request)
	.await?;
```

Saving reads each certificate. `SsoConnectionInfo::certificates` lists each one's subject, SHA-256 fingerprint and expiry, so you can compare them with what the provider shows, and says whether it has expired or expires within 30 days (`expired`, `expires_soon`). A key's signatures still count after its certificate expires, but the provider is likely to change keys around then. Give two certificates while the provider rotates its key. Saving again with `sso_url` and `certificates` left out keeps them. Switching between OpenID Connect and SAML, or to another entity ID, forgets the identities the old one gave, as a new issuer does.

The sign-in goes the same way. The app sends the browser to the provider with a sign-in request ([HTTP-Redirect binding](https://docs.oasis-open.org/security/saml/v2.0/saml-bindings-2.0-os.pdf)), which [every identity provider must take](https://docs.oasis-open.org/security/saml/v2.0/saml-conformance-2.0-os.pdf). Some list only HTTP POST in their metadata, such as Google Workspace. For those, `SsoConnectionInfo::sso_binding` is `SamlBinding::Post`, and the browser goes first to `GET /auth/sso/request`, a page on your site that posts the request to the provider. The request rides in that page's address sealed with the server's keys, so the page posts only a request your server made, to the provider it was made for, until the sign-in expires. To choose the binding yourself, set `SaveSsoConnection::sso_binding`. The provider posts its signed response back. The response is checked by a strict subset of SAML and [XML signatures](https://www.w3.org/TR/xmldsig-core1/) written in Rust, with no C library. These checks close the paths behind SAML's best-known bypasses, such as [ruby-saml's parser differentials](https://github.blog/security/vulnerability-research/sign-in-as-anyone-bypassing-saml-sso-authentication-with-parser-differentials/):

- The XML is read once, by one parser. A DTD, a comment, or two elements with the same `ID` is refused.
- The response must answer the request this browser just made (`InResponseTo`). It's used once.
- It must be sent to this app's ACS URL (`Destination` and `Recipient`), be meant for its entity ID (the audience), come from the provider's entity ID (the issuer), and be valid now, give or take a minute.
- It must hold exactly one assertion, signed (or inside a signed response) with RSA or ECDSA and SHA-256 or stronger, by a key in one of the saved certificates. A key the response carries is ignored.
- Who signed in is read from that very assertion. The subject's `NameID` is the identity. The address comes from an `email`, `mail`, or `emailaddress` attribute (WS-Federation's and LDAP's names count), or from the `NameID` when it's an address. A transient `NameID` is refused, since it names the person differently each time. Encrypted assertions aren't supported yet.

With `trust_idp_mfa`, the provider's word that it asked for a second factor counts when the assertion's authentication context is [REFEDS MFA](https://refeds.org/profile/mfa) or Microsoft's `multipleauthn` (in the context or in Entra ID's `authnmethodsreferences`). Sign-in gates see the assertion's claims: `name_id`, `authn_context`, the attributes under `attributes`, and `amr: ["mfa"]` when that's so.

A fresh sign-in (`ProviderOptions::fresh`) asks the provider to sign the person in again (`ForceAuthn`), and refuses an assertion whose `AuthnInstant` is older than its `max_age`. A native app signs in through SAML in the system browser, as with [any provider](#native-apps). The response the provider posts is too large to pass back to the app in its return address, so the server keeps it with the sign-in, the first one posted, and sends the app only the state. The app then finishes with its binding, which only it holds, and the response is checked then.

### Directory sync

With `leptoskit_auth`'s `scim` feature (`auth-scim` in `leptoskit`), an organization's identity provider can add its people, change them, and turn them off over [SCIM 2.0](https://www.rfc-editor.org/rfc/rfc7644), as [WorkOS's directory sync](https://workos.com/docs/directory-sync) and [Clerk's](https://clerk.com/changelog/2026-04-16-directory-sync.md) do. Someone with `sso:manage` reads `auth.organization_directory(&me, organization)` (`GET /auth/organizations/{id}/directory`) for the base URL to enter at the provider, `https://notes.example/auth/scim/{organization}/v2`, then makes its token after a [fresh sign-in](#a-fresh-sign-in-for-a-dangerous-action):

```rust
let made = auth.create_directory_token(&me, organization, &request).await?;
// Shown this once: paste it into the provider as the bearer token.
println!("{}", made.token); // lkscim_…
```

`POST /auth/organizations/{id}/directory/token` does the same. Only the token's hash is kept, and making another replaces it at once. `DirectoryInfo` says the token's last characters, when the provider last called, and how many people it keeps, active or not. `DELETE /auth/organizations/{id}/directory` turns sync off: the token stops working and the directory's users are forgotten, while the accounts and memberships stay as they are.

The endpoint takes what [Okta](https://developer.okta.com/docs/guides/scim-provisioning-integration-prepare/main/) and [Entra ID](https://learn.microsoft.com/en-us/entra/identity/app-provisioning/use-scim-to-provision-users-and-groups) send. That covers discovery (`ServiceProviderConfig`, `ResourceTypes`, `Schemas`) and `Users`: listed in pages with `eq` filters joined by `and` on `userName`, `externalId`, `id`, `active` or `emails.value`, then made, read, replaced (`PUT`), patched, and deleted. Entra ID's quirks are read as it sends them: capitalised ops, `active` as the string `"False"`, dotted names in a value with no path, and `emails[type eq "work"].value`. A token may come with or without `Bearer`. Errors use SCIM's error schema, and each directory may make 1,200 requests a minute. A provider set to push groups is told they aren't synced (`501`), so turn off group provisioning. `Auth::scim` answers a `ScimRequest`, for a server on another framework.

Provisioning follows [single sign-on](#single-sign-on)'s rule: the directory vouches only for addresses at the domains the organization [proved by DNS](#verified-domains). An active user is joined to the account that has the user's address there, confirmed, or a new account is made with it, and the account joins the organization with the default role. A user with no such address is refused with `400`, and the provider shows why. Passwords the provider sends are never kept. The account still signs in the ways the app offers, single sign-on among them.

Turning a user off, with `active: false` or by deleting it, cuts the person's access:

- An account the organization manages, one whose primary address is at its domains, is disabled, and its sessions end. It keeps its membership and role, and turning the user back on enables it. An account an operator disabled stays disabled.
- Any other account leaves the organization instead, and keeps working elsewhere. Turning the user back on has it rejoin with the default role. The organization's last owner isn't taken out this way, since an organization keeps an owner.

The drop-in [`OrganizationProfile`](#in-the-app) sets it up on its General page, under single sign-on. In the client, `organization_directory()` reads it, `create_directory_token()` makes a token, and `remove_directory()` turns sync off.

### Setup links

An organization's owner rarely runs its identity provider. A setup link lets them hand the work to the company's IT admin, who sets up what it covers without joining the organization, as [WorkOS's Admin Portal](https://workos.com/docs/admin-portal/guide) links do. Someone with `sso:manage` makes one after a [fresh sign-in](#a-fresh-sign-in-for-a-dangerous-action), naming its parts: the domains, single sign-on, directory sync, or several:

```rust
let made = auth
	.create_setup_link(
		&me,
		organization,
		&CreateSetupLink {
			email: Some("it@acme.com".into()),
			parts: SetupParts { sso: true, directory: true, ..SetupParts::default() },
		},
		&request,
	)
	.await?;
// https://notes.example/setup?setup=lksetup_…, emailed to it@acme.com
println!("{}", made.link);
```

`POST /auth/organizations/{id}/setup-link` does the same, `GET` reads the link while it works, and `DELETE` ends it. The link is the app's `setup_page` with the token as its `setup` parameter. It's emailed when it names an address, and shown once either way. It works for seven days, and an organization has one at a time: a new one ends the old.

The IT admin signs in, or signs up with an emailed code, and opens it. `POST /auth/setup/lookup` (`auth.setup_invitation`) says what it asks, even signed out, and `POST /auth/setup/claim` (`auth.claim_setup_link`) opens it. Both take the token in their body, so it stays out of request logs. The first person to open it holds it, and only they may use it after. A link sent to an address needs that address confirmed on their account. They then set up what it covers through the usual routes: proving domains, but not removing them or choosing how people there join, which stay the owners'; single sign-on; and directory sync. Each change is theirs in the audit trail, behind the same fresh-sign-in checks as an owner's. The answer, `SetupAccess`, shows the organization with the `setup` role and the permissions its parts need.

Holding a link isn't a membership: `auth.memberships` never lists the IT admin, so the app's own checks of who's in the organization keep its data from them. The link ends when they say they're done (`POST /auth/organizations/{id}/setup/finish`), when an owner ends it or makes another, or when its week is up.

The drop-in [`OrganizationProfile`](#in-the-app) makes and ends links on its General page, and [`OrganizationSetup`](#in-the-app) is the page they open. In the client, `setup_link()` reads an organization's link, `create_setup_link()` makes one, and `revoke_setup_link()` ends it; `setup_invitation()` reads what a link asks, with `access`, the organization as the IT admin sets it up, once it's theirs, `claim_setup_link()` opens it, and `finish_setup()` ends it when they're done.

### Sign-in policies

Some companies want everyone who works in their organization to come in through their identity provider, with a second step, or not on a sign-in from last week. An organization's policy says so, as [WorkOS's organization policies](https://workos.com/docs/authkit/organization-policies) and [Stytch's organization settings](https://stytch.com/docs/multi-tenant-auth/enterprise-ready/org-management/configure-auth-methods) do. Someone with `sso:manage` sets it after a [fresh sign-in](#a-fresh-sign-in-for-a-dangerous-action):

```rust
auth.set_organization_policy(
	&me,
	organization,
	&OrganizationPolicy {
		require_sso: true,          // through its single sign-on, while that's on
		require_second_step: true,  // their own, or the provider's where it's trusted
		session_hours: Some(12),    // signed in within the last 12 hours
	},
	&request,
)
.await?;
```

`POST /auth/organizations/{id}/policy` does the same, and `GET` reads it. Asking for single sign-on needs it turned on, and a policy the person setting it wouldn't meet themselves is refused, saying what to do first, so nobody shuts themselves out by accident.

The policy holds for each session, not each person. Someone who signed in another way stays a member, and their list of organizations says what their session lacks in each, as `OrganizationInfo::needs`: `OrganizationNeed::SingleSignOn` with the provider to start, `SecondStep` (with whether they have one to use, or must set one up), or `SignInAgain`. Until they do it, choosing the organization answers `organization_policy`, `auth.active_organization` says the session works in none, and the organization's routes refuse it. Leaving is always allowed. An owner may still come in another way with a second step, so an identity provider that breaks can't lock everyone out. When single sign-on is asked for, `POST /auth/sso/lookup` says so (`SsoRoute::required`), and the drop-in sign-in screen offers only the provider for addresses at the organization's domains.

The drop-in screens handle all of it. The organization page's General tab has a "Sign-in policy" section for those with `sso:manage`, each choice saving as it's made. The `OrganizationSwitcher` lists what each organization asks under its name, and choosing one asks for it: it goes to the organization's single sign-on, opens the "Confirm it's you" step, or offers to sign in again. A second step the account hasn't set up is named in the menu. Joining by invitation or domain says the same when the session can't work there yet. From the client, `organization_policy()` and `set_organization_policy()` read and set the policy, and `sign_in_through_organization()` starts the single sign-on a need names and comes back to the same page.

`auth.active_organization` checks the policy for the organization a session works in. For any other, such as the organization a row belongs to, ask `auth.organization_needs(&me, organization)` before acting on `auth.organization_allows`, which knows the person but not the session.

### The organization a session works in

Each session works in one organization, or in none. Making or joining one switches to it; `POST /auth/session/organization` (`auth.choose_organization`) switches between them, and a new sign-in starts where the person's last session was. `GET /auth/session` says which, with the role and permissions there, so the pages scope what they show by it. A session whose person leaves or is removed works in none again.

### What stays, and what goes

Deleting an organization (an owner, after a [fresh sign-in](#a-fresh-sign-in-for-a-dangerous-action)) deletes its memberships and invitations, and sessions working in it work in none. Point the app's own rows at `auth::Organization` with a foreign key, and they go as it says. Deleting an account deletes the organizations it was alone in. Merging accounts moves the other account's memberships; where both were in one, the merged account keeps its role, or becomes an owner if the other account was one. The audit trail records making, deleting, joining, leaving, being removed, role changes, invitations, asking to join, setting up or removing single sign-on, making a directory token or removing the directory, the directory turning someone off or back on, making, ending, opening, or finishing with a setup link, and changing the sign-in policy, each naming the organization, and verifying or removing a domain, naming it.

The routes, all for the signed-in person: `GET`/`POST /auth/organizations`; `GET`/`PATCH`/`DELETE /auth/organizations/{id}`; `GET …/{id}/members`; `PATCH`/`DELETE …/{id}/members/{account}`; `POST …/{id}/leave`; `GET`/`POST …/{id}/invitations` and `DELETE …/{id}/invitations/{invitation}`; `GET`/`POST …/{id}/domains`, `PATCH`/`DELETE …/{id}/domains/{domain}`, and `POST …/{id}/domains/{domain}/code`, `/confirm` or `/check`; `POST …/{id}/join`; `GET …/{id}/requests` and `POST …/{id}/requests/{request}/accept` or `/decline`; `GET`/`POST`/`DELETE …/{id}/sso`, with `oauth`; `GET`/`POST …/{id}/policy`; `GET /auth/organizations/roles` and `GET /auth/organizations/suggestions`; `GET /auth/invitations`, `POST /auth/invitations/link`, `POST /auth/invitations/accept`, and `POST /auth/invitations/{invitation}/accept` or `/decline`; and `GET`/`POST /auth/session/organization`. Only `POST /auth/sso/lookup` works signed out, besides `POST /auth/invitations/link`. They exist only when the app has organizations.

### In the app

The [sign-in client](#build-the-sign-in-screen) has a query or a change for each route, the same in the browser, in native apps, and while the server renders a page: `use_organizations()` and `use_active_organization()` read them, `members()`, `organization_invitations()`, `my_invitations()`, `organization_domains()`, `membership_requests()`, `organization_suggestions()` and `organization_sso()` are query scopes, and `create_organization()`, `choose_organization()`, `invite_member()`, `accept_invitation()`, `add_domain()`, `join_organization()`, `save_organization_sso()`, `sso_lookup()` and the rest are mutations that refresh what they change. `ActiveOrganization::can("projects:write")` tells a page whether to show a button.

The drop-in `OrganizationSwitcher` shows the organization the session works in, with its logo or initials. Its menu has "Manage organization", which opens `OrganizationProfile` (below) in a dialog unless the app goes to its own route, switches to the person's other organizations or to their personal account, lists the invitations waiting for them with "Join", suggests the organizations whose [verified domains](#verified-domains) let them in, with "Join" or "Request to join", and makes a new organization in a dialog:

```rust
use leptoskit::auth_ui::OrganizationSwitcher;

fn header() -> Element {
	View()
		.class("flex-row items-center justify-between p-4")
		.child(
			OrganizationSwitcher::new()
				.manage_organization(|| navigate("/organization"))
				.on_switch(|_| navigate("/"))
				.into_view(),
		)
		.child(UserButton::new().into_view())
}
```

Turn off `personal_account(false)` when everything in the app belongs to an organization, and `create_organization(false)` when `self_serve` is off. It draws with the same appearance as the other screens, and `Element::OrganizationButton` and `Element::OrganizationLogo` take more classes.

`OrganizationProfile` is the organization's own page, for the one the session works in. Its General page changes the name, short name, and logo, leaves the organization, and, for an owner, deletes it once they type its name and [prove it's them](#sensitive-actions-step-up). For someone with `domains:manage`, it lists the organization's verified domains too: adding one, verifying it with a code sent to an address there or by showing the DNS record to add and checking it, choosing how people there join, and removing it. For someone with `sso:manage`, in an app with `oauth`, it sets up [single sign-on](#single-sign-on): it shows the redirect URI to register at the provider, takes the provider's name, issuer, client ID, and secret, and whether its second step counts, then turns it on or off, edits it, or removes it, asking them to [prove it's them](#sensitive-actions-step-up) when the sign-in is old. Where the server has `saml`, it offers [SAML](#over-saml) too: it then shows the entity ID and ACS URL to enter at the provider instead, and takes the provider's metadata URL or XML, or its issuer, SSO URL, how it takes sign-in requests, and signing certificate, and lists each saved certificate's fingerprint and expiry, saying when one expires within 30 days. Where the server has `scim`, the same people set up [directory sync](#directory-sync): it shows the SCIM base URL, makes a token and shows it once until they say they've copied it, lists the token's last characters, when the provider last synced, and how many people it keeps, and makes a new token or turns sync off once they confirm. Under them, "IT admin setup" makes a [setup link](#setup-links) for what of those the server offers: they choose its parts, may give the IT admin's address to email it to, and see the link once until they say they've copied it, then who it's for or who opened it, what it sets up, until when, and End. Its Members page lists who's in it with their roles, answers requests to join with Accept or Decline, invites people by email with a role from `GET /auth/organizations/roles`, and revokes invitations no one has answered. Each person sees only what their role lets them change: a member sees who's there, an admin manages everyone but the owners, and only an owner makes or changes an owner. Add the app's own pages, such as billing, after Members:

```rust
use leptoskit::auth_ui::OrganizationProfile;

fn organization() -> Element {
	OrganizationProfile::new()
		.page("Billing", |organization| billing(organization.id))
		.on_left(|| navigate("/"))
		.into_view()
}
```

`JoinOrganization` is the page an invitation's link opens, at `invitation_page`. It says who invited the person to what, and as what, then offers Join and Decline. Someone signed out sees the invitation above the sign-in screen, and signing in (or up) with the invited address brings them back to Join:

```rust
use leptoskit::auth_ui::JoinOrganization;

fn join(invitation: Option<&str>) -> Element {
	JoinOrganization::new(invitation).on_joined(|_| navigate("/")).into_view()
}
```

`OrganizationSetup` is the page a [setup link](#setup-links) opens, at `setup_page`. It says who asked the IT admin to set up what, for which organization, and that they won't join it, then offers Start. Someone signed out sees the link above the sign-in screen. Once they've opened it, the page shows only the sections the link covers, the same ones `OrganizationProfile` shows, without removing domains or choosing how people at them join, and "I'm done", which ends the link:

```rust
use leptoskit::auth_ui::OrganizationSetup;

fn setup(setup: Option<&str>) -> Element {
	OrganizationSetup::new(setup).on_done(|| navigate("/")).into_view()
}
```

## Limits

Every step is rate limited, by address and by IP address:

| Step                                            | Default limit                                        |
| ----------------------------------------------- | ---------------------------------------------------- |
| Sending code                                    | 5 per address per 15 minutes; 20 per IP per hour     |
| Checking one                                    | 30 per IP per 15 minutes, and 5 guesses per code     |
| Authenticator or recovery code                  | 10 per account per 15 minutes, and 5 per second step |
| Starting a passkey, provider, or wallet request | 120 per IP per 15 minutes                            |
| Signing in with a wallet                        | 30 per IP per 15 minutes                             |
| Wrong second factors                            | 20 per account per day, then locked for an hour      |
| Passwords tried for one address                 | 10 per 15 minutes                                    |
| Wrong passwords for one address                 | 20 per day, then password sign-in pauses for an hour |
| Invitations from one organization               | 50 per hour                                          |

A [bot check](#bot-checks) can refuse emailed codes and password sign-ins before they count. Change the limits with `Limits`. An attempt over the limit fails with `AuthError::RateLimited`, which says how long to wait. An IPv6 caller is counted by their /64 rather than their exact address: one network hands a machine a whole /64, so changing address inside it doesn't reset the count. The counters live in `auth.rate_limits`, and concurrent attempts can't both take the last one. To count somewhere faster, such as Redis, implement `auth::RateLimiter`.

## Test sign-in

`auth::Mailbox` keeps the emails a test sends, so a test signs in the way a person would:

```rust
let mailbox = auth::Mailbox::new();
let auth = auth::Auth::builder(&db, auth::Keys::single("test", [7; 32]))
	.mailer(mailbox.clone())
	.on_sign_up::<User>()
	.build()?;

auth.send_email_code("ada@example.com", &auth::RequestInfo::default()).await?;
let mail = mailbox.latest_to("ada@example.com").unwrap();
let code = mail.subject.rsplit(' ').next().unwrap();
let sign_in = auth
	.verify_email_code("ada@example.com", code, &auth::RequestInfo::default())
	.await?
	.signed_in()
	.expect("no second factor yet");
```
