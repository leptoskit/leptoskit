# Styling, Assets, Accessibility & Localization

## Built-in Tailwind subset & defaults

leptoskit compiles Tailwind utility classes directly in Rust—no Node.js, PostCSS, or Tailwind CLI required. Both web and native use React Native-style layout defaults:

- **Default container:** `flex`, `flex-col`, `flex-nowrap`, `items-stretch`, `flex-grow: 0`, `flex-shrink: 0`, `box-sizing: border-box`, `position: relative`.
- **Root element:** Root `View` / `ScrollView` fills viewport width and grows with content; add `min-h-screen` to fill height.
- **Units:** 1 spacing step = `0.25rem` (`4px` logical on native). `1rem` = `16px` on native. Supports `px`, `rem`, `%`, `vw`, `vh`, `0`.
- **Default text:** system font, `14px` logical, normal weight. Named sizes (`text-sm`, `text-lg`) set font size only—pair with `leading-*` or shorthand `text-sm/6`.

### Responsive, theme & interaction variants

| Variant                                | Behavior                                                                                                       |
| -------------------------------------- | -------------------------------------------------------------------------------------------------------------- |
| `sm:` / `md:` / `lg:` / `xl:` / `2xl:` | Min-width breakpoints at 640, 768, 1024, 1280, 1536 logical px (plus arbitrary `min-[968px]:`, `max-[968px]:`) |
| `dark:`                                | Follows system `prefers-color-scheme` or `leptoskit::appearance::set(Appearance::Dark\|Light\|System)`         |
| `active:`                              | Pressed state on `Button` and `Pressable` across web and native (overrides responsive/dark)                    |
| `disabled:`                            | A disabled control and what is inside it, across web and native (overrides `active:`)                          |
| `hover:`                               | Colors, opacity, and cursor on web (`@media (hover:hover)`) and in macOS, Windows, and Linux windows           |
| `focus-visible:`                       | Colors, opacity, and cursor on web; native apps draw their own focus ring. `focus:` is an error                |
| `starting:`                            | CSS `@starting-style` enter pose for transitions on web, iOS, macOS, and Android                               |

### Supported vs. unsupported CSS features

- **Supported everywhere:** Flexbox, CSS Grid (`grid-cols-N`, `col-span-*`, `gap-*`, `fr`, `minmax`), sizing/min/max/aspect-ratio, padding/margins (including negative margins), solid/translucent colors (`#hex`, `rgb()`, palette, `/opacity`), uniform borders & border radii, `opacity`, `overflow-hidden`, `hidden`, `contents`, `relative`/`absolute` + physical insets.
- **Partial platform support:**
  - `italic` and per-edge borders (`border-t`, `border-l-2`): web, terminal, Linux (GTK), Android, HarmonyOS (upright/undrawn on AppKit, UIKit, Win32).
  - Transforms (`translate-*`, `scale-*`, `rotate-*`) and transitions/keyframes: web, iOS, macOS, Android (ignored on Windows, Linux, terminal, HarmonyOS).
  - Glass backdrop (`Element::backdrop(...)`): web blur + macOS 26 / iOS 26 Liquid Glass (plain background elsewhere).
- **Not in shared compiler:** CSS shadows (`shadow-*`), gradients (`bg-gradient-*`), filters, `z-index`, `sticky`/`fixed`, `calc()`, logical edges (`ps-*`/`ms-*`), `group-*`/`peer-*` variants, arbitrary `@theme` files.

## Theme tokens (`[theme]`) & custom fonts (`[theme.fonts]`)

Declare design tokens once in `leptoskit.toml`:

```toml
[theme.colors]
brand = "#e11d48"
surface = "#ffffff"
surface-dark = "#0f172a"

[theme.spacing]
gutter = "20px"

[theme.fonts.display]
faces = [{ file = "fonts/Inter-Variable.ttf", weight = [100, 900] }]
```

Use them in classes on every platform:

