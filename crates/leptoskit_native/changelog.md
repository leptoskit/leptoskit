# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.6.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.6.0) (2027-01-02)

### Features

#### Add CMS runtime crate and anti-flash DelayedLoading

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1921](https://github.com/leptoskit/leptoskit/pull/1921)

Adds `LoadingState` and `DelayedLoading` (pure `@starting-style` + `delay-*` anti-flash loading wrapper, default `200 ms`) beside `Skeleton` in `leptoskit_native::components`.

Adds the workspace `leptoskit_cms` and `leptoskit_cms_macros` crates (`#[derive(Slots)]`, `#[derive(Document)]`, `#[derive(Collection)]`, instant-first L0/L1/L2 `CmsClient` with LKW v1 + LZ4 persistent snapshots, singleflight coalescing, strict `LiveOnly` zero-stale enforcement, Canvist-compatible `RichTextView`, editorial review gates, rollback, redirects, and site feeds).

#### A game's frame costs what moves, not what is there

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

A level can hold tens of thousands of still things. Before, a game worked out every one of them again in every frame: where it is, whether it changed, and how to draw it. Now it does so once, and after that a frame only finds out which of them the camera sees, and which of them cast a shadow in it. You don't have to change or mark anything.

- Moving parents still move their children, and what glides between two steps still glides. The picture is the same.
- When nothing has changed and the camera stands still, the last frame's draws are used again.
- 3D scenes with ink lines, relief print, or the soft shadow under each model are drawn as before. In those, how a model looks depends on how large it is in the view. Shadow maps are fine.

The interface over a window's game is built in every frame. Wrap what seldom changes in `Element::memo`, and it is left alone until a value it shows changes:

```rust
.hud(|world| {
	let coins = world.get::<Purse>().map_or(0, |purse| purse.coins);
	Element::memo(coins, || Text(format!("{coins} coins")).class("text-white"))
})
```

`NativeSurface::set_root_with` and `try_set_root_with` do the same for a host of your own: they take a function that builds the tree, and keep its memoized parts.

With several `DirectionalLight3d` in the world, the sun is now the one whose `Entity` compares lowest, as with cameras. Before, it could change when entities gained or lost components.

A host that skips memoized elements could lose the label of a repeated row when two siblings had the same key. The second is now built afresh, as `Element::key` says.

### Fixes

- **Keep what a remembered value is made from.** A `Memo`, a signal or an effect created inside the closure of `remember` or `remember_keyed` now lives exactly as long as the remembered value. In the browser it was disposed the next time the screen was built, so an app that kept the handle stopped with a use-after-dispose error. In a native app it was never disposed, and an effect kept running after its screen was gone. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1830](https://github.com/leptoskit/leptoskit/pull/1830)

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-27)

### Features

- **TalkBack says "Link" and "Tab".** Android has no word for a link or a tab, so in generated apps TalkBack called both a button. It now says "Link" and "Tab", or the app's own words: `ComponentLabels` has a `link` and a `tab` for `provide_component_labels`. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1637](https://github.com/leptoskit/leptoskit/pull/1637)

