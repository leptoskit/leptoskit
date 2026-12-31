# Configuration

A leptoskit project is configured by one file, `leptoskit.toml`, at the project root. Every command looks for it in the current directory and then in each parent, so you can run `leptoskit` from anywhere inside a project.

Every section and every key is optional. Unknown keys are an error, so a typo fails loudly instead of being ignored. New projects include an editor schema directive and `schema_version = 0`. This schema is unstable: breaking changes are expected until the first version 1 schema.

```toml
#:schema https://leptoskit.dev/schemas/leptoskit.v0.schema.json

schema_version = 0

[app]
name = "my_app"
version = "0.1.0"
default_platform = "web"
platforms = ["web", "ios", "android", "macos", "windows", "linux"]
render = "islands"

[serve]
address = "127.0.0.1"
port = 3000

[build]
client_package = "my_app_app"
features = []
rustflags = []

[bundle]
optimize = "smallest"
split = true
wasm_opt = true
precompress = true
function_names = false
budget_kib = 80

[native]
package_id = "com.example.myapp"
viewport_width = 390.0
viewport_height = 844.0

[codepush]
enabled = true
server = "https://updates.example.com"
channel = "production"
mandatory = false
staging_dir = "codepush"
public_keys = [
	"3b6a27bcceb6a42d62a3a8d02a6f0d73653215771de243a63ac048a18b59da29",
]

[[plugins]]
name = "router"
options = { dir = "my_app_app/src/routes" }
```

## `[app]`