- Named theme colors: `bg-brand`, `text-brand/80`, `border-surface`
- CSS variable syntax: `bg-[var(--brand)]`, `bg-[var(--brand, #e11d48)]/50`, `p-[var(--gutter)]`
- Custom fonts: `font-[var(--display)]` (draws and measures in the bundled font on web, iOS, Android, macOS, Linux, and Windows; Windows draws a variable font at one weight, so declare a file per weight; system font on HarmonyOS, watchOS, and terminal)
- First paint on the web: the build puts the Latin letters of each family's body and bold faces in the page's styles (up to 96 KB), so the first frame is drawn in the app's font, and sizes a fallback to match each font, so text that waits for a file doesn't move when it arrives. SSR documents get the theme and font rules inline through `ShellOptions::from_env()`; don't link `leptoskit-theme.css` or `leptoskit-fonts.css` by hand. Set `preload = true` on a family whose pages use another script, to fetch its whole file early too, and `preload = false` on a family only some pages use. A Content Security Policy needs `font-src data:`.
- Scoped overrides: wrap a subtree with `ThemeScope(theme, || ...)`

## Assets & safe areas

- Put images, fonts, Rive `.riv` files, and `.glb` models in `assets/` and reference them with `asset://path/to/file.png`.
- Native hosts load `asset://` bundled assets and local `file://` paths (not remote HTTP URLs in `Image`).
- Safe-area padding utilities: `pt-safe`, `pb-safe`, `pl-safe`, `pr-safe`, `p-safe`, and offsets like `pb-safe-offset-4` (maps to `env(safe-area-inset-*)` on web and system bar/notch insets on native).

## Accessibility

- Give every icon-only `Button`, `Pressable`, and non-decorative `Image` an `.aria_label("...")` or `.accessibility_label("...")` (enforced for images by `lk lint` rule `image_label`). Mark purely decorative images `.aria_hidden(true)`.
- Use semantic roles (`.role(Role::Heading | Role::Navigation | Role::Dialog | Role::Alert | Role::Status | ...)`), `.aria_labelled_by(["id"])`, and `.aria_live(Live::Polite | Live::Assertive)`.
- Move focus imperatively with `FocusRequest` (`.focus_on(&req)`).
- Use `leptoskit_aria` for accessible composite widgets (`ComboBox`, `Tabs`, `Menu`, `Dialog` focus trap).

## Localization (`leptoskit_l10n`) & RTL

1. Put ICU ARB catalogs in `locales/` (e.g. `locales/en.arb`, `locales/ar.arb`).
2. Run `lk l10n` (or `lk dev` / `lk build`, plus `lk l10n --check` in CI) to generate a typed `Messages` trait with checked placeholders, plural categories (`zero`/`one`/`two`/`few`/`many`/`other`), `select`, and `selectordinal`. Write prices, numbers, and dates as `{total, number, ::currency/EUR}`, `{n, number, ::compact-short}`, `{when, date, long}`, or `{when, date, ::yMMMd}` so each locale formats them; a date parameter is a `leptoskit_l10n::DateTime`. A plain `{n}` is never grouped.
3. Start in the user's language: `L10n::new(&browser_locales())` in the browser, `accept_language(header)` on the server, and in a native guest `L10n::new(&[])` followed by `leptoskit::guest::spawn(async move { l10n.set_preferred_locales(&native_locales().await) })` with `"localization"` in `native.plugins`.
4. Give the outermost element the locale's language and direction: `View().language(l10n.locale()).direction(l10n.locale().direction())`. The language picks the screen reader's voice and is HTML's `lang`; words in another language set their own. The direction passes to everything inside, mirroring rows, grids, and text on web and native. Prefer edges that mirror (`ms-*`, `me-*`, `ps-*`, `pe-*`, `start-*`, `end-*`, `border-s`, `rounded-s-*`, `text-start`) over `ml-*`/`left-*`, use `rtl:`/`ltr:` for the rest, choose arrow images from `locale().direction().is_rtl()`, and set `.direction(Direction::Ltr)` on emails, phone numbers, and code.
