# Platform overview

A leptoskit app is one tree of components. The web renders it directly to the DOM through `leptoskit_web`; every other platform renders real native widgets laid out by leptoskit's layout engine.

| Platform                           | Drawn with                          | Build command                               | Components in a new app                                      |
| ---------------------------------- | ----------------------------------- | ------------------------------------------- | ------------------------------------------------------------ |
| [Web](web.md)                      | HTML and CSS, via `leptoskit_web`   | `leptoskit build --platform web`            | All                                                          |
| [Windows](windows-linux.md)        | Win32 common controls               | `leptoskit build --platform windows`        | All                                                          |
| [Linux](windows-linux.md)          | GTK 4 widgets                       | `leptoskit build --platform linux`          | All                                                          |
| [macOS](macos.md)                  | AppKit (`NSView`, `NSButton`, …)    | `leptoskit build --platform macos`          | All built-in controls (see below)                            |
| [iOS](ios.md)                      | UIKit (`UIView`, `UIButton`, …)     | `leptoskit build --platform ios`            | All built-in controls (see below)                            |
| [Android](android.md)              | Android views (`View`, `Button`, …) | `leptoskit build --platform android`        | All built-in controls (see below)                            |
| [HarmonyOS](harmonyos.md)          | ArkUI components                    | `leptoskit native build harmonyos`          | Eight, experimental                                          |
| [Wear OS](wearos.md)               | Watch surfaces (`leptoskit::watch`) | `leptoskit native prepare wearos`           | Experimental stubs (no APK yet)                              |
| [watchOS](watchos.md)              | Watch surfaces (`leptoskit::watch`) | `leptoskit native prepare watchos`          | Experimental stubs (no app yet)                              |
| [Meta Quest](quest.md)             | Android views, or OpenXR in 3D      | `leptoskit build --platform quest`          | Android's, in panel mode; experimental                       |
| [Meta Horizon](horizon.md)         | `horizon/ui` TypeScript or MHCP zip | `leptoskit native platform package horizon` | Six `horizon/ui` widgets or the full web build; experimental |
| [Terminal](tui.md)                 | Characters in the terminal's cells  | `leptoskit build --platform tui`            | All except `Rive`; `Scene3d` is a placeholder                |
| [Browser extensions](extension.md) | HTML and CSS, via `leptoskit_web`   | `leptoskit build --platform extension`      | All                                                          |

macOS and iOS apps build on a Mac, the Windows app on Windows, and the Linux app on Linux. `leptoskit native build` takes the same platforms plus simulator and architecture variants: `ios-simulator`, `android-x86_64` for x86-64 emulators, and `harmonyos-x86_64`. [Host projects](host-projects.md) lists the tools each platform needs.

## Pages in this section

- [Code reuse](code-reuse.md): what you write once, what you write per platform, and where the seams are.
- [Platform-specific features](platform-specific.md): detect the active platform, branch with `PlatformSwitch`, query capabilities, and opt into OS-specific features.
- [Web](web.md): server rendering, hydration, and serving.
- [Browser extensions](extension.md): popup, side panel, options, new tab, content scripts, and devtools panels for Chromium, Firefox, and Safari.
- [iOS](ios.md), [Android](android.md), [macOS](macos.md), and [Windows and Linux](windows-linux.md): each platform's build, run, and release steps.
- [Electron concepts](electron.md): mapping Electron desktop APIs (windows, trays, menus, shortcuts, deep links, auto-updater) to leptoskit.
- [HarmonyOS](harmonyos.md): the experimental target and its limits.
- [Meta Quest](quest.md) and [Meta Horizon extension](horizon.md): Quest headset builds, Meta Horizon Store publishing, Horizon Worlds `horizon/ui` templates, and MHCP offline web-zip packaging.
- [Watch UIs](watch.md), [Wear OS](wearos.md), and [watchOS](watchos.md): experimental watch surfaces.
- [Terminal](tui.md): the same screens in an interactive terminal, for long-lived apps.
- [Host projects](host-projects.md): the platform folders in your project, their requirements, and plugin registration.
- [Runtime plugins](plugins.md) and the [plugin support matrix](plugin-inventory.md): operating-system services such as the clipboard, location, and notifications.

## Where each platform stands

Web apps and browser extensions are in production. iOS, Android, macOS, Linux, Windows and the terminal are in development: nearly every control renders, with the gaps listed. The rest are experimental. Each platform's page and the [plugin support matrix](plugin-inventory.md) have the full per-feature breakdown.

### Production

Web apps and extensions you can ship today.