| Key                | Default                                                  | Meaning                                                                                                                                                                                                                     |
| ------------------ | -------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `name`             | the directory name                                       | The root server package name, also used for the package id and release names.                                                                                                                                               |
| `display_name`     | `app.name`                                               | The human-readable name shown under the icon, in menus, and in window titles. Cannot be blank or multi-line.                                                                                                                |
| `version`          | `"0.1.0"`                                                | The app's semantic version.                                                                                                                                                                                                 |
| `default_platform` | `"web"`                                                  | The destination for `build`. `dev` runs every platform in `platforms` it can.                                                                                                                                               |
| `platforms`        | `["web", "ios", "android", "macos", "windows", "linux"]` | Enabled application destinations. Each build selects one destination.                                                                                                                                                       |
| `render`           | `"csr"`                                                  | How the web build renders: `"csr"`, `"ssr"`, or `"islands"`. New projects set `"ssr"`.                                                                                                                                      |
| `icon`             | none                                                     | One square PNG or SVG, 1024×1024 or larger, that every platform's icons are made from. Prefer `[app.icons]` for per-platform images and notification icons. See [Publishing](24-publishing.md#one-icon-for-every-platform). |
| `icons`            | none                                                     | Flutter-shaped icon table: `image`, `notification`, per-platform overrides, and `extensions.<name>` metadata. See [Publishing](24-publishing.md#one-icon-for-every-platform).                                               |
| `launch_screen`    | none                                                     | Splash table (also `[app.splash]`): background, image, branding, Android 12 overrides, web splash, `animated`, and `extensions.<name>`. See [Publishing](24-publishing.md#a-launch-screen).                                 |

`platforms` lists the platforms you can build: `leptoskit build --platform <platform>` refuses one that isn't listed, before compiling anything. `default_platform` is the one `leptoskit build` uses without `--platform`, and it must be in `platforms`. The list can't be empty or repeat an entry.

Listing a platform doesn't compile anything for it. Each build turns on one platform feature in your app crate, such as `ios`, and with it that platform's [per-platform files](../platforms/code-reuse.md#use-a-different-file-on-one-platform).

`"harmonyos"` is also accepted for the experimental [HarmonyOS](../platforms/harmonyos.md) starter, and `"server"` compiles only the web server.

### Render modes

`render` decides the cargo features each side of a web build gets:

| `render`    | Server package                                          | Client package                                              | Who serves the app                                                        |
| ----------- | ------------------------------------------------------- | ----------------------------------------------------------- | ------------------------------------------------------------------------- |
| `"csr"`     | no mode feature                                         | no mode feature                                             | your server binary, or leptoskit's static server over `dist/` without one |
| `"ssr"`     | `ssr`                                                   | `hydrate`                                                   | your server binary, rendering each page                                   |
| `"islands"` | `ssr`, `leptoskit/islands` (or `leptoskit_web/hydrate`) | `hydrate`, `leptoskit/islands` (or `leptoskit_web/hydrate`) | your server binary, rendering each page                                   |

A client-rendered app with a server package, such as one with an API or sign-in, runs that server under `leptoskit dev` and `leptoskit serve`, and the server serves `dist/` itself. Without a server package, leptoskit's static server serves `dist/`.

The server-rendering modes need the server package to declare an `ssr` feature and the client to declare a `hydrate` feature, and `islands` needs both to depend on `leptoskit` or `leptoskit_web` directly. When one is missing, the build stops and tells you which package needs what. The [small bundles guide](09-small-bundles.md) walks through each mode.

## `[serve]`

For a graph frontend or service, `serve.address-env` names the variable its Linux backend reads for its complete listen address, such as `PLAY_BIND` or `LEPTOS_SITE_ADDR`. Graph executable releases require this explicit contract. The process receives a private loopback address; its health and readiness routes must answer there. This setting does not change how an existing standalone server binds its listener.

| Key       | Default       | Meaning                                                                                                                                                   |
| --------- | ------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `address` | `"127.0.0.1"` | The IP address to bind. Use `"0.0.0.0"` to listen on all of them.                                                                                         |
| `port`    | `3000`        | The port to bind.                                                                                                                                         |
| `probes`  | `false`       | Declares that the backend implements `/healthz` and `/readyz` with the readiness lifecycle. New projects set this to `true`; managed releases require it. |

## `[build]`

| Key              | Default       | Meaning                                                                                                                                                                                                                 |
| ---------------- | ------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `backend`        | auto-detected | Whether `app.name` supplies a backend binary. Set `true` for an API, including CSR apps, or `false` for static files. When omitted, Cargo binary targets determine backend presence. SSR and islands require a backend. |
| `client_package` | auto-detected | The wasm client crate. When unset, leptoskit uses the workspace member with a `cdylib` target; set it when there is more than one.                                                                                      |
| `features`       | `[]`          | Cargo features enabled for app builds.                                                                                                                                                                                  |
| `rustflags`      | `[]`          | Extra `rustc` flags for app builds.                                                                                                                                                                                     |

## `[bundle]`

What a release build ships: how hard the wasm client is optimized, how the output is compressed, and how much it may weigh. The [small bundles guide](09-small-bundles.md#release-builds) explains each setting.

| Key              | Default  | Meaning                                                                                                                                                                                                                                    |
| ---------------- | -------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `optimize`       | `"fast"` | How hard release builds optimize the client: `"fast"` (your `release` profile, then `wasm-opt`) or `"smallest"` (adds fat LTO and one codegen unit). Override per build with `--optimize`. A native app's guest always compiles for speed. |
| `cargo_profile`  | none     | A cargo profile from your `Cargo.toml` to compile the release client with, in place of the one `optimize` picks.                                                                                                                           |
| `split`          | `true`   | Split web `#[lazy]` code, lazy routes, and `#[island(lazy)]` into wasm chunks that load on demand. Clients without lazy code skip splitting.                                                                                               |
| `wasm_opt`       | `true`   | Whether release builds run `wasm-opt -Oz` over the wasm bundle.                                                                                                                                                                            |
| `precompress`    | `true`   | Whether release web builds write brotli (`.br`) and gzip (`.gz`) copies next to every compressible file.                                                                                                                                   |
| `function_names` | `false`  | Whether release web builds write the names of the client's functions to `dist/function-names`, for [crash reports](40-product-analytics.md#say-which-function-crashed). Needs `wasm_opt`, and a server to send the file.                   |
| `budget_kib`     | none     | The most the initial load may weigh, in KiB, brotli-compressed. Release builds over it fail.                                                                                                                                               |

## `[theme]`

Design tokens for Tailwind utilities and `var(--name)` references. Omit the table when you don't use custom tokens. Keys may be written with or without the leading `--`; both become `--name` at runtime.

```toml
[theme]
allow_classes = ["card-surface", "prose-*"]

[theme.colors]
brand = "#3b82f6"
glow = "rgba(13, 148, 136, 0.35)" # or 8-digit hex "#0d948859"
ink = "black"

[theme.lengths]
gap = "1rem"
pad = "16px"
```

| Key                     | Default | Meaning                                                                                                                                     |
| ----------------------- | ------- | ------------------------------------------------------------------------------------------------------------------------------------------- |
| `colors`                | `{}`    | Color tokens as hex (`#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`), `rgb(...)`, `rgba(...)`, `black`, `white`, or `transparent`.                 |
| `lengths`               | `{}`    | Length tokens as `px`, `rem`, `%`, `vw`, or `vh`.                                                                                           |
| `fonts`                 | `{}`    | Typefaces the app bundles, one table per family. See [Fonts](42-fonts.md).                                                                  |
| `allow_classes`         | `[]`    | External CSS class names or trailing-`*` prefix patterns (such as `"bg-brand-*"`) allowed to pass through verbatim when styled by your CSS. |
| `allow_unknown_classes` | `false` | When `true`, unrecognized class tokens pass through verbatim into web `class` attributes instead of failing Tailwind validation.            |

Installed `[theme.colors]` keys work both via arbitrary `var()` syntax (`bg-[var(--brand)]`) and directly as named color utilities (`bg-brand`, `text-ink`, `border-brand/50`). Use 8-digit hex (`#rrggbbaa`), `rgba(r, g, b, a)`, or CSS Color 4 `rgb(r g b / a)` for translucent tokens.

**Automatic installation:** you do not need to duplicate `[theme]` tokens in Rust for apps built with `leptoskit build`:

- **Web and browser extensions** automatically write `leptoskit-theme.css` (`:root { --name: value; }`) and link it into `index.html` and every generated extension HTML page. A server-rendered page has the same rule inline: `ShellOptions::from_env()` reads it from the `leptoskit-head.html` the build writes.
- **Generated iOS, Android, and macOS apps** automatically bundle `theme.json` beside `fonts.json` and install it process-wide (`lk_theme_install`) before the first guest render, so `var(--name)` and named theme colors resolve identically across UI and worker threads.

If you drive a custom Rust server or native backend directly outside `leptoskit build`, install the maps once at startup:

```rust,no_run
use leptoskit::prelude::*;

let (config, _) = LeptoskitConfig::load()?;
if let Some(theme) = &config.theme {
	Theme::install_global_config(
		&theme.colors,
		&theme.lengths,
		&theme.allow_classes,
		theme.allow_unknown_classes,
	)?;
}
```

`Theme::css()` emits the same names as a `:root` rule; the web adapter prepends it automatically when anything is set. See [CSS coverage](../reference/css-coverage.md).

Fonts need no call. Declare each family's files, inside `assets/`, under `[theme.fonts]`, and the build checks them and loads them on the web, iOS, Android, and macOS before the first layout:

```toml
[theme.fonts.hand]
family = "Skribble Noto Sketch"
faces = [
	{ file = "fonts/NotoSketch-Regular.ttf" },
	{ file = "fonts/NotoSketch-Bold.ttf", weight = 700 },
]
```

`font-[var(--hand)]` then chooses the family. [Fonts](42-fonts.md) has every key and what each platform does.

## `[native]`

| Key                         | Default                       | Meaning                                                                                                                       |
| --------------------------- | ----------------------------- | ----------------------------------------------------------------------------------------------------------------------------- |
| `package_id`                | `com.leptoskit.<name>`        | The reverse-domain application id used by native hosts.                                                                       |
| `plugins`                   | `[]`                          | Names of runtime plugins installed from direct dependencies of the selected host package.                                     |
| `required-plugins`          | `[]`                          | Granted plugins the app cannot run without; an unavailable one stops the build before packaging.                              |
| `optional-plugins`          | `[]`                          | Granted plugins the app can degrade without; an unavailable one warns and is left out.                                        |
| `required-capabilities`     | `[]`                          | Stable host capability identifiers the app requires, such as `host.plugin.rust.async` or `plugin.http`.                       |
| `optional-capabilities`     | `[]`                          | Capability identifiers the app can run without; an unavailable one warns.                                                     |
| `missing-plugins`           | `"warn"`                      | What a build does with a granted plugin in neither list that the platform can't run: `"warn"` leaves it out, `"error"` stops. |
| `experimental-rust-plugins` | `false`                       | Opts into experimental pure-Rust plugin implementations (`objc2` on iOS/macOS, `jni` on Android) where available.             |
| `targets`                   | `["macos", "ios", "android"]` | Native target list for single-platform starters such as HarmonyOS. Standard workspaces use `app.platforms`.                   |
| `orientation`               | —                             | Set to `"portrait"` to request upright portrait for the native iOS and Android apps.                                          |
| `viewport_width`            | `390.0`                       | The initial viewport width for the headless layout pass.                                                                      |
| `viewport_height`           | `844.0`                       | The initial viewport height for the headless layout pass.                                                                     |
| `update_contract`           | `"mobile-v1"`                 | The native compatibility contract named by code-pushed bundles in `runtime.json`.                                             |
| `ios.signing-style`         | `"automatic"`                 | How a release iOS build signs: `"automatic"` or `"manual"`. See [Signing a release](24-signing.md#ios).                       |
| `ios.export-method`         | `"app-store-connect"`         | Who a release iOS build's `.ipa` is for: `"app-store-connect"`, `"ad-hoc"`, or `"development"`.                               |

`native.package_id` defaults to `com.leptoskit.<name>`, with punctuation removed from the app name. Runtime plugin names belong in `native.plugins`. Each selected plugin must be a direct Cargo dependency of the selected platform's host package. See [automatic plugin registration](../platforms/host-projects.md#automatic-plugin-registration). A plugin left out of a platform's build answers every call with `Unavailable` there; set `missing-plugins = "error"` to fail the build instead, as described in [plugins a platform can't run](../platforms/host-projects.md#plugins-a-platform-cant-run). `required-plugins` and `required-capabilities` fail before packaging regardless of that setting, while `optional-plugins` and `optional-capabilities` warn. A declaration changes the requirement, never the grant: only `native.plugins` and the host's own permissions give runtime access.

Add the following setting to `leptoskit.toml` and rebuild your native app to request upright portrait.

```toml
[native]
orientation = "portrait"
```

LeptosKit sets the orientation on the launcher activities in the generated Android manifest and sets the supported orientations for iPhone and iPad in the generated iOS `Info.plist`. The setting takes precedence over orientation declarations in the source manifest and plist. On iPad, it requests Apple’s full-screen compatibility mode so the app can declare a single supported orientation. Omit the setting to use your own declarations or the platform defaults.

Meta Quest uses its headset launch orientation. The portrait setting applies to the app interface, so AR and VR still track how the device moves. Android may ignore the request on large screens, and iPadOS windowing can control how the app is presented. See [Android device compatibility](https://developer.android.com/guide/practices/device-compatibility-mode#android_16) and [iPadOS multitasking and orientation](https://developer.apple.com/documentation/technotes/tn3192-migrating-your-app-from-the-deprecated-uirequiresfullscreen-key).

Every native build resolves a versioned host capability descriptor from the destination flavour, the plugin registrations it actually generated, and the non-secret plugin option tables. It writes `capabilities.json` next to the bundle and embeds the corresponding descriptor in the mobile host's `codepush.json`. The descriptor carries a stable digest of host support, plugin grants, and option values. Guest requirements are signed separately; changing a requirement does not imply that the host changed. Code push signs the guest's required capabilities in `runtime.json`, and the installed host checks them against its own descriptor before staging or activating a release.

If an update retains a plugin grant that this host cannot resolve or run, its compatibility report is `incomplete`. A grant alone does not prove availability. Put a plugin the app needs in `required-plugins` to reject that build or update, or in `optional-plugins` when the app handles its absence. `verified` means the declared requirements and retained plugin availability match the host descriptor; it does not replace testing the app on a device.

Each package id segment starts with an ASCII letter and contains only ASCII letters and digits. Change `native.update_contract` in a store release when plugin grants or native behavior change incompatibly. Shared app workspaces append the destination, such as `mobile-v1/ios`, so hosts reject another platform's update bundle.

## `[codepush]`

| Key           | Default        | Meaning                                                                                                                                                 |
| ------------- | -------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `enabled`     | `false`        | Whether the app checks for over-the-air updates.                                                                                                        |
| `server`      | `""`           | The release registry's base URL. Required when `enabled = true`.                                                                                        |
| `channel`     | `"production"` | The release channel this build tracks.                                                                                                                  |
| `mandatory`   | `false`        | Whether updates install without asking. The generated mobile hosts don't read it yet; they always wait for the user to activate.                        |
| `staging_dir` | `"codepush"`   | Where `CodePushClient::sync` stages updates. The generated mobile hosts keep releases in their own private, non-backed-up app directory instead.        |
| `public_keys` | `[]`           | The hex-encoded ed25519 publisher keys whose signed releases the app installs. At least one is required when `enabled = true`. List two to rotate keys. |
| `allow_http`  | `false`        | Lets debug native builds reach a plaintext `http://` registry, for local development. Release builds always require HTTPS.                              |
| `provenance`  | —              | A table requiring independent source approvals before the native app installs a release. See below.                                                     |

### `[codepush.provenance]`

Set it to require independent source approvals from your public GitHub repository. Generated iOS and Android apps check approvals before download and on every launch; generated Linux, Windows, and terminal runners require `[codepush.provenance]` whenever `codepush.enabled = true` and enforce `WasmHost::set_plugin_policy` from `[native].plugins`. [Requiring source approvals](05-code-push.md#requiring-source-approvals) walks through it.

| Key          | Meaning                                                                                                                              |
| ------------ | ------------------------------------------------------------------------------------------------------------------------------------ |
| `repository` | The public GitHub repository releases are built from, written as `https://github.com/<owner>/<repo>`.                                |
| `approvers`  | The approvers' hex-encoded public keys, as `leptoskit codepush keygen --approver` prints them. None of them may be in `public_keys`. |
| `threshold`  | How many different approvers must approve each release: at least 1, and at most the number of approvers.                             |

All three keys are required. The app ships the policy, so changing it takes a store release.

## File router plugin

Enable file-based routing by adding the built-in `router` plugin:

```toml
[[plugins]]
name = "router"

[plugins.options]
dir = "src/routes" # optional, the default
output = "src/routes.rs" # optional; the default sits beside the directory
```

Without the plugin, leptoskit leaves `src/routes/` alone.

| Option   | Default        | Meaning                                                                                                                                                     |
| -------- | -------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `dir`    | `"src/routes"` | The routes directory, relative to the project root. It must stay inside the project, written without `.` or `..`, with a module-friendly final segment.     |
| `output` | beside `dir`   | The generated module's path, relative to the project root. The default sits beside the directory with the same name, so `src/routes/` gets `src/routes.rs`. |

## `[[plugins]]`

Each `[[plugins]]` table turns on one build plugin, which hooks into `leptoskit build` and `leptoskit dev`: it can generate code before cargo runs, adjust the build's cargo features, environment, and assets, run again before the dev and production servers start, answer its own `plugin:<name>` commands, and declare the native permissions and dependencies a generated host needs. These are not the runtime plugins that give native apps operating-system services; those are listed in `native.plugins` (see [runtime plugins](../platforms/plugins.md)).

| Key       | Default | Meaning                                                                                                |
| --------- | ------- | ------------------------------------------------------------------------------------------------------ |
| `name`    | —       | The plugin name. Names without a `path` resolve against the built-ins.                                 |
| `path`    | none    | A path to a local plugin crate.                                                                        |
| `leptos`  | `false` | Marks a leptos plugin, which is passed to the app build as a cargo feature.                            |
| `command` | none    | The program answering this plugin's hooks; without it, `leptoskit-plugin-<name>` is looked up on PATH. |
| `options` | `{}`    | A table of options handed to the plugin.                                                               |

### A plugin as a program

A plugin with a `command` — or an executable named `leptoskit-plugin-<name>` on PATH — is a separate program rather than compiled-in tooling, so anyone can write one in any language. leptoskit runs it once per hook with a JSON envelope on standard input and reads one JSON reply from standard output: `generate` replies with the files it `written`, the build hooks reply with extra `features`, `env`, and `rustflags`, and the plugin's own `plugin:<name> <command>` commands reply with their exit code. A `describe` hook, asked once when the plugin resolves, declares the plugin's CLI namespace, supported platforms, and commands.

Scaffold one with `leptoskit generate tool-plugin <dir>`, install it with `cargo install --path <dir>`, and declare it:

```toml
[[plugins]]
name = "demo"
command = "leptoskit-plugin-demo"
```

## `[services.<name>]`

Each table declares a [service](32-services.md): a separate program `leptoskit dev` and `leptoskit serve` run beside your app's server, with its own data and operations.

```toml
[services.analytics]
package = "analytics_service"
```

Each table has exactly one source:

| Key       | Meaning                                                                                             |
| --------- | --------------------------------------------------------------------------------------------------- |
| `package` | A crate in your Cargo workspace.                                                                    |
| `path`    | A crate in a directory, outside the workspace or in it.                                             |
| `crate`   | A crate from the registry, with an optional `version`.                                              |
| `git`     | A crate from a git repository, with at most one of `rev`, `branch`, or `tag`.                       |
| `url`     | A service that's already running elsewhere. Nothing is built or started; the app is only connected. |

The service's own `[package.metadata.leptoskit.service]` sets its defaults, and the table can override `bin`, `features`, `port`, `public`, `routes`, `database`, `pool`, `env`, `secrets`, `volumes`, and `bind`. `trust` (`"first-party"` or `"isolated"`) and `forward_identity` (whether the service [learns who is signed in](32-services.md#knowing-who-is-signed-in), on by default for first-party services) are only set here. The table's name must be the `name` the service's manifest declares, and can't be `volume` or start with `volume-`. A `url` service takes only `bind`, `trust`, and `forward_identity`: it can't be `public`, because browsers reach public services on your app's own address, and nothing forwards those requests to another server yet, so call it from your app's server instead. [Services](32-services.md#settings) explains each key.

## `[env]` and `[flavors]`

`[env]` holds public, build-time environment variables compiled into your app (read with `env!("KEY")`). Never put secrets in `[env]`. Values already set in your shell environment win.

`[flavors.<name>]` lets you define staging, beta, or dev builds of the same app inside one `leptoskit.toml`. Any table you write there merges over the base file, while scalars and arrays replace. Pass `--flavor <name>` (or set `LEPTOSKIT_FLAVOR=<name>`) to build it; web output goes to `.leptoskit/flavors/<name>/dist`. See [Staging and production apps](46-flavors.md).

## `[cloud]`

Configures managed deployments on [LeptosKit Cloud](41-leptoskit-cloud.md). When `project` is set, `lk deploy` ships directly to LeptosKit Cloud.

```toml
[cloud]
project = "notes"
# organization = "acme"
region = "eu-central"

[cloud.database]
size = "shared"
backups = "daily" # "daily" or "continuous"

[cloud.storage.buckets.uploads]
public = false
max_size_gb = 20

# Recommended production setup on LeptosKit Cloud (opt-in; enabled = false by default)
[cloud.verify]
enabled = true
mode = "witnessed" # "standard" | "witnessed" | "confidential"
repository = "https://github.com/example/notes"
require_reproducible = true
egress_allowlist = ["203.0.113.0/24"]
transparency_log = true

[cloud.environments.production]
size = "s"
min = 1
max = 3
sleep = "never"
```

| Key                              | Default                                          | Meaning                                                                                                                                                                                                                                                                            |
| -------------------------------- | ------------------------------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `project`                        | none                                             | Linked cloud project slug; written automatically by `lk cloud launch` or `lk cloud link`. Linking edits only this table and does not enable automatic deploy.                                                                                                                      |
| `organization`                   | personal org                                     | Organization slug; omit to target your personal organization.                                                                                                                                                                                                                      |
| `url`                            | hosted cloud                                     | Custom control-plane origin (`https://…`), for self-hosted control planes.                                                                                                                                                                                                         |
| `region`                         | cloud default                                    | Deployment region slug (for example `"eu-central"`).                                                                                                                                                                                                                               |
| `context`                        | app / workspace root                             | Relative directory packed as the container build context (for example `"../.."` in a monorepo).                                                                                                                                                                                    |
| `dockerfile`                     | `Dockerfile`                                     | Relative path to a custom `Dockerfile` inside the build context.                                                                                                                                                                                                                   |
| `[cloud.database]`               | `size = "shared"`, `backups = "daily"`           | Managed Postgres size (`"shared"`, `"s"`, `"m"`, `"l"`) and backup schedule (`"daily"` or `"continuous"`).                                                                                                                                                                         |
| `[cloud.storage.buckets.<name>]` | none                                             | Declares an application object-storage bucket (`public = true \| false`, optional positive `max_size_gb`).                                                                                                                                                                         |
| `[cloud.verify]`                 | `enabled = false`, `mode = "witnessed"`          | **Accepted but [not active on LeptosKit Cloud yet](41-leptoskit-cloud.md#verifiable-deployments-recommended).** Will enable platform-witnessed SLSA v1 builds, edge attestations, `require_reproducible`, public CIDR `egress_allowlist`, and `transparency_log` (default `true`). |
| `[cloud.test_mcp]`               | disabled                                         | Per-environment Test & Seeding MCP limits (`allowed_domains`, `max_active_users`, `max_ttl_minutes`, `rpc_bridge`, and `[cloud.test_mcp.production]`).                                                                                                                             |
| `[cloud.environments.<name>]`    | `size = "xs"`, `min = 0` (`1` with live queries) | Per-environment process sizing, replica bounds (`max` up to 20), scale-to-zero (`sleep = "when-idle"` requires `min = 0`; defaults to match `min`), custom domains, and per-service overrides under `services.<name>`.                                                             |

## `[cms]`

Configures database-backed dynamic content, Canvist collaborative editing, attached blog/docs/changelog sub-sites, media optimization, and AI-agent editorial workflows (see [Dynamic content and CMS](48-cms.md)).

> **Status:** `[cms]` parsing, JSON schema validation, and the four static CMS rules in `leptoskit lint` are active today; the runtime `leptoskit_cms` crate, Canvist Studio, and LeptosKit Cloud CMS Hub are rolling out next.

```toml
[cms]
mode = "auto" # "auto" | "embedded" | "service" | "cloud"
studio_enabled = true
studio_path = "/_leptoskit/cms"
locales = ["en", "fr"]
default_locale = "en"
strict_keys = true

[cms.workflow]
require_review_for = ["privacy-policy", "terms-of-use"]
allow_agent_publish = false

[cms.media]
bucket = "cms-media"
max_upload_mb = 25
formats = ["avif", "webp"]
strip_exif = true

[cms.cache]
default_freshness = "stale-while-revalidate" # "stale-while-revalidate" | "max-stale" | "live-only" | "immutable"
s_maxage_seconds = 3600
stale_while_revalidate_seconds = 86400
edge_purge = true
client_persist = true
loading_delay_ms = 200
live_only_slots = ["pricing.*"]

[cms.environments]
preview = "mirror-production" # "mirror-production" | "fork-production" | "isolated"
staging = "fork-production"

[cms.sites.blog]
subdomain = "blog" # exactly one of `subdomain`, `domain`, or `mount`
template = "blog" # built-in template or `frontend = "<name>"`
collections = ["posts", "authors"]
theme = "inherit" # "inherit" | "custom"
og_cards = true
rss = true
sitemap = true
llms_txt = true
```

| Key                  | Default                                                           | Meaning                                                                                                                                                                                                                                                                      |
| -------------------- | ----------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `enabled`            | `true`                                                            | Turns CMS support on when `[cms]` is present (`false` disables validation and enforcement for a flavor/environment).                                                                                                                                                         |
| `mode`               | `"auto"`                                                          | `"auto"` (Cloud CMS Hub on LeptosKit Cloud, embedded in `lk dev` / standalone), `"embedded"`, `"service"` (`[services.cms]`), or `"cloud"` (requires `[cloud]`).                                                                                                             |
| `studio_enabled`     | `true`                                                            | Whether to mount the lazy Canvist Studio on the app's own origin.                                                                                                                                                                                                            |
| `studio_path`        | `"/_leptoskit/cms"`                                               | Path prefix for the app-mounted Studio and preview routes (cannot overlap `/pkg`, `/api`, `/live`, or `/_leptoskit/services`).                                                                                                                                               |
| `space`              | project-owned                                                     | Optional shared organization-level CMS space slug.                                                                                                                                                                                                                           |
| `locales`            | `["en"]`                                                          | Enabled lowercase BCP-47 content locales (non-empty, unique).                                                                                                                                                                                                                |
| `default_locale`     | `"en"`                                                            | Fallback locale; must appear in `locales`.                                                                                                                                                                                                                                   |
| `strict_keys`        | `true`                                                            | Automatically elevates `cms_no_raw_key` to `"deny"` in `leptoskit lint` unless `[lint.rules]` overrides it explicitly.                                                                                                                                                       |
| `[cms.workflow]`     | `require_review_for = []`, `allow_agent_publish = false`          | Slugs requiring human review before publish, and whether AI agents may publish directly to production.                                                                                                                                                                       |
| `[cms.media]`        | `bucket = "cms-media"`, `max_upload_mb = 25`, `["avif", "webp"]`  | Media bucket slug, max upload MiB (`1..=512`), emitted responsive image formats, and `strip_exif` (`true`).                                                                                                                                                                  |
| `[cms.cache]`        | `stale-while-revalidate`, `client_persist = true`, `200 ms` delay | Default freshness policy (`stale-while-revalidate`, `max-stale`, `live-only`/`no-stale`, `immutable`), CDN `s_maxage_seconds`/`stale_while_revalidate_seconds`, `edge_purge`, local persistence, anti-flash `loading_delay_ms` (`0..=5000`), and `live_only_slots` patterns. |
| `[cms.environments]` | `preview = "mirror-production"`, `staging = "fork-production"`    | How non-production environments bind to production CMS data (`"mirror-production"`, `"fork-production"`, or `"isolated"`).                                                                                                                                                   |
| `[cms.sites.<name>]` | none                                                              | Attached content sites: set **exactly one** of `subdomain`, `domain`, or `mount`, and at most one of `template` (`blog`, `docs`, `changelog`, `landing`, `portfolio`, or `https://`) or `frontend`.                                                                          |

## `[verify]`

Declares reproducible release identity, trusted signing keys, transparency log anchoring, and behavioral capabilities for [Verifying a release](30-verifying-releases.md). Generate the initial table with `leptoskit verify init`.

```toml
[verify]
repository = "https://github.com/example/app"
deployment = "production"
origins = ["https://example.com"]
deployment_keys = ["<64-hex-ed25519-public-key>"]
# approvers = ["<64-hex-ed25519-public-key>"]
# threshold = 1
# builder_image = "docker.io/library/rust@sha256:<64-hex>"
# runtime_image = "<image>@sha256:<64-hex>"

[verify.transparency_log]
origin = "https://log.example.com"
public_key = "<64-hex-ed25519-public-key>"
required = true

[verify.capabilities]
tracking = "none" # "none" | "first_party_consent" | "first_party" | "third_party"
egress = ["https://api.example.com"]
cookies = []
local_storage = []
sri = true
strict_csp = true
receipts = false

[verify.capabilities.secrets]
DATABASE_URL = "Primary Postgres database connection string"
```

| Key                         | Default                                                                    | Meaning                                                                                                                                                                |
| --------------------------- | -------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `repository`                | none                                                                       | Canonical public GitHub repository (`https://github.com/<owner>/<repo>`).                                                                                              |
| `deployment`                | `"production"`                                                             | Deployment identifier such as `"production"` or `"staging"`.                                                                                                           |
| `origins`                   | `[]`                                                                       | Canonical `https://host[:port]` origins serving this deployment.                                                                                                       |
| `deployment_keys`           | `[]`                                                                       | 64-hex Ed25519 public keys authorized to sign `deployment.json`.                                                                                                       |
| `approvers`                 | `[]`                                                                       | 64-hex Ed25519 public keys of independent rebuild reviewers (distinct from `deployment_keys`).                                                                         |
| `threshold`                 | `0`                                                                        | Minimum distinct `approvers` required when `approvers` is non-empty.                                                                                                   |
| `builder_image`             | none                                                                       | Digest-pinned OCI builder image (`<image>@sha256:<64 hex>`).                                                                                                           |
| `runtime_image`             | none                                                                       | Digest-pinned OCI runtime base image (`<image>@sha256:<64 hex>`).                                                                                                      |
| `[verify.transparency_log]` | none                                                                       | Public RFC 6962 log anchor (`origin`, `public_key`, `required = true`).                                                                                                |
| `[verify.capabilities]`     | `tracking = "none"`, `sri = true`, `strict_csp = true`, `receipts = false` | Machine-verifiable privacy/security contract (`tracking`, `egress`, `cookies`, `local_storage`, `secrets` map of `NAME = "purpose"`, `sri`, `strict_csp`, `receipts`). |

## `[lint]`

Controls `leptoskit lint` syntax, accessibility, CMS content-safety, and anti-obfuscation checks (see [Linting](23-linting.md)).

```toml
[lint]
markup = "builder" # "builder" (default) | "view" | "any"
auditability = "strict" # optional: "standard" (warn) | "strict" (deny)
clippy = true
exclude = ["tests/fixtures/**"]

[lint.rules]
component_attribute = "deny"
markup_style = "deny"
cms_no_raw_key = "deny"
```

| Key            | Default     | Meaning                                                                                                                                                  |
| -------------- | ----------- | -------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `markup`       | `"builder"` | Enforces typed builder calls (`"builder"`), `view!` macro (`"view"`), or either (`"any"`).                                                               |
| `auditability` | none        | Preset enabling all six anti-obfuscation rules at `"standard"` (`warn`) or `"strict"` (`deny`). `leptoskit verify audit` always evaluates them strictly. |
| `clippy`       | `true`      | Runs `cargo clippy` alongside LeptosKit lint rules (`--no-clippy` skips it for one run).                                                                 |
| `exclude`      | `[]`        | Relative glob patterns skipped by LeptosKit lint rules.                                                                                                  |
| `[lint.rules]` | per-rule    | Per-rule level (`"allow"`, `"warn"`, `"deny"`) across all 17 rules (7 UI/builder + 6 anti-obfuscation + 4 CMS).                                          |

## Using the configuration from Rust

`leptoskit_config` is the library behind the file, so tools and build scripts read exactly what the CLI reads:

```rust,no_run
use leptoskit_config::LeptoskitConfig;

let (config, root) = LeptoskitConfig::load()
	.expect("a leptoskit.toml in this directory or a parent");
println!("{} at {}", config.app.name, root.display());
```
