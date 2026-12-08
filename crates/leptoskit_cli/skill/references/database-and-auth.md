# Database, Authentication, OIDC IdP & Security

## Rust-struct database & migrations (`leptoskit_db`)

Declare tables as Rust structs with `#[table(...)]` (`leptoskit_db::table`)—supports SQLite (local dev/edge) and Postgres (production, including PostGIS `geo` and pgvector `vector` features). Every `public` table generates a `Public<Table>` projection that excludes private fields:

```rust
use leptoskit_db::{Id, Timestamp, table};

#[table(name = "notes", public, live)]
pub struct Note {
	pub id: Id<Note>,
	#[db(min_len = 1, max_len = 500)]
	pub body: String,
	#[db(created_at)]
	pub created_at: Timestamp,
}

leptoskit_db::export_schema!();
```

### Schema & migration workflow (`lk db`)

```bash
lk db migration create add_notes   # diff #[db::table] structs and generate SQL migration
lk db migrate                      # apply pending migrations
lk db check                        # fail CI if structs drifted or on_account_merge is missing
lk db studio                       # open browser DB inspector (or `lk dev --studio`)
lk db --service analytics check    # run DB commands against a `[services.<name>]` database
```

- Combine schema packs from first-party modules with `leptoskit::db::packs!(leptoskit_auth, leptoskit_idp, leptoskit_mcp)`.
- When account merging is enabled in `[auth]`, every user-owned table must declare an `on_account_merge` strategy (`lk db check` enforces this).

## Authentication (`leptoskit_auth` + `leptoskit_auth_ui`)

Built-in, full-stack auth across web, iOS, Android, macOS, Linux, Windows, and browser extensions:

- **Methods:** Passkeys (WebAuthn / Apple `ASAuthorization` / Android Credential Manager), emailed magic/OTP codes, TOTP authenticator apps + recovery codes, opt-in passwords (with masked `PasswordInput`), step-up / required 2FA, Solana wallets (Wallet Standard on web), and **20 built-in OAuth/OIDC providers** (Google, Apple, Microsoft, GitHub, Facebook, X, Discord, LinkedIn, GitLab, Slack, Twitch, Spotify, Reddit, Amazon, Dropbox, Bitbucket, Notion, Zoom, TikTok, Yahoo) plus any custom OIDC provider.
- **Drop-in or ejectable UI:**
  ```bash
  lk generate auth             # wire [auth], server module, routes, and drop-in screens
  lk generate auth --idp       # also add OIDC IdP /consent, /device, and connected-apps UI
  lk generate auth --eject     # copy screen source into src/auth/ for full customization
  ```
- **Platform notes:**
  - Web uses HTTP-only secure cookies + CSRF checks; native apps and browser extensions sign in for bearer tokens kept in OS credential storage (`secure-store`) or extension storage.
  - Android OAuth uses Chrome 137+ Auth Tab; Apple passkeys require an associated domain.
  - Linux auto-registers `web-auth` + `secure-store` (loopback browser OAuth + Secret Service); Windows, Linux, and terminal have no native passkeys (`unsupported`), so offer email codes, passwords, TOTP, or providers.
- **CLI management:** `lk auth doctor`, `lk auth rotate-keys`, `lk auth provider add <name>`.

## First-party OIDC Identity Provider (`leptoskit_idp`)

Turn your own app into an OAuth 2.1 / OIDC Identity Provider (used by third-party apps and MCP clients):

- Enable `[auth.idp]` in `leptoskit.toml` (for MCP clients, `lk mcp enable` configures recommended OAuth 2.1 + PKCE + Dynamic Client Registration / CIMD flags).
- Register clients via `lk auth idp client add`, `lk auth idp client list`, `lk auth idp client remove`.
- Ship `/consent` and `/device` UI with `lk generate auth --idp`.

## Security & production scale

- Mount `leptoskit_axum`'s `Readiness`, `GracefulShutdown`, precompressed static file serving, and security headers (`CSP`, `X-Content-Type-Options`, `Strict-Transport-Security`, CORS allowlists).
- Enforce per-IP and per-user rate limits on auth and mutation routes; keep signing keys and OAuth client secrets in environment variables / `lk cloud secret set`, never in `leptoskit.toml`.
- Keep stateless request handlers and share session/elicitation secrets across replicas when horizontally scaling behind a load balancer.