| Target                             | Key working capabilities                                                                                                          | Notable current gaps                                                                                                    |
| ---------------------------------- | --------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------- |
| [Web](web.md)                      | Full DOM, SSR, hydration, islands, transforms, animations, motion, `Scene3d` (WebGPU/WebGL2), Rive, `CanvistEditor`, Web Push     | No `exiting` / `layout_transition` animations; CSS shadows, gradients, and filters not in shared utility compiler       |
| [Browser extensions](extension.md) | Popup, side panel/sidebar, options, new tab, isolated Shadow DOM content scripts, devtools panel, `lk publish` for Chrome/FF/Edge | Safari omits side panel, new tab, and devtools panel (browser limits); Mac App Store Safari host still needs sandboxing |

### In development

Nearly every built-in control renders as the platform's own widget; the gaps are what's left before production.

| Target                      | Key working capabilities                                                                                                                                                                                                                                                                           | Notable current gaps                                                                                                                                                                     |
| --------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| [iOS & iPadOS](ios.md)      | All built-in controls, `on_key` and shortcuts from a connected keyboard, code push, custom fonts, transforms/animations, Metal `Scene3d`, Rive, passkeys/Sign in with Apple, Live Activities, home-screen and Lock Screen widgets                                                                  | `Checkbox`/`Radio` drawn via `UIButton`; narrower VoiceOver roles; per-edge borders & system italic upright; custom widgets empty until registered; gestures press-only                  |
| [Android](android.md)       | All built-in controls, `on_key` and shortcuts from a connected keyboard, code push, custom fonts, transforms/animations, italic & per-edge borders, OpenGL ES/Vulkan `Scene3d`, Rive, Credential Manager passkeys, foldables, home-screen widgets, Android 16+ Live Updates, intents, exact alarms | Narrower TalkBack roles; custom widgets empty until registered; generated host gestures press-only (backend arena supports full gestures); OAuth needs Chrome 137+ Auth Tab              |
| [macOS](macos.md)           | All built-in controls, `on_key` and shortcuts, code push (with in-app hot refresh), native auto-updater, custom fonts, transforms/animations, Metal `Scene3d`, Rive, passkeys, file drop, AppKit menu/tray/window APIs                                                                             | Per-edge borders & system italic upright; generated Swift host ships minimal Edit menu; gestures press-only                                                                              |
| [Linux](windows-linux.md)   | All built-in controls (GTK 4), `on_key` and shortcuts, code push (with in-app hot refresh), native auto-updater, custom fonts, italic & per-edge borders, Rust `Sync`/`Worker`/`Async` plugins, browser OAuth + Secret Service                                                                     | No animations/transforms, `Scene3d`, or passkeys; live regions need GTK 4.14+                                                                                                            |
| [Windows](windows-linux.md) | All built-in controls (Win32), `on_key` and shortcuts, code push (with in-app hot refresh), native auto-updater, custom fonts, shared Rust `Sync`/`Worker`/`Async` plugins (`http`, `sqlite`, `store`, `shell`, `updater`, `clipboard`, …)                                                         | `Switch` drawn as checkbox; non-antialiased rounded corners; variable fonts at one weight; font line-height only; no animations/transforms, `Scene3d`, or auto `web-auth`/`secure-store` |
| [Terminal](tui.md)          | All built-in controls except `Rive`, `on_key` / controlled focus, styled text runs, shared Rust plugins                                                                                                                                                                                            | User's terminal font only; `Image`/`Vector`/`Scene3d` draw placeholders; no RTL reordering                                                                                               |

### Experimental

Builds and runs, with fewer components or surfaces, and not yet tested on every device.

| Target                           | Key working capabilities                                                                                                      | Notable current gaps                                                                                                  |
| -------------------------------- | ----------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------- |
| [HarmonyOS](harmonyos.md)        | 8 core components via ArkUI + Node-API, italic & per-edge borders, sync Rust + ArkTS plugins (`posture`, `health`, wearables) | Other components error; no code push, dark mode, custom fonts, or worker/async Rust plugins; not yet run on device CI |
| [Meta Quest & Horizon](quest.md) | Quest APK + OpenXR immersive `Scene3d` + `lk publish quest`; Horizon Worlds `horizon/ui` templates + MHCP web-zip packaging   | Not yet verified on physical Quest hardware or in Horizon Worlds Desktop Editor; immersive mode renders 3D only       |
| [Wear OS & watchOS](watch.md)    | `WatchApp` / `WearableApp` surfaces (pages, tiles, glances, complications) with layout budgets, Gradle/Xcode build wiring     | No automated watch emulator/simulator CI, code push, or store watch-track upload automation                           |

