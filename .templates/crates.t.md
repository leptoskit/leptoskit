# Shared crate summaries

Edit these blocks, then run `devenv shell docs:update`. The README and Rust crate docs use the same text.

<!-- {@kitSummary} -->
Start here. A web build enables `web` (or `csr`, `hydrate`, `ssr`, `islands`) and
renders through `leptoskit_web`; a native build enables a platform backend and commits
the same component tree as real OS widgets. Optional features add routing, queries,
forms, localization, database, auth, MCP, notifications, extensions, and `DevTools` only
when the app asks for them, keeping the facade lean.
<!-- {/kitSummary} -->

<!-- {@agentUiSummary} -->
It interprets interfaces an agent writes as text while the app runs: Markdown with
components, variables, formulas, charts, and actions. The documents are data, never
code, so a published app shows new interfaces without a new build.
<!-- {/agentUiSummary} -->

<!-- {@apmSummary} -->
Track slow and failing application routes without external infrastructure. The crate
keeps bounded minute aggregates and a small correlation buffer in memory, exposes a
per-process endpoint, and connects to `lk infra apm` or LeptosKit Cloud when you want
durable fleet history. Unexported in-memory data resets on restart.
<!-- {/apmSummary} -->

<!-- {@androidSummary} -->
Compile `android/WidgetHost.kt` into an Android app and construct `AndroidBackend::new`
on the UI thread. Every built-in primitive renders a real view; callbacks propose typed
events that the app commits through `NativeSurface`.
<!-- {/androidSummary} -->

<!-- {@appSummary} -->
Public website (`leptoskit.dev`), browser playground shell, and operator console crate
built with leptoskit's own component builders and declarative `Motion` API.
<!-- {/appSummary} -->

<!-- {@appkitSummary} -->
A `NativeSurface` built on it renders the same tree the web build renders as DOM. AppKit
is the reference backend, used by the gallery and custom Rust hosts. Generated macOS
apps use the smaller Swift renderer in `leptoskit_bridge_ffi`.
<!-- {/appkitSummary} -->

<!-- {@ariaSummary} -->
It owns behavior, not pixels: app code styles the pieces with Tailwind and gets shared
focus, keyboard, and ARIA metadata. Platform renderers determine which semantics reach
assistive technology. `leptoskit_form` builds its fields on top of it.
<!-- {/ariaSummary} -->

<!-- {@authSummary} -->
It owns the server-side session and the shared client, and uses the passkey and web-auth
plugins for native sign-in. `leptoskit_idp` turns the same accounts into an OIDC
provider.
<!-- {/authSummary} -->

<!-- {@axumSummary} -->
Axum middleware, asset serving, compression, and HTTP helpers for leptoskit servers.
Mounts cleanly beside `leptoskit_web` SSR and `leptoskit_rpc` routes while staying
independent of the UI runtime.
<!-- {/axumSummary} -->

<!-- {@bridgeSummary} -->
Plugins define methods, payload limits, cancellation, and error codes once; the guest
and the Swift, Kotlin, or C++ host then speak the same protocol. Most apps never name it
directly, but every runtime plugin does.
<!-- {/bridgeSummary} -->

<!-- {@bridge_ffiSummary} -->
Generated macOS, iOS, Android, and HarmonyOS shells link against it; the Rust backends
are used by tests and by hosts that embed leptoskit directly. It is the boundary between
the platform's UI thread and the guest.
<!-- {/bridge_ffiSummary} -->

<!-- {@buildSummary} -->
Generated apps call it from `build.rs`. It lets a shared module be replaced by a
`.macos.rs`, `.ios.rs`, or `.web.rs` file without changing the imports in the rest of
the app.
<!-- {/buildSummary} -->

<!-- {@scene3dSummary} -->
It draws 3D scenes the host owns: glTF models with skins, morph targets, and animation,
lit and shaded on the GPU with wgpu, physically based or in a hand-drawn style of banded
light and ink lines, in a `Scene3d` view. A guest describes a scene with compact ops and
hears back through events; the host animates and draws it on the display link, never in
the guest's frame loop.
<!-- {/scene3dSummary} -->

<!-- {@xrSummary} -->
It gives an app the real world to play in: camera passthrough, the device's position and
rotation, floors and walls, depth for hiding things behind real furniture, and hit
tests, through ARKit on iOS, ARCore on Android, OpenXR on Meta Quest and Android XR
headsets, and WebXR in the browser. Phones without AR fall back to looking around by
turning, and a recording plays back the same frames for tests and simulators.
<!-- {/xrSummary} -->

<!-- {@depthSummary} -->
It turns one camera picture into depth in metres, on the device, for AR on phones whose
platform measures none: the Solana Seeker and other phones without ARCore, ARCore phones
without its Depth API, and iPhones without LiDAR. The model is Depth Anything V2 Small,
fine-tuned for rooms, and it runs in pure Rust on the CPU in about a quarter of a
second.
<!-- {/depthSummary} -->

<!-- {@logSummary} -->
It sends leptoskit's own records to the platform's log: logcat on Android, the unified
log (`os_log`) on iOS and macOS, standard error on Linux and Windows, and the console in
a browser. The runtime installs it when an app starts, with a panic hook, so a failure
on a device says which plugin, call, node, and payload it was about. Nothing leaves the
device.
<!-- {/logSummary} -->

<!-- {@canvasSummary} -->
GPU-accelerated 2D retained vector canvas for custom graphics that native widgets cannot
express. A `Scene` lists shapes, paths, gradients, shadows, clips, and layers in order;
apps place `Canvas(CanvasId)` in any UI tree and stream retained `LK2D` ops to the
host's `CanvasHub` backed by `leptoskit_gpu` (`wgpu`).
<!-- {/canvasSummary} -->

<!-- {@cliSummary} -->
The `leptoskit` (`lk`) command-line interface and library driving every workflow:
project scaffolding (`lk new`), live development (`lk dev`), cross-platform builds (`lk
build`), file routing, database migrations, RPC codegen, app and developer MCP servers
(`lk mcp`), offline-embedded agent skills (`lk skill`), code push, store publishing,
LeptosKit Cloud (`lk cloud`), self-hosted `OpenTofu` + Kamal infrastructure (`lk infra`),
and reproducible backend verification (`lk verify build`, `reproduce`, `record`,
`check`).
<!-- {/cliSummary} -->

<!-- {@codepushSummary} -->
`leptoskit codepush` uses it to pack and publish, `leptoskit_axum` serves it, and
`leptoskit_wasm` consumes it on the device. It is the React Native update model applied
to the interface bundle.
<!-- {/codepushSummary} -->

<!-- {@configSummary} -->
The CLI, build pipeline, dev server, and native hosts all parse the same configuration,
so they agree on what the app is. Unknown keys and invalid combinations fail with the
file and field before a build starts.
<!-- {/configSummary} -->

<!-- {@dbSummary} -->
It gives shared code a typed database without hand-written SQL; `leptoskit db` diffs the
schema and writes migrations. Auth and IDP build their schema packs on it.
<!-- {/dbSummary} -->

<!-- {@db_macrosSummary} -->
Apps use them through `leptoskit::db` or `leptoskit_db`; this crate is the macro
implementation. Every mistake it can catch is a compile error that says what to write
instead.
<!-- {/db_macrosSummary} -->

<!-- {@db_schemaSummary} -->
`leptoskit db` and the `leptoskit_db` runtime use it; apps never depend on it. It uses
no database connection or files, and renders Postgres and SQLite SQL from the same plan,
with each step's risk assessed against existing rows.
<!-- {/db_schemaSummary} -->

<!-- {@deploy_consoleSummary} -->
Internal operator deployment broker and durable operation queue backed by SQLite,
driving the `OpenTofu` and Kamal deployment engine through fixed CLI operations.
<!-- {/deploy_consoleSummary} -->

<!-- {@devtoolsSummary} -->
Under `leptoskit dev`, the CLI starts the hub and these agents open sessions, mirror
trees, and carry commands back. Hooks expose the route, named state, forms, and query
caches that only the app knows.
<!-- {/devtoolsSummary} -->

<!-- {@devtools_protocolSummary} -->
It has no platform code: the browser, native host, guest, and front end all speak the
same protocol. A version mismatch is refused and both versions are named.
<!-- {/devtools_protocolSummary} -->

<!-- {@docsSummary} -->
MDX-style Rust-native static documentation site generator built on
`leptoskit_web::html`. Powers the leptoskit book and lets apps publish strict,
searchable documentation with custom Rust components, live reload, syntax highlighting,
and `llms.txt` / `llms-full.txt` generation.
<!-- {/docsSummary} -->

<!-- {@extensionSummary} -->
Apps enable the `extension` feature, name entry points with `entry!`, and build with
`--platform extension`. APIs return `Unavailable` instead of throwing, and listeners are
removed when their handle drops.
<!-- {/extensionSummary} -->

<!-- {@fmtSummary} -->
Parallel, content-cached `rustfmt` behind `leptoskit format`. It runs in editor
integrations, pre-commit, and CI with the project's own `rustfmt.toml`.
<!-- {/fmtSummary} -->

<!-- {@formSummary} -->
A form declares `FieldSpec` s once; the same state drives web inputs and native
controls, and `leptoskit_aria` supplies the accessible field wiring. Validation and
submission logic stay out of the view layer.
<!-- {/formSummary} -->

<!-- {@gtkSummary} -->
Initialize GTK on the application thread, construct `GtkBackend`, and hand it to
`NativeSurface`. `open_window` hosts a committed root and `run_application` drives the
loop; GTK objects stay on their creating thread.
<!-- {/gtkSummary} -->

<!-- {@idpSummary} -->
It turns the accounts `leptoskit_auth` already manages into an identity provider,
without a second user store. Authorization, consent, and token issuance stay in the app.
<!-- {/idpSummary} -->

<!-- {@l10nSummary} -->
Messages live in one ARB file per locale; `leptoskit l10n` writes the typed module, and
app code calls getters instead of parsing ARB at runtime. It works in SSR, the browser,
and native guests.
<!-- {/l10nSummary} -->

