# Staging and production apps

Suppose you want a staging build of Water installed next to the production app on your phone. Without flavors, that means editing `leptoskit.toml`, `Info.plist`, Android's manifest and Gradle file, and juggling ad hoc environment variables before every build.

With flavors, `leptoskit.toml` without a flavor is production. Any part of the file written again under `[flavors.<name>]` replaces those keys above it.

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
app.icon = "flavors/staging/icon.svg"
env.API_URL = "https://staging.water.example"
```

Everything in `assets/` ships with every build, so files only staging needs belong outside it.

Even an empty `[flavors.staging]` works. Build it with `--flavor` (or `--flavour`):

```sh
lk build --platform ios --flavor staging
lk build --platform web --flavor staging
```

On your phone you end up with two separate apps: **Water** (`com.example.water`) and **Water Staging** (`com.example.water.staging`). Each has its own icon, its own data, and its own update channel (`staging` instead of `production`).

Web builds for a flavor write to `.leptoskit/flavors/staging/dist` (or `.leptoskit/targets/<target>/flavors/staging/dist` with `--app-target`), never inside production's `dist/`. An explicit `--out` still wins.

If you declare `[flavors.dev]`, running `lk dev` with no flavor chosen picks it up automatically.

## Endpoints

Read `[env]` values in Rust with `env!`:

```rust
let api_url = env!("API_URL");
```

Values already set in your shell environment win over `[env]`. Only put public values here, never secrets: everything in `[env]` is compiled into your app binary and WebAssembly bundle where anyone can read it.

If your native app calls the staging server through the HTTP plugin, add the staging origin to `native.plugin-options.http.origins` under `[flavors.staging]` as well.

## Secrets

During `lk dev`, if `monosecret.toml` declares `[profiles.<flavor>]` and `MONOSECRET_PROFILE` is unset, the CLI runs `monosecret` with `run --profile <flavor>`.

## Updates and publishing

When a flavor is active, `lk codepush` commands default `--channel` to the flavor's `codepush.channel` instead of `production`, and `lk codepush release` defaults `--from` to the flavor's output directory.

Because a flavor with its own package ID is a separate app to every store, top-level `[publish]` tables are dropped unless you name the store inside `[flavors.staging]`:

```toml
[flavors.staging]
publish.play.track = "internal"
```

Servers that embed `leptoskit.toml` with `LeptoskitConfig::from_toml(include_str!(...), ...)` read `LEPTOSKIT_FLAVOR` at run time. Setting `LEPTOSKIT_FLAVOR=staging` on a staging server makes its app-association endpoints serve the staging app's package ID.

## Limits

- Server and remote-build commands (`cloud`, `infra`, `deploy`, `console`, `admin`, `release`, `verify`, `workspace`) refuse an active flavor. Stage servers with Cloud environments (`lk cloud deploy -e staging`).
- Flavors are not supported on HarmonyOS yet.
- Scaffolding commands that create app-owned host files refuse an active flavor so a flavor's ID is never baked into your project permanently.
- Opening the generated Android project directly in Android Studio builds without the flavor; leptoskit applies the flavor's `applicationId` via a Gradle init script passed during `lk build` and `lk publish`.
- Build one flavor of a platform at a time; generated host outputs under `.leptoskit/` are overwritten by the most recent build.
- Windows and Linux hosts created before this feature keep their compiled-in window titles until updated to read `generated::DISPLAY_NAME`.
- An Android app that gets its pushes through Firebase needs the flavor's package ID registered in Firebase. Give the flavor its own `app-id` in `[flavors.<name>.native.android.firebase]`, or add its package ID to `google-services.json`.
- Firefox extensions need their own `extension.firefox.id` inside the flavor.
