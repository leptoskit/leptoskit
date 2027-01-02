# The face of a game's interface

`GameWindow` draws its interface in `SkribbleNoto-Game.ttf` unless the game brings a face of its own with `GameWindow::font`. It is Skribble Noto Regular, under the SIL Open Font License beside it, cut to the Latin letters of Western and Central Europe and West Africa (with a dot below, open vowels, ŋ, and combining tone marks), `°`, `€`, `₦`, and common punctuation. Only builds with the `window` feature contain it.

It was cut from `docs/src/assets/fonts/skribble/SkribbleNoto-Regular.woff2`, whose readme records its source, with fonttools 4.69.1:

```sh
pyftsubset docs/src/assets/fonts/skribble/SkribbleNoto-Regular.woff2 \
	--output-file=game.woff2 --no-hinting --layout-features='mark,mkmk' \
	--unicodes="U+0020-007E,U+00A0-00FF,U+0100-017F,U+0186,U+0190,U+0254,U+025B,U+0300-0302,U+0304,U+030C,U+0323,U+1E0C-1E0D,U+1E24-1E25,U+1E62-1E63,U+1EB8-1EB9,U+1ECA-1ECD,U+1EE4-1EE5,U+2013-2014,U+2018-201D,U+2022,U+2026,U+2039-203A,U+20A6,U+20AC,U+2212"
```

and saved without the WOFF2 wrapper, because `leptoskit_canvas` reads TrueType only:

```python
from fontTools.ttLib import TTFont

font = TTFont("game.woff2", recalcTimestamp=False)
font.flavor = None
font.save("crates/leptoskit_game/assets/fonts/SkribbleNoto-Game.ttf")
```
