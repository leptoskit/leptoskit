# DevTools lettering

The interface's two faces are the design language's ([docs/agents/design-language.md](../../../docs/agents/design-language.md)): Skribble Noto Sketch for what a person reads, and Skribble Mono Playful for what the app reports. They come from the same exports as the docs site's (`docs/src/assets/fonts/skribble/`, whose readme records their source and licenses); the SIL Open Font Licenses are beside these files.

`[theme.fonts]` accepts TrueType and OpenType files only, so these are TrueType subsets of the Regular exports, cut with fonttools 4.69 to printable ASCII and the punctuation, arrows and marks the interface draws, then saved without the WOFF2 wrapper (`TTFont(path, recalcTimestamp=False)`, `flavor = None`, `save(path)`):

```sh
U="U+0020-007E,U+00A0,U+00B5,U+00B7,U+00D7,U+2013-2014,U+2018-201D,U+2022,U+2026,U+2039-203A"
pyftsubset docs/src/assets/fonts/skribble/SkribbleNotoSketch-Regular.woff2 \
	--output-file=devtools/assets/fonts/SkribbleNotoSketch-DevTools.ttf \
	--unicodes="$U" --layout-features='kern,liga,calt'
pyftsubset docs/src/assets/fonts/skribble/SkribbleMonoPlayful-Regular.woff2 \
	--output-file=devtools/assets/fonts/SkribbleMonoPlayful-DevTools.ttf \
	--unicodes="$U,U+2190-2199,U+2713" --layout-features='kern,liga,calt'
```

The sketch face has no arrows or check mark, so the interface draws its icons (✓ ! × • › ↗) in the mono face. Keep the subsets in step when it starts drawing another character.
