# Sign in with your app

Once people have accounts in your app, other apps start asking for them: a partner's site wants a "Sign in with Notes" button, your own command-line tool wants to act for its user, or someone builds an integration on your API.

Handing them passwords or long-lived API keys is how accounts get stolen. The safe way is OAuth and OpenID Connect: the other app sends the person to you, you ask them what to allow, and the app gets short-lived tokens that can do only that.

`leptoskit::idp` makes your app that provider. It builds on [sign-in](23-sign-in.md): the same accounts, the same sessions, the same database. You declare what other apps may do as typed scopes, mark the server functions each scope opens, and use the drop-in consent screen or design your own. `leptoskit auth idp enable` sets it up ([the screens](#build-the-consent-page)); the sections below explain each part. A partner's token then calls those functions as the person who said yes, so your [access policies](22-database.md) apply to it unchanged.

The provider runs on your server. The apps that sign in with yours can be another website, a single-page app, a native app on iOS, Android, macOS, Windows, or Linux, a command-line tool or a TV with no browser at all, or another server acting on its own. Your sign-in, consent, and device pages are pages of your own app, built from the same hooks on the web and in your native apps.

## Add the tables

Turn on the `idp` feature next to `auth` and your database, and add the `idp` pack after the `auth` one:

```toml
leptoskit = { version = "…", features = ["idp", "db-postgres", "server"] }
```

```rust
leptoskit::db::packs!(leptoskit_auth, leptoskit_idp);
```

Your next `leptoskit db migration create` adds the tables, in the `idp` namespace. Everything that belongs to a person goes when their account does:

| Table             | What it holds                                                                              |
| ----------------- | ------------------------------------------------------------------------------------------ |
| `clients`         | The apps that may ask: their redirect addresses, their scopes, and a hash of their secret. |
| `grants`          | What each person let each app do.                                                          |
| `authorizations`  | Requests waiting for consent, and authorization codes, as hashes. Codes last a minute.     |
| `families`        | One per sign-in of an app: the refresh tokens that descend from one code.                  |
| `refresh_tokens`  | Hashes of refresh tokens, and when each was used.                                          |
| `signing_keys`    | The public halves of the keys that sign tokens.                                            |
| `pushed_requests` | Requests apps sent ahead from their servers. Each works once, within 10 minutes.           |
| `device_codes`    | Sign-ins started on a CLI or a TV, waiting for someone to enter the code, as hashes.       |
| `assertions`      | The signed assertions apps already used, so none works twice.                              |

## Say what other apps may do

Scopes are the permissions an app asks for. Declare yours once, with a sentence each; the sentence is what your consent screen shows. Put the declaration in code your server functions can see, since they name the scopes:

```rust
leptoskit::rpc::scopes! {
	/// What other apps may do for the people who connect them.
	pub enum Scope {
		/// Read your notes.
		NotesRead = "notes:read",
		/// Create, edit, and delete your notes.
		NotesWrite = "notes:write",
	}
}
```

Then name the scope a server function needs with `#[api(scope = …)]`:

```rust
#[api(scope = Scope::NotesRead)]
#[server]
pub async fn list_my_notes() -> Result<Vec<PublicNote>, ServerFnError> {
	let me = auth::require_signed_in()?;
	let db = auth::request_db()?; // policies see the person who consented
	// …
}
```

A function with no scope stays yours alone: another app's token is refused there, and so is every other route in your app, such as `/auth/*`. A function can name several scopes, and then needs all of them. Inside it, the request is the consenting person's, exactly as if they'd called it themselves; `auth::current_session()?.delegation` says which app is calling, if you need to know.

The scopes also appear in your [published RPC](13-sharing-the-rpc.md): each function lists the scopes it needs under an `oauth2` security scheme, so generated clients know which to ask for.

Every provider also offers the three OpenID Connect scopes: `openid` (sign them in), `profile` (their name and picture, as you release them below), and `email` (their verified email address). An app may also ask for `offline_access`, OpenID Connect's scope for a refresh token, without registering it: every app gets one anyway, so it's accepted and grants nothing more. A fourth, `roles`, appears when your app says who has which role with `Auth::roles::<…>()` (see [an admin app that signs in through yours](#use-your-sites-sign-in-for-an-admin-app)), and with it a fifth, `operate`, which lets that admin act on people's accounts; only one of your own first-party apps can ask for either.

## Start the provider

Turn it on in `leptoskit.toml`. An empty table takes the defaults:

```toml
[auth.idp]
consent_page = "/connect" # where people say yes or no; the default is /consent
device_page = "/device" # where people enter a CLI's or a TV's code
```

| Setting                  | Default    | What it's for                                                                                      |
| ------------------------ | ---------- | -------------------------------------------------------------------------------------------------- |
| `issuer`                 | `origin`   | The address apps discover you at. Leave it to `[auth] origin` unless your sign-in lives elsewhere. |
| `audience`               | the issuer | What access tokens name as their audience: your API's origin, if it isn't the issuer.              |
| `resources`              | none       | Other servers tokens can be for, such as `"/mcp"` or `"https://api.notes.example"`.                |
| `sign_in_page`           | `/sign-in` | Where signed-out people sign in first.                                                             |
| `consent_page`           | `/consent` | Where people answer an app.                                                                        |
| `signed_out_page`        | `/`        | Where people land after an app signs them out, if it named nowhere it registered.                  |
| `device_page`            | `/device`  | Where people enter a device's code.                                                                |
| `rsa_key_env`            | none       | The environment variable holding an RSA key, for apps that need RS256 ID tokens.                   |
| `access_minutes`         | 10         | How long an access token lasts, at most 60.                                                        |
| `id_token_minutes`       | 10         | How long an ID token lasts.                                                                        |
| `refresh_days`           | 90         | How long an app stays signed in, however often it refreshes.                                       |
| `signing_key_days`       | 30         | How long a signing key signs before the next takes over.                                           |
| `developer_portal`       | `false`    | Lets your users register apps of their own.                                                        |
| `apps_per_person`        | 10         | How many apps one person may register in the portal.                                               |
| `dpop`                   | `false`    | Lets apps bind their tokens to a key they hold, so a stolen token is useless without it.           |
| `dynamic_registration`   | `false`    | Lets apps register themselves at `/oauth/register`.                                                |
| `registration_token_env` | none       | The environment variable holding the token apps must send to register. Without it, anyone may.     |
| `client_documents`       | `false`    | Lets apps sign in by the URL of a document describing them, as MCP clients do.                     |
| `client_document_hosts`  | any        | The hosts those documents may be on, such as `claude.ai` or `*.example.com`.                       |

Build the provider next to `Auth`, add its routes inside the session layer, and its own layer outside it:

```rust
let auth = auth::Auth::from_config(&db, &config)?.on_sign_up::<User>().build()?;
let idp = idp::Idp::from_config(&db, &auth, &config)?
	.scopes::<Scope>()
	.claims::<User>()
	.build()?;

// For `leptoskit auth idp client`: carries out the command and exits.
idp.run_command_if_requested().await;

let app = my_app_backend::router()
	.merge(auth.router())
	.merge(idp.router())
	.leptos_routes(&options, routes, move || shell(app_options.clone()))
	.layer(auth.layer())
	.layer(idp.layer());
```

The issuer, the address tokens name and apps discover you at, is `[auth] origin`, such as `https://notes.example`. It must be an `https` origin with no path; `http://localhost` works in development.

`claims::<User>()` releases what apps may learn about a person. The provider fills in `sub`, and with the `email` scope, their verified primary email; your type adds the rest, for the scopes that allow it:

```rust
impl idp::Claims for User {
	async fn claims(
		db: &Db,
		account: Id<auth::Account>,
		scopes: &idp::GrantedScopes,
		out: &mut idp::ClaimSet,
	) -> idp::Result<()> {
		if scopes.has("profile") {
			if let Some(user) = User::find(db, account).await? {
				out.name(&user.name).preferred_username(&user.handle);
			}
		}
		Ok(())
	}
}
```

`db` acts as the person, so their own policies apply here too.

## Register an app

Before an app can ask, register it. The command builds your server and runs it, so `run_command_if_requested` above must be in `main`:

```console
$ leptoskit auth idp client add "Partner" --redirect https://partner.example/callback --scopes openid,profile,notes:read
Registered Partner.

  client id: 3Jk2…
  auth: client_secret_basic
  redirects: https://partner.example/callback
  scopes: openid profile notes:read

  client secret: q8Zt…

The secret is shown this once; only its hash is kept. Store it in the app's secrets now.
```

- `--public` registers an app that can't keep a secret, such as a native or single-page app, or a command-line tool. It has no secret, and PKCE protects its codes.
- `--redirect` takes the exact addresses the app may be sent back to, compared character for character. They must be `https`, `http` to `127.0.0.1` or `localhost` (any port, for native apps that pick one when they start), or an app's own reverse-domain scheme such as `com.partner.notes:/callback`.
- `--grant` says how the app gets tokens, once per way: `code` (the default) sends people to sign in in a browser; `device` shows a code to enter on another device, for CLIs and TVs; `machine` lets a server act as itself. An app with only `device` or `machine` needs no `--redirect`.
- `--jwks keys.json` registers an app that proves who it is with its own key instead of a secret (`private_key_jwt`). The file holds its public keys as a JWK set, ES256 or RS256, so there's no secret to leak.
- `--rs256` signs the app's ID tokens with RS256, for libraries that check no other kind. The server needs an RSA key for it.
- `--post-logout-redirect` adds where the app may send people after signing them out.
- `--first-party` marks one of your own apps. It sees the account ID as `sub` and skips the consent screen. Every other app sees a different, stable `sub` for the same person, so two apps can't match up their users through you.
- `--introspect` lets a resource server introspect tokens issued to other apps.

`leptoskit auth idp client list` shows every app you registered, and `leptoskit auth idp client remove <client id>` removes one, with every grant and token it holds; everyone who had connected it finds that in their activity. `leptoskit auth idp client rotate-secret <client id>` replaces an app's secret and prints the new one once: the old secret stops working, and so do the tokens the app got as itself.

## Build the consent page

When someone signs in through another app, `/oauth/authorize` checks the request and then sends the browser to one of your pages:

- signed out, to your sign-in page, with `?return_to=/oauth/authorize?…`. Sign them in, then send them to `return_to`;
- signed in, and the app is asking for something they haven't allowed yet, to your consent page with `?request=…`;
- already allowed, straight back to the app with a code.

The fastest start is one command, which turns the provider on and mounts its screens beside the [sign-in screens](23-sign-in.md#start-from-a-template), for you to restyle:

```sh
leptoskit auth idp enable    # the same as `leptoskit generate auth --idp`
```

- **Consent**, at `/consent`: the app's name and, for an app that signs in by URL, the host it's served from; what it asks for in your scopes' own sentences; a warning when it sends people back to their own device; and Allow and Cancel. Either answer goes back to the app, with a link in case the browser doesn't go by itself.
- **Connect a device**, at `/device`: the code field, or the code from the device's link, then the app the code belongs to and what it asks for.
- **Sign-in**, at `/sign-in`, now takes `?return_to=`, so someone sent to sign in by `/oauth/authorize` goes back to it once they're in, by any method. Only a path on your own site is followed. Someone who's already signed in is asked whether to go on or to sign in as someone else, so an app that asks people to sign in again can't send them round in a loop.
- **Connected apps**, on the account page's Security tab, after the person's devices: each app, what it may do, when it was last used, and Disconnect.

They're `leptoskit::auth_ui`'s drop-in screens, in the same look as sign-in, restyled by the same `Appearance` and reworded by the same `Messages`. Someone who isn't signed in sees `SignIn` first. They go back to the app with `leptoskit::auth::client::go_to`, a full page load in the browser; a native app never shows them, since apps signing in with yours open your site in a browser.

It also adds `[auth.idp]` to `leptoskit.toml`, the `idp` feature, and, when your app has a server, a `sign_in::provider` function that builds the provider from the config for you to add your scopes and claims to. Running it with `--idp` on an app that already has the sign-in screens brings the files you haven't changed up to date; running it without `--idp` later never takes the screens away.

**Mounting them yourself.** Without the file router, mount them at your `consent_page`, `device_page`, and `sign_in_page`, with the query each is opened with:

```rust
use leptoskit::auth_ui::Consent;
use leptoskit::auth_ui::DeviceCode;
use leptoskit::auth_ui::SignIn;

fn consent(route: &ConsentRoute) -> Element {
	Consent::new(route.request.as_deref()).into_view() // ?request=
}

fn device(route: &DeviceRoute) -> Element {
	DeviceCode::new(route.user_code.as_deref()).into_view() // ?user_code=
}

fn sign_in(route: &SignInRoute) -> Element {
	SignIn::new()
		.redirect_to("/sign-in")
		.return_to(route.return_to.as_deref()) // ?return_to=/oauth/authorize?…
		.into_view()
}
```

A provider sign-in comes back to `redirect_to` with the same `?return_to=`, so a second step is finished on your sign-in page before going on, and the provider is still asked for the request's `max_age`. With the `idp` feature, the drop-in `Account` lists the connected apps by itself.

**Ejected screens.** `leptoskit generate auth --idp --eject` writes the screens' source into `src/auth/` instead, with **Connected apps** at `/connected-apps` and as a tab in the account bar, and **Your apps**, the developer portal, at `/developer-apps`. The ejected consent and sign-in screens leave your app through a function you give once, after `auth::provide()`. In the browser it's a full page load:

```rust
auth::screens().navigate_with(|address| {
	if let Some(window) = web_sys::window() {
		let _ = window.location().assign(address);
	}
});
```

Each page is built on hooks from `leptoskit::idp::client`, which you can use directly instead. The consent page reads the request and posts the answer:

```rust
use leptoskit::idp::ConsentDecision;
use leptoskit::idp::client::decide_consent;
use leptoskit::idp::client::use_consent;
use leptoskit::query::use_mutation;

let key = request.clone();
let consent = use_consent(move || key.clone()); // the app, what it asks for, where it goes back to
let decide = use_mutation(
	decide_consent().with_on_success(move |args| navigate(&args.data.redirect_to)),
);

decide.mutate(ConsentDecision::approve(request));
```

The hooks behave the same on every platform. In the browser they send the session cookie, which scripts can't read; in a native app they send the access token the [sign-in client](23-sign-in.md) keeps, renewing it when it runs out; while the server renders a page, they read the request's own session. A request expires after 10 minutes, belongs to the person it was made for, and can be answered once. Saying no sends the app `access_denied`.

## What the other app does

The other app sees a standard OpenID Connect provider, so any OAuth 2.1 or OIDC client library works. It discovers everything from `https://notes.example/.well-known/openid-configuration`, or from `/.well-known/oauth-authorization-server` (RFC 8414), which MCP clients read and which serves the same document:

| Route                                   | Does                                                                                           |
| --------------------------------------- | ---------------------------------------------------------------------------------------------- |
| `GET /.well-known/openid-configuration` | Discovery.                                                                                     |
| `GET /oauth/jwks`                       | The public keys that sign tokens.                                                              |
| `GET /oauth/authorize`                  | Starts a sign-in: `response_type=code`, PKCE with `S256`, and the scopes it wants.             |
| `POST /oauth/token`                     | Trades the code, or a refresh token, for tokens.                                               |
| `GET /oauth/userinfo`                   | Claims about the person, with the access token.                                                |
| `POST /oauth/revoke`                    | Revokes a token (RFC 7009).                                                                    |
| `POST /oauth/introspect`                | Says whether a token is live, and what it may do (RFC 7662).                                   |
| `GET /oauth/end_session`                | Signs the person out of the app, and of your site, with the ID token it got (`id_token_hint`). |
| `POST /oauth/par`                       | Pushes a sign-in request from the app's server ahead of the browser (RFC 9126).                |
| `POST /oauth/device_authorization`      | Starts a sign-in for a CLI or a TV (RFC 8628).                                                 |
| `POST /oauth/register`                  | An app registers itself, with `dynamic_registration` on (RFC 7591).                            |

When an app signs someone out, it can name where to send them next with `post_logout_redirect_uri`, plus a `state` to get back. The browser goes there only if that address is one the app registered with `--post-logout-redirect`, compared character for character. The app is the one the ID token in `id_token_hint` was issued to, or, without one, the app named by `client_id`. If the address isn't that app's, if neither names an app, or if `client_id` names a different app than the ID token, people land on your `signed_out_page` instead, without `state`. They're still signed out when the ID token is valid. This stops a sign-out link from sending people to an address some other app registered.

The token endpoints answer requests from any site, since they read no cookies, so single-page apps can call them directly. `/oauth/authorize` and `/oauth/end_session` also take a form `POST`, as OpenID Connect allows: the browser is sent on to the same page with the same parameters.

Apps authenticate to the token endpoints with their secret (HTTP Basic, or in the form), with a short-lived JWT signed by their own key (`private_key_jwt`: aimed at your issuer or the endpoint, and used once), or not at all if they're public, where PKCE protects the code.

**Pushing the request first.** A sign-in link carries everything the app asks for in the address bar, where browser extensions and logs see it, and where it can be changed on the way. An app with a server can instead post the same parameters to `/oauth/par`, authenticated, and get a `request_uri` that works once. It then sends the browser to `/oauth/authorize?client_id=…&request_uri=…`. Anything `/oauth/authorize` would refuse is refused at the push, while the app's server can still read why.

**Asking for a recent sign-in.** An app about to do something dangerous can pass `max_age`, in seconds: if the person signed in at your site longer ago than that, they're sent to your sign-in page to do it again before the app gets a code. `prompt=login` always asks again. Your sign-in page sends them back to the same request without the `prompt`, with a `max_age` of five minutes, or the app's own when it asked for less, and with `login_after`: the moment they were asked, less a few seconds, sealed with your server's keys and bound to that very request. Any sign-in at or after it satisfies the request, however long its second step took, even with `max_age=0`, so nobody is sent round again; a sign-in from before it never does, whatever the `max_age`. A pushed request keeps that moment in its own row instead, and `/oauth/authorize` reads it from there, so changing the address loosens nothing. Every ID token carries `auth_time`, when the person last signed in at your site, for the app to check; `leptoskit::auth` does with `ProviderOptions::fresh` ([a fresh sign-in](auth/providers/readme.md#a-fresh-sign-in-for-a-dangerous-action)). Your sign-in page must sign the person in again when it's sent there with such a request, even if they're signed in already; one that sends signed-in people straight back sends them round in a loop.

`auth_time` is when the person's session at your site says they signed in, so it's only as strong as the way they did. A provider sign-in on its way back to the request passes the `max_age`, and `prompt=login` with `login_after`, on to the provider, and needs its `auth_time` ([signing in for an app that asked for a fresh sign-in](auth/providers/readme.md#a-fresh-sign-in-for-a-dangerous-action)), when your sign-in page passes `return_to` on as the provider's `redirect_to`, or comes back to itself with the same `?return_to=`, as the drop-in `SignIn` does. But a session started by an email code, or by a provider that doesn't say when the person signed in there, is dated by when it started at your site, and someone at a laptop left open can start one without knowing any secret. So a fresh `auth_time` means a session started recently, not always that its owner proved who they are again.

**Asking for a token for one server.** Your provider issues tokens for your API, its `audience`. An app that calls another server of yours, such as an MCP server at `https://notes.example/mcp`, names it as the `resource` (RFC 8707) when it asks, and gets tokens whose `aud` is that server, which your API and every other server refuse. A stolen or leaked token then works only where it was meant to. List the servers in `resources`, as a path on your origin or an `https` URL:

```toml
[auth.idp]
resources = ["/mcp"]
```

The `resource` goes to `/oauth/authorize`, `/oauth/par` or `/oauth/device_authorization`, and the code, device code or refresh token keeps it: the app may repeat it at `/oauth/token`, but can't trade one server's grant for another's tokens. An app acting as itself names it at `/oauth/token`. Spelling doesn't matter (`HTTPS://Notes.Example/mcp/` is `https://notes.example/mcp`), but a server you didn't list, one with a query or a fragment, or a relative path is refused with `invalid_target`. Without a `resource`, tokens are your API's, as before. The server checks a token with `idp.verify_access_token_for(token, "https://notes.example/mcp")`, which takes only tokens for it; `verify_access_token`, and every `#[api]` function, take only your API's. Your provider's own `userinfo` and `/oauth/introspect` read a token for any of them, and introspection's `aud` says which. Discovery lists your API and these servers as `protected_resources`.

**Asking for claims in the ID token.** By default an ID token says only who signed in; the rest comes from `userinfo`. An app that wants, say, the email address in the ID token itself passes the `claims` parameter, such as `{"id_token":{"email":null}}`. Only claims the granted scopes release appear, so asking can't reveal more than `userinfo` would.

The answer to a code carries three tokens:

- **An access token**, a JWT that works for 10 minutes, for your API or the server the app named. The app sends it to your API as `Authorization: Bearer …`. Your server checks it on every call, including whether the person has since disconnected the app, and resource servers elsewhere can check its signature against the JWKS.
- **A refresh token**, which trades for a new set before the access token runs out. Each one works once. If one is used twice, someone has a copy, so every token from that sign-in stops working and the app must ask the person again.
- **An ID token**, with `openid`: a signed statement of who signed in, for the app itself.

Tokens are signed with ES256. The signing keys rotate every 30 days, and an old key stays in the JWKS until every token it signed has expired. Only the keys' public halves are in your database: each private key is derived from your `AUTH_ENCRYPTION_KEYS` when it's needed, so a copy of the database can't sign anything.

Some OpenID Connect libraries check only RS256 signatures, and OpenID certification asks for RS256 too. For those apps, give the server an RSA key and register them with `--rs256`:

```console
$ openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:3072 -out idp-rsa.pem
```

```toml
[auth.idp]
rsa_key_env = "IDP_RSA_KEY" # holds the PEM file's contents
```

Their ID tokens are then RS256; access tokens stay ES256. The RSA key lives in the environment with your other secrets, never in the database. To rotate it, give the server a new one: the old key stays published until every token it signed has expired.

## Sign in from a CLI or a TV

A command-line tool or a TV app can't show your sign-in page, and asking people to paste a token into a terminal teaches them to paste tokens. The device flow fixes that: the device shows a short code, the person enters it on their phone or computer, where they're already signed in, approves, and the device gets tokens.

Register the device app with `--grant device`, and `--public`, since a CLI on someone's laptop can't keep a secret. Then build the page people enter the code on, at `device_page`. `leptoskit generate auth --idp` mounts the drop-in `DeviceCode` there; the hooks are `use_device_request` and `decide_device`:

```rust
use leptoskit::idp::DeviceDecision;
use leptoskit::idp::client::decide_device;
use leptoskit::idp::client::use_device_request;

let key = code.clone();
let request = use_device_request(move || key.clone()); // the app on the device, and what it wants
let decide = use_mutation(decide_device());
decide.mutate(DeviceDecision { user_code: code, approve: true });
```

The code reads in any case, with or without its dash. Guessing someone else's is limited to 20 tries per person every 15 minutes, out of about 25.6 billion codes. Approving records the connection like consent does, so the CLI appears among the person's connected apps.

**A recent sign-in from a CLI.** A CLI about to do something dangerous can send `max_age` to `/oauth/device_authorization`, in seconds, as an app does to `/oauth/authorize`. If the person last proved who they are longer ago than that, approving answers `step_up_required` when they have a passkey or an authenticator app, and `reauthenticate` when they don't; the drop-in `DeviceCode` asks them to confirm it's them, or to sign in again, and then approves. A step-up counts as much as a sign-in, and any proof given after the CLI asked counts, however long it took, so `max_age=0` asks for a new one every time. The tokens' `auth_time` is that proof, for the server to check. Your own page can do the same with `ConfirmItsYou`, the dialog the drop-ins use: give it the refusal and the answer to send again.

**Your own app's CLI.** To let someone list their notes from a terminal, [publish your RPC](13-sharing-the-rpc.md) with a `notes:read` scope and generate a CLI with `leptoskit rpc generate --target cli`. With the app's device approval page and open dynamic registration enabled, they can sign in without looking up a client ID.

```console
$ notes-cli login
To sign in, open https://notes.example/device and enter the code WDJB-MJHT
Signed in to https://notes.example.
$ notes-cli list-my-notes
$ notes-cli permissions
$ notes-cli login --scope notes:write
$ notes-cli --profile work login --scope notes:read --scope openid
$ notes-cli --profile work whoami
```

Sign-in commands appear when at least one published function declares scopes. If a function already uses a command name such as `login`, use `auth-login` as shown in `--help`. The first plain login asks for the scoped query with the fewest required scopes. Without a scoped query it picks the smallest set required by one command. Ties follow the order in the spec. To choose the first grant yourself, pass `--scope` once per permission. Later logins add to this profile's grant. Use `logout` first to start over with less access.

Enable `dynamic_registration = true` under `[auth.idp]` to allow registration. This opens registration to other apps too. The CLI registers a public client for the requested scopes and may register a new one when you add scopes. If registration is off or requires an initial access token, register a public client once and supply its ID with `login --client-id` or `NOTES_CLI_CLIENT_ID`.

```sh
lk auth idp client add "notes-cli" --public --grant device --scopes notes:read,notes:write,openid
```

The CLI renews saved tokens as needed. It stores them in plain text under the user's config directory, for example `~/.config/notes-cli/credentials.json` for the default profile. On Unix it uses directory mode 700 and file mode 600. On Windows, keep the inherited permissions on the config directory private to the user. Use a separate `--profile` for each account or server. Credentials and sign-in endpoints must share the selected HTTPS origin. Local development also works over HTTP on loopback. `logout` attempts revocation before deleting the local credentials.

`status` reports local metadata. `permissions` lists command requirements and any known granted scopes. Neither verifies that a saved grant is still active. For device sign-ins, `whoami` fetches the subject from the app's UserInfo endpoint and needs `openid`. The CLI never starts browser approval while running an RPC. `login --non-interactive` fails before starting device approval.

**Automation.** Inject `NOTES_CLI_TOKEN` through your job's secret store. It takes precedence over saved credentials. The CLI sends it only to the generated origin unless you explicitly set `NOTES_CLI_TOKEN_ORIGIN` to the origin selected by `--server-url`. Use a personal access token (PAT) or an app API access token obtained separately through delegation or client credentials. Keep client secrets out of the binary. The CLI never saves, renews or revokes environment tokens. It reports their source and leaves the identity and scopes unknown. Your server verifies each call.

For delegated and service tokens, mount the app's IdP layer outside its auth layer. For PATs, enable the `sqlite` or `postgres` feature of `leptoskit_mcp`, install its database pack and add the following middleware to the HTTP RPC router. Use the same PAT service you use to issue tokens, including any custom prefix. Here `rpc` uses `.identify(auth.clone())`.

```rust,ignore
let routes = rpc.router()
    .layer(auth.layer())
    .layer(axum::middleware::from_fn_with_state(
        pats.clone(),
        leptoskit_mcp::pat::authorize_rpc,
    ))
    .layer(idp.layer());
```

Apply this middleware only to RPC routes. With no Authorization header, ordinary session authentication still works. A bearer must verify and carry every scope on the exact registered HTTP method and path. Unscoped routes, unregistered aliases and custom mounts that differ from the scope registry refuse bearers. Service tokens carry no signed-in user. Account policies still apply to user tokens. A token for another resource such as `/mcp` does not authorize the app API. This setup covers one-shot HTTP commands.

**Live identity.** Ordinary unscoped HTTP commands send no credentials. An unscoped `--watch` or channel join uses a saved device sign-in for the selected origin if one is available. Setting `NOTES_CLI_TOKEN` disables that fallback and leaves unscoped live connections anonymous. Scoped watches require the same permissions as the corresponding query. Your live server must authenticate the socket and enforce access to each subscription and channel separately.

## Protect an MCP server

An MCP server, or any other API of yours beside the `#[api]` functions, is protected by naming it as a resource:

```toml
[auth.idp]
resources = ["/mcp"]
```

`idp.layer()` then guards `/mcp` and every path under it. A request reaches your handler only with an access token for `https://notes.example/mcp`: a token for your API, another server's, a session cookie, or nothing is refused with `401` and

```http
WWW-Authenticate: Bearer resource_metadata="https://notes.example/.well-known/oauth-protected-resource/mcp"
```

That's how an MCP client such as Claude finds where to sign in, as the [MCP authorization spec](https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization) describes:

1. It reads the server's protected resource metadata (RFC 9728), which `idp.layer()` serves. The metadata names your site as the authorization server and lists your scopes.
2. It discovers your provider at `/.well-known/oauth-authorization-server`.
3. It signs the person in with PKCE and `resource=https://notes.example/mcp`, and calls the server with the token it gets. Nobody has to register it first when [it names itself by a URL](#let-apps-sign-in-by-url), as Claude and VS Code do.

The handler runs as the person who consented, so `SignedIn`, `auth::current_session()` and your policies work as in any other route. The token itself is in the request's extensions, for checking scopes:

```rust
async fn mcp(
	Extension(token): Extension<idp::AccessToken>,
	me: auth::SignedIn,
) -> Response {
	if !token.scopes.iter().any(|scope| scope == "notes:read") {
		return StatusCode::FORBIDDEN.into_response();
	}
	// … answer the MCP request as `me` …
}
```

Your API's own refusals point at its metadata too, at `/.well-known/oauth-protected-resource`. A resource on another origin, such as `https://files.notes.example`, isn't guarded by your app's layer. That server serves `idp.protected_resource_metadata("https://files.notes.example")` at its own `/.well-known/oauth-protected-resource` and checks tokens with `idp.verify_access_token_for`, or with introspection.

## Let a server act as itself

A nightly export job, or a partner's backend, has no person to sign in: it acts as itself. Register it with `--grant machine`. It authenticates with its secret or its key, and asks `/oauth/token` with `grant_type=client_credentials`:

- It gets an access token with your API's own scopes, never `openid`, `profile`, or `email`, and no refresh token: it asks again when the token runs out.
- Its token reaches `#[api(scope = …)]` functions with nobody signed in. `auth::require_signed_in()` refuses it, policies see no one, and `auth::current_session()?.delegation` names the app. Write the functions machines may call with that in mind.
- Revoking one of its tokens, or rotating its secret, ends the token at once on your server.

## Let people see and disconnect apps

People should be able to see which apps they let in, and take that back. The drop-in `Account` lists them on its Security page with the `idp` feature, and `leptoskit generate auth --idp --eject` writes a "Connected apps" page; the hooks are `use_connected_apps` and `disconnect_app`, over these routes:

| Route                       | Body              | Does                                                                     |
| --------------------------- | ----------------- | ------------------------------------------------------------------------ |
| `GET /oauth/grants`         |                   | The person's connected apps, with what each may do and when it was used. |
| `POST /oauth/grants/revoke` | `{ "client_id" }` | Disconnects one. Its tokens stop working straight away.                  |

Each of these lands in the person's activity, the `auth.events` table, naming the app: connecting an app or letting it do more (`app_connected`); disconnecting it, or the app being removed (`app_disconnected`); and a code or refresh token being used twice, which ends that sign-in (`app_token_reused`). Show them on a security page, so people notice a sign-in they didn't make: `auth::Event::query()` on `auth::request_db()?` returns only the signed-in person's own.

## Let developers register their own apps

If other people build on your API, they need client IDs without asking you for each one. Turn on the developer portal:

```toml
[auth.idp]
developer_portal = true
apps_per_person = 10
```

Signed-in people can then register, change, and delete apps of their own. With the `auth-ui` feature, the drop-in account page has a Developers page for it, after Security: each app with its client ID, where it comes back to and what it may ask for, a form that registers another with or without a secret, and buttons that make a new secret or delete one, each asking first.

```rust
Account::new().developer_apps().into_view()
```

`leptoskit generate auth --idp --eject` writes a page for it instead; the hooks are `use_my_apps`, `register_app`, `update_app`, `rotate_app_secret`, and `delete_app`, over `/oauth/apps`.

- Each person sees only their own apps, and `leptoskit auth idp client list` shows only yours.
- A portal app is never first-party, never skips consent, and can't introspect other apps' tokens; those stay for apps you register yourself.
- A secret is shown once, when it's made.
- Taking a scope away from an app takes it from everyone who connected it, and ends the sign-ins that carried it. Deleting an app disconnects it from everyone, and their activity says so.

## Bind tokens to the app's key

A bearer token works for whoever holds it. If an app's token leaks, from a log, a proxy, or a compromised device, anyone can use it until it expires, and a leaked refresh token keeps working for months. DPoP (RFC 9449) closes that gap: the app makes a key pair, keeps the private key, and signs a short proof for every request. Its tokens are bound to that key, so a copy without the key is useless.

Turn it on in `leptoskit.toml`:

```toml
[auth.idp]
dpop = true
```

Nothing changes for apps that don't use it. An app opts in by sending a `DPoP` header with its token requests, and most OAuth libraries for single-page and native apps can. Then:

- `/oauth/token` answers with `token_type: "DPoP"`, and the access token names the key's thumbprint. A public app's refresh token is bound to the key too; a confidential app's is already bound by its secret.
- Your API, and `userinfo`, take that access token only as `Authorization: DPoP …`, with a fresh proof signed by the same key for that very request. The same token sent as `Bearer`, without a proof, with someone else's proof, or with a proof already used, gets `401` with `WWW-Authenticate: DPoP error="invalid_dpop_proof"`.
- Introspection says `token_type: "DPoP"` and gives the key's thumbprint as `cnf`, so a resource server elsewhere can check the proof itself.
- Proofs must be made within a minute of the server's clock, and each works once.

To require it of an app, so a misconfigured client can't fall back to bearer tokens, register it with `--dpop`:

```console
$ leptoskit auth idp client add "Notes for iOS" --public --redirect com.example.notes:/callback --scopes openid,notes:read --dpop
```

Proofs are signed with ES256 or RS256. The server doesn't send nonces (`DPoP-Nonce`): freshness comes from the proof's time and from remembering every proof until it's too old to accept.

## Let apps register themselves

Registering every app by hand doesn't scale when your API is open to integrations, and some clients, such as the OpenID Foundation's test suite or tools that configure themselves from discovery, expect to register on their own. Dynamic registration (RFC 7591) lets an app post its own details and get a client ID back:

```toml
[auth.idp]
dynamic_registration = true
registration_token_env = "IDP_REGISTRATION_TOKEN" # optional: only apps you give this token can register
```

```console
$ curl -X POST https://notes.example/oauth/register \
    -H 'content-type: application/json' \
    -H "authorization: Bearer $IDP_REGISTRATION_TOKEN" \
    -d '{"client_name": "Partner", "redirect_uris": ["https://partner.example/callback"], "scope": "openid notes:read"}'
```

The answer holds the new `client_id`, a `client_secret` unless the app asked for `token_endpoint_auth_method: "none"` or `private_key_jwt`, and a `registration_access_token`, each shown this once. With that token, the app reads, changes, and deletes its registration at its `registration_client_uri` (RFC 7592): `GET`, `PUT` with its whole metadata, and `DELETE`.

- Without `registration_token_env`, anyone can register, at most 10 apps an hour from one address. The token must be at least 32 characters.
- A self-registered app is like one from the developer portal: never first-party, never able to introspect other apps' tokens, and limited to the scopes you offer. People still consent to it, and `leptoskit auth idp client list` marks it.
- It may ask for the code, device, and `client_credentials` grants, and the `code` response type only. `jwks_uri` isn't supported; it sends its keys as `jwks`.
- Without `scope`, it gets `openid profile email`. Without `id_token_signed_response_alg`, its ID tokens are RS256 if the server has an RSA key, as OpenID Connect makes the default, and ES256 otherwise.
- Taking scopes away in a change takes them from everyone who connected it, and changing how it authenticates ends its sign-ins. Deleting it disconnects it from everyone.

## Let apps sign in by URL

An MCP client can't be registered by hand with every server someone points it at. Instead it publishes a document describing itself, and sends that document's URL as its `client_id` (Client ID Metadata Documents, the way the [MCP authorization spec](https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization/client-registration) prefers):

```toml
[auth.idp]
client_documents = true
client_document_hosts = [
	"claude.ai",
	"*.example.com",
] # optional: only apps from these hosts
```

```json
{
	"client_id": "https://editor.example/oauth/client.json",
	"client_name": "Editor",
	"redirect_uris": ["http://127.0.0.1/callback"],
	"grant_types": ["authorization_code", "refresh_token"],
	"token_endpoint_auth_method": "none"
}
```

Discovery says `client_id_metadata_document_supported`, so clients know to. The first time an app asks, the provider fetches its document, checks it, and keeps it as an app of its own, so the people who connect it, their grants and their pairwise `sub` carry on as with any other. It fetches the document again once it's stale: after its `Cache-Control` says, between five minutes and a day, or an hour when it doesn't. A new name, new addresses or new keys apply from then; scopes it no longer lists leave everyone's grants, and a change in how it authenticates ends its sign-ins.

- The `client_id` is an `https` URL written the one way the URL standard writes it: a lowercase host, no default port, no `.` or `..`, no fragment, no user. It must match the document's own `client_id` exactly. A provider on `localhost` also takes `http` ones on this machine, for development.
- The document can't hold a secret. The app is public, with PKCE, or proves itself with `private_key_jwt` and keys in `jwks` or at `jwks_uri`.
- It may ask for the code and device grants. It can't act as itself (`client_credentials`), since nobody here registered it, and it can't introspect tokens. It may ask for the scopes it lists in `scope` that you offer, or any you offer when it lists none.
- People always consent to it. Your consent page gets the document's host in `app.site`, all that vouches for the name, and `returns_to_device` when the app sends people back to a loopback address or an app scheme, where any app on their device could be listening: the generated page shows both.
- A document that can't be fetched or used stops the sign-in on the provider's own error page, saying why, rather than sending anyone back to an address the document named.
- The provider fetches only from public addresses: it resolves the name itself and connects to its public addresses alone, so a document can't point it at your own network, including through DNS that changes its answer. It follows no redirects, uses no proxy, reads at most 5 KB of a document and 64 KB of keys, and gives up after five seconds. To fetch through your own egress proxy instead, give the builder a fetcher: `ClientDocuments::from_anywhere().fetch_with(…)`.

## Sign in with it from another leptoskit app

Another leptoskit app signs in with yours from your address alone, with nothing registered here, once `client_documents` is on:

```toml
[auth.providers.notes]
kind = "leptoskit"
issuer = "https://notes.example"
name = "Notes"
```

It names itself by the URL of the document it serves at `/auth/client/notes`, so your consent page shows its name and host the first time each person signs in with it. `leptoskit auth provider add notes --app https://notes.example` writes the table; see [another leptoskit app](auth/providers/leptoskit.md). An app that should skip consent, or read `roles`, is one of yours: register it as below and sign in with `kind = "oidc"`.

## Use your site's sign-in for an admin app

Sooner or later you build a second app of your own — a moderation panel, an internal dashboard — that only some of your people may open. It needs sessions of its own, but it shouldn't have its own passwords or its own copy of your accounts: it should send people to your main site to sign in, and only let them in if the main site says they may.

That's your provider and a generic OpenID Connect client, which `leptoskit::auth` already is on both ends. Three pieces make it work:

**Release the roles.** Say who has which role on the main site, with the `Roles` hook:

```rust
impl auth::Roles for User {
	async fn roles(
		db: &Db,
		account: Id<auth::Account>,
	) -> auth::Result<Vec<String>> {
		match User::find(db, account).await? {
			Some(user) if user.admin => Ok(vec!["admin".into()]),
			_ => Ok(Vec::new()),
		}
	}
}
```

Register it with `.roles::<User>()` next to your other hooks, and register the admin app with `--secret-post --first-party --scopes openid,profile,roles` — `--secret-post` because a leptoskit app authenticates at your token endpoint with its secret in the form body. The `roles` scope is only offered when such a hook exists, and only a first-party app — one of yours — may ask for it: another site can never read who keeps your place. An admin's ID token and `userinfo` then carry `"roles": ["admin"]`.

**Refuse everyone else.** On the admin app, add your main site as an OpenID Connect provider, ask for `userinfo` (the roles may arrive there rather than in the ID token), and check them with a gate:

```rust
let auth = auth::Auth::from_config(&db, &config)?
	.provider(
		auth::Provider::oidc(
			"main",
			"Notes",
			"https://notes.example",
			&client_id,
			Some(client_secret),
		)?
		.userinfo(true)
		.scopes(["openid", "email", "profile", "roles"]),
	)
	.gate(AdminGate)
	.build()?;
```

```rust
/// Only people the main site says are admins sign in here, and what it
/// said is kept, by their subject there, for `Roles` to read back.
struct AdminGate;

impl auth::SignInGate for AdminGate {
	async fn check(
		&self,
		tx: &auth::Tx,
		attempt: &auth::SignInAttempt<'_>,
	) -> auth::Result<()> {
		if !attempt.roles().contains(&"admin") {
			return Err(auth::AuthError::NotAllowed);
		}
		store_roles(tx, attempt.subject.unwrap(), &attempt.roles()).await?;
		Ok(())
	}
}
```

The gate runs once per sign-in, whatever the method — through a provider, an emailed code, a password, a passkey, or a wallet — before any session or account exists, so a refusal creates nothing, and the sign-in page gets the `not_allowed` error code to show. Its transaction is the sign-in's own, so what it writes lands only when the sign-in does. Keep what the provider said in your own table, keyed by `attempt.subject`, and read it back in the app's `Roles`:

```rust
impl auth::Roles for AdminRoles {
	async fn roles(
		db: &Db,
		account: Id<auth::Account>,
	) -> auth::Result<Vec<String>> {
		// the account's `main` identity names the subject; the roles row
		// recorded at sign-in says what they may do here
	}
}
```

Roles are then live at every guard, and a role taken away at the main site applies at the next sign-in.

**Leave one way in.** An admin app that only takes main-site sign-ins shouldn't also offer emailed codes or passwords:

```toml
[auth]
methods = ["oidc:main"]
```

Every other way to sign in is off: its routes answer 404, and the sign-in pages see none of it. Leave `methods` out to keep everything on, which is the default. Guard each server function with `auth::require_role("admin")?`, or extract `auth::WithRole<Admin>` in an axum handler, and a session that somehow got past the gate still can't do anything.

**Ask again before dangerous actions.** Add `.trust_auth_time(true)` to the main site's provider, and each of the admin app's sessions is dated by when the person last signed in at the main site, which its ID tokens say in `auth_time`, rather than by when they came back to the admin. Before something hard to undo, check `me.authenticated_within(Duration::from_mins(5))`, and when it's false, send the browser to a route that calls `auth.provider_sign_in_redirect("main", Some(here), ProviderOptions::fresh(Duration::from_mins(5)), &request)`: the main site asks them to sign in again, and the admin app refuses the answer unless it says they did. The [admin](32-admin.md#a-fresh-sign-in-for-dangerous-actions) works this way. That route starts a sign-in and sets a cookie, so let it answer only your own pages: refuse a request whose `Sec-Fetch-Site` is anything but `same-origin` or `none`, or, without one, whose `Origin` or `Referer` isn't your site, and one from someone not signed in. What the answer proves is what the main site's session proves: see the limits above.

**Act on accounts from the admin.** Your main site's [operators](auth/operators.md) can look people up, disable, unlock or delete their accounts, and sign in as them, at `/auth/operator/*`. The admin app reaches those routes with the operator's own access token, so register it with `operate` too (`--scopes openid,profile,roles,operate`) and ask for it at sign-in. Another app's token is refused there, and so is the admin's without that scope: the answer is `403` with `WWW-Authenticate: Bearer error="insufficient_scope", scope="operate"`. The token's holder must still be an operator, and a change needs their sign-in at the main site to be under five minutes old, as its `auth_time` says. The scope is offered only while someone can be an operator: a `Roles` hook exists and `[auth] operator_roles` isn't empty.

## What isn't there yet

- PKCE is required for every app, including confidential ones. Some older libraries, and the OpenID Foundation's basic certification tests, sign in without it; those can't use your provider yet.
- A request names one `resource`; RFC 8707 also lets a token be for several servers at once.
- An app that signs in by URL shows no logo, and the provider has no block list for one: removing it with `leptoskit auth idp client remove` lets it back in, with new pairwise subjects, the next time it asks, unless `client_document_hosts` leaves its host out.
- Binding an authorization code to a DPoP key at `/oauth/authorize` (`dpop_jkt`) and server-provided DPoP nonces.
- The generated CLI keeps its tokens in a file in your config directory, not in the operating system's keychain.
