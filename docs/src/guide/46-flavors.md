# Staging and production apps

Often you want a staging app and a production app installed side by side on the same phone or computer, with a different name, icon, API endpoint, and update channel. Without flavors, that means hand-editing `leptoskit.toml`, `Info.plist`, Android's manifest and Gradle file, and passing ad hoc environment variables on every build.

A **flavor** is any part of `leptoskit.toml`, written again under `[flavors.<name>]`. The tables you write merge over the top-level file; everything else, including arrays, replaces the value above it. The file without a flavor is production.

## Smallest example

```toml
[app]
name = "water"
display_name = "Water"
icon = "assets/icon.svg"

[native]
package_id = "com.example.water"

[env]
API_URL = "https://water.example"

[flavors.staging]
app.icon = "assets/icon-staging.svg"
env.API_URL = "https://staging.water.example"
```

Even an empty `[flavors.staging]` table produces a working, separate app.

Build it with `--flavor` (or `--flavour`):

```sh
lk build --platform ios --flavor staging
lk build --platform web --flavor staging
```

Web output is written to `dist/staging` (or `dist/<target>/staging` with `--app-target`). Intermediate build records live under `.leptoskit/flavors/staging`.

## What you get for free

When a flavor does not set these keys itself, leptoskit derives them from the base file:

- **`native.package_id`**: `<base>.<suffix>`, where `<suffix>` keeps only lowercase letters and digits (for example `com.example.water.staging`, or `com.example.water.usertesting` for `user-testing`). Every `[targets.<name>.native]` package ID is suffixed the same way, including an empty one.
- **`app.display_name`**: `<base display name> <Title Cased Flavor>` (for example `Water Staging` or `Water User Testing`). If the base sets `extension.name`, it gets the same suffix.
- **`codepush.channel`**: the flavor name (so a staging app never installs production updates). `targets.<name>.codepush.channel` does the same.
- **`[publish]`**: when the flavor's package ID differs from the base's, it is a separate app to every store. Only the store tables named under `[flavors.<name>.publish]` are kept (merged over the base's table), so a staging build cannot upload to your production listing.

Flavor names must match `^[a-z][a-z0-9-]*$`. `production` is reserved because the file without a flavor is production. Inside a flavor you cannot set `flavors`, `schema_version`, `app.name` (use `app.display_name`), `cloud`, or `infra`.

## Icon and name

Set `app.display_name` for the human-readable name shown under the icon, in macOS menus, and in desktop window titles. `app.name` stays the Cargo package name.

Override `app.icon` (or `[app.icons]`) inside `[flavors.staging]` to give the staging build a distinct icon on web, iOS, Android, macOS, and extensions.

## Endpoints with `[env]` and `env!`

Use `[env]` in `leptoskit.toml` for public, build-time values compiled into the app with Rust's `env!` macro:

```rust
let api_url = env!("API_URL");
```

Values already present in your shell environment win over `[env]`, matching Cargo's behavior. Keys must be valid uppercase environment variable names, and `LEPTOSKIT_FLAVOR` and `LEPTOSKIT_APP_TARGET` are reserved.

**Never put secrets in `[env]`.** Everything in `[env]` is compiled into your app binary and WebAssembly bundle where anyone can read it.

If your native app calls the staging server through the HTTP plugin, add the staging origin to `native.plugin-options.http.origins` inside `[flavors.staging]` too.

## Secrets with a Monosecret profile

When running `lk dev` with a flavor active and `monosecret.toml` declares `[profiles.<flavor>]`, the CLI runs `monosecret` with `--profile <flavor>` unless `MONOSECRET_PROFILE` is already set in your environment.

## `lk dev` and `[flavors.dev]`

If your `leptoskit.toml` declares `[flavors.dev]`, running `lk dev` with no `--flavor` flag and no `LEPTOSKIT_FLAVOR` variable picks `dev` automatically. No other command selects a flavor implicitly.

## Publishing a flavor

Add only the store table for the staging app under the flavor:

```toml
[flavors.staging]
publish.play.track = "internal"
```

Because the derived package ID differs from production, other top-level `[publish]` tables (such as `[publish.app_store]`) are dropped for the staging build until you opt them in inside `[flavors.staging]`.

## The staging server

Servers embed `leptoskit.toml` with `LeptoskitConfig::from_toml(include_str!(...), ...)`. That loader reads `LEPTOSKIT_FLAVOR` at run time, so a staging server only needs `LEPTOSKIT_FLAVOR=staging` in its environment to publish the staging app's package IDs from app associations.

## Limits

- Server and remote-build commands (`cloud`, `infra`, `deploy`, `console`, `admin`, `release`, `verify`, `workspace`) refuse an active flavor whether set by flag or `LEPTOSKIT_FLAVOR`. Use Cloud environments (for example `lk cloud deploy -e staging`) for servers.
- Opening the generated Android project directly in Android Studio builds the app without the flavor; leptoskit applies the flavor's `applicationId` via a Gradle init script passed during `lk build` and `lk publish`.
- Build one flavor of a platform at a time; generated host outputs under `.leptoskit/` are overwritten by the most recent build.
- Windows and Linux hosts created before this feature keep their compiled-in window titles until updated to read `generated::DISPLAY_NAME`.
- A push-enabled Android app needs the flavor's package ID registered in `google-services.json` too.
- Firefox extensions need their own `extension.firefox.id` inside the flavor.
