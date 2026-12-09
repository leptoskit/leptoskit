# Serve sign-in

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

**In a native app** on iOS, Android, macOS, Windows, or Linux there are no cookies to lean on, so the app holds two tokens instead. The [sign-in client](screens.md) does all of the following for you; it matters only to code that calls the routes itself. Send `"transport": "bearer"` with the code, and optionally a `"device_name"` such as "Ada's iPhone" for the list of devices. The answer carries `tokens`:

```json
{ "access_token": "…", "refresh_token": "…", "expires_in": 900 }
```

- Send the **access token** with each request as `Authorization: Bearer …`. It works for 15 minutes; `access_minutes` changes that, up to an hour.
- Keep the **refresh token** in the platform's secure store, never in plain storage. Before the access token runs out, or after a `401`, trade it at `POST /auth/refresh` for a new pair. It works once: the old access token stops working at the same moment.
- Refresh one request at a time. If a refresh's response is lost, retrying with the same refresh token works for 30 seconds. After that, the server takes a second use as a sign that someone copied it, ends the session for every holder, and records a `refresh_reused` event; the app has to sign in again.

**Requests from other sites** that would change something are refused with `403`. A browser's `POST` must carry your origin in `Origin`, or `Sec-Fetch-Site: same-origin`. A request that has neither is allowed only if it has no session cookie, which is how native apps and scripts call. A request with `Authorization: Bearer` and no session cookie is allowed from any origin, because browsers never send that header on their own. Another origin may also ask for a code and sign in with `"transport": "bearer"`, which sets no cookie; only signing in for a cookie must come from your own site. That is how a [browser extension](../../platforms/extension.md) signs in and calls from its own origin. Set `origin` to your site's URL; without it, a request must come from the host it was sent to.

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

## In development

Two builder options make sign-in easy to try. Release builds don't have either, so they can't ship by accident:

- `.dev_mailbox()` keeps the newest 500 emails instead of sending them, and shows them at `/_leptoskit/mail`.
- `.dev_sign_in()` adds `POST /auth/dev/sign-in`, which takes `{ "email" }` and signs in to that address without a code, creating its account if needed.