### Shared by every platform

Every target builds on the same crates. The web and the server ship all of them today; a native target uses them as far as its row above allows.

- **Web and server:** A direct browser DOM renderer, async SSR, single-pass hydration, partial-hydration islands, `wasm-opt`, Axum server toolkit (`LeptoskitRoutes`, `ShellOptions`, `SsrOptions`, readiness, graceful shutdown), and service workers.
- **UI and components:** A shared flexbox and grid layout engine (`leptoskit_yoga`), built-in Tailwind compiler with `[theme]` CSS tokens and `[theme.fonts]`, full form primitives (`Form`, `TextInput`, `PasswordInput`, `Select`, `NumberInput`, `DatePicker`, `TimePicker`, `DateTimePicker`, `FileInput`, `ColorPicker`, `RichText`, `Link`), composable UI kit (`AlertDialog`, `Sheet`, `Tooltip`, `Callout`, `Accordion`, `Breadcrumb`, `Pagination`, `SegmentedControl`, `Avatar`, `Skeleton`, `EmptyState`, `StatCard`), toasts, tables, virtualized lists, and typed `l10n` translations.
- **Full stack and AI:** File routes, typed RPC (`LKW v1` binary wire + TypeScript/OpenAPI generation), cached queries, real-time live queries/channels/presence, SQLite/Postgres `leptoskit_db`, passkey/OAuth/OIDC sign-in, durable notifications + push (APNs/FCM/Web Push) + transactional email, product analytics, embedded admin console, app MCP servers (`leptoskit::mcp`), CLI developer MCP (`lk mcp`), `leptoskit_agent_ui`, trace flight recorder/replay, and LeptosKit Cloud / `lk infra` deploys.

