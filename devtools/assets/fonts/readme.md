# DevTools lettering

The interface's two faces are the design language's ([docs/agents/design-language.md](../../../docs/agents/design-language.md)): Skribble Noto Sketch for what a person reads, and Skribble Mono Playful for what the app reports. The mono comes from the same export as the docs site's (`docs/src/assets/fonts/skribble/`, whose readme records its source and license). The docs have moved on to the plain Skribble Noto, so the sketch face's Regular export is in this repository's history (`git show 1cff1457:docs/src/assets/fonts/skribble/SkribbleNotoSketch-Regular.woff2`); the SIL Open Font Licenses are beside these files.

`[theme.fonts]` accepts TrueType and OpenType files only, so these are TrueType subsets of the Regular exports, cut with fonttools 4.69 to Latin-1 and Latin Extended-A (so names and text the app reports in most European languages draw in the face) and the punctuation, arrows and marks the interface draws, then saved without the WOFF2 wrapper (`TTFont(path, recalcTimestamp=False)`, `flavor = None`, `save(path)`):

```sh
U="U+0020-007E,U+00A0-00FF,U+0100-017F,U+2013-2014,U+2018-201D,U+2022,U+2026,U+2039-203A,U+2212"
pyftsubset SkribbleNotoSketch-Regular.woff2 \
	--output-file=devtools/assets/fonts/SkribbleNotoSketch-DevTools.ttf \
	--unicodes="$U" --layout-features='kern,liga,calt'
pyftsubset docs/src/assets/fonts/skribble/SkribbleMonoPlayful-Regular.woff2 \
	--output-file=devtools/assets/fonts/SkribbleMonoPlayful-DevTools.ttf \
	--unicodes="$U,U+2190-2199,U+2265,U+2713" --layout-features='kern,liga,calt'
```

The sketch face has no arrows, check mark or ≥, so the interface draws its icons (✓ ! × • › ↗) and comparisons in the mono face. index.html gives the mono a monospace fallback, so figures still line up if the face fails to load. Keep the subsets in step when it starts drawing another character.
