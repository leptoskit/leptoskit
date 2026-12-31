# Fonts

An app's typeface carries much of its look, and a browser loads one from a stylesheet.

A phone app has no stylesheet: the font has to ship inside the app, and each platform registers and draws a bundled font in its own way. Put the font files in your project's `assets/` folder, name them once in `leptoskit.toml`, and choose a family with the same `font-[var(--name)]` class on every platform.

## Bundle a font

With the files at `assets/fonts/` in your project, declare each family under `[theme.fonts]`:

```toml
[theme.fonts.hand]
family = "Skribble Noto Sketch"
faces = [
	{ file = "fonts/NotoSketch-Regular.ttf" },
	{ file = "fonts/NotoSketch-Bold.ttf", weight = 700 },
	{ file = "fonts/NotoSketch-Italic.ttf", style = "italic" },
]

# A variable font: one file draws every weight its `wght` axis reaches.
[theme.fonts.display]
faces = [{ file = "fonts/Recursive.ttf", weight = [300, 1000] }]
```

Then choose a family with its name:

```rust
use leptoskit::prelude::*;

#[component]
pub fn Title() -> Element {
	View()
		.class("font-[var(--hand)]")
		.child(Text("Reap the dead market").class("text-3xl font-bold"))
		.child(Button("Hunt").class("italic"))
}
```

A family set on an element reaches every text inside it: labels, buttons, text inputs, password inputs, and text areas. `font-sans`, `font-serif`, and `font-mono` return to the system font for an element and everything inside it.