<!-- {@l10n_codegenSummary} -->
The `leptoskit l10n` command and the CLI's build pipeline use it; apps never depend on
it. It checks every translation against the template and reports placeholder, plural,
and naming problems with a file and line.
<!-- {/l10n_codegenSummary} -->

<!-- {@lintSummary} -->
rustc and clippy check Rust; these rules check the conventions a leptoskit project
relies on, with diagnostics that name the file, line, and fix.
<!-- {/lintSummary} -->

<!-- {@macrosSummary} -->
Procedural macros re-exported through `leptoskit::prelude`: `#[component]`, `#[island]`,
`#[slot]`, `#[lazy]`, `#[derive(Props)]`, `#[derive(Store)]`, `#[derive(Patch)]`, and
`platform_module!`. Components use typed builder calls checked directly by the Rust
compiler with no template macro layer.
<!-- {/macrosSummary} -->

<!-- {@nativeSummary} -->
Cross-platform UI primitives (`View`, `Text`, `Button`, `TextInput`, `ScrollView`, …),
built-in Tailwind style compiler, accessibility properties, and mutation tree protocol.
Native backends implement `NativeBackend` to render real OS widgets, while
`leptoskit_web` renders the exact same builder trees directly to the browser DOM and SSR
HTML. App code reaches it through `leptoskit::prelude`.
<!-- {/nativeSummary} -->

<!-- {@pluginSummary} -->
Build-time plugin contract (`LeptoskitPlugin`) declared in `leptoskit.toml` for build
hooks, code generators (such as file routes), and optional Cargo feature forwarding.
Runtime device plugins use `leptoskit_bridge` instead.
<!-- {/pluginSummary} -->

<!-- {@p_accelerometerSummary} -->
Add `{{ plugin_accelerometer.package.name }}` as a direct dependency and select the
`{{ plugin_accelerometer.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::Accelerometer` rather than resolving the plugin on every call. iOS and Android
use real system sensors, desktop has no sensor, and the browser uses Generic Sensor or
`DeviceMotion`.
<!-- {/p_accelerometerSummary} -->

