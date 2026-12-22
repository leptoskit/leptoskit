# DevTools lettering

The interface's two faces are the design language's ([docs/agents/design-language.md](../../../docs/agents/design-language.md)): Skribble Noto for what a person reads, and Skribble Mono Playful for what the app reports. Both come from the same exports as the docs site's (`docs/src/assets/fonts/skribble/`, whose readme records their source and license); the SIL Open Font Licenses are beside these files.

`[theme.fonts]` accepts TrueType and OpenType files only, so these are TrueType subsets of the Regular exports, cut with fonttools 4.69.1 to Latin-1 and Latin Extended-A (so names and text the app reports in most European languages draw in the face) and the punctuation, arrows and marks the interface draws, then saved without the WOFF2 wrapper (`TTFont(path, recalcTimestamp=False)`, `flavor = None`, `save(path)`):

```sh
U="U+0020-007E,U+00A0-00FF,U+0100-017F,U+2013-2014,U+2018-201D,U+2022,U+2026,U+2039-203A,U+2212"
pyftsubset docs/src/assets/fonts/skribble/SkribbleNoto-Regular.woff2 \
	--output-file=devtools/assets/fonts/SkribbleNoto-DevTools.ttf \
	--unicodes="$U" --layout-features='kern,liga,calt,pnum,tnum'
pyftsubset docs/src/assets/fonts/skribble/SkribbleMonoPlayful-Regular.woff2 \
	--output-file=devtools/assets/fonts/SkribbleMonoPlayful-DevTools.ttf \
	--unicodes="$U,U+2190-2199,U+2265,U+2713" --layout-features='kern,liga,calt'
```

The text subset's proportional "1" is then narrowed by 80 units with the script in the docs' font readme, as the docs' own subset is (saved with `flavor = None`): the face's tabular "1" stands a space apart from the next figure, so "108" reads "1 08". `index.html` sets running text in proportional figures.

The text face has no arrows, check mark or ≥, so the interface draws its icons (✓ ! × • › ↗) and comparisons in the mono face. index.html gives the mono a monospace fallback, so figures still line up if the face fails to load. Keep the subsets in step when it starts drawing another character.