[Cross-cutting notes](#cross-cutting-notes) below covers what applies across platforms: styling, native media, plugin storage, DevTools, Cloud and the server framework.

## Generated apps and backend crates

leptoskit draws native widgets in two places, and today they don't cover the same components.

<!-- {=generatedHostLimits} -->

Generated macOS, iOS, and Android apps use the Swift or Kotlin renderers in `leptoskit_bridge_ffi`. They support all built-in widget kinds, including layout, text, rich text, forms, inputs, pickers, controls, modals, popovers, scroll views, images, vectors, Rive, and media surfaces. Names, descriptions, roles, states, and live regions reach each platform's screen reader; a labelled `Vector` is an accessible image and `Rive` can be decorative. Generated Linux, Windows, and terminal apps use the full Rust backends and automatically register Rust runtime plugins (`Sync`, `Worker`, and `Async` flavours, including the desktop `updater` plugin when `[updater].enabled = true` on macOS, Windows, and Linux); app-owned `Service` plugins still require explicit registration in a custom host. Automatic code push update checks, staging, rollback, and old-version cleanup run across generated iOS, Android, macOS, Linux, and Windows hosts (supporting in-app hot refresh without restarting on desktop, plus `next-launch` and `force-restart` modes). Generated Linux, Windows, and terminal runners also support `[codepush.provenance]` verification, pinning the host provenance constants and enforcing `WasmHost::set_plugin_policy` from `[native].plugins` (with a host-owned verification bar provided by `leptoskit_gtk::verification` on Linux GTK 4).

<!-- {/generatedHostLimits} -->

Generated macOS, iOS, Android, Windows, Linux, terminal, and experimental HarmonyOS apps give the guest a cancellable timer through the reserved `leptoskit.timer` plugin. HarmonyOS schedules the next deadline on its UI thread. A host that has not enabled timers answers `Unavailable` instead of claiming a sleep completed.

Every native bundle and generated host build writes `capabilities.json`, a versioned host capability descriptor. It lists:

- the destination flavour (`ios`, `ios-simulator`, `android-x86_64`, `harmonyos`, …);
- the guest ABI and plugin bridge protocol;
- what the generated host can run (`host.plugin.rust.sync`, `host.plugin.rust.async`, `host.plugin.service`, the native plugin dispatchers, and code push);
- each granted plugin's state and options digest.

That descriptor is how a host answers for the timer above: `leptoskit.timer` appears only where the generated host actually registers it, and a host without it reports `Unavailable` rather than inheriting a neighbouring platform's guarantee. The same descriptor is embedded in the mobile host's `codepush.json`.

It is declared build support, not runtime proof: the device probes and widget suites below are separate evidence, and a descriptor never promises that a particular device passed them. `required-plugins`/`required-capabilities` fail the build when the descriptor cannot satisfy them; `optional-*` only warn. Watch and HarmonyOS destinations remain experimental, so their descriptors mark the platform and the specific plugin flavours they cannot run.

**The backend crates**, `leptoskit_appkit`, `leptoskit_uikit`, `leptoskit_android`, `leptoskit_gtk`, and `leptoskit_windows`, draw every built-in component. They are what the screenshots on this site, the [examples](../examples.md), and leptoskit's own widget tests use. You use them directly when you put a `NativeSurface` in your own native Rust app, for example with `UIKitHost` on iOS. Your screens are then compiled into the app rather than run as WebAssembly, so code push doesn't apply.

## What each platform doesn't do yet

The macOS backend crate is the reference. Compared with it:

| Platform     | Differences                                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| ------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| macOS        | The generated app draws the built-in controls. Keyboard and VoiceOver activation don't show a button's pressed style.                                                                                                                                                                                                                                                                                                                                                |
| iOS          | The generated app draws the built-in controls. iOS has no native checkbox or radio button, so `Checkbox` and `Radio` are drawn with `UIButton`, and VoiceOver has words for fewer roles than on macOS. It says expanded and collapsed from iOS 18. Keyboard and VoiceOver activation don't show a button's pressed style.                                                                                                                                            |
| Android      | The generated app draws the built-in controls. A `Custom` widget kind with no registered native implementation is an empty container. TalkBack has no word for some roles, such as a tab or a menu item, so they need an `aria_role_description`. Italic text and per-edge borders paint.                                                                                                                                                                            |
| Linux        | Live regions are announced where GTK is 4.14 or newer; leptoskit supports GTK 4.6 and newer. Italic text and per-edge borders paint through GTK.                                                                                                                                                                                                                                                                                                                     |
| Windows      | `Switch` is drawn as a checkbox. Rounded corners are cut with a window region, so their edges aren't smoothed, and borders stay rectangular inside them. Windows has no name for some ARIA roles, such as a landmark or an article; they read as a group. A `Vector` with no background takes clicks only where it has ink.                                                                                                                                          |
| HarmonyOS    | Only `View`, `Text`, `Button`, `TextInput`, `PasswordInput`, `ScrollView`, `Image`, and `Rive`; other components, including `Vector`, stop with an error. Italic text and per-edge borders paint through ArkUI the same way as on Android and GTK. No code push, dark mode, horizontal scrolling, public scroll events, native text measurement, or `active:` pressed styles. Host templates live in `leptoskit_platform_harmonyos`. See [HarmonyOS](harmonyos.md).  |
| Meta Horizon | Experimental extension (`leptoskit_platform_horizon`). Scaffolds TypeScript `horizon/ui` Custom UI host scripts (`View`, `Text`, `Button`, `Pressable`, `ScrollView`, `Image`) and packages offline MHCP web zips (`leptoskit native platform package horizon`). Horizon Worlds scripts are not compiled or uploaded by the CLI yet and have not been run in the Horizon Worlds Desktop Editor. See [Meta Horizon extension](horizon.md) and [Meta Quest](quest.md). |
| Wear OS      | Experimental. Watch apps use `leptoskit::watch` surfaces (pages, tiles, complications), not phone file routes. `leptoskit native build wearos` transforms the manifest and packages an APK from an app-owned Gradle host; live emulator CI, code push, and Play Wear track publishing remain open. See [Wear OS](wearos.md) and [Watch UIs](watch.md).                                                                                                               |
| watchOS      | Experimental. Watch apps use `leptoskit::watch` surfaces (pages, glances, complications), not phone file routes. `leptoskit native build watchos` generates `.leptoskit/watchos` inputs and invokes `xcodebuild -sdk watchos` on macOS; automated simulator CI, code push, and App Store Connect upload remain open. See [watchOS](watchos.md) and [Watch UIs](watch.md).                                                                                            |
| Terminal     | The font is the user's terminal font: sizes and weights draw as attributes and colours, not different metrics. `Image` and `Vector` draw a placeholder texture, `Rive` playback is unsupported, and right-to-left text is not reordered. See [Terminal](tui.md).                                                                                                                                                                                                     |

Some limits apply to every native platform:

- `Image` loads [`asset://` pictures](../guide/36-assets.md) bundled from your `assets/` folder and local files, not URLs. iOS also accepts `resource://` names and Android `android.resource://` URIs.
- [Rive](../guide/20-rive.md) supports vector scenes. Native text, images, layout, scripts, audio, view models, and some draw features are rejected. HarmonyOS uses an application-supplied reduced-motion preference and still needs device playback validation.
- An app's own [fonts](../guide/42-fonts.md) draw on iOS, Android, macOS, Linux, and Windows, where a variable font has a single weight; HarmonyOS, watchOS, and the terminal draw the system font.
- CSS shadows, gradients, filters, and native letter spacing aren't supported yet; transforms (`translate-*`, `scale-*`, `rotate-*`) run on the web, iOS, macOS, and Android, while Windows, Linux, the terminal, and HarmonyOS ignore them; and Windows draws text at the font's own line height. The [CSS coverage reference](../reference/css-coverage.md) lists what is supported.
- A link (`href`) is followed by the browser on the web. A native app opens a link to another site, an email address or a phone number outside itself once you turn on the `links` feature; see [links to other places](../guide/shared/overlays.md#link-to-another-site-or-a-file). Without it, a link is a plain pressable there.
- A scroll view's [`scroll_offset`](../guide/17-virtualized-lists.md#programmatic-scrolling) and a [`Reveal`](../guide/shared/controls.md#scroll-an-element-into-view) move it on the web and in the generated macOS, iOS, Android, Windows, Linux, and terminal apps. Windows, Linux, and the terminal jump where the others animate. HarmonyOS doesn't scroll from code yet.
- A [date or time field](../guide/shared/controls.md#ask-for-a-date-or-a-time) (`Keyboard::Date`, `Time`, or `DateTime`) is a picker only on the web. Every native platform and the terminal show a text field that takes the same ISO 8601 text, with the format as its placeholder, and none of them enforce `min` or `max`.
- The generated macOS, Windows, and Linux apps don't check for code push updates yet; only the iOS and Android apps do. Ship a new build to update a desktop app.

## How a native app is put together

```text
your app's screens, as
  WebAssembly, replaced over
  the air by code push
        │
        │ a tree of components
        ↓
the leptoskit renderer
  diffs the tree, lays it out
  with flexbox and grid
        │
        │ create, update, move,
        │ remove
        ↓
the platform backend
  AppKit, UIKit, Android views,
  GTK 4, Win32, or ArkUI
        │
        ↓
the platform's real widgets
```

Your screens run as WebAssembly inside a small interpreter that ships in the app. That is what lets [code push](../guide/05-code-push.md) replace them without an app store release: the interpreter, the renderer, and the widgets stay in the installed app, and only the WebAssembly changes. The interpreter is `wasmi`, which does not generate machine code at runtime. Distributing an interpreter or an interface update still requires compliance with the target store’s policies.

## Cross-cutting notes

- **Styling & CSS:** Shared utilities cover flexbox, CSS Grid, spacing, borders, colours, `var(--token)` theme variables, `[theme.fonts]` (on web, iOS, Android, and macOS), and transforms/animations (on web, iOS, Android, and macOS). CSS shadows, gradients, and filters are not in the shared compiler yet—see [CSS coverage](../reference/css-coverage.md).
- **Native images & media:** Native `Image` loads bundled [`asset://`](../guide/36-assets.md) files and local files (not remote URLs). `Video`, `Camera`, `Map`, and `LivePhoto` surfaces work on Apple/Android (and web for `Video`/`Camera`); Windows, Linux, and HarmonyOS return `Unavailable`.
- **Native plugins & storage budgets:** Filesystem, SQLite, and secure-store plugins enforce aggregate storage quotas alongside per-operation limits; see [storage and networking](plugin-inventory.md#storage-and-networking). Unwired mobile frameworks (StoreKit 2 / Play Billing, Apple/Google Pay, CallKit, VisionKit/ML Kit scanners, live App Attest / Play Integrity) require host-supplied native plugins today.
- **DevTools & overlays:** Web and generated macOS, iOS, and Android apps report live trees, element picking, and screenshots to [DevTools](../guide/26-devtools.md) and `lk mcp`; Windows, Linux, terminal, and HarmonyOS do not report yet. `Modal` and `Popover` work on every platform; `leptoskit_aria`'s `ComboBox` is made for the web, and the [accessible components guide](../guide/16-accessible-components.md#combobox) says how far it works elsewhere.
- **LeptosKit Cloud:** `lk cloud launch`, `lk deploy`, `lk cloud status`, `lk cloud logs`, `lk cloud estimate`, secrets, domains, usage, and the `lk mcp` cloud tools are wired end to end; live cluster acceptance runs, dedicated Postgres tiers (`s`/`m`/`l`), cluster-worker dump/restore, and automatic bucket provisioning remain open. See [LeptosKit Cloud](../guide/41-leptoskit-cloud.md).
- **Server framework:** Axum is the supported web server.
