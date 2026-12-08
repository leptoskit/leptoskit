# Sign-in

Sign-in is the part of an app where small mistakes are the most expensive. Session tokens get stored as they are, so a leaked database backup signs everyone in. A form says "no account with that email", which tells an attacker whose accounts exist. A code can be guessed because nothing counts the guesses. And one server function forgets to check who is asking.

`leptoskit::auth` handles all of these in one place, in your app's own database. It keeps only hashes of tokens and codes, gives the same answer for every address, and limits every attempt. It also tells your access policies who is signed in, so each table's rules apply on every query.

This page sets sign-in up: the tables, the service, emailed codes, sessions, and the rules that use them. Every other way in, and each larger feature, has a page of its own:

- [Build the sign-in screen](auth/screens.md): the client functions behind your own screens, and the account pages around them.
- [Two-step verification](auth/two-step.md): a code from an authenticator app after the emailed one.
- [Passkeys](auth/passkeys.md): one tap with a fingerprint, face, or screen lock, and nothing to phish.
- [Passwords](auth/passwords.md): off by default, for audiences that expect one.
- [Sign in with other sites](auth/providers/readme.md): Google, Apple, GitHub, and the other built-in providers, or any OpenID Connect provider.
- [Solana wallets](auth/wallets.md) and [merging accounts](auth/merging.md).
- [Operators](auth/operators.md): support staff who look people up and act for them.
- [Organizations](auth/organizations.md) and [single sign-on](auth/single-sign-on.md): teams, roles, invitations, and a company's own identity provider.

## Start from a template

Wiring sign-in by hand means a config table, a user table, server routes, and two screens, before anyone can sign in at all. leptoskit writes all of it for you, and the sections below explain each piece; the screens have [a page of their own](auth/screens.md).

For a new app, pass `--auth`:

```sh
leptoskit new my_app --auth
cd my_app
leptoskit db migration create init
export AUTH_ENCRYPTION_KEYS="$(date +%Y-%m):$(openssl rand 32 | basenc --base64url | tr -d =)"
leptoskit dev
```

The app opens on a sign-in screen. Type any address, then open `/_leptoskit/mail` to read the code, which a debug build keeps instead of sending. Once you're signed in, the button at the top shows your initials and opens a menu: "Manage account" opens the account page, with your email addresses, [connected accounts](auth/providers/readme.md), [passkeys](auth/passkeys.md), [two-step verification](auth/two-step.md), where you're signed in, and what happened lately, and "Sign out" signs you out. The home screen under it is a notes screen that calls the shared `Notes` and `AddNote` operations: it shows loading, empty, failed, and loaded states, validates the body, and reports the save result. Signing out drops it, and signing in as someone else clears the previous account's cached list before loading theirs; each account sees only its own notes because the server runs every operation as the caller. The browser keeps the list current over `/live`; native apps use the HTTP plugin and Refresh, and the Windows and terminal hosts report that they can't reach the server because they don't host plugins yet. The project has a SQLite database unless `--db postgres` picks Postgres, a `User` table that gets a row for each new account, and the server's routes and layer.

For an app you already have, generate the screens:

```sh
leptoskit generate auth
```

It mounts leptoskit's drop-in screens from `leptoskit::auth_ui`, in one module in an `auth/` folder beside your client crate's root source file (normally `src/auth/mod.rs`):

- **`SignIn`**: an emailed code, a passkey button and the email field's passkey suggestions, a "Continue with …" button with its mark for each provider, a password when the server takes them, an organization's [single sign-on](auth/single-sign-on.md) for an address at its domains, the second step when an account has one, and "Last used" on the way this device signed in before.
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

The screens are built from leptoskit's own components and Tailwind classes, on the [sign-in client](auth/screens.md), so the same screens build and render in the browser and in native apps on every platform. They show a message while they load, show the server's error messages, and after too many attempts count down on the button until the server will take another.

In a native app the screens reach the server through the `http` plugin, keep the session with `secure-store`, and sign in with passkeys and other sites through `passkeys` and `web-auth` (see [native apps](#native-apps)). A project made with `--auth` grants all four, lets the HTTP plugin reach the development server, and looks for its server at the `SERVER` address in `my_app_app/src/lib.rs`, `http://localhost:3000` until you change it. Before you ship, set `SERVER` to your site and list it in the HTTP plugin's `origins`, as [Build the sign-in screen](auth/screens.md) shows.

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

The newest key hashes new codes and encrypts new authenticator secrets, and any listed key checks or decrypts one. To rotate, put a new key first, keep the old one listed, and run `leptoskit auth rotate-keys` to re-encrypt what's stored. Recovery codes hashed with a removed key stop working, so ask people to make new ones before you remove it. Keep the variable in your secret store, such as [Monosecret](secrets.md), which new projects use during development.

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
- In a server function, `auth::require_signed_in()?` and `auth::request_db()?` do the same.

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

**In a native app** on iOS, Android, macOS, Windows, or Linux there are no cookies to lean on, so the app holds two tokens instead. The [sign-in client](auth/screens.md) does all of the following for you; it matters only to code that calls the routes itself. Send `"transport": "bearer"` with the code, and optionally a `"device_name"` such as "Ada's iPhone" for the list of devices. The answer carries `tokens`:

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

An address the rules refuse is refused with `AuthError::AddressNotAllowed` (`address_not_allowed`, saying why in words) wherever it enters: no code is emailed to it, no account is made for it, it can't be added to an account, and a provider's sign-up with it fails. With an allow list, a provider's sign-up needs an address the provider [vouched for](auth/providers/readme.md#which-addresses-a-provider-vouches-for), since an unchecked address proves nothing about its domain. The rules don't reach accounts that already exist: they keep signing in with passkeys, providers, and passwords, though a refused address gets no more codes. Every address gets the same answer whether or not it has an account, so the rules reveal nothing about who has one.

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
