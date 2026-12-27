---
"leptoskit_cli": minor
"leptoskit_config": minor
"leptoskit_web": minor
---

# Web pages draw their first frame in the app's fonts

A page that uses `[theme.fonts]` is drawn in those fonts from its first frame. Before, text showed in a system font until the font file arrived, then changed and moved. There is nothing to change in an app.

The build cuts each family's upright faces nearest weight 400 and 700 down to the Latin letters, digits, and punctuation, about 20 KB for one weight, and puts them in the page's styles. A browser fetches the font file only for other characters or another face. A page carries up to 96 KB of letters, and preloads the file of a body face that doesn't fit. A Content Security Policy has to allow `font-src data:`, or the text waits for the file as before.

Text that does wait for a file no longer moves when it arrives. The build reads each face's letter widths and line height, and declares a fallback of the same size after it: Arial for most fonts, bold Arial from weight 600, and Courier New for a monospace font. The variable that names the family, such as `--hand`, includes the fallback.

The new `preload` key changes how a family loads. Set it to `true` when your pages are in another script, such as Greek or Japanese, to fetch the whole file along with the page too. Set it to `false` for a family that only some pages use, to do neither:

```toml
[theme.fonts.display]
preload = false
faces = [{ file = "fonts/Display.ttf" }]
```

Server-rendered pages now get their `[theme]` colors, lengths, and fonts. Before, only `index.html` linked them, so a server-rendered app drew `font-[var(--hand)]` in the system font and `bg-brand` without a color unless it served and linked both stylesheets itself. The build writes them to `leptoskit-head.html`, and `ShellOptions::from_env()` puts them inline at the start of every document's `<head>`. If your app links `leptoskit-theme.css` or `leptoskit-fonts.css` by hand, remove those links.

A server that builds its own `ShellOptions` names the file with `theme_head_file`, and one that writes its own document includes `ShellOptions::theme_head()`. `ShellOptions` has a new public field, so code that lists every field needs `theme_head_file` or `..ShellOptions::default()`.