| Key            | Default        | Meaning                                                                                                                         |
| -------------- | -------------- | ------------------------------------------------------------------------------------------------------------------------------- |
| table name     |                | The custom property the family is chosen with: `[theme.fonts.hand]` is `font-[var(--hand)]`. It may not name a color or length. |
| `family`       | the table name | The family name the web stylesheet declares.                                                                                    |
| `faces`        |                | The family's files, at least one.                                                                                               |
| `preload`      | not set        | How web pages load the family before they first draw. See [The first paint on the web](#the-first-paint-on-the-web).            |
| `faces.file`   |                | The file's path inside `assets/`, as an `asset://` path is written. TrueType (`.ttf`) or OpenType (`.otf`).                     |
| `faces.weight` | `400`          | The weight the file draws, from 1 to 1000, or `[min, max]` for a variable font's `wght` axis.                                   |
| `faces.style`  | `"normal"`     | `"normal"` or `"italic"`.                                                                                                       |

The [typefaces example](https://github.com/leptoskit/leptoskit/tree/main/examples/typefaces) draws a static and a variable family beside the system font on the web, iOS, Android, and macOS.

## Which face draws

Each piece of text asks for a weight (`font-thin` through `font-black`, including `font-extrabold` for 800) and a style (`italic`), and the family's faces are matched as browsers match `@font-face` rules:

1. The style comes first: the faces in the style asked for, or the other style when the family has none.
2. Then the weight: a face that draws it. Otherwise, for a weight from 400 to 500, the nearest heavier face up to 500, then the nearest lighter one, then the nearest heavier one; below 400 the nearest lighter face, then heavier; above 500 the nearest heavier face, then lighter.
3. A variable face draws the weight asked for, held within its `[min, max]`.

Native platforms never fake a weight or a slant: a family with no bold face draws bold text in its nearest weight, and a family with no italic face draws italic text upright. Browsers may thicken or slant a face that is missing, so declare the bold and italic files when they matter.

Layout measures each piece of text in the face that draws it, so a label in a wide hand-drawn face gets the room it needs, and changing a family lays the text out again.

## What each platform does

The build checks every declared file. Each native platform then loads the faces before it measures the first text drawn in one of them:

| Platform                         | How the fonts load                                                                                                                                                                                                                                                                                                                                                       |
| -------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Web                              | The build writes `leptoskit-fonts.css`: an `@font-face` rule per face, with `font-display: swap`, the letters the first frame is drawn in, a fallback of the same size for each face, and a `:root` rule naming each family. `index.html` links it, and a server-rendered page has the same rules inline. See [The first paint on the web](#the-first-paint-on-the-web). |
| Browser extensions               | Each packaged extension writes `leptoskit-fonts.css` at the package root beside `assets/` and links it automatically in every generated extension page (`popup.html`, `options.html`, `side_panel.html`, `overlay.html`, …) before `assets/app.css`.                                                                                                                     |
| iOS                              | The app bundles `fonts.json` and the `assets` folder. At start-up the host registers each file with Core Text for the app's process, and draws and measures with the same Core Text font.                                                                                                                                                                                |
| Android                          | The APK carries `fonts.json` and the files under its assets. The host loads each face with `Typeface.Builder`, setting the `wght` axis of a variable face, and measures with the same typeface it draws.                                                                                                                                                                 |
| macOS                            | As on iOS, from `Contents/Resources/fonts.json` and `Contents/Resources/assets`.                                                                                                                                                                                                                                                                                         |
| Linux                            | The files go in the `assets` folder beside the executable. The app adds them to Fontconfig for its own process, and measures and draws labels, buttons, and fields in them. A character the font lacks is drawn in the system font. If the computer has a font of the same family installed, a system with Pango older than 1.56 may draw that one instead of yours.     |
| Windows                          | From the same folder, for the app's own process, with one limit: a variable font is drawn at a single weight. See [Variable fonts on Windows](#variable-fonts-on-windows).                                                                                                                                                                                               |
| HarmonyOS, watchOS, the terminal | The system font. The class is accepted and the build still checks the files, but nothing loads them yet.                                                                                                                                                                                                                                                                 |

Wear OS and Meta Quest builds use the Android host, so they load the fonts the same way; they have not been checked on a device.

Linux and Windows apps made before they drew your fonts need no change: build them again. Texts in a declared family then take the room your font needs, so check screens that were laid out around the system font.

### Variable fonts on Windows

Windows draws a variable font at the one weight its file starts at, usually regular. `font-bold` and every other weight look the same. Until that changes, declare a file for each weight you use:

```toml
[theme.fonts.display]
faces = [
	{ file = "fonts/Recursive-Regular.ttf" },
	{ file = "fonts/Recursive-Bold.ttf", weight = 700 },
]
```

Windows also refuses a font whose family name, as written inside the file, is longer than 31 characters. The app says so on standard error and draws the system font.

## The first paint on the web

A browser shows a page before its font files arrive. It draws the text in a font the device has, then draws it again in yours. The letters change, and when the two fonts are different sizes, every line changes length and the page jumps. The build stops both, and there is nothing to turn on:

- **The page carries your letters.** The build cuts each family's body face (the upright one nearest weight 400) and bold face (the one nearest 700) down to the letters, digits, and punctuation of the Western European languages, and puts them in the page's styles. The first frame is drawn in your font, and a browser fetches the file only when some text has other characters in it, or needs another face. One weight takes about 20 KB.
- **The fallback is the size of your font.** Text that does wait for a file keeps its place. The build reads each face's letter widths and line height, and declares a second family, such as `"Skribble Noto Sketch Fallback"`, that scales Arial (Roboto on Android, Liberation Sans on Linux) to match. A weight of 600 or more scales the bold face, and a monospace font scales Courier New. `--hand` names it straight after your family, so when the file arrives the letters change shape and the lines stay where they are.
- **A server-rendered page has its styles in it.** The build writes `leptoskit-head.html` beside `index.html`, with the `[theme]` colors and lengths, the font rules, and your letters. `ShellOptions::from_env()` puts it at the start of every document's `<head>`, before your own styles, so you can override any of it.

A server that writes its own document instead of calling `render_document_async` puts the same thing in its `<head>`:

```rust,no_run
use leptoskit::web::ShellOptions;

let head = ShellOptions::from_env().theme_head().to_html_string();
```

The match is on average letter width, so a very short line, such as a button's label, can still change by a pixel or two, and Firefox can round a line's height a pixel differently. An icon font, or any font without Latin letters, has nothing to compare and falls back to the system font as it is. Safari [before 27.3](https://caniuse.com/mdn-css_at-rules_font-face_ascent-override) ignores the line height overrides, so set a line height, such as `leading-6`, on text that must not move there.

A page carries up to 96 KB of letters: every family's body face first, then the bold faces. When a body face doesn't fit, or has no Latin letters, the page [preloads](https://developer.mozilla.org/en-US/docs/Web/HTML/Reference/Attributes/rel/preload) its file instead, and the fallback shows until it arrives. A variable font with many axes is often too big; one with only a weight axis usually fits, and draws every weight. `preload` changes this for a family:

- `preload = true` fetches the body face's whole file along with the page, as well as carrying its letters. Set it when your pages are in Greek, Arabic, Japanese, or any other script the letters leave out.
- `preload = false` does neither. Set it on a family that only some pages use.

The letters keep the font's kerning, ligatures, variable axes, and the equal-width digits of `tabular-nums`. They leave out optional features, such as stylistic sets, so set `preload = false` on a family whose optional features your own CSS turns on. A Content Security Policy has to allow `font-src data:` for the browser to read the letters. Without it, text is drawn in the fallback until the file arrives.

## A missing file

A declared file that is not in `assets/`, or that is not a TrueType or OpenType font, stops the build instead of drawing the system font:

```text
error: [theme.fonts.hand] faces[1] declares `fonts/NotoSketch-Bold.ttf`, which must be a font file in the app's assets folder
caused by: no font file at /path/to/app/assets/fonts/NotoSketch-Bold.ttf
```

A WOFF or WOFF2 file loads only in browsers, so `leptoskit.toml` rejects one with the reason, as it does a font collection (`.ttc`).

## Fonts and code push

Fonts ship with the store build, as every asset does. A code push update carries the guest alone: it can use any family the installed app declares, but a release that adds a font needs a new store build.

## Hosts you write yourself

The apps `leptoskit new` generates install the fonts for you. An app that drives a native backend from its own Rust host, such as `leptoskit_appkit` or `leptoskit_gtk`, installs them before its first layout:

```rust,no_run
use leptoskit_native::fonts;

let manifest = std::fs::read("fonts.json")?;
fonts::install(fonts::Fonts::from_json(&manifest)?, "assets")?;
# Ok::<(), Box<dyn std::error::Error>>(())
```

The AppKit, UIKit, GTK, and Windows backends then draw and measure the declared faces. The Android backend written in Rust, `leptoskit_android`, still draws the system font.

## Limits

- Of a variable font's axes, only `wght` follows the text, and on Windows not even that one. Declare italics as their own files: the `ital` and `slnt` axes stay at the file's defaults.
- Native platforms don't synthesize bold or italic, as described above.
- Linux and Windows find a font by the family name, weight, and style written inside its file. Two files that say the same about themselves can't be told apart there, whatever `leptoskit.toml` calls them.
- `tabular-nums`, `tracking-*`, and OpenType feature controls still apply only on the web. See [CSS coverage](../reference/css-coverage.md).