#### Tell TalkBack about roles and states

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1569](https://github.com/leptoskit/leptoskit/pull/1569)

In a generated Android app, TalkBack now hears each element's role, its place in a list, and whether it is checked, pressed, selected, expanded, required, invalid, or read-only. A person can expand and collapse a control with TalkBack's own actions. Dialogs announce themselves by name, and a named link or picture reads as one item.

Apps built on the `leptoskit_android` backend get the same. Before, that backend ignored every role, state, and live region, and swapped the expand and collapse actions.

`Status` and `Alert` announce their changes in generated apps without `aria_live`. HarmonyOS reads an element's description and value text, and a named link or picture as one item.

#### Fit text, switches and corners to their boxes

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1533](https://github.com/leptoskit/leptoskit/pull/1533)

- **Padding on text:** padding and borders set directly on a `Text`, `TextInput`, `PasswordInput`, `NumberInput` or `TextArea` now move the text in from the edges on iOS, Android and macOS. Before, the box grew but the text stayed at its edge. `NativeSurface` passes the space to backends as the new `content_insets` property. Padding given as a percentage still takes its space in layout but does not move the text.
- **Cut-off text on iOS:** text no longer loses its top or bottom after a screen change. A reused label kept the line height of the text it showed before.
- **Switches on iOS:** generated apps scale a `Switch` to the space layout gives it, as `leptoskit_uikit` does, so the wider iOS 26 switch no longer runs past its row.
- **`rounded-full` on macOS:** generated apps limit a corner radius to half the view's shorter side. Before, a larger radius made the view disappear.
- **Text fields on macOS:** a field taller than its text centres the text and the placeholder.
- **Placeholders:** on iOS and macOS a placeholder is a faded version of the field's own text colour, so it stays readable on dark fields.
- **Pressables and VoiceOver:** generated iOS apps left every `Pressable` out of VoiceOver. It is now one button named by its label, on iOS and macOS, unless the app hides it with `aria_hidden`. One that the app stops hiding comes back, and `leptoskit_uikit` no longer shows VoiceOver a hidden one.
- **The `switch` role:** a `Pressable` with this role is reported as the system's own switch, on or off, on iOS and macOS. Before, iOS and generated Mac apps ignored the role, and `leptoskit_appkit` reported a group.
- **Popovers on macOS:** a popover opened again while it was still fading out now stays open.

#### Going back leads to the link that was opened

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1754](https://github.com/leptoskit/leptoskit/pull/1754)

In a native app, going back moved a screen reader's cursor to the heading of the screen, and someone in a long list had to find their place again. It now moves to the link they had followed, or to the heading when the link is gone. Links in a `For` are built later, and there it is still the heading.

`Arrival::lead_to` is new, for an app with a router of its own.

#### The caret stays at the text being typed

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1595](https://github.com/leptoskit/leptoskit/pull/1595)

When your app replaces the text of a field someone is typing in, the caret now stays before the same text as it was. A field that groups the digits of a number keeps the caret at the digit just typed, and picking a suggestion puts it behind the suggestion. On Linux, Windows and in the terminal, and in a Rust app that hosts `leptoskit_android` itself, the caret kept its old distance from the start: typing 12345 into a field that shows 12,345 gave 12,354. On the web it jumped to the end, also when the person was correcting a letter in the middle. Generated iOS and Android apps already did this.

A backend of your own can use the same rule: `leptoskit_native::caret_in_new_text`.

#### A `ComboBox` says its suggestions

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1635](https://github.com/leptoskit/leptoskit/pull/1635)

The list of a `ComboBox` opens while focus stays in the field, so screen reader users did not learn that it was there. They now hear how many options it shows, "Suggestions: 3", or that nothing matches. On iOS, Android, macOS, Windows and Linux they also hear each option the arrow keys move to, which only browsers said, and whether it can be picked.

`ComponentLabels` holds these words as `suggestions`, `no_matches`, `loading` and `unavailable`, so an app translates them once. `empty_text` and `loading_text` still set them for a single `ComboBox`. The new `component_labels()` returns the words in force, for component libraries that have built-in words of their own.

#### Translate the words built into components

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1608](https://github.com/leptoskit/leptoskit/pull/1608)

`Pagination`, `Sheet`, `Breadcrumb` and toasts say a few words of their own: "Previous", "Next", "Close", and names for screen readers such as "Dismiss notification". An app can now give them in its own language, once, where it starts:

```rust
provide_component_labels(move || ComponentLabels {
	previous: l10n.previous().to_owned(),
	next: l10n.next().to_owned(),
	..ComponentLabels::default()
});
```

They stay English in an app that provides none.

#### Add DirectHost direct-native runtime and iOS AOT support

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1486](https://github.com/leptoskit/leptoskit/pull/1486)

- Add `leptoskit_native::DirectHost` (re-exported from `leptoskit::native` and `leptoskit::prelude`) to render portable Rust views directly onto `NativeSurface` without linking `wasmi`, `wasmtime`, or the Wasm wire ABI. Supports reactive signals, bindings, `For`/`Show` regions, `remember` screen state, `direct::viewport()`/`direct::unchanged()`, and `Element::memo` subtree skipping.
- Skip Wasm guest compilation and `app.wasm`/`app.cwasm` bundling in `leptoskit native build` for Linux, Windows, and TUI desktop runners that mount through `DirectHost`.
- Export `leptoskit::wasm` when `leptoskit/compiled-only` is enabled, and configure Wasmtime explicit bounds checks (`signals_based_traps(false)`, zero guard reservation) for `aarch64-apple-ios` and `aarch64-apple-ios-sim` via `leptoskit_wasm::precompile_ios`.
- Add the `screen-direct.*` native benchmark suite to `leptoskit_bench` to compare direct-native execution alongside `wasmi` and `wasmtime` across all native targets (including iOS).

#### Lay out right-to-left languages from the root

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1564](https://github.com/leptoskit/leptoskit/pull/1564)

Set the direction once, on the outermost element, and everything inside follows: `View().direction(l10n.locale().direction())`. Before, an Arabic or Hebrew screen had to set `Direction::Rtl` on every element. `Locale::direction` says which way a language runs.

Tailwind's logical utilities work on every platform: `ms-*`, `me-*`, `ps-*`, `pe-*`, `start-*`, `end-*`, `border-s`, `border-e`, and `rounded-s`, `-e`, `-ss`, `-se`, `-es`, `-ee`. The `ltr:` and `rtl:` variants apply a class in one direction only.

On the web, an element that sets its direction gets the HTML `dir` attribute instead of the CSS `direction` property.

`Direction` is in the prelude, and has a third value, `Inherit`, and it is the default. A `match` over it needs one more arm; `Direction::is_rtl` is usually shorter.

#### Say which language a screen is in

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1634](https://github.com/leptoskit/leptoskit/pull/1634)

`Element::language` names the language of an element and everything inside it, so a screen reader speaks Arabic with an Arabic voice instead of an English one. Set it on the outermost element, beside the direction:

```rust
View().language(l10n.locale()).direction(l10n.locale().direction())
```

On the web it is HTML's `lang` attribute, and the outermost element's is also the `lang` of a server-rendered page. VoiceOver and TalkBack get it in generated iOS and Android apps. Words in another language can name their own.

#### Keep typed text in fields without a value

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1581](https://github.com/leptoskit/leptoskit/pull/1581)

A text field that you give no `value` now keeps what the person types on every platform. Before, it lost each letter on the web, in the terminal, and on Linux and Windows as soon as the app redrew the screen, for example to show how many letters were typed. Generated iOS, Android, and macOS apps lost the text when anything else about the field changed.

A field with a `value` works as before: it goes back to the value you render. When you take the value away, the field empties once and then belongs to the person typing in it.

`NumberInput` now takes typed numbers in the terminal, where only the Up and Down keys worked, and it shows its value and reports changes on Windows, where it did neither. `NativeKind::is_text_field` tells a backend which kinds a person types into.

On HarmonyOS, submitting a field without a `value` now sends the text in it instead of nothing.

Backends can ask `NativeProps::field_text` and `NativeProps::field_text_after` what to write into a field.

- **Generated apps know how far a page is scrolled.** In a generated app, layout took every scroll view to be at its start. A `Menu`, a `ComboBox` list or a `Tooltip` on a scrolled page opened too low on Android, `reveal` could scroll a page that already showed the element, and a sideways scroll view in a right-to-left app reported its offset from the wrong end. `NativeSurface::note_scroll` now takes what the platform reports. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1624](https://github.com/leptoskit/leptoskit/pull/1624)

#### Half-ticked checkboxes on every platform

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1630](https://github.com/leptoskit/leptoskit/pull/1630)

`Checkbox(false).indeterminate(true)` stands for several other boxes of which some are ticked. Only the web and Linux showed it. Now every platform does, and its screen reader says that the box is mixed. A press proposes the opposite of the box's own value, as on the web.

VoiceOver on iOS also says it in the user's language for a control you drew yourself with `aria_checked` or `aria_pressed`, where it read the English word "mixed".

TalkBack has no word of its own for such a box and called it "not checked". It now says "Partially checked", or what the app puts in the new `partially_checked` of `ComponentLabels`.

#### Keyboard shortcuts and `on_key` on Linux and Windows

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1592](https://github.com/leptoskit/leptoskit/pull/1592)

Linux and Windows apps now hear the keyboard. `on_key` gets each key press before the focused control acts on it, and `use_shortcut` runs wherever focus is, as on the web. The arrow keys work in `Tabs`, `RadioGroup` and `Menu`, and the arrow keys, Enter and Escape work in a `ComboBox` on Linux.

Shortcuts also run in terminal apps, where `Shortcut::primary` means Ctrl on every computer, and `F1` to `F12` reach `on_key` there.

A new app has this from the start. An app made with an earlier version keeps its own `linux/src/main.rs` and `windows/src/main.rs`: compare them with a newly generated app and add the `set_key_listener` call. An app that hosts `GtkBackend` or `WindowsBackend` itself does the same:

```rust
backend.set_key_listener(move |node, key| {
	surface.dispatch_event(node, &NativeEvent::Key(key.clone()))
});
```

On Linux, a menu that was opened a second time closed again at once. It now stays open.

A recorded trace no longer shows the letters a person typed when it is set to hide text.

#### Linux apps show Select and ColorPicker

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1619](https://github.com/leptoskit/leptoskit/pull/1619)

A `Select` and a `ColorPicker` were blank on Linux. A `Select` is now a GTK drop-down: it shows its placeholder until the app has a value, names its groups, greys out options that are off, and tells the app only what a person chooses. A `ColorPicker` is GTK's colour button and reports `#rrggbb`. A screen reader says the name of either and what it shows.

`NativeProps::select_rows` gives other native backends the same list, one `SelectRow` for each line. A `Select` now also carries its padding in `content_insets`, as text fields do.

- **Style disabled controls with `disabled:` classes.** `disabled:opacity-50` and any other utility now apply to a control that is disabled, and to what is inside it, in the browser and in native apps. Until now an app had to choose the look in Rust, or write CSS that native apps never read, so a disabled button of the app's own drawing looked ready to press on a phone. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1558](https://github.com/leptoskit/leptoskit/pull/1558)
- **Screen readers call a link a link on every platform.** A `Link`, a `Pressable` with an `href` and a router link were read as buttons by screen readers on phones and desktops. They now read as links, as they already did in the browser. The items of a navigator's tab bar and drawer are router links, so they read as links too. An element with a role of its own keeps it. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1614](https://github.com/leptoskit/leptoskit/pull/1614)

#### Native apps say which screen you came to

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1649](https://github.com/leptoskit/leptoskit/pull/1649)

Going to another screen, or back, said nothing to someone who doesn't see it. Now the new screen's level 1 heading is where a screen reader goes. On iOS and Android, VoiceOver and TalkBack move to it. On macOS, Windows and Linux the screen reader says it, and in a terminal the cursor waits on it. A press on a tab leaves the screen reader on the tab, as in a phone's own tab bars.

`Element::focus_on` does the same for any `Text` on a computer, where it did nothing before. A router of your own can provide `leptoskit_native::Arrival` as context for the same effect.

- **Hear focus come and go with `on_focus` and `on_blur`.** `on_focus` runs when focus comes to an element or to one inside it, and `on_blur` when it leaves. Both take a closure, like `on_press`, so a field can check what was typed once the person is done with it. Before, this took `.on(NativeEventSlot::Blur, ..)` and an `EventOutcome`, which still work. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1597](https://github.com/leptoskit/leptoskit/pull/1597)

#### One rule for what screen readers announce

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1660](https://github.com/leptoskit/leptoskit/pull/1660)

A polite live region, such as `Status`, no longer reads itself out on iOS and macOS just because its screen opens. It speaks when its text changes, as it already did on Linux and the web. To announce something new, keep the region on the screen and change its text.

An `Alert` is announced as soon as it appears. In apps that use `leptoskit_appkit` or `leptoskit_windows`, which includes generated Windows apps, it was silent until its text changed.

#### Each page keeps its own remembered state

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1747](https://github.com/leptoskit/leptoskit/pull/1747)

A component that calls `remember` and is used on two pages carried its value from one page to the next: text typed into a search box on one page showed up in the box on another, and an open menu stayed open. Generated routes now keep a value for each page, and a layout keeps its own as before. Run `leptoskit routes` once to update `routes.rs`.

An app that writes its `Render` by hand can wrap each page in the new `remember::within`.

#### Tooltips, hover styles and right-clicks in desktop windows

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1533](https://github.com/leptoskit/leptoskit/pull/1533)

- `Element::tooltip("Rename")` shows the platform's own tooltip: `title` in a browser, and the system tooltip in macOS, Windows, and Linux windows.
- `hover:` classes now apply in macOS, Windows, and Linux windows, as they do on the web. The window restyles the element itself, so moving the pointer never runs the app. `NativeSurface::hover` and `NativeSurface::hovered` do the same for a custom host.
- `Element::on_hover` and `Element::on_context_menu` report from macOS, Windows, and Linux windows, which ignored them before. On Windows the menu key reports as well, and on a Mac so does a Control-click.
- `DirectHost` now applies `active:` and `hover:` classes too, and `WidgetTester` has `hover` and `leave`.
- Only elements that use one of these are tracked (`RareProps::tracks_hover`, `tracks_context_menu`, and `tooltip`), and phones and watches are never sent them.

#### Scroll an open popover with its anchor

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1698](https://github.com/leptoskit/leptoskit/pull/1698)

On Linux, on Windows and in the terminal an open `Popover` or `Tooltip` stayed where it was when the page behind it scrolled, so a menu ended up beside something else. It now moves with the element it hangs from, as it already did on macOS, iOS and Android.

A backend whose platform doesn't move popovers itself says so with `NativeBackend::popovers_stay_put`, and a host that owns a `NativeSurface` calls `NativeSurface::follow_scroll` after a scroll. Apps don't need to change anything.

#### `remember` keeps its value inside `Show` and `For`

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1593](https://github.com/leptoskit/leptoskit/pull/1593)

A value remembered inside `Show`, `For`, `Suspense` or `ErrorBoundary` started over each time that part of the screen updated on its own, and in the browser each time the screen was rebuilt. A press inside a `Show` that counted, opened something or moved focus could lose its effect at once. Such a part now keeps what was remembered inside it, until it stops asking for it.

This also covers what is built on `remember`: a `FocusRequest`, a `RevealRequest`, `use_shortcut`, and the `Tabs`, `RadioGroup`, `Menu` and `ComboBox` of `leptoskit_aria`.

In a `For`, a remembered value now follows its row when rows move, as `remember_keyed` does. Before, it stayed at its position.

#### Mirror controls, grids, and sideways scrolling

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1567](https://github.com/leptoskit/leptoskit/pull/1567)

In a right-to-left language, sliders and progress bars fill from the right on every platform, the web's `Switch` turns on towards the left, and the left arrow key raises a slider. Grids place their columns from the right on native platforms, as they do in a browser.

A sideways `ScrollView` starts at its right end and reaches everything in it. Its `scroll_offset` and its scroll events count from there too, so a sideways `VirtualList`, `DynamicVirtualList`, or `VirtualGrid` works in either direction without changes.

Generated Android apps declare `android:supportsRtl="true"`, without which Android ignores an app's direction. Set it to `false` in your own manifest to opt out. HarmonyOS apps align and shape right-to-left text.

The terminal now scrolls to a `ScrollView`'s `scroll_offset` and to a revealed element, and so do apps built on the `leptoskit_android` backend.

#### Build-time static Tailwind CSS and slimmer Wasm bundles

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1485](https://github.com/leptoskit/leptoskit/pull/1485)

- Extract static Tailwind utilities at build time into `pkg/leptoskit-tailwind.css` for release web and browser extension builds, stripping the runtime Tailwind parser, palette tables, and CSS emitter from the `.wasm` binary while automatically falling back when dynamic class parsing (`try_class`, `Tailwind::parse`, `leptoskit_agent_ui`, `leptoskit_auth_ui`) is used.
- Target-gate `leptoskit_yoga`'s layout solver, `leptoskit_native`'s `NativeSurface` / gesture arena, and `leptoskit`'s `config` / `plugin` crates off `wasm32` targets, and parse SSR hydration payloads without pulling `serde_json` into browser clients.
- Gate `--emit-relocs` on actual `#[lazy]` / `wasm_split` usage, make `schemars` optional behind `server` in scaffolded `shared` crates, and count `pkg/*.css` honestly in `BundleReport` and `size_bench.ts`.

#### Follow the text size people set on their device

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1582](https://github.com/leptoskit/leptoskit/pull/1582)

Text in an iOS, Windows, or Linux app now grows with the text size the person chose in their device's settings, as it already did in a generated Android app. The app measures the larger text and lays the screen out again, also when the setting changes while it runs.

A new iOS, Windows, or Linux app does this by itself, and so does an existing iOS app after its next build. In an existing Windows or Linux app, add a line to your host program before it calls `start`:

```rust
// linux/src/main.rs
if let Some(settings) = gtk::Settings::default() {
	host.set_text_scale(leptoskit::gtk::text_scale(&settings));
}

// windows/src/main.rs
app.set_text_scale(WindowsWindow::text_scale());
```

To follow a change while the app runs, call it again from `connect_gtk_xft_dpi_notify` on Linux, or when `WindowsWindow::take_settings_change` returns true on Windows.

`NativeSurface`, `WasmHost`, and `DirectHost` have `set_text_scale`, and `leptoskit_gtk::text_scale`, `WindowsWindow::text_scale`, `AndroidBackend::text_scale`, and `leptoskit_uikit::text_scale` read the setting. `UIKitHost` follows it by itself. `WidgetTester::set_text_scale(2.0)` shows a test what someone with text twice as large sees.

- **Return a plain string from a text closure.** `Text(move || if on.get() { "On" } else { "Off" })` and `Text(move || l10n.app_title())` compile. A closure given to `Text`, `Heading`, `Status`, and the other text components can now return a `&'static str`, or anything else that becomes a `String`, without `.to_owned()`. A closure that ends in `.into()`, `.parse()`, or `.collect()` has to name its type, since `String` is no longer the only choice. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1574](https://github.com/leptoskit/leptoskit/pull/1574)

#### Run toasts in web and native apps

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1702](https://github.com/leptoskit/leptoskit/pull/1702)

A `Toaster` moved on with `poll`, which takes an `Instant`. Web apps and generated native apps run as Wasm, where `Instant::now` panics, so no toast could open or leave there by itself.

`Toaster::poll_at` takes the time on any clock as a `Duration`, for example `Duration::from_millis(leptoskit::query::now_ms())`. It returns how long to wait until the next call, so an app sleeps instead of asking again and again. `pause_at` does the same for `pause`. `poll` stays for hosts that have an `Instant`, and returns the wait too.

[Toasts](https://leptoskit.dev/docs/guide/33-toasts.html) shows a screen that runs them.

#### `sr-only` leaves words to screen readers

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1627](https://github.com/leptoskit/leptoskit/pull/1627)

The class `sr-only` takes an element out of sight and out of the layout, and screen readers still get it, on every platform. `not-sr-only` shows it again, as in `sr-only md:not-sr-only`. Both were refused as unknown classes.

`ToastViewport` uses it for the words it has screen readers announce. They used to show as plain text in the corner of the screen, beside the toast itself.

### Fixes

- **Say "Loading" in the app's language.** Screen readers call an `ActivityIndicator` without a label, and a `LinearProgressIndicator` without a fraction, by the `loading` word an app gives with `provide_component_labels`. They said the English "Loading" in every language. In apps that host `leptoskit_uikit`, a progress bar keeps the `aria_value_text` its app gives it. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1665](https://github.com/leptoskit/leptoskit/pull/1665)

#### Shrink Element, NativeProps, WireNode, and VNode layouts

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1483](https://github.com/leptoskit/leptoskit/pull/1483)

- Expose `leptoskit_yoga::Style::DEFAULT` and introduce `leptoskit_native::LayoutStyle` (`Option<Box<Style>>`, 1 word) for `Element.style` and `WireNode.style`, eliminating ~256 bytes of inline default-style traffic on every declarative node and making default checks/equality O(1).
- Move 9 cold/large fields (`source`, `accessibility_label`, `aria`, `id`, `border_width`, `border_color`, `opacity`, `line_height`, `font_family`) from `NativeProps` into `RareProps` (still accessible by name via `Deref`/`DerefMut` and serialized identically on the wire), preserving `LogBudget`'s O(1) fast path for ARIA rows.
- Box cold `Element` interactive metadata (`handlers`, `gesture`, `bindings`, `region`) into `ElementExtras` and simplify `Element::owns_nothing`, cutting `Element` by ~3.6× on 64-bit (~4.2× on `wasm32`) and cutting Wasmtime AOT guest instruction counts by ~50% and `native.build-1000` by 67% (3× faster).
- Box `VNode::Island(Box<VIsland>)` in `leptoskit_web` (cutting `VNode` from 112 B to 32 B on 64-bit), outline generic UI kit builders in `components/kit.rs`, and add unit tests locking in `Element`, `NativeProps`, `LayoutStyle`, and `VNode` size bounds.

- **Say where `FileInput` works.** The documentation said that `FileInput` opens a document picker in desktop and mobile apps. It draws nothing there. It now says so, and names `leptoskit_plugin_document_picker`, which opens the system's picker in iOS, Android, and macOS apps. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1743](https://github.com/leptoskit/leptoskit/pull/1743)

#### Name the right focus variant

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1734](https://github.com/leptoskit/leptoskit/pull/1734)

`focus:bg-sky-100` stops an app, because the variant is `focus-visible:`. The error says so now, and the guide and the agent skill list the variant and say which platforms use it.

The skill also said that native apps ignore `hover:`. macOS, Windows and Linux windows show it.

#### Leave room for scroll bars on a Mac with a mouse

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1713](https://github.com/leptoskit/leptoskit/pull/1713)

With a mouse, or with "Show scroll bars: Always" in System Settings, macOS puts a bar beside the content instead of over it. A page was laid out as if the bar weren't there, so it covered the right edge, and a second bar came up below for what was hidden. Generated Mac apps also showed empty bars around everything that could scroll.

The layout now leaves the bar's width free while there is more content than fits, as a browser does. A generated app follows the setting while it runs, such as when a mouse is plugged in. A bar without anything to scroll is hidden.

`HeadlessBackend::set_scroll_bar_width`, `NativeSurface::scroll_bars_changed` and `lk_app_set_scroll_bar_width` are new, for hosts that draw the widgets themselves.

#### Keep screens with hundreds of lists fast

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1579](https://github.com/leptoskit/leptoskit/pull/1579)

When many lists, conditions, or labels follow one signal, updating them now takes time in proportion to how many there are. Each of them used to look through all the others, so a press that changed a dashboard of 256 widgets took over a second, and then stopped the app because it ran out of its instruction budget. The same press now takes a sixth of the time, and one on 1,024 widgets a seventeenth.

`leptoskit_reactive::graph::SourceSet` keeps the sources of a custom subscriber, each once.

- **Let a list's row ask for a render while it is built.** A component or a row of a `For` that called `guest::render`, `guest::flush` or `guest::poll` while it was built stopped a native app. The runtime was still changing the tree the call wanted to read. The call now waits: the row is shown, its tasks run, and the view is built again before the turn ends. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1557](https://github.com/leptoskit/leptoskit/pull/1557)

#### Expand binary render wire and optimize native renderers

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1481](https://github.com/leptoskit/leptoskit/pull/1481)

- Switch the macOS host controller from `lk_app_render` JSON decoding to `lk_app_render_pending` and `lk_app_render_binary`, matching iOS and Android.
- Expand the `LKB1` binary render transaction (bits 27–30) with typed encodings for `id`, `scroll_offset`, `focused`, `focus_request`, `overlay`, `slider`, `progress`, text-input props (`read_only`, `max_length`, `autocorrect`, `autocomplete`, `keyboard`, `capitalize`, `submit_label`), and all 21 platform-rendered `aria` fields across Rust, Swift, and Kotlin, eliminating `NativeProps::clone()` and JSON serialization on virtualized lists, scroll views, overlays, inputs, and ARIA widgets.
- Avoid O(N) per-child `NSView.subviews` copies on macOS append (`MacWidgetRenderer`) and track active overlays, scroll views, editors, and Rive nodes in sets on macOS, iOS, and Android so post-commit sweeps are O(1) when absent.
- Skip redundant release-mode Wasm guest `Element::validate()` (the host validates every assembled tree natively), reuse leaf elements by value without constructing dummy `Element::view()` placeholders, and add `font_family` to `LogBudget`'s O(1) prop-size fast path.

- **Run effects and tasks a native app starts while it opens.** In a native app, an `Effect` or a `leptoskit::reactive::spawn_local` task that a screen started while it was built didn't run until a plugin answered, so an app without a data layer could wait forever. They now run before the turn that queued them ends, whether the app is opening, handling an event, or building a list's rows. `leptoskit::guest::spawn` can be called while a view is built, and its task then starts once the view is on the screen. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1572](https://github.com/leptoskit/leptoskit/pull/1572)

#### Let native apps show as much as they have memory for

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1580](https://github.com/leptoskit/leptoskit/pull/1580)

A native app no longer stops with a render limit error because a screen holds a lot. These limits are gone:

- 4,096 elements on the screen
- 64 KiB of text and other properties in one element, and 4 MiB in all of them
- 32 MiB of changes waiting to be drawn, and 64 MiB in one update
- 16 MiB of copied screen reader text. Labels past that are now cut short, and the app keeps running.

An app may now use 512 MiB of memory instead of 64 MiB, and run five times as many instructions in one turn. It still stops if it passes either of them, for example when it changes its interface in a loop that never ends.

When Rust plugins answer many calls in a row and each answer changes much of the screen, the platform now draws in between.

A text with more than 65,535 styled spans, or an animation with more than 255 keyframes, no longer stops the app either. On Android, spans with an underline, a link, or a size of their own now keep their colors and weights.

In `leptoskit_wasm`, `MAX_RENDER_ALLOCATED_NODES`, `MAX_NODE_PROPERTY_BYTES`, and `MAX_RENDER_COMMIT_BYTES` are removed, and `MAX_RENDER_WORK` is a `u64`.

- **Menus open beside their button on phones and Macs.** In a generated iOS, Android or macOS app, a `Popover` inside a container with padding or a place of its own opened too far down and to the right, by as much as the container was from the corner of the screen. That is every `Menu` and `ComboBox`, whose button and list share a container. On Android the list could end up below the screen. `Flattener::for_backend` now picks the flattener that suits how a backend shows overlays. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1620](https://github.com/leptoskit/leptoskit/pull/1620)
- **Menus open beside their button on a scrolled page.** On Linux, Windows, Android and in the terminal a `Popover` was placed where its anchor is before anyone scrolls. A `Menu`, a `ComboBox` list or a `Tooltip` further down a page opened that much too low, or at the bottom edge of the screen. It now opens beside its anchor wherever the page is scrolled to, and above it only when there is no room below. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1623](https://github.com/leptoskit/leptoskit/pull/1623)
- **Optimize reactive hot paths and fix effect owner leak.** Eliminates redundant dependency clones on clean memo reads and dirty effect runs, reuses effect child owners in place to fix zombie owner accumulation, replaces per-write subscriber and store-trigger heap allocations with inline storage and a prefix trie, fixes false cycle panics when flushing more than 100 distinct effects, and switches guest slots to `leptoskit_reactive::sync::Mutex`. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1478](https://github.com/leptoskit/leptoskit/pull/1478)

#### Keep busy screens running

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1577](https://github.com/leptoskit/leptoskit/pull/1577)

An app no longer stops with "render work limit exceeded; reload the guest" when one action changes many parts of a screen, such as a dashboard whose lists and conditions all follow the same data. The screen is now updated once per action, however many parts of it changed, and reordering a long list no longer counts every row again for each row that moves.

A guest that calls `commit` several times in one entry shows the tree as the last of them left it.

- **State kept in an app's own root survives rebuilds.** An app that hydrates makes its state in its first build, under a root owner of its own, as `lk new` writes it. A `FocusRequest`, a `Reveal` or a remembered value made there was disposed by the next build, and the page stopped with "use-after-dispose: get on Signal". Such a value now lives as long as the screen does. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1629](https://github.com/leptoskit/leptoskit/pull/1629)
- **Give toasts an edge.** A toast is a white pill, and on a white page nothing showed where it began: its words seemed to belong to the page under it. It now has a thin line around it, on every platform. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1704](https://github.com/leptoskit/leptoskit/pull/1704)
- **Let screen readers find a toast's words once.** Going through a page with VoiceOver, TalkBack or a desktop screen reader met the words of a toast twice: on the toast, and in the invisible live region that announces it. The region even kept them once the toast was gone. `Toaster::poll` now empties `ToasterState::status` and `ToasterState::alert` a second after a toast has come, and they are empty when the last toast goes. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1701](https://github.com/leptoskit/leptoskit/pull/1701)

#### Toasts leave the rest of the page alone

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1646](https://github.com/leptoskit/leptoskit/pull/1646)

`ToastViewport` covered the whole page, with or without a toast in it, so buttons behind it could not be pressed in a browser or on iOS, macOS, Windows and Linux, and VoiceOver could not find them. It is as large as its toasts now, and one point while there are none.

A toast at the top or bottom center is in the center in native apps too, where it was at the left. One with much to say wraps on a phone instead of leaving the screen, its progress bar is as long as its progress, and a screen reader says it once.

#### Fine-grained web regions and fast browser DOM patching

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1484](https://github.com/leptoskit/leptoskit/pull/1484)

- Keep deferred reactive regions (`For`, `Show`, `ErrorBoundary`, and `Suspense`) isolated in their own child `RenderEffect`s in both `MemoryDom` and browser CSR/hydration, so signal updates inside a region patch only that container without rebuilding the enclosing screen and incrementally adopt newly discovered CSS scopes.
- Replace intermediate `NodePatch`/`ChildOp`/`VNode::clone()` browser diff allocations with single-pass in-place DOM patching (`patch_browser_node` / `patch_browser_children_keyed`), `DocumentFragment` batch appends, O(1) `textContent = ""` clears, cached inline text-node `CharacterData.data` mutations, and a compact `fast_dom` inline JS bridge that collapses styled `div`/`span` creation and append into one call with zero `instanceof` or `try/catch` overhead.
- Add per-render scope caching in `leptoskit_web::vdom` for plain `View` and `Text` elements, cache `RootStyles` base stylesheet generation against `Theme::generation()`, short-circuit `Tailwind::arranges_children()` on `FLAG_ARRANGES`, eliminate unnecessary `Element` clones in `mount_html_to_body`/`hydrate_html_body`, and add regression tests locking in zero-rebuild reactive region updates and disposal cleanup.

#### Web text follows the browser's font size

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1606](https://github.com/leptoskit/leptoskit/pull/1606)

Text without a size of its own, and text sized in code with `font` or a `TextSpan`, now grows with the font size people set in their browser, as text sized with a class such as `text-sm` already did. The page writes these sizes, and line heights set in code, in `rem` instead of `px`. Nothing changes for someone who left the setting alone.

A size you write in pixels, such as `text-[15px]`, stays as it is.

#### Windows pages leave room for their scroll bar

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1681](https://github.com/leptoskit/leptoskit/pull/1681)

A page that scrolls was laid out as wide as its window, so the scroll bar covered its right edge and a second bar came up below it to reach what was covered. As in a browser, the content now takes the width beside the bar.

A backend of your own whose bars take room from the content says how much with `NativeBackend::scroll_bar_width`.

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Features

#### Cut Wasm bundle size and runtime overhead across crates

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1466](https://github.com/leptoskit/leptoskit/pull/1466)

Reduces Wasm binary size and runtime overhead across the LeptosKit stack:

- Removes `url` (`idna` / ICU tables) from `leptoskit_router` and `leptoskit_plugin_http` on `wasm32`, and removes `parking_lot` from `leptoskit_reactive` and `leptoskit_web` on `wasm32`.
- Gates `#[track_caller]`, `flight_recorder`, and arena tombstones in `leptoskit_reactive` behind the opt-in `diagnostics` feature, switches `SourceSite::file` to `Cow<'static, str>`, and avoids `Vec` allocations on `Store` field hits.
- Fixes `leptoskit_web` hydration SSR style duplication, latches `lift_splash_after_render`, gates `MemoryDom` out of `wasm32`, fixes `props_changed` / `bindings.text` / allocation-free hydration child walking, and outlines `Pattern::href` and high-fanout `Element` builders.
- Adds a release guest `Tailwind::from_guest_raw` fast path, drops workspace-wide `serde_json/float_roundtrip`, caches `leptoskit_skribble` rough drawings, inlines simple `leptoskit_l10n` plural rules, gates `leptoskit_agent_ui` prompt docs behind `reference`, and tightens `leptoskit_cli` release/guest profiles and `.ttf`/`.otf` precompression.

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Breaking changes

#### Drop external Leptos stack in favor of owned runtime

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1220](https://github.com/leptoskit/leptoskit/pull/1220)

Completes the migration of the entire `leptoskit` workspace, CLI templates, examples, and docs off the external upstream Leptos stack (`leptos`, `leptos_axum`, `leptos_meta`, `leptos_router`, `tachys`, `reactive_graph`, `reactive_stores`, `hydration_context`, `any_spawner`, `typed-builder`, `server_fn`):

- **Owned Web & Reactive Core (`leptoskit_web`, `leptoskit_reactive`, `leptoskit`):** Removes the `leptos` feature and `leptos`/`leptos_axum`/`leptos_meta`/`leptos_router` re-exports from `leptoskit`, wiring `web`, `csr`, `hydrate`, `islands`, `ssr`, and `server` directly to `leptoskit_web` and `leptoskit_axum`. Removes the legacy `leptos-bridge` compatibility layer from `leptoskit_reactive` and moves web rendering out of `leptoskit_native` into `leptoskit_web`.
- **Owned Server Functions & Data (`leptoskit_rpc`, `leptoskit_rpc_macros`, `leptoskit_query`, `leptoskit_router`, `leptoskit_auth`, `leptoskit_idp`):** Provides owned `#[server]`, `ServerFn`, `ServerFnError`, HTTP codecs, `ArcAsyncDerived`, `Action`, and `SuspenseContext` with zero dependency on external `leptos` or `any_spawner`.
- **Owned HTML Tooling & UI (`leptoskit_docs`, `leptoskit_db`, `leptoskit_admin*`, `leptoskit_deploy_console`, `leptoskit_cli`):** Ports the docs generator, database studio, admin console, deploy console, project scaffolds (`leptoskit new` / `generate auth`), examples, and benchmarks onto `leptoskit_web` and `leptoskit_reactive`.

### Features

#### Auto-install [theme] tokens across web and native hosts

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1317](https://github.com/leptoskit/leptoskit/pull/1317) · _Closed issues:_ [#638](https://github.com/leptoskit/leptoskit/issues/638), [#647](https://github.com/leptoskit/leptoskit/issues/647)

- Add a process-wide fallback store and `Theme::install_global_json` in `leptoskit_native` so theme tokens installed by a host on startup are visible across guest/worker threads.
- Export `lk_theme_install` (C ABI + JNI) in `leptoskit_bridge_ffi` and automatically install bundled `theme.json` during iOS, macOS, and Android host startup before the first guest render.
- Emit and auto-link `leptoskit-theme.css` during web and browser extension builds and write `theme.json` beside `fonts.json` for native builds, eliminating manual Rust token duplication.

- **A mutation batch takes a sixteenth of the memory.** `Mutation::Create` and `Mutation::UpdateProps` now hold their props as `Box<NativeProps>`. Every mutation took the space of the largest one, 672 bytes, so a batch of frame updates and child inserts copied whole sets of props it did not carry each time the batch grew or moved; a mutation is now 40 bytes. Code that builds these two mutations wraps the props in `Box::new`; code that reads them is unchanged, and the JSON a backend receives is the same. In the native screen benchmark this cuts host CPU instructions by 1.6%. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1146](https://github.com/leptoskit/leptoskit/pull/1146)

#### Add cross-platform composable UI kit components

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1307](https://github.com/leptoskit/leptoskit/pull/1307)

Adds higher-level accessible UI components composed from LeptosKit primitives so they render natively across Web, Desktop, Mobile, and Terminal:

- Feedback & display: `Callout` (`CalloutTone`), `Avatar` (`AvatarSize`), `Skeleton`, `SkeletonCircle`, `SkeletonText`, `EmptyState`, `StatCard`.
- Navigation & selection: `Breadcrumb` (`BreadcrumbItem`), `Pagination`, `SegmentedControl` (`SegmentedOption`).
- Disclosure & overlays: `Accordion` (`AccordionItem`), `Tooltip`, `AlertDialog`, `Sheet` (`SheetSide`).

#### Cross-platform pointer, layout, gesture, and boundary APIs

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1371](https://github.com/leptoskit/leptoskit/pull/1371)

`Element` gains unified `on_pointer`, `on_hover`, `on_wheel`, `on_context_menu`, and `on_layout` listeners across web and native platforms, with bubbling for pointer/wheel/context-menu events and target-only delivery for hover and layout notifications.

`Gesture` trees now serialize across the Wasm guest boundary via `GestureSpec` with bounded nesting depth and node counts so the host gesture arena drives guest gesture callbacks deterministically without requiring closures in Wasm host code. `WasmHost::pointer` and `WasmHost::advance_gestures` feed the arena and forward recognized callbacks to the guest, and `on_layout` notifications flow back to guests with bounded recursion depth.

`leptoskit_native` and `leptoskit::prelude` add fallible `Result`-based `ErrorBoundary` and `Suspense` builders that recover reactively on both web (`wasm32` with `panic = "abort"`) and native surfaces. The generated macOS, iOS, and Android native renderers now forward keyboard events through the bridge FFI (`kind = 11`) with normalized W3C key names and modifiers, and the bridge FFI event decoder supports append-only kinds `11..=16` (`Key`, `Pointer`, `Hover`, `Wheel`, `ContextMenu`, `Layout`).

#### Float controls on glass

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1345](https://github.com/leptoskit/leptoskit/pull/1345) · _Closed issues:_ [#1305](https://github.com/leptoskit/leptoskit/issues/1305)

`Element::backdrop(Backdrop::glass())` shows a material behind an element's content: what is behind it, blurred and brightened, for toolbars, sidebars, and floating buttons. On the web it is a CSS `backdrop-filter`; on macOS 26 and iOS 26 it is the system's Liquid Glass (`NSGlassEffectView`, `UIGlassEffect`), in the backdrop's style and tint and rounded like the element; earlier macOS and iOS get the system's blur material. Other platforms draw only the element's background for now. `Backdrop::clear()` blurs less, and `.blur`, `.saturation`, and `.tint` tune either.

`leptoskit_skribble` adds `WiredGlass`, skribble's hand-drawn glass: a frosted pane on a backdrop with a rough ink rim and two brush-stroke glints, in `GlassVariant::Regular`, `Clear`, `Tinted`, or `Prominent` for the one loud action. Leave `corner_radius` unset for a capsule bar or button, or set it for a panel such as a sidebar.

On macOS, a `rounded-full` view (a capsule button or chip) no longer vanishes: AppKit now keeps the corner radius to half the view's shorter side, as UIKit already did, because a masked layer with a larger radius draws nothing.

#### A size-class allocator for native Wasm guests

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1127](https://github.com/leptoskit/leptoskit/pull/1127)

A native guest that rebuilds its screen after an event allocates thousands of blocks of a handful of sizes, and frees most of them in the next frame. The allocator Rust gives `wasm32-unknown-unknown`, dlmalloc, is charged about 1,750 units of fuel to place each element list, between a seventh and a fifth of such a frame's fuel. The new `allocator` feature of `leptoskit_native` installs an allocator that keeps a free list per size class, so taking or returning one of those blocks costs a few dozen instructions; larger and over-aligned requests still go to dlmalloc. `leptoskit/guest` turns it on. A guest that sets its own `#[global_allocator]` now gets a conflict: depend on `leptoskit_native` with `guest` alone to keep yours.

In the native screen benchmark, the host's CPU instructions fall 5% for a ticker frame, 2–4% for creating or updating 1,000 cards, 3% for mounting the 10,000-item feed, and 4–8% for a scroll step through it. The guest's fuel, which the performance check tracks, falls 17%, 20%, 18%, and 12–28%. Memory a class frees stays with that class, so a guest's heap holds the most each class held at once.

#### Build a native screen once per event, or not at all

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1166](https://github.com/leptoskit/leptoskit/pull/1166)

Inside an event handler, or a task the runtime polls, `leptoskit::guest::render()` now asks for one build when the turn ends instead of building at once, however many times it is called. A handler that renders by hand on a screen that keeps its state in plain values used to build it twice, and a task spawned from a handler now settles with the handler's turn rather than in the middle of it.

The new `leptoskit::guest::unchanged()` tells the runtime that the event being handled changed nothing the screen shows, so a screen that keeps its state in plain values is not built again for it. A signal the handler wrote still updates what reads it.

- **Fill elements and patch lists in place.** Three methods let a host that builds elements from another tree, as the Wasm host does from a guest's wire nodes, fill each element where it will stay instead of moving it through the builder: `Element::set_key` gives the key `Element::key` gives, `Element::try_add_class` appends classes as `Element::try_class` does and leaves them unchanged on an error, and `NativeSurface::try_patch_from` commits a list of patches as `try_patch` does, then empties the list and keeps its capacity for the next frame. Elements are large, and a list of them as long as a screen's rows is a large allocation. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1184](https://github.com/leptoskit/leptoskit/pull/1184)
- **Keep unchanged children in a subtree patch.** `Element::kept(kind, key)` stands, inside a `SourcePatch::Subtree`, for the committed child with that key and kind. The surface puts the committed child back in its place, wherever the new child list moves it, and keeps its widgets and everything below them without resolving or comparing them again. A kept child is resolved again only when what it inherits from its parent changes. A patch whose stand-in names no committed child of that kind, or sits under a new element, is declined, and the caller commits in full. `Element::is_kept` tells a stand-in from a full element. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1165](https://github.com/leptoskit/leptoskit/pull/1165)

#### Sticky layout, scoped themes, 2D grids & virtual tables

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1377](https://github.com/leptoskit/leptoskit/pull/1377)

- Added `PositionType::Sticky`, per-axis `overflow-x`/`overflow-y`, `z-index` (clamped `-100_000..=100_000`), `CornerRadii` (`rounded-{t,r,b,l,tl,tr,br,bl}-*`), and `BoxShadow` (`shadow-*`) across `leptoskit_yoga`, `leptoskit_native` Tailwind/wire, `leptoskit_bridge_ffi`, and `leptoskit_web`.
- Added semantic light/dark theme tokens (`Theme::set_semantic_color`) and panic-safe scoped sub-themes (`ThemeScope`, `ThemeOverrides`) with strict CSS custom-property validation against injection, plus rich `TextSpan` `font_size`, `underline`, and XSS-filtered `href`.
- Added `DynamicVirtualList` (automatic variable-height measurement via `Element::on_layout`) and 2D `VirtualGrid` to `leptoskit_virtual`.
- Added custom `Element` cell renderers (`Column::cell_view`), multi-column sorting (`for_multi_header_press`, `TableState::extra_sorts`), sticky headers (`DataTableOptions::sticky_header`), and `VirtualizedDataTable` to `leptoskit_table`.

#### Show agent interfaces inside AI chat apps

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1430](https://github.com/leptoskit/leptoskit/pull/1430)

An agent connected over MCP can now show the person the same interfaces it writes in your app: figures, charts, and sliders that explore a what-if, drawn inside the conversation by any MCP Apps host.

- `leptoskit_mcp`'s new `agent-ui` feature (`mcp-agent-ui` in `leptoskit`) adds `AgentUiViews`. `ServerBuilder::agent_ui` registers its widget and render tool, `.ui(views.uri())` links a tool to it, and `AgentUiViews::result` builds the tool's result. The server renders the document to HTML, because these hosts do not run WebAssembly, and the widget asks it to render again when the person changes an input. Buttons with `action="ask"` send their value to the conversation. The HTML travels in the result's `_meta`, which hosts keep out of the model's context, and problems in the document go back to the agent in the result's text.
- The widget completes the MCP Apps handshake (`ui/initialize`, then `ui/notifications/initialized`), follows the host's light or dark theme and its colour variables, and reports its height with `ui/notifications/size-changed`.
- `DynamicTool::visibility(ToolVisibility::App)` sends `_meta.ui.visibility: ["app"]`, so hosts keep a tool that only a widget calls out of the model's list.
- `format="money"` no longer assumes dollars: `<Stat>`, `<Chart>`, `<Slider>`, `<Stepper>`, `<Progress>` and `<DataTable>` take a `symbol` prop, such as `symbol="£"`, so a chart of pounds says so on its axis.
- `AgentUi::set_input` sets an input variable as a control would, and `Value::to_json` writes a value as JSON.
- Controls in agent documents name what they change in `data-agent-bind`, `data-agent-set`, `data-agent-to`, `data-agent-action`, and `data-agent-value`, which `Element::data` adds to server-rendered HTML. Native backends and the wasm client leave them out.

#### Keep a wrapper along with the memoized child it holds

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1154](https://github.com/leptoskit/leptoskit/pull/1154)

`Element::memo_around(deps, child, wrap)` keeps the element `wrap` builds around a child that comes from `Element::memo`, for as long as `deps` and the child's own dependencies are unchanged. A wrapper that only places a memoized child, such as a list's row container, was otherwise built and compared on every render while its child was kept. A child that is not memoized is wrapped every time.

Memo dependencies also hash faster: the renderer's hasher now folds a `u32` or `usize` in one step instead of byte by byte.

- **Keep a list whole while every row it shows is kept.** `element.memo_children(deps)` keeps the element, with its children, when `deps` and every child are unchanged since the screen last showed it, and every child comes from `Element::memo` or `Element::memo_around`. A list whose rows were all kept was otherwise still built and handed a stand-in per row to match on every render. With a child that is not memoized, the element is used as it is, every time. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1166](https://github.com/leptoskit/leptoskit/pull/1166)

#### Add native Form, HiddenInput, and named form controls

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1254](https://github.com/leptoskit/leptoskit/pull/1254) · _Closed issues:_ [#763](https://github.com/leptoskit/leptoskit/issues/763)

Adds first-class cross-platform form primitives and HTML form attributes so forms round-trip cleanly through web SSR/CSR (including progressive enhancement without JavaScript) and coordinate submission natively:

- `Form()` (`NativeKind::Form`) renders `<form>` on web with safe `action`, `method` (`FormMethod`), `enctype` (`FormEnctype`), `novalidate`, and `on_submit` (preventing default only when handled). On native surfaces, pressing a descendant `Button::submit()` dispatches `NativeEvent::Submit` to the enclosing `Form`.
- `HiddenInput(name, value)` (`NativeKind::HiddenInput`) renders `<input type="hidden">` on web and stays non-visual on native hosts.
- `Button::submit()` / `Button::button_type(ButtonType::{Button, Submit, Reset})` and `name`/`value` support on `Button`.
- `.name(...)`, `.required(...)`, `.pattern(...)`, `.value(...)` (for `Checkbox`, `Radio`, `Switch`, `HiddenInput`, `Button`, including checkbox groups like `repositories[]`), and `.indeterminate(...)` on `Checkbox` (`aria-checked="mixed"` + live DOM `.indeterminate`).
- Upgrades `leptoskit_form` (`input`, `submit_button`, and new `form_element`) to emit named, required inputs, `<button type="submit">`, and `<form>`.

#### Add NumberInput, FileInput, ColorPicker, and date pickers

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1304](https://github.com/leptoskit/leptoskit/pull/1304)

Adds first-class cross-platform HTML input controls and builder helpers:

- New primitives: `NumberInput()` (`NativeKind::NumberInput`), `FileInput()` (`NativeKind::FileInput`), and `ColorPicker()` (`NativeKind::ColorPicker`), plus `.step(...)` and `.accept(...)` builders.
- Ergonomic date/time builders: `DatePicker()`, `TimePicker()`, and `DateTimePicker()`.
- Web (`leptoskit_web`): renders native `<input type="number|file|color|date|time|datetime-local">` with `<label for>`, bounds/step/accept/multiple attributes, controlled listeners, and browser-safe `FileList` filename reading.
- Native & TUI: wired across wire ABI (codes 29–31), terminal keyboard/mouse stepping, and desktop/mobile backends and bridge renderers.

#### Send ARIA props packed to hosts that read them

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1165](https://github.com/leptoskit/leptoskit/pull/1165)

A native host now also offers `wire::WIRE_PACKED_ARIA`. Once offered, a guest sends an element's ARIA properties as packed bytes, after a second presence word that the new `wire::BINARY_MAGIC_EXTENDED` lead byte announces, instead of serializing them into the binary format's JSON tail for the host to parse back. A virtual list row, which sets a role and its place in the set, then sends no JSON at all. A guest that is not offered the feature, such as one delivered by code push to an older host, still sends JSON, and hosts still read it.

In the native benchmark's screen guest this cuts host CPU instructions by 7.5% for a scroll jump to unrelated offsets, 3.6% for a flung scroll step, and 1.8% for a dragged one. A ticker frame and the card scenarios, which set no ARIA, cost about 0.4% more, from code generation around the encoder in the guest.

#### Port reactive runtime and wire causal observability

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1173](https://github.com/leptoskit/leptoskit/pull/1173)

Core UI, routing, hooks, plugin, and app crates now run on `leptoskit_reactive` instead of `reactive_graph`, `reactive_stores`, and `any_spawner`, removing `wasm-bindgen` imports completely from native Wasm guests (verified on `hooks_guest_probe`, `agent_ui_guest_probe`, `soundboard_example`, and `leptoskit` with `guest,devtools`).

Causal reactive graph snapshots and zero-PII flight-recorder breadcrumbs are now wired end to end:

- `leptoskit_log` panic reports include recent reactive flight-recorder breadcrumbs with exact `file:line:col` call sites and zero signal values.
- `leptoskit_apm` snapshots carry zero-PII `ReactiveEvidence` breadcrumbs.
- `leptoskit_devtools_protocol`, `leptoskit_plugin_devtools`, and `leptoskit_devtools` expose live reactive graph nodes, edges, causal execution triggers, dependency cycles, disposal records, use-after-dispose violations, and flight-recorder trails.
- `leptoskit mcp` adds `inspect_reactive_graph`, `why_rendered`, and `flight_recorder` tools and surfaces reactive cycles and use-after-dispose faults in `runtime_errors`.
- `leptoskit_reactive` adds `ArcField<T>`, `From<T>` / `From<&str>` conversions on `Signal<T>`, callable write syntax on `WriteSignal` / `ArcWriteSignal`, and a transitional `leptos-bridge` feature (enabled only for web/query builds, never for native guests).

#### Add Props, slot, Store, Patch, island, and lazy macros

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1162](https://github.com/leptoskit/leptoskit/pull/1162)

Adds the core component, props, slots, store, and code-splitting macros to `leptoskit_macros` and re-exports them through `leptoskit`:

- `#[derive(Props)]` generates compile-time-checked builders for explicit prop structs with required/optional/default/`into`/single & repeated `#[prop(slot)]` fields and `.child(...)`/`.children(...)` helpers without `typed-builder`.
- `#[slot]` declares Leptos-style slot structs with typed builders and the `Slot` marker trait.
- `#[component]` supports uppercase explicit prop-struct components (`fn Card(props: CardProps)` and destructured `fn Card(CardProps { .. }: CardProps)`), `#[component(props)]`, `#[component(island)]`, `#[component(island, lazy)]`, and the `#[island]` shorthand.
- `#[derive(Store)]` and `#[derive(Patch)]` target `leptoskit_reactive::store` for zero-capture `Subfield` getters and path-minimal `.patch(next)` diffing.
- `#[lazy]` provides unified fallible-by-default Wasm code splitting through `wasm_split_helpers` (`leptoskit::split::SplitLoaderError`).

#### Keep rarely set props behind one pointer

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1165](https://github.com/leptoskit/leptoskit/pull/1165)

`NativeProps` now holds the props most widgets set (text, source, colors, borders, opacity, fonts, alignment, direction, ARIA, and id) and keeps the rest in `RareProps`, behind one pointer in its `rare` field that stays unset until one of them is set. The props shrink from 640 to 192 bytes and an element from 1,000 to 552, so comparing, copying, and dropping a common widget touches about half the memory it did. In the native benchmark's screen guest, each scenario costs 6–12% fewer host CPU instructions: drag scrolling 9.9%, fling scrolling 9.5%, a ticker frame 12.2%, creating 1,000 cards 9.9%, and updating them 11.5%.

Reading and assigning a rarely set prop is unchanged: `props.checked` reads `props.rare.checked` through `Deref`, and `props.checked = Some(true)` sets it through `DerefMut`. Serialized props keep the same flat keys. Code that names rarely set props in a `NativeProps` struct literal or pattern moves them into `RareProps`:

```rust
let props = NativeProps {
	text: Some("Search".into()),
	rare: RareProps {
		placeholder: Some("Type to search".into()),
		..RareProps::default()
	}
	.into(),
	..NativeProps::default()
};
```

Moving a rarely set prop out of owned props takes it from `props.rare.into_props()`, or clones it. To clear one without allocating, check `props.rare.get_mut_if_set()` first.

#### Retained Canvas element, LK2D protocol & WebGL2 portability

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1383](https://github.com/leptoskit/leptoskit/pull/1383)

- Add `NativeKind::Canvas`, `Element::canvas(CanvasId)`, and the `Canvas(CanvasId)` component builder (rendering `<canvas data-lk-canvas="id">` on web with accessible `role="img"` / `aria-label` or `aria-hidden` semantics), plus the `canvas` and `canvas-renderer` features on `leptoskit`.
- Add the compact binary `LK2D` retained display-list protocol (`CanvasId`, `PathId`, `ImageId`, `PictureId`, `CanvasOp`, `RetainedCanvas`, `encode_ops`/`decode_ops`) and `CanvasHub` sharing `leptoskit_gpu::GpuHub::global()`.
- Replace storage buffers in `leptoskit_canvas/src/shader.wgsl` with a universal `Rgba32Float` 2D paint texture, switch stencil attachments to `Depth24PlusStencil8` with dynamic `1×`/`4×` MSAA probing, and validate shader translation across MSL, SPIR-V, HLSL, and GLSL ES 3.0 (WebGL2) via `naga`.
- Add a reusable `TessellatorPool` with a collision-free bounded LRU path tessellation cache, hardware `set_scissor_rect` fast-path and culling for axis-aligned rectangular clips, clip-bounded layer texture allocation and compositing, final-pass `StoreOp::Discard` for TBDR GPUs, and render-pass state deduplication.

#### Add RichText sanitized HTML and Link target/rel support

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1306](https://github.com/leptoskit/leptoskit/pull/1306) · _Closed issues:_ [#766](https://github.com/leptoskit/leptoskit/issues/766), [#767](https://github.com/leptoskit/leptoskit/issues/767)

Resolves #766 and #767:

- `RichText(html)` / `SanitizedHtml(html)` (`NativeKind::RichText`, wire code 32): sanitizes HTML fragments via a built-in allow-list sanitizer (stripping `<script>`, `<iframe>`, `on*` handlers, and unsafe URLs), renders sanitized HTML on web SSR & CSR, and automatically extracts clean, entity-decoded plain text on native desktop, mobile, and terminal backends.
- Link `target` & `rel`: adds `Element::rel(...)`, `Element::target_name(...)`, `LinkTarget::{Parent, Top}`, and ergonomic `Link(label, href)` while always preserving `noopener noreferrer` on `target="_blank"` anchors.

#### Add cross-platform `Select` component with optgroups

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1255](https://github.com/leptoskit/leptoskit/pull/1255) · _Closed issues:_ [#763](https://github.com/leptoskit/leptoskit/issues/763)

Adds a first-class `Select()` (`NativeKind::Select`) dropdown/picker control and `SelectOption`:

- Builders: `Select()`, `.option(value, label)`, `.option_item(SelectOption::new(v, l).group(...).disabled(...))`, `.options(...)`, `.multiple(bool)`, alongside `.name(...)`, `.value(...)`, `.placeholder(...)`, `.required(...)`, and `.on_change(...)`.
- Web (`leptoskit_web`): renders native `<select>` with `<option>`, `<optgroup>`, `<label for>` auto-wiring, live `HtmlSelectElement.value` syncing, and controlled `"change"` event dispatch (supporting both JS-enhanced reactive selection and no-JS SSR form submission).
- Terminal (`leptoskit_tui`): keyboard-focusable selector rendering `[ selected v ]` with Up/Down/Left/Right/Enter/Space and click option cycling.
- Wired across wire ABI (code 28), native backends, and Swift/Kotlin bridge renderers.

#### Draw focus by hand on Skribble controls

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1187](https://github.com/leptoskit/leptoskit/pull/1187)

A focused Skribble control now shows focus by redrawing its own hand-drawn outline in the focus colour with a heavier stroke, and no platform focus ring appears on it. Before, a focused `WiredInput` on macOS showed AppKit's crisp blue rounded ring around the real text field, inset inside the pen-drawn frame and over a bezelled fill of its own, so the field read as a box inside a box; browsers drew their outline the same way.

- `WiredInput` redraws its frame while the field holds focus. `WiredButton`, `WiredCheckbox`, `WiredRadio`, `WiredSwitch`, the map's zoom buttons and pressable pins redraw their outline after keyboard navigation and not after a click, as the web's `:focus-visible` does. Each takes a `focus` tone; the default, `focus::FOCUS`, is a blue ballpoint that keeps 3:1 against the paper in light and dark, drawn at twice the theme's line (at least 3 points). On a filled control the outline is drawn over a band of paper, so it stands apart from a fill close to the pen. The outline covers the control like its border does, so focus moves nothing.
- `leptoskit_skribble::focus` holds the rule and `FocusOutline`, which a control you draw yourself uses to follow it: put `indicator()` after the border and pass the focusable element through `control()`.
- `Element::draws_own_focus` says the app draws a control's focus indicator, so the platform draws none: the web sets `outline: none`, macOS turns off the field's or button's focus ring, iOS sets a focus effect that draws nothing, and Android turns off the default focus highlight. `Element::focus_indicator` marks the drawn indicator; the web shows it only while focus is inside its frame (`FocusIndicator::WhileFocused`) or the control has keyboard focus (`FocusIndicator::WhileFocusVisible`).
- The generated macOS app draws no bezel or fill of its own inside a text field the app paints (a background, border, or corners), as the AppKit backend and text areas already did, and reports focus when a field gains it rather than at the first keystroke.
- The AppKit backend turns a painted field's focus ring off only when the app draws its own, so a painted field without a drawn indicator keeps the system ring.

#### Support rgb/rgba, focus-visible, and custom theme tokens

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1313](https://github.com/leptoskit/leptoskit/pull/1313) · _Closed issues:_ [#641](https://github.com/leptoskit/leptoskit/issues/641), [#642](https://github.com/leptoskit/leptoskit/issues/642), [#765](https://github.com/leptoskit/leptoskit/issues/765)

- Parse `rgb()` and `rgba()` colors (both comma-separated and CSS Color 4 space/slash forms) in `[theme.colors]` and Tailwind arbitrary color utilities.
- Add the web-only `focus-visible:` Tailwind variant alongside `hover:`.
- Resolve named `[theme.colors]` tokens directly in color utilities (`bg-brand`, `text-mute`) and add `Theme::allow_classes` / `Theme::set_allow_unknown_classes` (plus `[theme]` config fields) so custom `@theme` stylesheet classes pass through cleanly.

#### Deterministic trace recording and replay for Wasm guests

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1374](https://github.com/leptoskit/leptoskit/pull/1374)

Add the core record-and-replay foundation for native Wasm guests:

- **`leptoskit_trace`**: new platform-free crate defining the portable `.lktrace` trace format (header, sequence-numbered input tape with millisecond offsets, commit and plugin-request observations, and session outcome), compressed JSON codec (`LKTRACE1` magic + format version + gzip via `flate2`), replay outcome and tree snapshot types (`Reproduced`, `Diverged`, `NotReproduced`), and shape-preserving / fixed-length secure text redaction (`Redaction` policy defaulting to recording everything).
- **`leptoskit_native` (`guest` feature)**: installs a panic hook that writes the panic message and source location into a fixed static buffer without heap allocation and exports it through the optional `leptoskit_panic_info() -> i64` ABI function. No new host import is required, so older hosts continue to load newer guests.
- **`leptoskit_wasm`**: adds opt-in recording (`WasmHost::start_recording` / `take_trace`, off by default at one branch and zero allocations) capturing every host-to-guest boundary input and observation up to an 8 MiB default cap, reads `leptoskit_panic_info` after traps, and adds `leptoskit_wasm::replay` for exact headless replay with guest SHA-256 verification, observation divergence detection, and `--until <step>` element tree inspection.

- **Fix Web reactive bindings, hydration arms, and island leaks.** Subscribe `leptoskit_web` (`MemoryDom` and browser `web_sys`) directly to `Element` fine-grained `Bindings` so `Text(move || ...)` and the expanded `bind_*` builders (`bind_text`, `bind_background`, `bind_color`, `bind_opacity`, `bind_value`, `bind_checked`, `bind_enabled`, `bind_hidden`) update leaf DOM nodes in place without rebuilding the enclosing screen. Also add browser hydration arms for `VNode::Fragment`, `VNode::Island`, `VNode::RawHtml`, and `RichText`, skip redundant listener patches when handler slices are pointer-identical, preserve stylesheets in `register_element_island`, and manage hydrated island handles without leaking via `std::mem::forget`. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1359](https://github.com/leptoskit/leptoskit/pull/1359)

#### Web labels lay out as blocks

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1233](https://github.com/leptoskit/leptoskit/pull/1233)

A `Text` holding only its own words now renders with `display:block` instead of as a flex container, unless something arranges its words: a typed or utility flex direction, wrap, gap, justification, child or content alignment, or a grid. As a flex container its words sat in an anonymous flex item, one more layout object for every label. The two lay out the same, because that item stretched across the label as a block's lines do. A screen of changing labels now lays out a third faster: in the web arena's ticker, layout time is down 33% and total time 17%, level with React Native Web's layout.

`Tailwind::arranges_children` tells whether any utility in a class list arranges an element's children rather than the element itself.

#### The web renderer keeps memoized rows

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1236](https://github.com/leptoskit/leptoskit/pull/1236)

A browser screen built again keeps every `Element::memo` subtree it already shows when its dependencies are unchanged, as the native guest does. It neither builds, compiles nor compares the subtree. A scrolled virtual list now does the work of the rows that scroll in rather than of every row it shows: in the web arena's autoscroll, script time is down 31% and total time 11%.

A subtree tied to the rest of the screen is always built: one holding a value bound with `text_from`, an id, a text field or other input, a focus, scroll or reveal request, or an overlay. So is one whose parent now disables or hides it. A memoized element that a disabled or hidden parent wraps now shows that state, which it did not when only its dependencies were compared.

Only an element that can scroll listens for scroll events, rather than every element inside one with a scroll handler. Scroll events reach only the element that scrolls, so every row of a list attached and detached a listener it never used.

`leptoskit_native::memo` is public for renderers that keep what they show. `memo::keep` opens a render that skips the elements it names, and `memo::release` closes it. `Element::shown_memo` names an element for the next render. `Tailwind::may_scroll` is now public.

#### Send a native guest's styles packed when its host reads them

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1165](https://github.com/leptoskit/leptoskit/pull/1165)

A native host now offers a guest the wire formats it reads through a new optional export, `leptoskit_wire_features(i64)`, which the host calls on load before any other entry point and the `guest` feature of `leptoskit_native` provides. Once offered `wire::WIRE_PACKED_STYLE`, a guest sends each element's style as `Style::write_packed` bytes rather than in the JSON tail. A bundle delivered by code push to a host that predates the export still sends JSON, and a host still reads guests that send JSON.

In the native benchmark's screen guest this cuts host CPU instructions by 10% for a scroll jump to unrelated offsets, 5% for mounting the feed, 4% for a flung scroll step, and 1% for a dragged one. A ticker frame and the card scenarios, whose elements carry classes rather than styles, cost about 1% more.

- **Read a wire node in place.** `WireNode::read_wire(&mut self, bytes)` reads a node the guest sent into an existing node, replacing everything it held, as `WireNode::from_wire` reads a new one. A wire node is large, and a host that decodes one for every changed node each frame can now decode into a spare node and swap it into place instead of moving each decoded node through several `Result`s. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1186](https://github.com/leptoskit/leptoskit/pull/1186)

### Fixes

- **Take and return guest blocks inside the allocator's shim.** The guest allocator's `alloc` and `dealloc` are always inlined into the global allocator's shim, so taking or returning a small block no longer makes a second call. In the native benchmark's screen guest, every scenario costs 0.3% to 1.0% fewer host instructions, and the first showing of a screen 2.5% fewer with one codegen unit. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1165](https://github.com/leptoskit/leptoskit/pull/1165)
- **Bound the mutation log's size instead of serializing it.** A `HeadlessBackend` with a mutation log limit, which every wasm host on Android, iOS, and macOS sets, no longer serializes each batch's props to JSON only to count its bytes. It charges a bound of the batch's size, which for plain props and list rows' ARIA takes a few field checks, and counts the log exactly only when the bounds reach the limit, so a recorder still fails at the same byte. In the native benchmark's screen guest, host instructions fall 3.8% for a ticker frame, 4.3% for creating 1,000 cards, 3.0% for marking them, 3.7% for jumps, 1.9% for fling scrolling, 1.0% for drag scrolling, and 1.3% for mount. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1165](https://github.com/leptoskit/leptoskit/pull/1165)
- **Encode guest elements without comparing whole styles.** `Style::is_default` says whether a style is the default by comparing each field with a constant, and a native guest now asks it of each element it sends instead of comparing the whole style with a default copy, which cost about 4,000 host instructions per element inside the interpreter. The guest's encoder also skips the rarely set props in one check when an element sets none, and `Rare::get_if_set` gives other code the same check. In the native benchmark's screen guest, a ticker frame costs 6.1% fewer host CPU instructions, creating 1,000 cards 8.0%, updating them 5.8%, a jump to an unrelated scroll offset 4.1%, fling scrolling 2.0%, and drag scrolling and mounting about 1%. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1165](https://github.com/leptoskit/leptoskit/pull/1165)
- **Checking a native screen's tree costs less per element.** A native guest checks every element of every frame against the control and accessibility rules before it renders. The rules for particular kinds, such as inputs, media, and radios, now sit behind one test, so a plain `View` or `Text` meets only the rules that apply to any element. The rules and the errors they report are unchanged. In the native screen benchmark this cuts guest fuel by 3–4% for a ticker frame, creating 1,000 cards, and a scroll step, and host CPU instructions by 0.4%. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1140](https://github.com/leptoskit/leptoskit/pull/1140)
- **Parse motion and grid classes only in apps that use them.** Each class utility is tried against the utility families in turn, so a color class also ran the motion and grid parsers before reaching its own, and under the interpreter, which compiles a function whole the first time it runs, every app compiled both at startup. A cheap check of the prefixes every motion and grid utility starts with now comes first, and the parsers themselves run only for a utility that could be one. On the benchmark screen, which uses neither, starting the app and showing the feed costs 3.6% fewer host instructions. Parsing results are unchanged. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1166](https://github.com/leptoskit/leptoskit/pull/1166)
- **Remember which nodes have a default style.** The native guest's tree remembers whether each node's style is the default. Classes carry most elements' look, so most styles are, and a rebuilt element whose style is the default now needs only that one check, which encoding reuses, instead of a field-by-field comparison with the old style. In the native benchmark's screen guest a ticker frame costs 3.6% fewer host instructions, the first showing of a screen 2.6% fewer, scrolling 1.2% to 1.6% fewer, and showing 1,000 cards 0.5% fewer. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1165](https://github.com/leptoskit/leptoskit/pull/1165)
- **Building an element's children moves each child once.** `Element::children` now writes each child straight into the element's list instead of passing it through a push, so a child is moved once rather than several times. Elements are large, so this cuts the cost of building a tree: 8% fewer instructions to build 1,000 cards natively, 1.5% fewer host instructions to create them in the native Wasm guest, and 3–4% less guest fuel per scroll step through a feed. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1128](https://github.com/leptoskit/leptoskit/pull/1128)
- **Generational NodeId recycling for native surfaces.** Long-running native apps that replace views or scroll dynamic lists now recycle torn-down `leptoskit_yoga` and `NativeSurface` arena slots with incremented generations instead of leaking shadow slots until `MAX_RENDER_ALLOCATED_NODES` traps the guest. Stale `NodeId` handles are rejected by generation checks across layout, surface inspection, and event dispatch while keeping dense integer wire serialization unchanged. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1362](https://github.com/leptoskit/leptoskit/pull/1362)

#### GTK leaves out views that only arrange children

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1198](https://github.com/leptoskit/leptoskit/pull/1198)

A `View` with no background, border, corners, opacity, transform, clipping, accessibility or id draws nothing, yet on Linux each one was a GTK widget: created, styled, laid out and drawn. Android and iOS already leave such views out and place their children in the nearest view that draws, as React Native's view flattening does; GTK now does the same. Hit testing and events run on the surface's own tree, so they are unchanged, and the gallery renders pixel for pixel as before.

With 1,000 cards in the arena, mounting, updating and clearing them five times takes 23% fewer instructions, and creating them 30% less time under Xvfb.

`Flattener::presenting_overlays` makes a flattener for a backend that presents `Modal` and `Popover` itself: their frames are in viewport coordinates, so the containers flattened above them no longer move them.

#### Read only the labels whose signals changed

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1201](https://github.com/leptoskit/leptoskit/pull/1201)

A label bound to state with `Text(move || …)` or `Element::text_from`, and a background bound with `Element::background_from`, was read again whenever the native guest settled a turn, which it does on every frame it is woken for. A screen of a thousand cards each with a bound title formatted all thousand titles every frame to find the hundred that changed. On a screen of more than sixteen bound labels and backgrounds, each bound node now subscribes to the signals its binding reads, the first time a refresh reads it, and a refresh reads only the nodes whose signals changed since. A screen of sixteen or fewer still reads them all, which costs less than following their signals: on the interpreter, following the starter counter's one label made each tap take half again as long.

There, a binding follows the signals it reads, as it does on the web. A value it reads from state kept outside a signal reaches the screen when the view is built again, not on the next frame.

In the arena's Linux mount scenario (1,000 cards created, a hundred titles updated, and the cards cleared, five times), the whole app ran 8% fewer instructions, and the guest's share fell from 160,000 title reads to about 5,500.

- **Start native screens faster under the interpreter.** The interpreter compiles a guest function whole the first time it runs, so rarely used code inside a hot function costs every app at startup. Two such paths now live in functions of their own: the JSON parsing of text, toggle, value, and key events, and the JSON tail of element properties the compact wire form has no field for, such as `test_id`. On the benchmark screen, showing the feed the first time costs 7% fewer host instructions and creating 1,000 cards 1% fewer; a screen whose elements set none of those properties also starts about 5 million host instructions sooner. Scrolling is unchanged. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1166](https://github.com/leptoskit/leptoskit/pull/1166)
- **Preserve custom local executors when mounting native guests.** `leptoskit_native::guest::mount` now installs the runtime's built-in local pool only when the guest has not already installed a custom thread-local executor, using the new `leptoskit_reactive::Executor::try_init_local_custom_executor`. Guests that install and poll their own local executor before mounting — such as the database and auth scaffolds' `tasks` pool — no longer lose query refetches, mutations, or sign-in tasks into the unpolled runtime pool. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1247](https://github.com/leptoskit/leptoskit/pull/1247)
- **Look up a memoized element inline in each memo call.** The lookup that decides whether a `memo` call can hand back a stand-in is inlined into the app's `memo` calls instead of called across crates. In the native benchmark's screen guest, drag scrolling costs 2.4% fewer host instructions and fling scrolling 1.4%. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1165](https://github.com/leptoskit/leptoskit/pull/1165)
- **Reuse a kept item's stand-in for the row around it.** When `Element::memo_around` keeps a row whose memoized item was kept too, the item's stand-in now becomes the row's, instead of being dropped for a new stand-in built from scratch. Each kept row of a scrolled virtual list builds and drops one placeholder element fewer, which cost about 1,800 host instructions inside the native guest's interpreter. In the native benchmark's screen guest, drag scrolling costs 4.9% fewer host CPU instructions and fling scrolling 2.8%; other scenarios are unchanged. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1165](https://github.com/leptoskit/leptoskit/pull/1165)
- **Match a scrolled list's rows by position first.** Matching a rebuilt element's keyed children against its previous children looks first at the previous child just past the last one matched, then scans, and builds a map of keys only when many children moved. A scrolled list keeps its rows in order, so a frame no longer hashes every row's key. With one codegen unit, the native benchmark's screen guest spends 1.4% fewer host instructions per drag step and 2.2% fewer per fling step. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1165](https://github.com/leptoskit/leptoskit/pull/1165)
- **Find a kind's wire code with a match.** `wire::kind_code` matches the kind to its code instead of searching the list of kinds, and inlines into the native guest's tree. In the native benchmark's screen guest, every scenario costs 0.5% to 0.9% fewer host instructions, except the first showing of a screen, which is unchanged. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1165](https://github.com/leptoskit/leptoskit/pull/1165)

#### Add `leptoskit_web` zero-Tachys DOM, SSR, and Axum runtime

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1176](https://github.com/leptoskit/leptoskit/pull/1176)

Introduces `leptoskit_web` as the owned web runtime for `leptoskit`, with zero dependency on `leptos`, `tachys`, `leptos_meta`, `leptos_axum`, `reactive_graph`, `hydration_context`, or `any_spawner`:

- **DOM & Reconciliation (`dom`, `vdom`, `semantics`, `styles`):** Compiles `leptoskit_native::Element` directly to semantic HTML, ARIA attributes, `<label for>`, inline SVG drawings, and deterministic scoped Tailwind CSS with a keyed LIS reconciler, `Element::memo` subtree short-circuiting, controlled input restoration, and both a browser `web_sys` backend (`csr`/`hydrate`) and a host-testable `MemoryDom` driver.
- **Async SSR & Hydration (`ssr`, `suspense`, `html`):** Provides XSS-safe HTML/attribute/JSON script escaping, `ShellOptions` with CSP nonces, `MetaContext`, `SuspenseContext` + `ErrorBoundary`, `MemorySharedContext::wait_idle()` settling, and single-pass hydration with `FlightRecorder` mismatch breadcrumbs.
- **Islands & Code Splitting (`islands`, `split`):** Global island registry, `<lk-island>` SSR serialization, eager and lazy hydration, and fallible `SplitLoaderError` helpers.
- **Axum 0.8 Integration (`axum`):** Direct `ResponseOptions`, `RequestParts`, `redirect`, `render_app_async`, and `LeptoskitRoutes` without `leptos_axum`.

- **Keep a memo's claim on its entry.** A native guest records that a render handed a memoized element a stand-in on that element's entry in the memo map, as the render's number, instead of in a set of its own. A stand-in then takes one probe of the map instead of two, and a render no longer clears the set. In the native benchmark's screen guest, drag scrolling costs 4.9% fewer host instructions and fling scrolling 2.9%. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1165](https://github.com/leptoskit/leptoskit/pull/1165)
- **Name a memo's call site by its address.** `Element::memo` and `Element::memo_around` hash their call site as the address of its `Location` instead of its file name, line, and column. Every call site has its own `Location` for as long as the program runs, and memo hashes never leave it, so the same elements are kept; a `memo` call no longer reads its file name's bytes. In the native benchmark's screen guest, where each visible row of a scrolled list makes two such calls per frame, drag scrolling costs 4.8% fewer host instructions and fling scrolling 2.9%. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1165](https://github.com/leptoskit/leptoskit/pull/1165)
- **A focus request keeps its call site's handle.** `FocusRequest::new` now remembers its handle by the caller's own location, so each call site keeps its own request whatever order a screen builds them in. Before, a branch appearing above a control could hand that control another control's request, and focus landed in the wrong place. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1449](https://github.com/leptoskit/leptoskit/pull/1449)

#### Keep enough text sizes for a long list

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1201](https://github.com/leptoskit/leptoskit/pull/1201)

Every native surface keeps the sizes its platform measured, by text, style and width, so a label showing a text another label measured is not measured again. It kept 1,024 sizes, fewer than a list of 1,000 cards with a title and a subtitle shows, so rebuilding that list with the same rows measured every row again. It now keeps up to 4,096, and grows its tables as it fills them instead of reserving the room up front, so a screen with a few labels keeps a few sizes.

On Linux, the arena's `mount` scenario (1,000 cards created, updated and cleared five times) runs 24% fewer instructions, and creating the cards takes 35–40 ms instead of 51 ms under Xvfb. Measuring text through JNI on Android costs more than through Pango, so a list rebuilt there saves more.

- **Encode each element's wire props in one pass.** The binary wire encoder now writes each set prop and its presence bit together and fills in the header last, instead of checking every prop once to build the header and again to write it. The bytes are the same. Inside the native guest's interpreter, where encoding is 10% to 15% of the host's CPU work, a ticker frame costs 1.2% fewer host instructions, creating 1,000 cards 1.6%, updating them 1.1%, a jump to an unrelated scroll offset 1.0%, and mounting and scrolling the feed up to 0.7%. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1165](https://github.com/leptoskit/leptoskit/pull/1165)
- **Patch elements in place instead of copying them.** An incremental commit copied each patched element, about 1 KB, roughly thirteen times on its way into the committed tree: into a sorted list, out of it, around placeholders, and again for each `Result` and list it passed through. The surface now sorts its patches by index and swaps each element into place, the wasm host builds each changed region's element inside the patch the surface reads, and checking a single node no longer allocates. In the native benchmark's screen guest, a jump to an unrelated scroll offset and a ticker frame each cost 4.8% fewer host CPU instructions, and the other scenarios cost up to 1% fewer. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1165](https://github.com/leptoskit/leptoskit/pull/1165)
- **Find a patched node's place with one allocation.** Each patch to a committed tree first finds its node's path from the root. The path now counts its levels before it is filled, so it is allocated once at its size instead of growing level by level. A jump through the native benchmark's feed, which patches the rows it shows again, costs 1.2% fewer host instructions on the compiled engine and 0.7% fewer interpreted. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1183](https://github.com/leptoskit/leptoskit/pull/1183)
- **Read plain scroll offsets without the float parser.** A native guest reads a scroll offset written as plain digits, such as `1234.5`, with one exact division when its digits fit an `f32`'s mantissa, and uses the full float parser only for other forms. The value is the same. In the native benchmark's screen guest, drag steps cost 0.4% to 1.6% fewer host instructions. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1165](https://github.com/leptoskit/leptoskit/pull/1165)
- **Keep memo and class state in plain statics on wasm.** A wasm module built without the `atomics` feature keeps the render's memoized elements and the parsed class strings in plain statics instead of `thread_local!`, which reached them through an indirect call on every access. In the native benchmark's screen guest, drag scrolling costs 6.2% fewer host instructions, fling scrolling 4.0%, jumps 2.1%, and the first showing of a screen 2.2%. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1165](https://github.com/leptoskit/leptoskit/pull/1165)
- **Find recently used class strings without hashing them.** `Tailwind::parse` looks for a class string it has parsed in a small table placed by the string's length and end bytes before hashing the whole string into its map. Inside the native guest's interpreter, a cached `.class(...)` call costs about a third less, and the ticker benchmark's frames about 4% less. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1165](https://github.com/leptoskit/leptoskit/pull/1165)
- **Read scroll events without the JSON parser.** A native guest reads a scroll event's `{"x":…,"y":…}` payload, in the exact shape hosts send it, with two number parses instead of the general JSON parser, and falls back to the parser for any other shape. Every scroll step sends one. In the native benchmark's screen guest, drag scrolling costs 0.8% fewer host instructions and fling scrolling 0.4%. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1165](https://github.com/leptoskit/leptoskit/pull/1165)
- **Share measured text sizes across labels.** A surface now keeps the sizes its text measurer returned, by text, style, and width, and every label reads them, so text one label measured is not measured again for another: a ticker that shifts its numbers along a row of tiles, a list scrolled back to rows it showed before, or the same title on every row. On a device each measurement is a call into the platform's text layout. The newest 512 sizes are kept, with the 512 before them while they are still read, and replacing the measurer forgets them. In the native benchmark's screen, a ticker frame that rewrites 300 labels now measures 1 instead of 300. With the benchmark's approximate measurer, which costs about as little as a lookup, scrolling costs 1% to 1.5% fewer host instructions and creating 1,000 cards 1.2% more. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1183](https://github.com/leptoskit/leptoskit/pull/1183)
- **Skip dropping stand-ins that own nothing.** When a memoized row is kept, the guest tree no longer runs the drop code for the stand-in element the row was given if that element owns no heap memory. In the native benchmark's screen guest, dragging a list costs 0.6% to 1.8% fewer host instructions and flinging one 0.4% to 1.1% fewer, with other scenarios unchanged. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1165](https://github.com/leptoskit/leptoskit/pull/1165)
- **Measure each list label once instead of twice.** A label in a column that shrinks to fit its text, as in most list rows, was measured twice when it first showed: once in the row's width and again in the column's, which is the width the label measured. Lines break greedily on every platform, so text that came out no wider than the width it is offered breaks the same way there and has the same size. The surface now reuses that measurement instead of asking the platform again; buttons, whose native chrome is laid out with their title, still measure each width. In the native benchmark's screen, scrolling now measures half as many labels (jump: 4,804 to 2,402; drag: 84 to 42; fling: 448 to 224), which on Linux, Android, and the Apple platforms are calls into the platform's text layout. With the benchmark's approximate measurer, jump costs 2.7% fewer host instructions on the compiled engine and 1.5% fewer interpreted; fling 1.4% and 0.7%; drag 0.9% and 0.6%. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1177](https://github.com/leptoskit/leptoskit/pull/1177)
- **Validate rarely set props only where they are set.** The element checks every guest frame runs now look at media, scroll offsets, and overlays only when an element sets one of its rarely set props, which most elements never do. In the native benchmark's screen guest, a ticker frame and a jump to an unrelated scroll offset cost 0.8% fewer host instructions, and drag scrolling 0.4%. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1165](https://github.com/leptoskit/leptoskit/pull/1165)
- **Leave stand-ins out of a tree's validation walk.** Validating an element tree leaves memo stand-ins out of its walk as it reaches them, instead of queuing each and skipping it later. A scrolled list's children are nearly all stand-ins, so its walk no longer grows a queue for them. With one codegen unit, the native benchmark's screen guest spends 1.1% fewer host instructions per drag step. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1165](https://github.com/leptoskit/leptoskit/pull/1165)

#### Update bound web labels without rebuilding the screen

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1206](https://github.com/leptoskit/leptoskit/pull/1206)

On the web, a label made with `Element::text_from` (or `Text(move || …)`) now rewrites its own text node when a signal it read changes, and a colour bound with `background(move || …)` sets its own node's colour. Before, building the screen read every bound value in the screen's own effect, so changing one label rebuilt the whole screen around it, as `move || leptoskit::web::render(screen())` does. Binding reads while an element is built are now untracked on every platform; the native guest already refreshed its bindings on its own.

In the arena's `mount` scenario in headless Chromium, marking 100 of 1,000 cards now reaches the screen in one frame (update 19.5 → 16.4 ms), and the script it runs drops from 6.4 ms to 0.4 ms. Creating and clearing the cards cost the same as before: each label subscribes through one small subscriber rather than an effect, and the labels whose signals changed are refreshed together in one task.

A text field's bound value and a switch's bound colour are still read by the screen, which rebuilds when they change.

#### Cache the web renderer's repeated strings

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1206](https://github.com/leptoskit/leptoskit/pull/1206)

The web renderer sends the browser the same few strings for every element: attribute names such as `data-lk-style` and `class`, tag names, and the style scope and class string that elements which look alike share. Each one was copied out of wasm memory and decoded again. leptoskit now turns on `wasm-bindgen`'s string cache and adds those strings to it, so they cross as one cached JavaScript string.

Creating 1,000 cards in the screens benchmark decodes 2,000 strings instead of 16,000, and its script time is 6–16% lower in headless Chromium. The cache keeps at most 2,048 style strings and starts over past that, so styles that change every frame cannot grow it without bound. The wasm grows by about 3 KB gzipped.

#### Adopt web scoped styles as constructed stylesheets

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1210](https://github.com/leptoskit/leptoskit/pull/1210)

In a browser that adopts constructed stylesheets, the web renderer now adds each element's scoped styles to the document once, in stylesheets the document adopts, and selects them by a class the element carries. Before, every render wrote all the scopes it showed into its own `<style>` and named its root after that set, so a list that scrolled a row with a new look into view replaced the whole sheet, and the browser parsed it again and restyled every element. A render now builds the CSS of only the scopes the document has not seen, and puts them in a new small sheet: a rule added to a sheet the document already holds makes the browser analyse that whole sheet again and restyle the page, while a new sheet costs it only its own rules. Small sheets merge in pairs of like size, up to 256 scopes, so the document keeps a few dozen at most. The render's own `<style>` keeps the defaults, and adopted sheets come after it in the cascade, so the computed styles are the same as before on every arena screen.

In the arena's `autoscroll` scenario in headless Chromium, the page spends 21% less time in script and 72% less restyling than with one sheet that gains rules, and creating 1,000 cards in `mount` takes 3.9% less time. The `ticker` scenario is unchanged within noise.

A server render, and a browser without adopted stylesheets, writes every scope into the render's `<style>` as before. `leptoskit_testing_library` leaves the scope classes out of the markup it compares, as it already did for the scope attribute.

#### Match keyed web children by key, not position

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1210](https://github.com/leptoskit/leptoskit/pull/1210)

On the web, a child with a key (`Element::key`) now keeps the DOM node of the child that had its key when the screen is built again, as the native renderers already did. Before, the web renderer matched children by position, so a virtual list that scrolled by one row rewrote every row it kept with its neighbour's text, colour, place, and position in the set, and the browser restyled them all. A list that recycles its children (`Element::recycle_children`) hands the node of a row that left to the row that arrived. Children without a key still match by position, and the server's markup is unchanged.

In the arena's `autoscroll` scenario in headless Chromium, the feed's DOM writes over two seconds of scrolling drop from 1,858 text and 1,858 class changes to 54 of each, layout time drops by 66%, and script time by 7.5%. Creating, updating, and clearing the `mount` scenario's 1,000 cards cost the same as before.

#### Lay out plain web texts as blocks, not flex boxes

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1206](https://github.com/leptoskit/leptoskit/pull/1206)

On the web every element was a flex container, a `Text` included, so the browser wrapped each label's own text in an anonymous flex item and ran the flex algorithm around it. A `Text` that holds only its text, with no class or style that sets its display or how it arranges content, is now a block: it lays the text out exactly where the flex box put it, without the flex pass. The benchmark screens render pixel for pixel as before.

In headless Chromium, creating 1,000 cards (2,000 labels) takes 19% less time and their layout 44% less; marking every tenth card takes 10% less, and a ticker frame of 300 labels 17% less.

- **Scan a web root for radios only when it has some.** On the web, a screen that is built again no longer searches its whole DOM for radios, rewrites its radio scope attribute, and adds its touch listener on every render. The root does that work when it is first built, and again on later renders only when its tree holds radios to name. A scrolled list rebuilt on every frame skipped none of it before. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1210](https://github.com/leptoskit/leptoskit/pull/1210)

#### Keep web event listeners attached across renders

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1210](https://github.com/leptoskit/leptoskit/pull/1210)

On the web, an element's press, key, focus, blur, scroll, and text input listeners now stay attached while the screen is built again, and call the handlers of the latest render. Before, each rebuild removed every listener and added a new one with a new JavaScript function, since one closure cannot be told from another. Every node inside a scroll view listens for scroll, because a scroll event does not bubble, so a scrolled list re-attached a listener for each node of each row it showed on every frame.

In the arena in headless Chromium, the `autoscroll` scenario runs 27% less script and `ticker` 5.8% less. Pressing a button still reaches the app, and the `mount` scenario is unchanged.

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

#### Keyboard shortcuts for the whole app on the web

_Owner:_ Ifiok Jr. · _Introduced in:_ [8de3f4c](https://github.com/leptoskit/leptoskit/commit/8de3f4c497639561553ce1d2767baabbe41f2933) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`use_shortcut` runs a function when the person presses a key, wherever focus is, even when nothing has focus. It suits ⌘K to search or a single letter that opens a drawer, which `on_key` can't express because it only hears keys pressed inside its element.

```rust
let search = FocusRequest::new();
use_shortcut(Shortcut::primary("k"), move || search.request());
use_shortcut(Shortcut::key("w").unless_typing(), move || toggle_drawer());
```

`Shortcut::primary` holds ⌘ on Apple devices and Ctrl elsewhere. `.shift()` and `.alt()` add modifiers, and `.unless_typing()` leaves the key alone in a text field. A shortcut stops when its component goes, the newest of two matching shortcuts wins, and a key an element's `on_key` handled never reaches one.

Shortcuts work on the web today. Native hosts and the terminal don't deliver keys to them yet, so there a shortcut does nothing for now.

#### CanvistEditor: a place for a canvist text editor

_Owner:_ Ifiok Jr. · _Introduced in:_ [5c71502](https://github.com/leptoskit/leptoskit/commit/5c71502b830239c1bcbf9301497142aa2003aa9a) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`CanvistEditor(id)` is a new element, with its own `NativeKind::CanvistEditor`, that marks where a [canvist](https://github.com/canvist/canvist) text editor shows. The app owns the editor through a state handle and gives the element the handle's id, so the document never travels through props. `placeholder`, `read_only`, and an accessible label work as on a `TextArea`, and the element must have a name like any text field.

This change adds only the place. On the web the element renders an empty `<div data-lk-canvist-editor="id">` that the editor's host looks for, and a server-rendered page names the browser's own editor on it when it hydrates; the host is the experimental, unpublished `leptoskit_canvist` crate, and the `leptoskit` component that joins the two comes next. macOS, iOS, Android, Linux, and Windows show an empty view, the terminal a dim block, and the watch surfaces refuse the element. The Swift and Kotlin renderers that generated apps use show an empty view too; the Swift ones used to stop on a kind they did not know.

The wire name is `canvist_editor`, appended last in the wire kind table, so existing codes keep their meaning.

#### Date and time fields on `TextInput`

_Owner:_ Ifiok Jr. · _Introduced in:_ [bbc40cd](https://github.com/leptoskit/leptoskit/commit/bbc40cd01577edbdf282bacbda927be4835fdcd2)

`Keyboard` gains `Date`, `Time`, and `DateTime`, which make a `TextInput` a date or time field without hand-written JavaScript. Its value is the ISO 8601 text a browser's own picker produces: `YYYY-MM-DD`, `HH:MM`, or `YYYY-MM-DDTHH:MM`, with no offset or time zone. `Element::min` and `Element::max` bound it in the same format, `NativeProps::min` and `NativeProps::max` read the bounds back, and `Keyboard::check` checks a value against the format, the calendar, and the bounds, answering a `DateTimeError` (`Empty`, `Malformed`, `BeforeMin`, or `AfterMax`).

The web renders `<input type="date">`, `type="time"`, or `type="datetime-local"` with `min` and `max`. Every other platform has no picker yet and shows a text field with the format as its placeholder, which `Element::keyboard` sets when the field has none: iOS (UIKit and the Swift renderer) offers its numbers-and-punctuation keyboard, the terminal takes only digits and the format's separators up to its length, and Android, macOS, Windows, and GTK take any text. No native platform enforces the bounds. Matching on `Keyboard` now needs arms for the three new kinds.

#### `Element::memo` skips rows a native screen already shows

_Owner:_ Ifiok Jr. · _Introduced in:_ [93e1d37](https://github.com/leptoskit/leptoskit/commit/93e1d37ef168f89a9be7bd5a3032d27c2a9bb811)

A native app's screen is built again after every event, so a list that scrolls a few points rebuilds every row it shows only to find most of them unchanged. `Element::memo(deps, || row)` builds the row only when `deps` changed since the screen last showed it from the same call site. Otherwise the native guest keeps the widgets it has, without building, comparing, or sending anything for that row.

```rust
fn feed_item(item: &VirtualItem) -> Element {
	let index = item.index;
	Element::memo(index, || feed_row(index))
}
```

`deps` must name everything the row shows and everything its handlers read when they are built, as with a dependency list in React's `useMemo`. Values bound with `text_from` and `background_from` keep following their signals in a kept row, and elements that rebuild their own children, such as `For`, are always built. Other renderers build the row every time, so `memo` changes how much work a frame does, never what it shows.

In the native benchmark, wrapping the 10,000-item feed's rows in `memo` cut the host's CPU instructions for a drag scroll step by 49% and a fling step by 37%, and the guest's fuel by 65% and 56%. Mounting the feed costs about 6% more CPU and 2% more fuel, for the bookkeeping of its first rows, and screens that do not use `memo` cost about 1% more fuel and no more CPU.

#### Add ergonomic platform features and capability catalog

_Owner:_ Ifiok Jr. · _Introduced in:_ [65c9b66](https://github.com/leptoskit/leptoskit/commit/65c9b66b6d97b26fece49f1003ceb73cb80ae59a) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Expose opt-in Cargo features on `leptoskit` (`live-activities`, `home-widgets`, `app-shortcuts`, `android-intent`, `menu`, `window-state`, `updater`, plus the `mobile-surfaces` and `desktop-extras` bundles) that re-export those plugins under `leptoskit::platform::*` and forward `leptoskit/guest`.

Expand `leptoskit_native::target::Capability` with exhaustive iOS and Android OS capabilities (including both wired built-in plugins and transparent entries for OS capabilities not yet wired as native plugins), along with `Capability::ALL`, `as_str()`, `plugin_crate()`, `runtime_plugin_name()`, `cargo_feature()`, `has_builtin_plugin()`, `summary()`, `TargetPlatform::supports()`, `PlatformCapabilities::supported_capabilities()`, and `PlatformCapabilities::available_capabilities()`.

#### Move keyboard focus once with `FocusRequest`

_Owner:_ Ifiok Jr. · _Introduced in:_ [f9752b8](https://github.com/leptoskit/leptoskit/commit/f9752b87d178230e24d89cb8df527e6f7e9518b6) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`FocusRequest::new()` makes a `Copy` handle. Give it to a widget with `focus_on(request)` and call `request()` from any handler: focus moves to that widget once, after the screen next updates, and later updates leave focus where the person has since put it. Use it to land in the code field after a code is sent, to return to the button that opened a menu, or to put a screen reader on an error summary. `focused(true)` is unchanged and still suits a widget that should always hold focus.

It works on every backend: `focus()` on the web (text and containers get `tabindex="-1"` so they can take it), the focus ring in the terminal, `grab_focus` on GTK, first responder on macOS and iOS, `SetFocus` on Windows and `requestFocus` on Android. Where a platform has no keyboard focus for a widget, iOS and Android move the VoiceOver or TalkBack cursor instead, and macOS and Windows leave focus alone. On macOS, Windows, iOS and Android the widget does not hear a `Focus` event for a requested move.

Renderer authors: `NativeProps` gains `focus_request`. `NativeSurface` sends it only with the commit that makes a new request, so a backend focuses `MutationList::focus_target()` after applying a batch and keeps no state.

- **Gestures on a view.** A view can follow a finger. `gesture(Gesture::tap())`, `pan`, `long_press`, `pinch`, `rotation`, and `fling` recognize the pointer in one arena shared by the Android widget backend and Linux. `simultaneous`, `exclusive`, and `race` compose recognizers the way a pinch and a rotation share one gesture, or a pan wins over a tap. A drag that wins claims the pointer so the control underneath does not also click. A tap does not, so a button still presses. iOS, macOS, Windows, the web, the terminal, and the generated Swift and Kotlin renderers still deliver presses and clicks only. _Owner:_ Ifiok Jr. · _Introduced in:_ [955a1bf](https://github.com/leptoskit/leptoskit/commit/955a1bf7d00666992a8ccd52032131c7ae97cca1) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Hear the ⌘ key in key handlers on the web

_Owner:_ Ifiok Jr. · _Introduced in:_ [25a25a8](https://github.com/leptoskit/leptoskit/commit/25a25a8f96aa4774c9f855eff3423c0061308c6f) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`on_key` on the web now hears keys pressed with ⌘ held. Until now it skipped every one of them, so a web app could not save on ⌘+Enter or open search on ⌘+K.

`KeyPress` gains a `meta` field for the command key, with `KeyPress::meta()` to build one in a test. `KeyPress::is_primary()` is true when the platform's shortcut modifier is held: ⌘ on a Mac, an iPhone or an iPad, and Ctrl everywhere else. In a browser it follows the device the browser runs on.

```rust
View().on_key(move |key| {
	if key.is_primary() && key.key == "Enter" {
		save();
		EventOutcome::Handled
	} else {
		EventOutcome::Unhandled
	}
})
```

A ⌘ key that no handler takes is still the browser's, so ⌘+R reloads and ⌘+L goes to the address bar as before.

Two things to check in existing code. `KeyPress` has a new public field, so a `KeyPress { .. }` literal needs `meta`. And `KeyPress::is` no longer matches while ⌘ is held, which only matters on the web, where those keys never arrived before. `Tabs`, `RadioGroup` and `Menu` leave ⌘ with an arrow key alone, since that is back and forward in a browser on a Mac.

A terminal is never told about ⌘, so `meta` is always false there. The native widget backends do not deliver key presses to `on_key` yet.

#### Keyed children, and a virtual list that recycles its rows

_Owner:_ Ifiok Jr. · _Introduced in:_ [69b6b77](https://github.com/leptoskit/leptoskit/commit/69b6b7749c0bee5e552be3ec864bcc166e851878)

`Element::key` names a child among its siblings, so a rebuild that moves it keeps its widget and everything inside it. Children without a key still match by position. Give the rows of a list that reorders or gains rows at the top the key of what they show, and a rebuild sends only the rows that arrived or left, moving the rest:

```rust
View().children(messages.iter().map(|message| MessageRow(message).key(message.id)))
```

`Element::recycle_children` goes further for lists that show content rather than keep state: when a rebuild drops some keyed children and adds others, the new ones take over the widgets of the ones that left, the way `RecyclerView` and `FlashList` reuse their cells. A move puts back only the children that changed order, so a window that shifted by a row moves one row.

`VirtualList` now does both: each row is keyed by its index and the list recycles. Scrolling rewrites only the rows that scrolled in, on widgets that already exist, and creates nothing however long the list is. On the 10,000-item feed benchmark a fling step sends 15 mutations instead of 99 and takes less than half the time on Linux, and a drag step sends 4 instead of 29. Since a row's widget can move to another item, keep per-item state in the screen's data rather than in the row.

Native apps that run their UI as a Wasm guest get the same matching: the host keys each node by the guest's own identity for it, so a row the guest moved keeps its widget on the device.

#### A field's label focuses it on the web

_Owner:_ Ifiok Jr. · _Introduced in:_ [0170294](https://github.com/leptoskit/leptoskit/commit/0170294ffef2da84f21c303fb7859fc8eec160e8) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

A `Text` that names a field through `aria_labelled_by` now renders as `<label for="…">` on the web, so a click on the label focuses a `TextInput`, `PasswordInput`, `TextArea` or `Slider` and toggles a `Checkbox`, `Switch` or `Radio`, with no handler and no script. It applies when the field has an `id`, is named by exactly one plain `Text`, and no other field is named after the same text. `leptoskit_aria::Field` and `leptoskit::form` already build this shape. The markup for such a text changes from `<span>` to `<label>`; its styles and its `id` stay the same.

On Android, the label's view gets `labelFor`, so TalkBack knows which field it names. Other platforms are unchanged: clicking a label is not a convention there, and the field already carries the label's text as its name.

#### Open links in a new tab, save them, or open them natively

_Owner:_ Ifiok Jr. · _Introduced in:_ [e5e6912](https://github.com/leptoskit/leptoskit/commit/e5e6912ebad6fcc21582314d0aa6355cca54c554) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

A `Pressable` link can now say where it opens and whether it is a download.

```rust
Pressable("Open the admin")
	.href("https://admin.example.com/")
	.target(LinkTarget::NewTab)
	.child(Text("Open the admin ↗"));

Pressable("Export").href("/people/7/export").download("person-7.json");
```

On the web, `LinkTarget::NewTab` renders `target="_blank" rel="noopener noreferrer"` and tells screen reader users the link opens in a new tab. `download(name)` renders `<a href download>`, so the browser saves the file under that name. A name that is not one plain file name is ignored.

Native apps used to ignore `href`. With the new `links` feature, pressing a link that has no `on_press` handler opens an absolute HTTP(S), `mailto:`, `tel:` or `sms:` link outside the app, through `leptoskit_plugin_linking`: directly on macOS, Windows and Linux, and through the host's `linking` plugin in a Wasm guest on iOS and Android. A link with a handler, a relative link and a disabled link behave as before.

#### An app's own fonts on every platform

_Owner:_ Ifiok Jr. · _Introduced in:_ [b4744bd](https://github.com/leptoskit/leptoskit/commit/b4744bd432011c953a8a1a932f3306b270eed0ef) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Declare the typefaces an app bundles once, in `leptoskit.toml`, and choose one with the class the web already uses:

```toml
[theme.fonts.hand]
family = "Skribble Noto Sketch"
faces = [
	{ file = "fonts/NotoSketch-Regular.ttf" },
	{ file = "fonts/NotoSketch-Bold.ttf", weight = 700 },
	{ file = "fonts/NotoSketch-Italic.ttf", style = "italic" },
]

[theme.fonts.display]
faces = [{ file = "fonts/Recursive.ttf", weight = [300, 1000] }]
```

`font-[var(--hand)]` now draws the family on the web, iOS, Android, and macOS, and every text inside the element inherits it. Faces are matched by weight and style as `@font-face` rules are, a variable face draws the weight asked for on its `wght` axis, and layout measures each label in the face that draws it.

- The build checks every declared file and stops with an error naming the `[theme.fonts]` entry and the path it looked at when a file is missing or isn't a TrueType or OpenType font.
- Native builds write `fonts.json` beside the app bundle; the generated iOS, Android, and macOS hosts register the files before their first layout. The web build writes and links `leptoskit-fonts.css`.
- `leptoskit_native::fonts` holds the manifest, the face selection, and `install` for hosts written in Rust; `NativeProps::font_family` and `TextStyle::{italic, face}` carry the choice to measurement and drawing. `font-sans`, `font-serif`, and `font-mono` now return to the system font on native platforms.
- The AppKit and UIKit backends draw and measure declared faces once installed. The host text measurer's C ABI gains the face to measure in, and `lk_fonts_install` and `lk_fonts_select` let Swift and Kotlin hosts install the manifest and choose faces exactly as layout does.
- Windows, Linux, HarmonyOS, watchOS, the terminal, and the Rust `leptoskit_android` backend still draw the system font.

#### Modal and Popover show content above the screen

_Owner:_ Ifiok Jr. · _Introduced in:_ [08a70cb](https://github.com/leptoskit/leptoskit/commit/08a70cb0dbd8a153b2b8eb285099920fb6d2252c) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`Modal(open)` blocks the screen until it is answered, and `Popover(anchor, open)` hangs from the element with that `id`. Both stay in the tree while closed. `.on_dismiss(...)` hears Escape and a press outside as a request to close, and the overlay closes when the next build says so. `.initial_focus(id)` names what takes focus on opening, and `.placement(Placement::BelowEnd)` picks a popover's side. In `view!` they are `<Modal open=…>` and `<Popover anchor=… open=…>`.

On the web a `Modal` is a `<dialog>` opened with `showModal()` and a `Popover` uses the `popover` attribute, so the browser supplies the top layer, the inert page, the focus trap and focus restore. The terminal draws overlays last, keeps Tab inside an open modal, and gives focus back on close.

macOS, iOS, Android, Linux and Windows draw an overlay as a layer in the right place for now. Nothing asks to dismiss it there, focus is not moved or kept inside, and a parent that clips or scrolls cuts it off.

For backend authors: `NativeKind` gains `Modal` and `Popover`, `NativeEvent` gains `Dismiss`, and `NativeProps` gains `overlay`. A backend that returns `true` from the new `NativeBackend::presents_overlays` is told the real kinds and given open overlays' frames in viewport coordinates. Every other backend is given a `View` with a frame relative to its parent. The guest event ABI gains kind 9 (dismiss), and the bridge event codes gain 10.

#### Add platform targeting and capability queries

_Owner:_ Ifiok Jr. · _Introduced in:_ [fee46c0](https://github.com/leptoskit/leptoskit/commit/fee46c0e80a311139a43d5b33ea3f559aae84df6) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`leptoskit::target` adds a shared runtime and compile-time platform API (`TargetPlatform`, `PlatformFamily`, `PlatformSwitch`, `PlatformCapabilities`, `Capability`, `CapabilitySupport`, `with_platform`, and `on_ios` / `on_android` / `on_mobile` / `on_macos` / `on_windows` / `on_linux` / `on_desktop` / `on_apple` / `on_web` / `on_extension` / `on_watch`) so universal apps can cleanly opt into platform-specific features and test every platform branch from any host.

`leptoskit_build::platforms()` now also recognizes `harmonyos`, `wearos`, `watchos`, and `quest` alongside the existing platform features.

#### Camera sessions and Camera surface

_Owner:_ Ifiok Jr. · _Introduced in:_ [f58eb08](https://github.com/leptoskit/leptoskit/commit/f58eb08f0bec47c9958a5b0bb2d5a3d9792cbf28) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`leptoskit_plugin_camera` is a new runtime plugin, `camera`, for host-owned camera sessions. Create or release a session for the back or front lens, set torch when the hardware supports it (otherwise `Unavailable`), take a bounded still into app cache (URI + width/height/mime/size matching `image_picker` Asset framing), and snapshot status. Show the same session with a new `Camera(session_id)` native widget kind that binds a host-owned id the way `Scene3d` and `Video` bind theirs (requires an accessible label or `aria_hidden`).

Ask for camera access through the `permissions` plugin; this plugin returns `PermissionDenied` when capture lacks a grant. iOS and macOS use `AVCaptureSession` / `AVCaptureVideoPreviewLayer`; Android uses CameraX / `PreviewView`; the browser uses `getUserMedia` into HTML `<video>`. Windows, Linux, and HarmonyOS return `Unavailable`. Video recording remains out of scope for this release.

- **Add `leptoskit_plugin_live_photo` with create/start/stop/status/release and a `LivePhoto` surface bound by session id (`PHLivePhotoView`).** Android and browser remain Unavailable; editing remains later scope. _Owner:_ Ifiok Jr. · _Introduced in:_ [13da9d6](https://github.com/leptoskit/leptoskit/commit/13da9d61f3252c056816f1da31516fd4e5040f9c) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Add `leptoskit_plugin_maps` with create/camera/markers/status/release and a `Map` surface bound by session id (MapKit / Google Maps).** User location and shapes remain later scope. _Owner:_ Ifiok Jr. · _Introduced in:_ [10ddb6f](https://github.com/leptoskit/leptoskit/commit/10ddb6fef86dc107d73054a9e2f2542f6e922da8) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Screen state and queries survive a rebuild

_Owner:_ Ifiok Jr. · _Introduced in:_ [c7a85ef](https://github.com/leptoskit/leptoskit/commit/c7a85ef05c4a1a510f6136b444ad4a0c2ef1af5e) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

leptoskit builds a screen again whenever a signal it read changes. Two things broke under that: a `RwSignal::new(..)` inside a screen ran again with every rebuild, so a chosen filter or a typed field reset as soon as the screen redrew, and a `use_query` in a screen refetched in a loop, because the rebuild its data caused mounted the query again while the data already counted as stale.

- `leptoskit_native`: `remember(|| initial)` returns the same `RwSignal` on every build of the screen, told apart by its place in the source and by order. `remember_keyed(&key, || initial)` names the value by a key instead, for rows that move. A value is released once a whole build no longer reaches it, such as after navigating to another route. `guest::mount` keeps the values for native apps. In the browser, `web::screen(move || ..)` replaces `move || web::render(..)` and does the same. `ScreenState` is the store underneath, for hosts of their own. Both functions are in `leptoskit::prelude`, and the module is `leptoskit::remember`.
- `leptoskit_query`: a query mounted within two seconds of this client's last fetch of it takes that fetch's data or error instead of fetching again, like SWR's deduping interval. The window covers `RefetchOn::Always` and `retry_on_mount`, and not invalidation, `refetch()`, focus, reconnect, or intervals. Data from `set_query_data`, initial data, or hydration doesn't count as a fetch. Set it with `with_mount_dedupe` on `QueryDefaults`, `QueryOptions`, or `QueryObserverOptions`; `Duration::ZERO` gives TanStack's behaviour. `QueryOptions`, `QueryDefaults`, and `ResolvedQueryOptions` gain a `mount_dedupe` field, so code that builds them with struct literals needs it too.

An app with its own keyed store and a long stale time to work around this can switch to `remember` and drop both.

#### Scroll an element into view with `Reveal`

_Owner:_ Ifiok Jr. · _Introduced in:_ [6aef48a](https://github.com/leptoskit/leptoskit/commit/6aef48a580ac38f8dc06b281c49c9036faf04151) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

A screen can now bring one element into view without knowing where layout put it. Create a `Reveal`, give it to the element with `reveal_on(&reveal, ScrollAlign::Nearest)`, and call `reveal.request()` from any handler. Each request scrolls once, after the next update, and the person scrolls freely afterwards. `ScrollAlign` is `Start`, `Center`, `End` or `Nearest`, and `Nearest` does nothing when the element is already in view.

On the web this is the browser's `scrollIntoView`, smooth unless the person asked for reduced motion. In native apps the surface works out the offset from layout and scrolls the nearest `ScrollView` around the element. Only that one view scrolls, and an element outside any `ScrollView` is left alone.

The GTK, Windows, AppKit and UIKit backend crates now apply `scroll_offset`, which they ignored before, so `Reveal` and `VirtualList`'s programmatic scrolling work in the generated Windows and Linux apps. GTK, Windows and AppKit jump to the offset; UIKit animates when asked. The terminal and HarmonyOS still don't scroll from code.

`NativeProps` gains a `reveal` field, which the surface answers itself and never sends to a backend.

#### TextArea: a field for several lines of text

_Owner:_ Ifiok Jr. · _Introduced in:_ [ce9d470](https://github.com/leptoskit/leptoskit/commit/ce9d470863cd327cdd87a36a12738c0fd356986c) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`TextArea()` is a new component, with its own `NativeKind::TextArea`, for notes, comments and messages. Enter adds a line instead of submitting, long lines wrap, and the field scrolls its own content. It is controlled like `TextInput`: `on_change` receives the proposed text with lines separated by `\n`, and `placeholder`, `read_only`, `max_length`, `capitalize`, `autocorrect` and `autocomplete` apply. It never raises `Submit`.

The web renders a `<textarea>`; macOS an `NSTextView` in an `NSScrollView`; iOS a `UITextView`; Android a multi-line `EditText`; Linux a `gtk::TextView` in a `gtk::ScrolledWindow`; Windows a multi-line `EDIT` control; the terminal a wrapping editor with line-wise arrow keys. The Swift and Kotlin renderers that generated apps use draw it too. GTK and Windows show no placeholder, and HarmonyOS and the watch surfaces do not draw the component.

`aria_multiline(true)` on a `TextInput` or `PasswordInput` now fails validation, because a single-line field that calls itself multi-line misreports itself to assistive technology. Use `TextArea` instead.

- **Typed text-input hints.** `TextInput` now carries the keyboard and text-editing hints that hand-written JavaScript used to provide, so every interface stays in leptoskit's own Wasm tree: `keyboard` (Text, Email, Number, Decimal, Phone, Url, Search), `read_only`, `max_length`, `capitalize` (None, Words, Sentences, Characters), `autocorrect`, and `submit_label` (Done, Go, Next, Search, Send). Each platform maps them to its own controls: the web to `type`, `inputmode`, `readonly`, `maxlength`, `autocapitalize`, `autocorrect`, `spellcheck`, and `enterkeyhint`; iOS to `keyboardType`, `autocapitalizationType`, `autocorrectionType`, `spellCheckingType`, and `returnKeyType`; Android to `inputType`, `imeOptions`, `InputFilter.LengthFilter`, and a cleared key listener for read-only fields; GTK to `set_input_purpose`, `set_editable`, `set_max_length`, and `InputHints`; macOS to `isEditable` and delegate truncation plus the field editor's correction and spell checking; Windows to `EM_SETREADONLY` and `EM_LIMITTEXT`. `read_only` implies `aria-readonly`. The Swift and Kotlin bridge renderers and the terminal backend honour the same props. _Owner:_ Ifiok Jr. · _Introduced in:_ [6d42b06](https://github.com/leptoskit/leptoskit/commit/6d42b068273560b572fa4c7f5f4475b33a03563b) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Ding-inspired toast pills.** Status toasts arrive as a 44px shape, spring open into a pill, morph in place when a newer message arrives, and shrink before they leave — the same phase model and spring tunings as [Ding](https://github.com/YusufCeng1z/ding). Hold a `Toaster`, call `success` / `error` / `warning` / `info` / `loading`, rebuild from `toaster.state()`, and advance phases with `poll`. `ToastViewport` draws the stack from shared builders, so every backend that already draws `View`, `Text`, `Button`, and `Vector` can show a toast. _Owner:_ Ifiok Jr. · _Introduced in:_ [ab77e98](https://github.com/leptoskit/leptoskit/commit/ab77e9807ae2c781c3d7a80ff5e00c270cfac4b6) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Video players and Video surface

_Owner:_ Ifiok Jr. · _Introduced in:_ [130c61f](https://github.com/leptoskit/leptoskit/commit/130c61f9f2fa514b14122055e7c1021735ce2a3b) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`leptoskit_plugin_video` is a new runtime plugin, `video`, for host-owned URL video players. Create or replace a source, play, pause, seek, set muted/loop/rate, snapshot status, and release the player. Show the same player with a new `Video(player_id)` native widget kind that binds a host-owned id the way `Scene3d` binds a scene (requires an accessible label or `aria_hidden`).

iOS and macOS use `AVPlayer` with an `AVPlayerLayer` surface; Android uses Media3 ExoPlayer with a `PlayerView`; the browser uses an HTML `<video>` element. Windows, Linux, and HarmonyOS return `Unavailable`. Tracks, caching, AirPlay, fullscreen controls, and iOS picture-in-picture enter against an attached player remain out of scope for this release.

### Fixes

- **Keep Android builds warning-free: omit the unused stderr fallback on Logcat, simplify pointer decisions, and account for Clippy's Android TLS false positive while retaining const initialization.** _Owner:_ Ifiok Jr. · _Introduced in:_ [7237130](https://github.com/leptoskit/leptoskit/commit/723713098b125431f6e762cbf4b6f3ebe5506a23) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Add invite redemption and 1-click Solana wallet billing

_Owner:_ Ifiok Jr. · _Introduced in:_ [2d52af1](https://github.com/leptoskit/leptoskit/commit/2d52af17bc259c1bdfb11c76434fdc968844df3d)

Adds the invite-only redemption flow and 1-click Wallet Standard Solana subscription management to the LeptosKit Cloud console, along with semantic element hydration regression tests.

- **Invite-only redemption screen (`leptoskit_cloud_app`):** gates signed-in accounts with `whoami.admitted == false` to `/invitations` across `/`, `/welcome`, and console routes, offering an accessible invite-code form backed by `redeem_cloud_invite`, clear error reporting, a `lk cloud invite redeem <code>` CLI hint, and a sign-out escape hatch.
- **Browser Wallet Standard Solana transactions (`leptoskit_auth`, `leptoskit_cloud_app`):** exposes `connect_wallet`, `sign_and_send_solana_transaction`, `broadcast_signed_solana_transaction`, `SignedTransaction`, and `solana_chain_id` on `leptoskit_auth::client` using Wallet Standard `standard:connect`, `solana:signAndSendTransaction`, and `solana:signTransaction` fallback in pure Rust/Wasm, and wires 1-click subscribe, cancel, and resume controls on `/<org>/settings/billing` alongside CLI instructions.
- **Semantic element hydration tests (`leptoskit_native`):** audits the web renderer to confirm zero tachys `custom()` elements remain and adds regression coverage for every semantic `Tag` variant and labelled form inputs across reactive rebuilds.

- **Fix panic when shrinking children during reconcile.** - Slice added children from `common..new_len` instead of `old_len..new_len` in `NativeSurface::update_source_node` so removing children from an existing container no longer panics with an out-of-range slice index. _Owner:_ Ifiok Jr. · _Introduced in:_ [5d323bf](https://github.com/leptoskit/leptoskit/commit/5d323bfc6b15ae70a243fbe3d0d21bd6836d1765) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Hydrated web screens refresh their stylesheet when classes change.** Switching a theme or opening a panel could introduce new style scopes while leaving the initial CSS in place, so controls lost their layout and colours. The browser regression hydrates server HTML and changes padding in both directions. _Owner:_ Ifiok Jr. · _Introduced in:_ [9189d6a](https://github.com/leptoskit/leptoskit/commit/9189d6a89173a9ff009bf0a7d30b0639fd356fa9) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Regions committed together keep their own widgets

_Owner:_ Ifiok Jr. · _Introduced in:_ [7e61e9b](https://github.com/leptoskit/leptoskit/commit/7e61e9bceefea4db7c8e3a70fdd31deb21597898) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`NativeSurface::try_patch` applies patches in tree order, and it answered in that order too, though its contract (and the wasm host, which pairs each answer with the patch it sent) is the order given. A commit that changed two regions whose wire ids ran against the tree, such as a label above a list that gained a row, paired one region's wire ids with the other's widgets. A debug host stopped with "surface and wire tree diverged"; a release host could send a widget's events to another node. On a Solana Seeker, buying anything in Reapers stopped the app.

`try_patch` now answers in the order given. The wasm host's incremental tests check, after every commit, that each widget pairs with the wire node it was built from.

#### Native props read the same whatever serde_json's features

_Owner:_ Ifiok Jr. · _Introduced in:_ [736759c](https://github.com/leptoskit/leptoskit/commit/736759cc6082c21aa05025aab6823b785a0c3a21) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

An Android app that also used Solana's clients drew nothing: its first vector failed in the Wasm host with `invalid type: map, expected f32`. Those clients turn on serde_json's `arbitrary_precision` for the whole build, and under it a buffered number with a fraction is a map. The host read a node's props through `#[serde(flatten)]`, which buffers every value, and so did each animation `Keyframe`.

The host now reads a node with `WireNode::from_json`: the props and the keys beside them in two passes, with nothing buffered, and `Keyframe` lists its look's `opacity` and `transform` itself. Its JSON is unchanged.

The guest and the host now share `leptoskit_native::wire`: one table of kind codes and one `WireNode`. That fixes two more ways the sides disagreed:

- The host's own kind table stopped at `Camera`, so a `Map` or a `LivePhoto` showed as a plain view.
- An image's `source` was taken by the DevTools location, which used the same key, so native images had no source. A `DevTools` guest now sends its location as `source_location`.

`test:wire` runs the guest-to-host tests under `arbitrary_precision` too.

#### Compact layouts, fast Yoga, streaming diff & O(log N) hit

_Owner:_ Ifiok Jr. · _Introduced in:_ [3677b62](https://github.com/leptoskit/leptoskit/commit/3677b6245db20cc2387b3f547855364c319db735) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

- Box cold `Style.grid`, `Element.gesture`, and `Element.bindings` fields, pack `Tailwind` into a single `Option<Arc<TailwindInner>>`, gate DevTools-only `#[track_caller]` behind `devtools`, and fuse `Element::validate()` into a single pass.
- Optimize `leptoskit_yoga` with contiguous flex-line ranges, empty/measured leaf fast paths, direct in-flow child iteration, inline `LayoutCache`, and `subtree_pass` dirty pruning.
- Stream `NativeSurface` reconciliation directly without cloning a resolved intermediate tree, prune clean subtrees in `collect_frames`/`place`, binary-search monotonic hit-test siblings in O(log N), switch `Flattener` to a dense zero-clone arena, and encode FFI mutation props by reference without cloning `NativeProps`.

#### Faster Wasm host, external measure & in-place guest tree

_Owner:_ Ifiok Jr. · _Introduced in:_ [53e3f0e](https://github.com/leptoskit/leptoskit/commit/53e3f0e757532c73ef87282497e75c28e7df0fde) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

- Consolidate `leptoskit_wasm`'s `HostState` into a single `FastHash` node map with dense `wire_by_node` lookups, bool-deduped dirty lists, cached `TypedFunc` Wasm exports, and O(1) tail detachment in `HostState::detach`.
- Add `Yoga::set_measured` and `Yoga::calculate_layout*_with_measure` so `NativeSurface` measures text via an inline `Copy` `TextMeasureCache` reading `&shadow.props` directly instead of allocating per-node `Arc<RwLock<_>>` closures and cloning strings.
- Add `NativeBackend::apply_owned` so `HeadlessBackend` moves `MutationList` without cloning every `NativeProps`, share a static default `ApproxTextMeasurer`, and accelerate `LogBudget::admit` with exact fast-path JSON byte accounting.
- Reconcile `guest::tree::Tree::update` in place with a leaf fast path, immediate subtree eviction reusing a single DFS stack, and reverse build-order deletions (leaves and trailing siblings first).

#### Smaller web Wasm, lazy listeners & precompressed serving

_Owner:_ Ifiok Jr. · _Introduced in:_ [4001dbb](https://github.com/leptoskit/leptoskit/commit/4001dbb8ed91ecbdcb3caffdc86690b17607ba9c) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

- Remove `sha2` from `leptoskit_native`'s `web` feature in favor of a deterministic 64-bit `ScopeHasher`, emit non-default base CSS style deltas directly with `styles::delta_for`, fuse tree pre-scans into one `scan_tree` pass, attach DOM event listeners lazily via `Either` only when handled, and make `NodePath` zero-sized without `devtools`.
- Inject `<link rel="modulepreload">` and `<link rel="preload" as="fetch" type="application/wasm" crossorigin>` hints into built `index.html` files and enable `--strip-producers --low-memory-unused` in `leptoskit_cli`'s `wasm-opt` pipeline.
- Negotiate precompressed `.br`/`.gz` `index.html` in `leptoskit_axum`'s `SpaFallback` and serve precompressed static site/docs assets with `Vary: accept-encoding` in `leptoskit_app`.

#### Binary LKW1 guest wire, smaller guests, and fast Tailwind

_Owner:_ Ifiok Jr. · _Introduced in:_ [42c3217](https://github.com/leptoskit/leptoskit/commit/42c32178289561103166d9067be713926265efb2) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

- Stream native guest trees to the host with a compact binary wire protocol (`LKW1`) into a reused staging arena instead of per-node JSON serialization, while keeping single-pass JSON decoding for legacy and JS guests.
- Strip dead browser `wasm-bindgen` custom sections and unreachable exports before `wasm-opt -Oz` in `leptoskit_cli`'s guest optimizer, reducing native guest `.wasm` sizes by ~45–52% raw (~29–35% brotli).
- Defer `For`/`Show` region evaluation until expansion (avoiding duplicate subtree construction) and replace heavy sorting networks in `Tailwind::parse` with a compact insertion sort and bitflag fast paths.

- **App shortcuts wait while a modal is open.** On the web, an app shortcut such as Escape or W no longer runs while a `Modal` is open, and it no longer takes the key from the modal. Escape now closes the modal, as it should. Before, an app with its own Escape shortcut kept the key, so the modal stayed open. Shortcuts work again as soon as the modal closes. _Owner:_ Ifiok Jr. · _Introduced in:_ [535aa35](https://github.com/leptoskit/leptoskit/commit/535aa353b341e4e4479d5c9ce19f2b407dbf7b55) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Keep focus across web rebuilds and inside modals

_Owner:_ Ifiok Jr. · _Introduced in:_ [a1dd169](https://github.com/leptoskit/leptoskit/commit/a1dd169266d9fc0c2bc17705cdcc0afe846fb584) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

On the web, a screen that rebuilt replaced every landmark (`main`, `nav`, `header`, `footer`, `aside`, `article`, `section`, `search`), every heading, list, paragraph and label with a new element, instead of updating the one already there. Anything inside went with it: a text field lost its focus and its selection, and a person typing was dropped back to the top of the page.

Those elements now update in place, as `div` and `span` always did, so focus stays where it was after any rebuild.

A rebuild also no longer takes a node's `id`, `role`, `aria-*` and `tabindex` attributes off and puts them back: it sets the ones whose value changed and removes the ones that are gone. Before, a focused element that is only focusable through `tabindex`, such as a dialog's heading, lost focus to the page on every rebuild.

A `Modal` on the web now wraps Tab: past its last control focus comes back to its first, and Shift+Tab past its first goes to its last, instead of leaving the page for the browser's toolbar.

- **The web launch screen lifts once the app is drawn.** The HTML splash that `[app.launch_screen]` injects into `index.html` used to stay over the app for good: nothing called its `leptoskitDismissSplash()`. The web renderer now fades it out once the app's first render is painted, as iOS and Android end theirs at the first frame. An app that calls `leptoskit::splash::hold()` keeps it until `leptoskit::splash::dismiss()`, which now lifts it on the web too. _Owner:_ Ifiok Jr. · _Introduced in:_ [44cfd11](https://github.com/leptoskit/leptoskit/commit/44cfd118a6ab5aa6e98eb641048fa307c91e47d2) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Smaller server-rendered pages

_Owner:_ Ifiok Jr. · _Introduced in:_ [f8440e7](https://github.com/leptoskit/leptoskit/commit/f8440e78ff6fad3cf23ac1257bf146d31778eddd) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Server-rendered and static pages no longer repeat leptoskit's style reset for every differently styled element. Each element's typed styles start from about sixty declarations, such as `display:flex`, `flex-shrink:0`, and zeroed margins and padding, and every distinct look carried its own copy of all of them, about a kilobyte each. `leptoskit::web::render` now writes those defaults once per stylesheet, and each style scope's sheet holds only what differs from them, often a single declaration. Elements look the same: the defaults keep the specificity and order they had, below utility classes. A list of two dozen rows that differ only in width used to carry 27 copies of the reset and now carries one, and its markup is under 9 KB. Style scopes are also 16 hex digits instead of 64, since every element carries its scope.

The root element of each render now carries `data-lk-root`, which keeps one render's defaults from resetting the elements of a render earlier in the page. `leptoskit_testing_library` leaves it out of the markup it prints, as it does `data-lk-style`.

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit_native: components, Tailwind, and the renderer

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit_native` is the native side of the shared tree: builders for every component, from `View`, `Text`, and `Button` to `TextInput`, `PasswordInput`, `Slider`, and `ScrollView`, the Tailwind compiler, the retained element tree, and the diff that turns a commit into a mutation batch.

Every native backend implements `NativeBackend` and consumes the mutations this crate produces; the web build uses its optional `web` feature to render the same builders through leptos. App code normally reaches it through `leptoskit::prelude`, not as a direct dependency, so one screen works on every target.

### Features

- **Theme tokens in leptoskit.toml and deeper CSS var().** `[theme.colors]` and `[theme.lengths]` in `leptoskit.toml` name design tokens that `Theme::install_maps` loads into the process-wide Theme map. Arbitrary color and length utilities accept `var(--name)`, one nested `var()` fallback, and `/opacity` on color vars. The web adapter prepends `Theme::css()` so the browser sees the same `:root` custom properties native resolves through Theme. Tailwind `@theme` / `tailwind.config` files remain unsupported. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #538](https://github.com/leptoskit/leptoskit/pull/538)
- **CSS color variables and a Theme map.** Arbitrary color utilities can use `var(--name)` or `var(--name, fallback)`. The web stylesheet keeps the CSS function. Native paint resolves the name through `Theme::set_color` (or the fallback when the theme has no entry). `Theme::css` emits a `:root` sheet of the same names for the browser. Nested `var()`, non-color variables, and opacity modifiers on `var()` stay unsupported. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #536](https://github.com/leptoskit/leptoskit/pull/536)

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)
- **Paint italic text and per-edge borders on Linux and Android.** `border-t`, `border-l-2`, and the other edge border utilities now get the same default stroke color as a uniform `border`, and GTK and Android paint each edge instead of leaving those strokes undrawn. The `italic` utility also draws through GTK labels and Android text views, matching the web and the terminal. AppKit, UIKit, and Win32 still leave per-edge borders undrawn and italic upright. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #534](https://github.com/leptoskit/leptoskit/pull/534)
- **Yoga LayoutUnit rounding for Chrome grid parity.** Fractional grid tracks and percentage lengths resolve through Blink-style 1/64 CSS-pixel layout units, so Yoga frames match Chrome `getBoundingClientRect` for the shared Tailwind class trees. The grid parity probe covers nested grids, dense auto-flow, minmax, flex edges, absolute insets, percentages, and overflow. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #540](https://github.com/leptoskit/leptoskit/pull/540)
