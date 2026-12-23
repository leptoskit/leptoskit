---
"leptoskit_cli": minor
"leptoskit_config": minor
"leptoskit_web": minor
---

# Web pages keep their layout when their fonts arrive

Text on a page that uses `[theme.fonts]` no longer moves when a font file arrives. The build reads each face's letter widths and line height, and declares a fallback of the same size after it: Arial for most fonts, bold Arial from weight 600, and Courier New for a monospace font. The variable that names the family, such as `--hand`, includes the fallback, so there is nothing to change in an app.

Pages also preload each family's upright face nearest weight 400. Turn that off for a family that only some pages use:

```toml
[theme.fonts.display]
preload = false
faces = [{ file = "fonts/Display.ttf" }]
```

Server-rendered pages now get their `[theme]` colors, lengths, and fonts. Before, only `index.html` linked them, so a server-rendered app drew `font-[var(--hand)]` in the system font and `bg-brand` without a color unless it served and linked both stylesheets itself. The build writes them to `leptoskit-head.html`, and `ShellOptions::from_env()` puts them inline at the start of every document's `<head>`. If your app links `leptoskit-theme.css` or `leptoskit-fonts.css` by hand, remove those links.

A server that builds its own `ShellOptions` names the file with `theme_head_file`, and one that writes its own document includes `ShellOptions::theme_head()`. `ShellOptions` has a new public field, so code that lists every field needs `theme_head_file` or `..ShellOptions::default()`.
