# Browser Extensions

A leptoskit browser extension compiles your existing Rust routes into one Wasm client packaged for Chromium browsers (Chrome, Edge, Brave, Opera, Arc, Vivaldi), Firefox, and Safari.

## Supported surfaces

<!-- {=extensionSurfaces} -->

| Surface           | Entry point                   | Notes                                                           |
| ----------------- | ----------------------------- | --------------------------------------------------------------- |
| `popup`           | Toolbar icon click            | Bounded popover UI; renders with `leptoskit_web`                |
| `side_panel`      | Persistent browser side panel | Chrome Side Panel API / Firefox Sidebar Action                  |
| `options`         | Extension settings page       | Full-tab or embedded options UI                                 |
| `new_tab`         | New tab override              | Replaces browser new-tab page                                   |
| `content_scripts` | Injected into matched pages   | Runs inside an isolated Shadow DOM container                    |
| `background`      | Service worker / event page   | Handles alarms, messaging, and storage without a visible window |

<!-- {/extensionSurfaces} -->

Plus `[extension.devtools_page]` (`route` + `panel`) for a custom developer tools panel in Chromium browsers and Firefox (omitted automatically from Safari).

## Entry points & messaging

Enable `extension = ["csr", "leptoskit/extension"]` in your app crate and declare entry points once:

```rust
#[cfg(feature = "extension")]
leptoskit::extension::entry!(main: extension::main, background: extension::background);
```

- Guard your website's own `#[wasm_bindgen(start)]` with `#[cfg(all(feature = "web", not(feature = "extension")))]`.
- `main(surface)` receives `leptoskit::extension::Surface` and returns `impl Fn() -> Element + Send + Sync + 'static` (usually `Navigation::new(Route::parse(surface.route())...)`).
- `background(&worker)` registers handlers: `on_message`, `on_connect`, `on_installed`, `on_alarm`, `on_context_menu`, `on_command`, `on_tab_updated` (list matching events in `[extension.background].events`).
- **One-shot RPC:** `leptoskit::extension::runtime::send(&msg).await?` with serde request/reply types.
- **Streaming ports:** `leptoskit::extension::runtime::connect("channel")?` paired with `worker.on_connect(...)`.
- **Browser APIs:** `browser` (`BrowserSwitch`, `current()`, `info()`, `with_browser()` for tests), `storage` (`get`, `set`, `remove`, `clear`, `keys`, `get_bytes_in_use`, `on_changed`), `permissions` (`request`, `request_permissions`, `get_all`, `on_added`, `on_removed`), `tabs`, `windows`, `action`, `scripting`, `alarms`, `context_menus`, `commands`, `notifications`, `side_panel`, `offscreen` (Chromium only), `omnibox`, `native_messaging`, `devtools`. Missing browser APIs return `Error::Unavailable`.

## Content scripts (CSP-safe Shadow DOM)

Because major sites forbid compiling Wasm in page contexts, content script UIs run inside an extension frame mounted in a closed shadow root. Interact with the host page through `leptoskit::extension::page`:

- `connect()`, `info()`, `selection()`, `place(Placement::NearSelection { .. })`, `highlight(&quotes)`, `scroll_to(id)`, `close()`, `on_event`.
- **Best practice for store review:** Prefer `inject = "on_request"` with the `activeTab` permission (inject via `scripting::inject(tab, name)` on user action) rather than requesting broad host permissions at install.

## Build, develop & test

```bash
lk new my_app --extension                          # scaffold app with popup + background worker
lk build --platform extension [--release]          # writes .leptoskit/extension/{chromium,firefox,safari}/ + zips + firefox-source.zip
lk dev --platform extension                        # live reload in Chrome for Testing (--browser firefox for Firefox)
lk test extension                                  # automated surface, worker, and CSP content-script tests (--browser firefox)
```

- **Chrome for Testing:** Install `chrome@stable` and matching `chromedriver@stable` (`npx @puppeteer/browsers install ... --path ~/.cache/puppeteer`, or set `LEPTOSKIT_CHROME` / `LEPTOSKIT_CHROMEDRIVER`).
- **Firefox:** Install Firefox 138+ and `geckodriver` (or set `LEPTOSKIT_FIREFOX` / `LEPTOSKIT_GECKODRIVER`), include `"firefox"` in `[extension].browsers`, and set `[extension.firefox].id` + `data_collection`.
- **Safari:** Automatically embedded inside your macOS (`Contents/PlugIns/SafariExtension.appex`) and iOS (`SafariExtension` Xcode target) builds when `"safari"` is in `[extension].browsers`.
- **Code push rule:** Code push cannot be enabled when `"extension"` is in `app.platforms` (extension stores forbid remote code updates).
- **Independent origin verification (`leptoskit_extension::verify`):** Browser extensions can independently verify a live LeptosKit web origin's `/.well-known/leptoskit/*` artifacts against pinned Ed25519 keys via `verify_origin_evidence` and render an extension-owned status pill with `ExtensionVerificationBadge` (outside the page DOM).
- Explain every requested permission in `store/permissions.toml` for `lk publish`.