<!-- {@p_accessibilitySummary} -->
Add `{{ plugin_accessibility.package.name }}` as a direct dependency and select the
`{{ plugin_accessibility.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; the generated iOS, Android, macOS, Windows, Linux, terminal, and
HarmonyOS apps discover it from Cargo metadata and register it. Guests enable the `guest`
feature and reuse `guest::Accessibility` rather than resolving the plugin on every call. A
setting the platform doesn't tell apps about is `None`, and an announcement succeeds
whether or not a screen reader is running.
<!-- {/p_accessibilitySummary} -->

<!-- {@p_android_alarm_managerSummary} -->
Add `{{ plugin_android_alarm_manager.package.name }}` as a direct dependency and select
the `{{ plugin_android_alarm_manager.package.metadata.leptoskit.runtime.name }}` plugin
in `native.plugins`; the generated Android host discovers it from Cargo metadata and
declares its alarm and boot receivers and its `SCHEDULE_EXACT_ALARM` and
`RECEIVE_BOOT_COMPLETED` permissions. Guests enable the `guest` feature and keep one
`guest::AndroidAlarmManager`. It schedules one-shot and repeating Android `AlarmManager`
alarms by integer ID, with exact, wakeup, allow-while-idle, alarm-clock and
reschedule-on-reboot options, and keeps scheduled and fired alarms in an on-device store
that survives process death. Guests wait for or drain fired alarms, and an alarm marked
`headless` starts the guest without UI when the app isn't running. iOS, macOS, Windows,
Linux, HarmonyOS and the browser return `Unavailable`: they have no equivalent that runs
app code at a set time.
<!-- {/p_android_alarm_managerSummary} -->

<!-- {@p_android_intentSummary} -->
Add `{{ plugin_android_intent.package.name }}` as a direct dependency and select the
`{{ plugin_android_intent.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; generated Android hosts discover it from Cargo metadata. Guests enable
the `guest` feature and reuse `guest::AndroidIntent` rather than resolving the plugin on
every call. It launches, broadcasts and resolves arbitrary Android intents with typed
extras, the way Flutter's `android_intent_plus` does. Only Android registers it: on the
web, iOS, macOS, Windows, Linux, the terminal, HarmonyOS, Wear OS and watchOS,
`guest::AndroidIntent::new` returns `Unavailable`. Guest code can change over the air,
so the plugin refuses URI-permission grant flags, `file:` URIs and parcelable extras.
<!-- {/p_android_intentSummary} -->

<!-- {@p_applicationSummary} -->
Add `{{ plugin_application.package.name }}` as a direct dependency and select the
`{{ plugin_application.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::Application` rather than resolving the plugin on every call. Apple reads
`Bundle.main`, Android reads the running package record, and a Rust desktop host
supplies its own packaging metadata; browsers have no equivalent installed-app identity.
Native snapshots also carry the install source, install and update times, and on Android
the signing certificate's SHA-256 digest.
<!-- {/p_applicationSummary} -->

<!-- {@p_appUsageSummary} -->
Add `{{ plugin_app_usage.package.name }}` as a direct dependency and select the
`{{ plugin_app_usage.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::AppUsage` rather than resolving the plugin on every call. Android reports typed
usage events, foreground sessions and screen-time summaries from Usage Access, which the
app's owner grants on the system's own screen; iOS and macOS give third-party apps no
per-app usage, so sessions and summaries are unavailable and events are the lock and
unlock transitions buffered while the app is alive.
<!-- {/p_appUsageSummary} -->

<!-- {@p_argumentsSummary} -->
Add `leptoskit_plugin_arguments` as a direct dependency and expose the plugin explicitly
from the native host; it has no `native.plugins` entry. Guests enable the `guest`
feature and reuse `guest::ArgumentsClient` rather than resolving the plugin on every
call. The host chooses which arguments to disclose; mobile and browser process capture
returns `Unavailable`, while explicit snapshots and parsing still work.
<!-- {/p_argumentsSummary} -->

<!-- {@p_audioSummary} -->
Add `{{ plugin_audio.package.name }}` as a direct dependency and select the
`{{ plugin_audio.package.metadata.leptoskit.runtime.name }}` plugin in `native.plugins`;
supported generated hosts discover it from Cargo metadata. Generated Linux, Windows, and
terminal hosts automatically register it where it has a Rust implementation (`Sync`,
`Worker`, or `Async`); app-owned `Service` plugins still require explicit registration
in a custom host. Guests enable the `guest` feature and reuse `guest::Audio` rather than
resolving the plugin on every call. iOS, Android, macOS, and Linux play through one Rust
engine that decodes with symphonia and outputs with cpal; the browser uses `web::Audio`
over Web Audio. HarmonyOS has no audio output yet.
<!-- {/p_audioSummary} -->

<!-- {@p_autostartSummary} -->
Native hosts construct it explicitly and may expose it through the bridge to
`guest::AutostartClient`. There is no automatic `native.plugins` registration.
Constructing the manager never enables login startup; registration is an explicit call,
and mobile, browser, and unsupported desktops return `Unavailable`.
<!-- {/p_autostartSummary} -->

<!-- {@p_backgroundSummary} -->
Add `{{ plugin_background.package.name }}` as a direct dependency and select the
`{{ plugin_background.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Android
runs a foreground service with a persistent notification and wakes the app's
`AppService` on a schedule, with a `WorkManager` fallback and an opt-in boot receiver;
iOS registers `BGTaskScheduler` tasks that wake the `AppService`. iOS gives no guarantee
of continuous execution, and macOS, desktop, and the browser report `Unavailable`.
<!-- {/p_backgroundSummary} -->

<!-- {@p_recorderSummary} -->
Add `{{ plugin_recorder.package.name }}` as a direct dependency and select the
`{{ plugin_recorder.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::Recorder` rather than resolving the plugin on every call. iOS records through
`AVAudioEngine` and Android through `AudioRecord` with a `MediaCodec` AAC encoder; the
app supplies its `NSMicrophoneUsageDescription` purpose string and, for Android
background recording, runs the `background` plugin's microphone-typed foreground
service.
<!-- {/p_recorderSummary} -->


<!-- {@p_age_rangeSummary} -->
Add `{{ plugin_age_range.package.name }}` as a direct dependency and select the
`{{ plugin_age_range.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::AgeRange` rather than resolving the plugin on every call. Query whether the host
can ask, then request a declared age band around a threshold. Responses are Declined,
Unavailable, or Shared with inclusive lower/upper bounds (`upper == 0` means
open-ended). This MVP returns `Unavailable` on every host until Declared Age Range /
Play Age Signals wiring lands. Never invents an age band when the OS declines or
withholds one.
<!-- {/p_age_rangeSummary} -->

<!-- {@p_app_integritySummary} -->
Add `{{ plugin_app_integrity.package.name }}` as a direct dependency and select the
`{{ plugin_app_integrity.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::AppIntegrity` rather than resolving the plugin on every call. Query whether
attestation is available, then request a bounded token for an app-owned challenge.
Tokens are opaque bytes for server verification; this MVP returns Unavailable on every
host until App Attest / Play Integrity wiring lands. Never invents a passing
attestation.
<!-- {/p_app_integritySummary} -->

<!-- {@p_assetSummary} -->
Add `{{ plugin_asset.package.name }}` as a direct dependency and select the
`{{ plugin_asset.package.metadata.leptoskit.runtime.name }}` plugin in `native.plugins`;
supported generated hosts discover it from Cargo metadata. Generated Linux, Windows, and
terminal hosts automatically register it where it has a Rust implementation (`Sync`,
`Worker`, or `Async`); app-owned `Service` plugins still require explicit registration
in a custom host. Guests enable the `guest` feature and reuse `guest::Asset` rather than
resolving the plugin on every call. Query whether packaged-asset resolution is
available, then resolve a logical asset name to a local URI. This MVP returns
Unavailable on every host until packaged-asset ownership wiring lands. Never invents a
file URI for a missing asset.
<!-- {/p_assetSummary} -->

<!-- {@p_diagnosticsSummary} -->
Add `{{ plugin_diagnostics.package.name }}` as a direct dependency and select the
`{{ plugin_diagnostics.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::Diagnostics` rather than resolving the plugin on every call. Query availability,
start and end named spans, and record one-shot events for startup and interaction
timing. This MVP is an in-process no-op allocator on Apple, Android, Linux, Windows, and
the browser — spans succeed without choosing a hosted exporter; OpenTelemetry / OS
logging backends remain later scope.
<!-- {/p_diagnosticsSummary} -->



<!-- {@p_blobSummary} -->
Add `{{ plugin_blob.package.name }}` as a direct dependency and select the
`{{ plugin_blob.package.metadata.leptoskit.runtime.name }}` plugin in `native.plugins`;
supported generated hosts discover it from Cargo metadata. Generated Linux, Windows, and
terminal hosts automatically register it where it has a Rust implementation (`Sync`,
`Worker`, or `Async`); app-owned `Service` plugins still require explicit registration
in a custom host. Guests enable the `guest` feature and reuse `guest::Blob` rather than
resolving the plugin on every call. Query availability, create an owned byte blob, read
a bounded slice, and release it without copying the whole payload through every control
message. This MVP keeps blobs in process memory on Apple, Android, Linux, Windows, and
the browser; durable shared-memory / object-URL backends remain later scope.
<!-- {/p_blobSummary} -->







<!-- {@p_background_taskSummary} -->
Add `{{ plugin_background_task.package.name }}` as a direct dependency and select the
`{{ plugin_background_task.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::BackgroundTask` rather than resolving the plugin on every call. Register and
unregister named OS background tasks, query availability, and complete an in-flight
invocation before the OS expiration window. This is distinct from
`{{ plugin_background.package.name }}`, which keeps an `AppService` awake with a
foreground service / scheduled wake. Android uses `WorkManager`; Apple, Windows, Linux,
HarmonyOS, and the browser return `Unavailable` until declared `BGTaskScheduler`
identifiers and honest register/submit error handling land. Guaranteed cadence and
in-guest Wasm execution while suspended remain later scope.
<!-- {/p_background_taskSummary} -->



<!-- {@p_barometerSummary} -->
Add `{{ plugin_barometer.package.name }}` as a direct dependency and select the
`{{ plugin_barometer.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::Barometer` rather than resolving the plugin on every call. iOS and Android use
real pressure sensors, desktop has no sensor, and no relative altitude estimate is
fabricated.
<!-- {/p_barometerSummary} -->

<!-- {@p_batterySummary} -->
Add `{{ plugin_battery.package.name }}` as a direct dependency and select the
`{{ plugin_battery.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::Battery` rather than resolving the plugin on every call. Unknown readings stay
unknown instead of being reported as a full battery, and a simulator is never presented
as physical hardware.
<!-- {/p_batterySummary} -->

<!-- {@p_cellularSummary} -->
Add `{{ plugin_cellular.package.name }}` as a direct dependency and select the
`{{ plugin_cellular.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::Cellular` rather than resolving the plugin on every call. Carrier name, MCC/MNC,
radio generation, and `VoIP` allowance stay Unknown, Unavailable, or Restricted when the
platform does not expose them — values are never invented.
<!-- {/p_cellularSummary} -->

<!-- {@p_brightnessSummary} -->
Add `{{ plugin_brightness.package.name }}` as a direct dependency and select the
`{{ plugin_brightness.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::Brightness` rather than resolving the plugin on every call. Android changes only
the activity window, iOS changes the screen and restores the previous value, and desktop
and the browser return `Unavailable`.
<!-- {/p_brightnessSummary} -->

<!-- {@p_calendarSummary} -->
Add `{{ plugin_calendar.package.name }}` as a direct dependency and select the
`{{ plugin_calendar.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::Calendar` rather than resolving the plugin on every call. Status never prompts;
request permission only after the user chooses. List calendars (max 64), create an
event, get one event by id, or list events in a time window (max 64). Purpose strings
and manifest permissions stay app-owned; denied access never invents calendars or
events. Browsers and desktop hosts report unavailable; legacy Expo Calendar APIs remain
out of scope.
<!-- {/p_calendarSummary} -->

<!-- {@p_clipboardSummary} -->
Add `{{ plugin_clipboard.package.name }}` as a direct dependency and select the
`{{ plugin_clipboard.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::Clipboard` rather than resolving the plugin on every call. Only plain text is
supported; browser operations need a secure context and may need a user gesture.
<!-- {/p_clipboardSummary} -->

<!-- {@p_contactsSummary} -->
Add `{{ plugin_contacts.package.name }}` as a direct dependency and select the
`{{ plugin_contacts.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::Contacts` rather than resolving the plugin on every call. Status never prompts;
request permission only after the user chooses. Pick presents the system contact picker
for one bounded contact. Query returns at most 32 contacts with id, display name, and
optional primary phone/email. Purpose strings and manifest permissions stay app-owned;
denied access never invents contacts. Browsers report unavailable; the Contacts Picker
API remains later scope.
<!-- {/p_contactsSummary} -->

<!-- {@p_cryptoSummary} -->
Add `{{ plugin_crypto.package.name }}` as a direct dependency and select the
`{{ plugin_crypto.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Native hashing and entropy run on the Rust
worker, and browsers use the same Rust implementation compiled to Wasm.
<!-- {/p_cryptoSummary} -->

<!-- {@p_deviceSummary} -->
Add `{{ plugin_device.package.name }}` as a direct dependency and select the
`{{ plugin_device.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::Device` rather than resolving the plugin on every call. Native guests, Rust
desktop hosts, and browsers each return a validated binary snapshot with the fields that
platform can actually provide. The snapshot never holds persistent identifiers or names
a person gave the device; those come only from the separate `identifiers` call.
<!-- {/p_deviceSummary} -->

<!-- {@p_device_keysSummary} -->
Add `{{ plugin_device_keys.package.name }}` as a direct dependency and select the
`{{ plugin_device_keys.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Apple
generates a P-256 key in the Secure Enclave and signs through `LAContext`; Android
generates in `AndroidKeyStore` and signs through `BiometricPrompt`. Every signature is
fresh proof that the device owner authenticated on this device just now; the key can
never be copied off the device. Desktop hosts without a native handler, and browsers,
report `Unavailable`.
<!-- {/p_device_keysSummary} -->

<!-- {@p_device_motionSummary} -->
Add `{{ plugin_device_motion.package.name }}` as a direct dependency and select the
`{{ plugin_device_motion.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::DeviceMotion` rather than resolving the plugin on every call. iOS uses
`CoreMotion` device motion, Android fuses accelerometer, gravity, gyroscope and
rotation-vector sensors, desktop has no sensor, and the browser uses `DeviceMotionEvent`
with `DeviceOrientationEvent` for attitude.
<!-- {/p_device_motionSummary} -->

<!-- {@p_devtoolsSummary} -->
Apps never select it. The shared runtime installs it in `leptoskit dev` builds, and the
host merges the guest's route, state, forms, and queries into the session it reports.
<!-- {/p_devtoolsSummary} -->

<!-- {@p_dialogSummary} -->
Use this crate directly from a Rust desktop host or its browser adapter. It has no
runtime plugin metadata, guest client, or `native.plugins` registration; mobile document
import uses `leptoskit_plugin_document_picker`. Desktop calls need an initialized
application event loop and a parent window; the browser adapter uses the File System
Access API with an explicit byte limit.
<!-- {/p_dialogSummary} -->

<!-- {@p_document_pickerSummary} -->
Add `{{ plugin_document_picker.package.name }}` as a direct dependency and select the
`{{ plugin_document_picker.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. The user picks the document; the app receives
owned bytes under a size limit and never gets a reusable path into the document
provider.
<!-- {/p_document_pickerSummary} -->

<!-- {@p_filesystemSummary} -->
Add `{{ plugin_filesystem.package.name }}` as a direct dependency and select the
`{{ plugin_filesystem.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::Filesystem` rather than resolving the plugin on every call. Every native path
stays inside the application-owned data directory; guests cannot select an arbitrary
filesystem root.
<!-- {/p_filesystemSummary} -->

<!-- {@p_global_shortcutSummary} -->
Native hosts construct `GlobalShortcuts` after event-loop startup and may expose
`ShortcutPlugin` to the typed guest client. There is no automatic `native.plugins`
registration. macOS, Windows, and X11 are supported; native Wayland, browsers, and
mobile return `Unavailable`, with no `XWayland` fallback or fake browser shortcut.
<!-- {/p_global_shortcutSummary} -->

<!-- {@p_gyroscopeSummary} -->
Add `{{ plugin_gyroscope.package.name }}` as a direct dependency and select the
`{{ plugin_gyroscope.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::Gyroscope` rather than resolving the plugin on every call. iOS and Android use
real system sensors, desktop has no sensor, and the browser converts `DeviceMotion`
degrees to radians.
<!-- {/p_gyroscopeSummary} -->

<!-- {@p_hapticsSummary} -->
Add `{{ plugin_haptics.package.name }}` as a direct dependency and select the
`{{ plugin_haptics.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::Haptics` rather than resolving the plugin on every call. iOS uses UIKit feedback
generators, Android uses platform haptic feedback, and macOS approximates the mobile
styles with its trackpad performer; browsers use the Vibration API where allowed.
<!-- {/p_hapticsSummary} -->

<!-- {@p_httpSummary} -->
Add `{{ plugin_http.package.name }}` as a direct dependency and select the
`{{ plugin_http.package.metadata.leptoskit.runtime.name }}` plugin in `native.plugins`;
supported generated hosts discover it from Cargo metadata. Generated Linux, Windows, and
terminal hosts automatically register it where it has a Rust implementation (`Sync`,
`Worker`, or `Async`); app-owned `Service` plugins still require explicit registration
in a custom host. Native requests use reqwest with rustls and need a Tokio runtime; the
browser uses fetch with incremental body reading. Redirects are not followed, and every
destination origin is explicit.
<!-- {/p_httpSummary} -->

<!-- {@p_image_manipulatorSummary} -->
Add `{{ plugin_image_manipulator.package.name }}` as a direct dependency and select the
`{{ plugin_image_manipulator.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Native calls run on the Rust worker so a batch
takes one bridge round trip; browser calls use the same engine compiled to Wasm, and
large jobs belong in a Web Worker.
<!-- {/p_image_manipulatorSummary} -->

<!-- {@p_image_pickerSummary} -->
Add `{{ plugin_image_picker.package.name }}` as a direct dependency and select the
`{{ plugin_image_picker.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`). The user picks one library image or
video; the app receives a temporary URI and metadata under a size limit, never a
persistent gallery grant. For live camera capture, use `leptoskit_plugin_camera`.
<!-- {/p_image_pickerSummary} -->

<!-- {@p_keep_awakeSummary} -->
Add `{{ plugin_keep_awake.package.name }}` as a direct dependency and select the
`{{ plugin_keep_awake.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::KeepAwake` rather than resolving the plugin on every call. iOS preserves and
restores the idle timer, Android uses the activity's keep-screen-on flag, desktop uses
OS assertions, and the browser uses the Screen Wake Lock API; none of them promise
background execution.
<!-- {/p_keep_awakeSummary} -->

<!-- {@p_light_sensorSummary} -->
Add `{{ plugin_light_sensor.package.name }}` as a direct dependency and select the
`{{ plugin_light_sensor.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::LightSensor` rather than resolving the plugin on every call. iOS, macOS, and
desktop have no supported public ambient-light API and return `Unavailable`; display
brightness is never substituted for illumination.
<!-- {/p_light_sensorSummary} -->

<!-- {@p_linkingSummary} -->
Add `{{ plugin_linking.package.name }}` as a direct dependency and select the
`{{ plugin_linking.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::Linking` rather than resolving the plugin on every call. Incoming deep links
need host lifecycle integration and are not handled by this crate.
<!-- {/p_linkingSummary} -->

<!-- {@p_local_authenticationSummary} -->
Add `{{ plugin_local_authentication.package.name }}` as a direct dependency and select
the `{{ plugin_local_authentication.package.metadata.leptoskit.runtime.name }}` plugin
in `native.plugins`; supported generated hosts discover it from Cargo metadata.
Generated Linux, Windows, and terminal hosts automatically register it where it has a
Rust implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still
require explicit registration in a custom host. Guests enable the `guest` feature and
reuse `guest::LocalAuthentication` rather than resolving the plugin on every call. This
is not account identity or server authorization; the plugin reports explicit terminal
outcomes and never invents a success.
<!-- {/p_local_authenticationSummary} -->

<!-- {@p_localizationSummary} -->
Add `{{ plugin_localization.package.name }}` as a direct dependency and select the
`{{ plugin_localization.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; the generated iOS, Android, macOS, Windows, Linux, terminal, and
HarmonyOS apps discover it from Cargo metadata and register it. A host you wrote yourself
registers it explicitly. Guests enable the `guest` feature and reuse
`guest::Localization` rather than resolving the plugin on every call. Each snapshot
reflects current platform state, no global locale is mutated, and a host should re-query
after the application resumes.
<!-- {/p_localizationSummary} -->

<!-- {@p_locationSummary} -->
Add `{{ plugin_location.package.name }}` as a direct dependency and select the
`{{ plugin_location.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::Location` rather than resolving the plugin on every call. Native reads never
prompt; request permission as a separate, intentional action, and the app supplies its
usage descriptions and manifest permissions. Continuous updates run through
`start_updates` with an accuracy request, distance filter and interval, buffered into a
bounded batch stream by `next_updates`; background updates need the `background`
plugin's location-typed foreground service on Android and the "Always" grant on iOS.
<!-- {/p_locationSummary} -->

<!-- {@p_loggingSummary} -->
Add `{{ plugin_logging.package.name }}` as a direct dependency and select the
`{{ plugin_logging.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. There is no global logger or remote backend; the
host chooses the log directory and limits, and the guest protocol stays bounded
independently of JSON-lines output.
<!-- {/p_loggingSummary} -->

<!-- {@p_magnetometerSummary} -->
Add `{{ plugin_magnetometer.package.name }}` as a direct dependency and select the
`{{ plugin_magnetometer.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::Magnetometer` rather than resolving the plugin on every call. This is a magnetic
sensor measurement, not a compass heading; platform calibration differs, and desktop has
no sensor.
<!-- {/p_magnetometerSummary} -->


<!-- {@p_mapsSummary} -->
Add `{{ plugin_maps.package.name }}` as a direct dependency and select the
`{{ plugin_maps.package.metadata.leptoskit.runtime.name }}` plugin in `native.plugins`;
supported generated hosts discover it from Cargo metadata. Generated Linux, Windows, and
terminal hosts automatically register it where it has a Rust implementation (`Sync`,
`Worker`, or `Async`); app-owned `Service` plugins still require explicit registration
in a custom host. Guests enable the `guest` feature and reuse `guest::Maps` rather than
resolving the plugin on every call. Create a session, bind it with `Map(session)`, then
set the camera and a bounded marker list. iOS and macOS use `MapKit`; Android uses
Google Maps (`MapView`); Windows, Linux, HarmonyOS, and the browser return
`Unavailable`. User location, polygons, and clustering remain later scope.
<!-- {/p_mapsSummary} -->

<!-- {@p_media_librarySummary} -->
Add `{{ plugin_media_library.package.name }}` as a direct dependency and select the
`{{ plugin_media_library.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::MediaLibrary`. Status never prompts. List returns at most 64 assets with id,
media kind, URI, dimensions, and creation time. Save copies an app-owned file URI into
the system library. Change observation, albums, and limited-library nuance remain later
scope. Browsers report Unavailable.
<!-- {/p_media_librarySummary} -->

<!-- {@p_menuSummary} -->
Native hosts construct it explicitly; it is not a guest plugin and installs nothing by
default. The desktop host owns the menu and installs it on its own windows; definitions
are validated before any native allocation, and mobile and the browser expose no menu.
<!-- {/p_menuSummary} -->

<!-- {@p_networkSummary} -->
Add `{{ plugin_network.package.name }}` as a direct dependency and select the
`{{ plugin_network.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::Network` rather than resolving the plugin on every call. Apple uses
`NWPathMonitor`, Android uses `ConnectivityManager`, desktop reports interface state,
and the browser uses `navigator.onLine` plus `NetworkInformation`. Each reading names a
primary connection and the full set of transports in use (Wi-Fi, cellular, ethernet,
Bluetooth, VPN, satellite, other), as Flutter's `connectivity_plus` lists them; an
active connection never claims a server is reachable.
<!-- {/p_networkSummary} -->

<!-- {@p_networkInfoSummary} -->
Add `{{ plugin_network_info.package.name }}` as a direct dependency and select the
`{{ plugin_network_info.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Guests
enable the `guest` feature and reuse `guest::NetworkInfo`. One snapshot reports the
Wi-Fi name (SSID, as raw bytes), BSSID, IPv4 and IPv6 addresses, subnet mask, broadcast
address and gateway, as Flutter's `network_info_plus` does. Each field is `None` when
the platform withholds it; the plugin never returns placeholders and never asks for
permission. The SSID and BSSID need location authorization, which the `location` plugin
requests, and on iOS the Access Wi-Fi Information entitlement too. Browsers return
`Unavailable`.
<!-- {/p_networkInfoSummary} -->

<!-- {@p_notificationsSummary} -->
Add `{{ plugin_notifications.package.name }}` as a direct dependency and select the
`{{ plugin_notifications.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::Notifications` rather than resolving the plugin on every call; web builds keep
the default `browser` feature, and interpreter guests turn it off so their dependency
tree stays free of browser imports. A successful call means the OS accepted the request,
not that a banner appeared; focus modes and user settings can still suppress it. On iOS
and macOS the generated app delegate forwards APNs device tokens into the plugin's
broker, and on Android a push-enabled generated app forwards FCM registration tokens
into the same broker; `REMOTE_REGISTER` turns an explicit opt-in into a bounded, typed
registration answer, answers `unconfirmed` when the OS stays silent rather than
replaying a prior token, and carries refusal as stable reason codes instead of the OS's
own text. Every other platform reports `Unavailable` for it.
<!-- {/p_notificationsSummary} -->

<!-- {@p_osSummary} -->
Add `{{ plugin_os.package.name }}` as a direct dependency and select the
`{{ plugin_os.package.metadata.leptoskit.runtime.name }}` plugin in `native.plugins`;
supported generated hosts discover it from Cargo metadata. Generated Linux, Windows, and
terminal hosts automatically register it where it has a Rust implementation (`Sync`,
`Worker`, or `Async`); app-owned `Service` plugins still require explicit registration
in a custom host. The values come from compile-time constants of the host build, so the
guest sees the real platform even though its own target is wasm32.
<!-- {/p_osSummary} -->

<!-- {@p_passkeysSummary} -->
Add `{{ plugin_passkeys.package.name }}` as a direct dependency and select the
`{{ plugin_passkeys.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::Passkeys` rather than resolving the plugin on every call. Apple platforms use
`ASAuthorization` and Android uses Credential Manager; WebAuthn JSON crosses the bridge
unchanged.
<!-- {/p_passkeysSummary} -->

<!-- {@p_healthSummary} -->
Add `{{ plugin_health.package.name }}` as a direct dependency and select the
`{{ plugin_health.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::Health` rather than resolving the plugin on every call. Android reads Health
Connect and iOS reads `HealthKit`; the app supplies the Apple purpose string and any
background or history manifest permissions it wants to request.
<!-- {/p_healthSummary} -->

<!-- {@p_pedometerSummary} -->
Add `{{ plugin_pedometer.package.name }}` as a direct dependency and select the
`{{ plugin_pedometer.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::Pedometer` rather than resolving the plugin on every call. iOS uses `CoreMotion`
and Android uses its step counter; the app supplies the motion usage description or
activity-recognition permission.
<!-- {/p_pedometerSummary} -->

<!-- {@p_permissionsSummary} -->
Add `{{ plugin_permissions.package.name }}` as a direct dependency and select the
`{{ plugin_permissions.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::Permissions` rather than resolving the plugin on every call. Querying status
never shows a prompt; request only after the user chooses, and use the dedicated
location, notification, and photo APIs for permissions with different OS flows.
<!-- {/p_permissionsSummary} -->

<!-- {@p_postureSummary} -->
Add `{{ plugin_posture.package.name }}` as a direct dependency and select the
`{{ plugin_posture.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::DevicePosture` rather than resolving the plugin on every call. A posture
describes the device the app is running on and every hinge that crosses its window;
desktop reports a rigid device; supporting browsers use Device Posture and Viewport
Segments, with a rigid fallback when those APIs are absent.
<!-- {/p_postureSummary} -->

<!-- {@p_routerSummary} -->
Generated apps enable it by default, so `src/routes/` is always in step with the build.
The runtime and derive live in `leptoskit_router`; this crate only owns the build hook.
<!-- {/p_routerSummary} -->

<!-- {@p_screen_captureSummary} -->
Add `{{ plugin_screen_capture.package.name }}` as a direct dependency and select the
`{{ plugin_screen_capture.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::ScreenCapture` rather than resolving the plugin on every call. The plugin never
captures pixels or reads screenshots; Android can protect its owned window, while iOS
can observe scene capture and app screenshots without prevention.
<!-- {/p_screen_captureSummary} -->

<!-- {@p_screen_orientationSummary} -->
Add `{{ plugin_screen_orientation.package.name }}` as a direct dependency and select the
`{{ plugin_screen_orientation.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::ScreenOrientation` rather than resolving the plugin on every call. A pending
hold is not an acknowledgement that the OS rotated; the snapshot reports the presented
interface, not accelerometer orientation.
<!-- {/p_screen_orientationSummary} -->

<!-- {@p_secure_storeSummary} -->
Add `{{ plugin_secure_store.package.name }}` as a direct dependency and select the
`{{ plugin_secure_store.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::SecureStore` rather than resolving the plugin on every call. Native mobile
handlers ship with the crate; desktop hosts construct the store over their own
credential backend, and secrets never become a guest-selected filesystem path.
<!-- {/p_secure_storeSummary} -->

<!-- {@p_sharingSummary} -->
Add `{{ plugin_sharing.package.name }}` as a direct dependency and select the
`{{ plugin_sharing.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. The app supplies text, a web URL, or files from
its own files directory or memory; the user picks the destination, and the reply says
which one where the platform reports it. It never confirms delivery.
<!-- {/p_sharingSummary} -->

<!-- {@p_sensorsSummary} -->
Add `{{ plugin_sensors.package.name }}` as a direct dependency and select the
`{{ plugin_sensors.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::Sensors`, which streams the accelerometer, gravity-free acceleration, gyroscope,
magnetometer, and barometer from one plugin. iOS and Android use real system sensors on
the same axes, desktop has no sensor, and the browser uses Generic Sensor or
`DeviceMotion` and has no barometer.
<!-- {/p_sensorsSummary} -->
<!-- {@p_smsSummary} -->
Add `{{ plugin_sms.package.name }}` as a direct dependency and select the
`{{ plugin_sms.package.metadata.leptoskit.runtime.name }}` plugin in `native.plugins`;
supported generated hosts discover it from Cargo metadata. Generated Linux, Windows, and
terminal hosts automatically register it where it has a Rust implementation (`Sync`,
`Worker`, or `Async`); app-owned `Service` plugins still require explicit registration
in a custom host. Guests enable the `guest` feature and reuse `guest::Sms` rather than
resolving the plugin on every call. Completion means the OS finished its composer
callback; it never confirms delivery. Outbound `sms:` URLs remain
`leptoskit_plugin_linking`.
<!-- {/p_smsSummary} -->

<!-- {@p_mail_composerSummary} -->
Add `{{ plugin_mail_composer.package.name }}` as a direct dependency and select the
`{{ plugin_mail_composer.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::MailComposer` rather than resolving the plugin on every call. Completion means
the OS finished its composer callback; it never confirms delivery. Attachments are
deferred in this MVP. Outbound `mailto:` URLs remain `leptoskit_plugin_linking`.
<!-- {/p_mail_composerSummary} -->

<!-- {@p_printSummary} -->
Add `{{ plugin_print.package.name }}` as a direct dependency and select the
`{{ plugin_print.package.metadata.leptoskit.runtime.name }}` plugin in `native.plugins`;
supported generated hosts discover it from Cargo metadata. Generated Linux, Windows, and
terminal hosts automatically register it where it has a Rust implementation (`Sync`,
`Worker`, or `Async`); app-owned `Service` plugins still require explicit registration
in a custom host. Guests enable the `guest` feature and reuse `guest::Print` rather than
resolving the plugin on every call. Completion means the print dialog finished or the
platform accepted a job; it never confirms paper left a printer.
<!-- {/p_printSummary} -->

<!-- {@p_shellSummary} -->
Generated desktop hosts select
`{{ plugin_shell.package.metadata.leptoskit.runtime.name }}` in `native.plugins` with
explicit command policies; guests enable `guest` and use `guest::ShellClient`. Custom
hosts can construct and expose it explicitly. Generated Linux, Windows, and terminal
hosts automatically register it where it has a Rust implementation (`Sync`, `Worker`, or
`Async`); app-owned `Service` plugins still require explicit registration in a custom
host. macOS, Linux, and Windows run only absolute executables with fixed argument slots
and an explicit environment; the host never accepts a shell command string from a guest.
<!-- {/p_shellSummary} -->

<!-- {@p_single_instanceSummary} -->
Native hosts construct it explicitly; it is not a guest plugin and installs nothing by
default. Call `InstanceGuard::acquire` before constructing the app and keep the guard
alive; macOS, Linux, and Windows release the OS lock on drop or process exit, including
a crash.
<!-- {/p_single_instanceSummary} -->

<!-- {@p_speechSummary} -->
Add `{{ plugin_speech.package.name }}` as a direct dependency and select the
`{{ plugin_speech.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::Speech` rather than resolving the plugin on every call. iOS and macOS use
`AVSpeechSynthesizer`, Android uses `TextToSpeech`, and the browser uses
`speechSynthesis`; overlapping speech returns `Busy`.
<!-- {/p_speechSummary} -->

<!-- {@p_videoSummary} -->
Add `{{ plugin_video.package.name }}` as a direct dependency and select the
`{{ plugin_video.package.metadata.leptoskit.runtime.name }}` plugin in `native.plugins`;
supported generated hosts discover it from Cargo metadata. Generated Linux, Windows, and
terminal hosts automatically register it where it has a Rust implementation (`Sync`,
`Worker`, or `Async`); app-owned `Service` plugins still require explicit registration
in a custom host. Guests enable the `guest` feature and reuse `guest::Video` rather than
resolving the plugin on every call. iOS and macOS use `AVPlayer` with an `AVPlayerLayer`
surface, Android uses Media3 `ExoPlayer` with a `PlayerView`, and the browser uses an
HTML `<video>` element; Windows, Linux, and HarmonyOS return `Unavailable`.
<!-- {/p_videoSummary} -->

<!-- {@p_video_thumbnailsSummary} -->
Add `{{ plugin_video_thumbnails.package.name }}` as a direct dependency and select the
`{{ plugin_video_thumbnails.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::VideoThumbnails` rather than resolving the plugin on every call. Extract one
JPEG frame from an app-owned video URI at a time offset. iOS and macOS use
`AVAssetImageGenerator`; Android uses `MediaMetadataRetriever`; Windows, Linux,
HarmonyOS, and the browser return `Unavailable`. Multi-frame extraction and custom sizes
remain later scope.
<!-- {/p_video_thumbnailsSummary} -->



<!-- {@p_cameraSummary} -->
Add `{{ plugin_camera.package.name }}` as a direct dependency and select the
`{{ plugin_camera.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::Camera` rather than resolving the plugin on every call. Ask for camera access
through the `permissions` plugin; this plugin returns `PermissionDenied` or
`Unavailable` when capture lacks a grant. iOS and macOS use `AVCaptureSession` with an
`AVCaptureVideoPreviewLayer` surface, Android uses `CameraX` with a `PreviewView`, and
the browser uses `getUserMedia` into an HTML `<video>` element; Windows, Linux, and
HarmonyOS return `Unavailable`. Video recording is not in this MVP.
<!-- {/p_cameraSummary} -->

<!-- {@p_sqliteSummary} -->
Add `{{ plugin_sqlite.package.name }}` as a direct dependency and select the
`{{ plugin_sqlite.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it because it ships a Rust
implementation (`Sync`, `Worker`, or `Async`). Guests enable the `guest` feature and
reuse `guest::Sqlite` rather than resolving the plugin on every call. The database lives
in Rust with native support on iOS, Android, macOS, Windows, Linux, and the terminal;
the browser has no SQLite plugin.
<!-- {/p_sqliteSummary} -->

<!-- {@p_storeSummary} -->
Add `{{ plugin_store.package.name }}` as a direct dependency and select the
`{{ plugin_store.package.metadata.leptoskit.runtime.name }}` plugin in `native.plugins`;
supported generated hosts discover it from Cargo metadata. Generated Linux, Windows, and
terminal hosts automatically register it where it has a Rust implementation (`Sync`,
`Worker`, or `Async`); app-owned `Service` plugins still require explicit registration
in a custom host. Guests enable the `guest` feature and reuse `guest::Store` rather than
resolving the plugin on every call. Each application gets one store, values are JSON
over a binary envelope, and guests cannot choose filesystem paths.
<!-- {/p_storeSummary} -->

<!-- {@p_store_reviewSummary} -->
Add `{{ plugin_store_review.package.name }}` as a direct dependency and select the
`{{ plugin_store_review.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::StoreReview` rather than resolving the plugin on every call. Acceptance never
proves a dialog appeared or a review was submitted, and the plugin never substitutes
another application's scene.
<!-- {/p_store_reviewSummary} -->

<!-- {@p_thermalSummary} -->
Add `{{ plugin_thermal.package.name }}` as a direct dependency and select the
`{{ plugin_thermal.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; generated iOS, Android, and macOS hosts discover it from Cargo
metadata. Guests enable the `guest` feature and reuse `guest::Thermal` rather than
resolving the plugin on every call. A platform that cannot report its thermal state
answers `Unknown` instead of pretending the device is cool, and Android's finer
throttling status is kept alongside the shared four-level state.
<!-- {/p_thermalSummary} -->

<!-- {@p_tracking_transparencySummary} -->
Add `{{ plugin_tracking_transparency.package.name }}` as a direct dependency and select
the `{{ plugin_tracking_transparency.package.metadata.leptoskit.runtime.name }}` plugin
in `native.plugins`; supported generated hosts discover it from Cargo metadata.
Generated Linux, Windows, and terminal hosts automatically register it where it has a
Rust implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still
require explicit registration in a custom host. Guests enable the `guest` feature and
reuse `guest::TrackingTransparency` rather than resolving the plugin on every call. It
never reads advertising identifiers or starts tracking; iOS returns the system status,
and other platforms return `Unavailable`.
<!-- {/p_tracking_transparencySummary} -->

<!-- {@p_traySummary} -->
Native hosts construct it explicitly; it is not a guest plugin and installs nothing by
default. The host calls `TrayHost::install` after its event loop starts and owns
removal; Linux uses the GTK-free KSNI backend, and mobile and the browser have no tray.
<!-- {/p_traySummary} -->

<!-- {@p_web_authSummary} -->
Add `{{ plugin_web_auth.package.name }}` as a direct dependency and select the
`{{ plugin_web_auth.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::WebAuth` rather than resolving the plugin on every call. It follows RFC 8252:
the provider page never loads in a web view inside the app.
<!-- {/p_web_authSummary} -->

<!-- {@p_web_browserSummary} -->
Add `{{ plugin_web_browser.package.name }}` as a direct dependency and select the
`{{ plugin_web_browser.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::WebBrowser` rather than resolving the plugin on every call. This opens HTTP(S)
in an in-app or system browser and answers when it is dismissed. It is not `web-auth`
(no OAuth return address) and not `linking.open` (which does not wait for dismiss).
<!-- {/p_web_browserSummary} -->

<!-- {@p_websocketSummary} -->
Add `{{ plugin_websocket.package.name }}` as a direct dependency and select the
`{{ plugin_websocket.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Native connections use tokio-tungstenite with
rustls and need a Tokio runtime; browser connections own their socket and event
callbacks. Every destination origin is explicit.
<!-- {/p_websocketSummary} -->

<!-- {@p_window_stateSummary} -->
Native hosts construct it explicitly; it is not a guest plugin and installs nothing by
default. The portable state and placement API works everywhere; native capture and
restore adapters currently ship for macOS, and the host owns persistence and which
window is restored.
<!-- {/p_window_stateSummary} -->

<!-- {@querySummary} -->
It is the data layer for screens that read server functions: queries share a cache
across components, refetch on focus and reconnect, persist across tabs or native
windows, and pause offline. `leptoskit_rpc` supplies the calls it wraps.
<!-- {/querySummary} -->

<!-- {@riveSummary} -->
The shared `Rive` component uses it on every backend that supports vector playback; the
runtime crate pins the offline C++ build behind it. Apps bring their own assets and keep
playback out of the network path.
<!-- {/riveSummary} -->

<!-- {@rive_runtimeSummary} -->
Applications use `leptoskit_rive`; this crate exposes no application API. Its separate
Cargo build lets changes to the Rust player or image adapter reuse the C++ compilation
cache.
<!-- {/rive_runtimeSummary} -->

<!-- {@routerSummary} -->
The CLI's `leptoskit routes` runs the codegen; `leptoskit_plugin_router` runs it before
cargo; this crate is what app code imports. A route file is the only place a URL shape
is declared, so links and parsing cannot drift.
<!-- {/routerSummary} -->

<!-- {@router_codegenSummary} -->
The `leptoskit routes` command and the CLI's build pipeline use it; apps never depend on
it. It reports every problem with its file and line, and never overwrites a file
leptoskit did not write.
<!-- {/router_codegenSummary} -->

<!-- {@router_macrosSummary} -->
It is an implementation detail of `leptoskit_router`, which re-exports the derive.
`Option<T>` may be absent, `Vec<T>` takes every value, and other types are required
unless the field is `#[route(default)]`.
<!-- {/router_macrosSummary} -->

<!-- {@rpcSummary} -->
It is the boundary between shared screens and the server. The same call runs during SSR,
in the browser, and in a native guest; `leptoskit_rpc_codegen` turns the specification
into TypeScript, Python, Go, Rust, Dart, and CLI clients.
<!-- {/rpcSummary} -->

<!-- {@rpc_codegenSummary} -->
The server writes the specification; the CLI reads it back and generates clients that
speak the RPC's own protocol, plus an OpenAPI 3.1 document. The generators sit behind a
default feature, so the server binary can depend on the types alone.
<!-- {/rpc_codegenSummary} -->

<!-- {@rpc_macrosSummary} -->
Procedural macros re-exported through `leptoskit_rpc` (`#[api]`, `#[rpc::query]`,
`#[rpc::mutation]`, `#[rpc::action]`, `#[rpc::channel]`, `#[rpc::job]`). Publishes typed
server operations across web, SSR, native Wasm guests, and generated multi-language
clients; retry and cache behavior belongs to `leptoskit_rpc` and `leptoskit_query`.
<!-- {/rpc_macrosSummary} -->

<!-- {@sensorSummary} -->
The sensor plugins share its request/reply layout, cancellation rules, timestamps, and
browser fallbacks, so an app can switch sensors without relearning the contract. Apps
depend on the individual sensor crate; this crate is the common floor.
<!-- {/sensorSummary} -->

<!-- {@tableSummary} -->
It computes the model; the app renders rows with leptoskit components and keeps the same
behavior on web and native. It pairs with `leptoskit_virtual` for long lists.
<!-- {/tableSummary} -->

<!-- {@testingSummary} -->
It tests element trees without a device, using semantic finders, interactions, bounded
pumping, and diagnostic trees. The CLI can run the same journeys against a real native
app.
<!-- {/testingSummary} -->

<!-- {@testing_librarySummary} -->
It mounts through the web renderer and shares finders with `leptoskit_testing`, so a
team can test the browser build with the same vocabulary it uses for native widget
tests.
<!-- {/testing_librarySummary} -->

<!-- {@tuiSummary} -->
Every cell is 8×16 logical pixels, so Yoga layout, Tailwind spacing, and text
measurement land on the monospace grid. `leptoskit dev/build --platform tui` drives it,
and `examples/opencode` is a full coding-agent interface built with it.
<!-- {/tuiSummary} -->

<!-- {@uikitSummary} -->
It consumes the same Yoga mutation stream as every other backend. Custom Rust hosts
embed it through `UIKitHost`. Generated iOS apps use the smaller Swift renderer in
`leptoskit_bridge_ffi`.
<!-- {/uikitSummary} -->

<!-- {@useSummary} -->
Cross-platform reactive hooks and utilities built on `leptoskit_reactive` signals and
explicit host services, so the same hook code runs in browsers and inside native Wasm
guests without browser coupling.
<!-- {/useSummary} -->

<!-- {@virtualSummary} -->
It decides which items a viewport intersects so a long list only builds the visible
rows, on web and native alike. Infinite queries and tables use the same model.
<!-- {/virtualSummary} -->

<!-- {@wasmSummary} -->
This is what makes the shipped app a shell: the interface arrives as Wasm, renders
through the same renderer, and can be replaced without a store update. The generated
iOS, Android, macOS, Windows, and Linux hosts embed it.
<!-- {/wasmSummary} -->

<!-- {@watchSummary} -->
Watch apps are not phone apps with a smaller viewport. This crate models the surfaces
Wear OS and watchOS actually give you — interactive pages, tiles, glances, and
complications — and lets each one carry a leptoskit `Element` tree under a hard layout
budget. Phone file routes do not map onto these surfaces.
<!-- {/watchSummary} -->

<!-- {@watchosSummary} -->
Experimental watchOS backend for `leptoskit_watch` surfaces. Builds on every host as a
recording stub so guests and tests compile; the Swift files under `swift/` name the
`WatchKit` / `WidgetKit` entry points a real device host will bind later.
<!-- {/watchosSummary} -->

<!-- {@wearosSummary} -->
Experimental Wear OS backend for `leptoskit_watch` surfaces. Builds on every host as a
recording stub so guests and tests compile; the Kotlin files under `android/` name the
Wear OS services a real device host will bind later.
<!-- {/wearosSummary} -->

<!-- {@windowsSummary} -->
The backend owns its HWNDs on one UI thread and consumes the existing Yoga mutation
stream; it never embeds a browser or creates a second layout tree. The executable
includes the provided manifest for version 6 common controls and layered-window support.
<!-- {/windowsSummary} -->

<!-- {@yogaSummary} -->
`leptoskit_native` calls it for every commit; backends only apply the frames it returns.
It is also usable on its own when a Rust tool needs React Native-style layout or a CSS
grid implementation without a browser.
<!-- {/yogaSummary} -->

<!-- {@p_app_shortcutsSummary} -->
Add `{{ plugin_app_shortcuts.package.name }}` as a direct dependency and select the
`{{ plugin_app_shortcuts.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::AppShortcuts` rather than resolving the plugin on every call. The plugin
publishes a bounded static shortcut list to the OS launcher or dock; generated iOS,
Android, and macOS hosts call `noteLaunch` when the OS activates one. It never invents
icons or deep-link handlers.
<!-- {/p_app_shortcutsSummary} -->

<!-- {@p_badgeSummary} -->
Add `{{ plugin_badge.package.name }}` as a direct dependency and select the
`{{ plugin_badge.package.metadata.leptoskit.runtime.name }}` plugin in `native.plugins`;
supported generated hosts discover it from Cargo metadata. Generated Linux, Windows, and
terminal hosts automatically register it where it has a Rust implementation (`Sync`,
`Worker`, or `Async`); app-owned `Service` plugins still require explicit registration
in a custom host. Guests enable the `guest` feature and reuse `guest::Badge` rather than
resolving the plugin on every call. Browser pages without a native host call `web::set`
/ `web::clear` over the Badging API. Setting a count asks the OS or browser to show an
app-icon badge; it never proves the badge is visible under the user's focus or
notification settings.
<!-- {/p_badgeSummary} -->

<!-- {@p_deep_linkSummary} -->
Native hosts construct `DeepLinks` with the schemes and file types they claim, push OS
open-URL / open-file activations into it, and may expose it through the bridge. There is
no automatic `native.plugins` registration. Outbound HTTP(S)/mailto/tel/sms opening
remains `leptoskit_plugin_linking`. Packaging still has to declare the associations in
Info.plist, the Windows registry, or a `.desktop` file; this crate holds the runtime
queue and the association descriptors the host/packager use.
<!-- {/p_deep_linkSummary} -->

<!-- {@p_device_policySummary} -->
Add `{{ plugin_device_policy.package.name }}` as a direct dependency and select the
`{{ plugin_device_policy.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::DevicePolicy` rather than resolving the plugin on every call. Only Android
implements Device Admin / Device Policy Manager capabilities; every other platform
returns `Unavailable`. Status never prompts. Privileged actions require an active device
admin the user enabled, and wipe requires an explicit confirmation token.
<!-- {/p_device_policySummary} -->

<!-- {@p_home_widgetsSummary} -->
Add `{{ plugin_home_widgets.package.name }}` as a direct dependency and select the
`{{ plugin_home_widgets.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::HomeWidgets` rather than resolving the plugin on every call. An app describes a
widget once in Rust and declares it under `[[native.widgets]]`; the macOS, iOS, and
Android builds generate the `WidgetKit` extension or App Widget that draws it and passes
on its button presses.
<!-- {/p_home_widgetsSummary} -->

<!-- {@p_live_activitiesSummary} -->
Add `{{ plugin_live_activities.package.name }}` as a direct dependency and select the
`{{ plugin_live_activities.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::LiveActivities` rather than resolving the plugin on every call. Only iOS
implements `ActivityKit`; other platforms return `Unavailable`. Starting an activity
does not prove Lock Screen or Dynamic Island UI appeared: the app must ship a Widget
Extension that renders `LeptosKitLiveActivityAttributes`.
<!-- {/p_live_activitiesSummary} -->

<!-- {@p_live_photoSummary} -->
Add `{{ plugin_live_photo.package.name }}` as a direct dependency and select the
`{{ plugin_live_photo.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::LivePhoto` rather than resolving the plugin on every call. Create a session from
an app-owned Live Photo asset URI, bind it with `LivePhoto(session)`, then start or stop
playback. iOS and macOS use `PHLivePhotoView`; Android, Windows, Linux, HarmonyOS, and
the browser return `Unavailable`. Editing and export remain later scope.
<!-- {/p_live_photoSummary} -->



<!-- {@p_nfcSummary} -->
Add `{{ plugin_nfc.package.name }}` as a direct dependency and select the
`{{ plugin_nfc.package.metadata.leptoskit.runtime.name }}` plugin in `native.plugins`;
supported generated hosts discover it from Cargo metadata. Generated Linux, Windows, and
terminal hosts automatically register it where it has a Rust implementation (`Sync`,
`Worker`, or `Async`); app-owned `Service` plugins still require explicit registration
in a custom host. Guests enable the `guest` feature and reuse `guest::Nfc` rather than
resolving the plugin on every call. A successful read returns one bounded NDEF text or
URI record; it never writes tags or claims background tag delivery.
<!-- {/p_nfcSummary} -->

<!-- {@p_picture_in_pictureSummary} -->
Add `{{ plugin_picture_in_picture.package.name }}` as a direct dependency and select the
`{{ plugin_picture_in_picture.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; supported generated hosts discover it from Cargo metadata. Generated
Linux, Windows, and terminal hosts automatically register it where it has a Rust
implementation (`Sync`, `Worker`, or `Async`); app-owned `Service` plugins still require
explicit registration in a custom host. Guests enable the `guest` feature and reuse
`guest::PictureInPicture` rather than resolving the plugin on every call. Android can
enter activity picture-in-picture and, with `SYSTEM_ALERT_WINDOW`, hold a system overlay
window. iOS reports whether system picture-in-picture is supported but does not yet
enter it without an attached video player, and has no draw-over-apps overlay. Desktop
and the browser return `Unavailable`.
<!-- {/p_picture_in_pictureSummary} -->

<!-- {@p_power_monitorSummary} -->
Native hosts construct `PowerMonitor` and may expose it through the bridge. There is no
automatic `native.plugins` registration. The host pushes suspend/resume and related
lifecycle events from its event loop; idle-time queries work on Windows today and return
`Unavailable` elsewhere until a platform adapter lands. Mobile and browsers return
`Unavailable` for idle queries; the queue and snapshot codecs still compile everywhere.
<!-- {/p_power_monitorSummary} -->

<!-- {@p_updaterSummary} -->
Full native desktop auto-updater for macOS, Windows, and Linux, matching and extending Electron's `autoUpdater`, with automatic `native.plugins = ["updater"]` host registration from `[updater]` in `leptoskit.toml`:

- Built-in **LeptosKit Cloud** update feeds (`/_leptoskit/updates/...`) and configurable **self-hosted** update servers (`updater_router` / `lk updater serve`) or CDNs.
- User-prompted updates (`UpdateMode::Prompt`), **forced / mandatory background updates** (`UpdateMode::ForceBackground` or `mandatory: true`) that download, atomically replace, and restart at runtime, and `InstallOnQuit`.
- Per-OS signing policies (**signed required on macOS and Windows** via Ed25519 + `codesign` / Authenticode; **optional/configurable on Linux**).
- Constant-memory (64 KiB RAM) streaming downloads with HTTP `Range` resume and **`LKD2` binary delta patching**.
- Crash-safe atomic replacement, rollback tracking, and **automatic cleanup of old versions** (`RetentionPolicy` & `VersionStore::cleanup`).
<!-- {/p_updaterSummary} -->

<!-- {@serviceWorkerSummary} -->
Register a worker script, wait for control, exchange messages, open Cache Storage,
describe caching strategies, and manage Web Push subscriptions. Outside a browser every
call returns `Unavailable`.
<!-- {/serviceWorkerSummary} -->

<!-- {@platformSummary} -->
Contracts for platform extension crates: a versioned manifest, a capability matrix, and
scaffold file lists. In-tree and (later) out-of-tree shells implement these so the CLI
can grow destinations without baking every OS into `leptoskit_config`.
<!-- {/platformSummary} -->

<!-- {@harmonyosPlatformSummary} -->
HarmonyOS platform extension: ArkUI host templates and the capability manifest the CLI
and docs use for the experimental destination.
<!-- {/harmonyosPlatformSummary} -->

<!-- {@oculusPlatformSummary} -->
Experimental Meta Quest / Oculus foreign-headless platform extension: host stubs and
capability manifest. First-party Meta Quest packaging uses
`leptoskit build --platform quest` and `leptoskit publish quest`.
<!-- {/oculusPlatformSummary} -->

<!-- {@cloudSummary} -->
Shared types, deterministic source archive, price estimator, authorization matrix, and
control-plane backend for LeptosKit Cloud. Feature-free builds compile for
`wasm32-unknown-unknown`; the `server` feature provides typed RPC routes,
envelope-encrypted secrets, deployments, domains, managed Postgres records, metering,
and both Stripe and Solana Subscriptions billing.
<!-- {/cloudSummary} -->

<!-- {@cloudRuntimeSummary} -->
Desired-state `ReleaseSpec`, `Runtime` adapter trait, deterministic Kubernetes manifest
generator, and `kube` cluster adapter for LeptosKit Cloud environments: `gVisor`
sandboxing, default-deny `NetworkPolicy`, KEDA HTTP scale-to-zero, CPU autoscaling,
custom-domain TLS, bounded log reads, and environment status observation.
<!-- {/cloudRuntimeSummary} -->

<!-- {@cloudPlatformSummary} -->
Operator provisioning tool (`leptoskit-cloud-platform`) for LeptosKit Cloud clusters:
generates inspectable `OpenTofu` JSON, two-phase hardened k3s + `gVisor` node bootstrap
scripts, Kubernetes add-ons (`CloudNativePG`, KEDA, cert-manager, Traefik, Zot,
cloudflared, control plane, and workers), and orchestrates end-to-end installs via
`leptoskit-cloud-platform up`.
<!-- {/cloudPlatformSummary} -->

<!-- {@cloudWorkerSummary} -->
`LeptosKit` Cloud execution worker (`leptoskit-cloud-worker`) supporting the `build`
role (with the built-in `build-app` OCI builder and optional store publishing) and the
`cluster` role (Kubernetes rollouts, shared Postgres provisioning, periodic status and
runtime log reporting, and `--reconcile-on-start` recovery).
<!-- {/cloudWorkerSummary} -->

<!-- {@cloudAppSummary} -->
Production binary (`leptoskit-cloud-control`) and hydrated web console for `LeptosKit`
Cloud. Wraps `leptoskit_cloud`'s server routes, OAuth/OIDC device login, readiness
probes, database migrations, operator bootstrapping, and S3/Stripe/SMTP environment
validation.
<!-- {/cloudAppSummary} -->

<!-- {@traceSummary} -->
Portable trace format, compressed codec, text redaction, and replay outcome types for
deterministic record-and-replay of native Wasm guests. It has no platform code, so
hosts, replayers, CLI commands, and debugger front ends share one format.
<!-- {/traceSummary} -->

<!-- {@reviewSummary} -->
Guided reviews for leptoskit apps: the tour of a change, the room that the reviewer
and the agent share while they walk through it, and what changed on screen between the
version before the change and the one after it.
<!-- {/reviewSummary} -->

<!-- {@adminSummary} -->
Deployable admin web application for a leptoskit site covering product analytics,
messaging, infrastructure status, accounts, organizations, and interactive guides,
signed in through your site's `leptoskit_idp` with the `admin` role.
<!-- {/adminSummary} -->

<!-- {@adminPagesSummary} -->
Shared component trees for `leptoskit_admin` that render on the server from a typed
`Model` and hydrate in the browser as WebAssembly with no hand-written JavaScript.
<!-- {/adminPagesSummary} -->

<!-- {@analyticsSummary} -->
Product analytics for leptoskit apps. Feature-free builds stay lightweight with the
event client and batch wire format; enable `web` or `native` for client capture,
`derive` for `#[derive(Event)]`, `ops` for typed read queries, or `service` to run the
standalone analytics service process declared under `[services.analytics]`.
<!-- {/analyticsSummary} -->

<!-- {@analyticsMacrosSummary} -->
Procedural macro (`#[derive(Event)]`) powering typed product analytics events. Use it
through `leptoskit_analytics` with the `derive` feature enabled.
<!-- {/analyticsMacrosSummary} -->

<!-- {@animationSummary} -->
Declarative animations that execute on the platform compositor rather than inside the
Wasm guest: springs, timing curves, keyframes, layout transitions, and enter/exit
transitions driven by Core Animation on Apple platforms, the Android animation
framework, and CSS transitions/animations on the web.
<!-- {/animationSummary} -->

<!-- {@authUiSummary} -->
Drop-in cross-platform authentication and account management screens (`SignIn`,
`SecondStep`, `Account`, `Consent`) styled with Tailwind classes and rendered
identically across web, iOS, Android, macOS, Windows, and Linux.
<!-- {/authUiSummary} -->

<!-- {@canvistSummary} -->
Canvas-rendered rich text editor (`CanvistEditor` / `CanvistState`) backed by `canvist`
and compiled to WebAssembly with zero hand-written JavaScript. Load documents, subscribe
to changes, and export content directly from Rust.
<!-- {/canvistSummary} -->

<!-- {@cloudNotificationsSummary} -->
Multi-tenant hosted notifications hub (`leptoskit-cloud-notifications`) for LeptosKit
Cloud clusters. Serves `[services.notifications]` tenants from one cluster-level process
with isolated per-environment Postgres databases and push transport credentials.
<!-- {/cloudNotificationsSummary} -->

<!-- {@emailSummary} -->
Responsive, cross-client transactional HTML email components (`Html`, `Head`, `Preview`,
`Body`, `Container`, `Section`, `Row`, `Column`, `Heading`, `Text`, `Button`, `Link`,
`Img`, `Markdown`, `Badge`, `Callout`) with pixel-based Tailwind utilities and automatic
plain-text fallback rendering, and the emails most apps send (a sign-in code or link, a
welcome, an invitation, a security notice, a reminder, a receipt) laid out in a `Brand`
you describe once.
<!-- {/emailSummary} -->

<!-- {@gameSummary} -->
High-performance 3D and 2D game engine for leptoskit combining a safe-Rust Archetype
ECS, modular `GameApp` schedules, physics, and `wgpu` rendering in a desktop window or a
browser canvas with ordinary leptoskit builder components (`View`, `Text`, `Button`,
Tailwind) as HUDs and menus over the game world.
<!-- {/gameSummary} -->

<!-- {@gpuSummary} -->
Shared process-wide `wgpu` GPU substrate (`GpuHub::global`, `GpuDevice`, capability tier
probing, surface configuration, and device-lost recovery) shared across
`leptoskit_canvas`, `leptoskit_3d`, `leptoskit_rive`, and `leptoskit_game`.
<!-- {/gpuSummary} -->

<!-- {@mcpSummary} -->
First-class Model Context Protocol (MCP) server framework for leptoskit apps. Implements
MCP `2026-07-28` plus stateless legacy protocol compatibility over Streamable HTTP and
stdio, with cumulative `mcp::levels!`, single-source `Guide` instructions, stateless
MRTR confirmations, MCP Tasks, sandboxed `ui://` MCP Apps, opt-in Events, OAuth 2.1 via
`leptoskit_idp`, and scoped Personal Access Tokens.
<!-- {/mcpSummary} -->

<!-- {@mcpCodegenSummary} -->
Extensible AI provider plugin, marketplace, `.mcpb` desktop bundle, and local config
installer code generator driven from `leptoskit_mcp::McpManifest`. Ships 10 built-in
providers (Claude, Claude Desktop, `ChatGPT`, Gemini, Grok, Meta Muse, Cursor, VS Code,
Official MCP Registry, and generic README) plus custom TOML/Rust providers and CI drift
checking (`check_generated`).
<!-- {/mcpCodegenSummary} -->

<!-- {@mcpMacrosSummary} -->
Procedural macros (`#[mcp::tool]`, `#[mcp::hidden]`, `#[mcp::resource]`,
`#[mcp::prompt]`, `#[mcp::app]`, `#[mcp::event]`) for publishing typed RPC operations
and standalone handlers as MCP capabilities through `leptoskit_mcp` or `leptoskit::mcp`.
<!-- {/mcpMacrosSummary} -->

<!-- {@mcpUiSummary} -->
Drop-in cross-platform builder UI components for app MCP integrations: `ConnectAi`
(endpoint URL, copy action, extensible `ProviderCardRegistry`), `ConnectedAiApps`
(unified OAuth 2.1 + PAT grant management), `PersonalAccessTokens` (scoped PAT creation
and revocation), and `consent_access_levels` for downgradeable OAuth consent screens.
<!-- {/mcpUiSummary} -->

<!-- {@notificationsSummary} -->
Durable notifications service and client inbox for leptoskit apps. Send to explicit
users, topic subscribers, attribute-filtered audiences, or everyone; store one durable
inbox row per recipient in a dedicated database; and deliver push alerts over APNs, FCM,
and Web Push with background retries.
<!-- {/notificationsSummary} -->

<!-- {@horizonPlatformSummary} -->
Experimental Meta Horizon platform extension: Horizon Worlds TypeScript Custom UI
(`horizon/ui`) host templates, capability manifest, and offline web-bundle validation.
<!-- {/horizonPlatformSummary} -->

<!-- {@playgroundServerSummary} -->
Resource-bounded compilation backend for the `leptoskit.dev/play/` browser playground,
compiling fixed Cargo harnesses inside disposable containers.
<!-- {/playgroundServerSummary} -->

<!-- {@p_bleSummary} -->
Add `{{ plugin_ble.package.name }}` as a direct dependency and select the
`{{ plugin_ble.package.metadata.leptoskit.runtime.name }}` plugin in `native.plugins`;
supported generated hosts discover it from Cargo metadata. Provides Bluetooth Low Energy
GATT central scanning, characteristic subscriptions, and standard wearable sensor
decoders (heart rate, HRV/RR-intervals, `SpO2`, temperature, cadence, cycling power) on
iOS, watchOS, macOS, Android, Wear OS, and HarmonyOS.
<!-- {/p_bleSummary} -->

<!-- {@p_dev_clientSummary} -->
Add `{{ plugin_dev_client.package.name }}` as a direct dependency and select the
`{{ plugin_dev_client.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`. Connects a development phone to a local `leptoskit dev` session via
the run's scoped QR-code capability URL, on the local network or over `https`.
<!-- {/p_dev_clientSummary} -->

<!-- {@p_watch_syncSummary} -->
Add `{{ plugin_watch_sync.package.name }}` as a direct dependency and select the
`{{ plugin_watch_sync.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; guests enable the `guest` feature and reuse `guest::WatchSync`.
Provides bidirectional phone and watch companion messaging and durable transfers over
`WatchConnectivity`, Wear OS Data Layer, and Huawei Wear Engine.
<!-- {/p_watch_syncSummary} -->

<!-- {@p_wearableSummary} -->
Add `{{ plugin_wearable.package.name }}` as a direct dependency and select the
`{{ plugin_wearable.package.metadata.leptoskit.runtime.name }}` plugin in
`native.plugins`; guests enable the `guest` feature and reuse `guest::Wearable`.
Provides direct on-watch live and passive biometric sensors across Wear OS (Health
Services and Android `SensorManager`), watchOS (`HKWorkoutSession` and `CMPedometer`),
and HarmonyOS Wearable.
<!-- {/p_wearableSummary} -->

<!-- {@reactiveSummary} -->
Fine-grained push-pull reactive graph, field-level `Store`s, scoped async executor,
causal `Observer` graph hooks, automatic cycle and use-after-dispose forensics, and a
bounded zero-PII production `FlightRecorder`. Compiles to pure WebAssembly with zero
`web-sys`, `js-sys`, or `wasm-bindgen` imports by default and supports callable signal
reads on stable Rust.
<!-- {/reactiveSummary} -->

<!-- {@webSummary} -->
Fine-grained, zero-Tachys web runtime for leptoskit: direct keyed DOM renderer for
`leptoskit_native::Element` trees, fast single-buffer and async SSR with
`SuspenseContext` and `MetaContext`, single-pass hydration, partial-hydration islands,
lightweight HTML builders, direct Axum SSR routes, and zero-PII flight-recorder
breadcrumbs.
<!-- {/webSummary} -->

<!-- {@wireSummary} -->
Schema-aware, adaptive columnar binary wire format (`LKW v1`, media type
`application/vnd.leptoskit.wire.v1`) for Rust and multi-language RPCs. Works with plain
`serde::Serialize` / `Deserialize` types, transposes arrays of 4+ structs into compact
per-field columns with automatic codec selection, supports both self-describing and
fingerprint-cached schema modes, and decodes cleanly with zero-dependency TypeScript,
Python, Go, Dart, and Wasm decoders.
<!-- {/wireSummary} -->

<!-- {@solanaKitSummary} -->
Explicit leptoskit RPC transports and optional wallet controls for off-chain Solana Kit
clients. Interpreted Wasm guests use typed clients while the native host owns network
connections, signing sessions, and platform access; published in lockstep with
leptoskit.
<!-- {/solanaKitSummary} -->
