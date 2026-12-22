# Skribble lettering

Skribble Noto Sketch Regular and Skribble Mono Playful Regular/Bold come from [openbudgetfun/skribble](https://github.com/openbudgetfun/skribble/tree/e3aa34766d4f0cdb447f8ed19b1f33a7315362c1/packages), commit `e3aa34766d4f0cdb447f8ed19b1f33a7315362c1` (22 December 2026).

The original TTF files live in `skribble_font_noto_sketch/assets/fonts` and `skribble_font_recursive/lib/fonts`. These WOFF2 exports were made with fonttools 4.69.1 using `TTFont(source, recalcTimestamp=False)`, setting `flavor = "woff2"`, then saving the result. The original SIL Open Font Licenses are included beside the exports. `LICENSE.skribble` is the upstream MIT license for the drawing system.

`SkribbleNotoSketch-Latin.woff2` and `SkribbleMonoPlayful-Latin.woff2` are the Regular exports cut down to printable ASCII and a little punctuation (with `×` for sizes such as 390×844, the units and signs `°`, `²`, `³`, `µ`, `−` and the narrow no-break space, and the mono's `▶`, `◀`, `▲` and `▼` for diagrams and sort marks, and `≤`, `≥` and `≠`, which the sketch face borrows with the arrows) for the landing page and the docs, which preload them; any other character loads the full font. They were made with fonttools 4.69.1 (the sketch subset adds `pnum,tnum` to the layout features; the mono subset keeps only these, since its full face's `pnum` would set code in proportional figures):

```sh
pyftsubset <Regular>.woff2 --flavor=woff2 --output-file=<Latin>.woff2 \
	--unicodes="U+0020-007E,U+00A0,U+00B0,U+00B2-00B3,U+00B5,U+00B7,U+00D7,U+2013-2014,U+2018-201D,U+2022,U+2026,U+202F,U+2190-2199,U+2212,U+2260,U+2264-2265,U+25B2,U+25B6,U+25BC,U+25C0" \
	--layout-features='kern,liga,calt,zero'
```

The sketch subset is then run through this fonttools script, which narrows the proportional "1" (the glyph `pnum` maps `one` to) by 80 units: its right side bearing of 0.174em still left a gap after it, so "108" read as "1 08". The pages set `font-variant-numeric: proportional-nums` on running text and keep `tabular-nums` for right-aligned table columns.

```python
from fontTools.ttLib import TTFont

font = TTFont("SkribbleNotoSketch-Latin.woff2", recalcTimestamp=False)
one = font.getBestCmap()[ord("1")]
for record in font["GSUB"].table.FeatureList.FeatureRecord:
	if record.FeatureTag == "pnum":
		for index in record.Feature.LookupListIndex:
			for table in font["GSUB"].table.LookupList.Lookup[index].SubTable:
				if one in getattr(table, "mapping", {}):
					target = table.mapping[one]
advance, bearing = font["hmtx"][target]
font["hmtx"][target] = (advance - 80, bearing)
font.flavor = "woff2"
font.save("SkribbleNotoSketch-Latin.woff2")
```

The sketch font has no arrows or triangles, so only the mono subset carries them. The mono subset keeps Recursive's `zero` feature, which code turns on so a zero never reads as a capital O. Keep the `unicode-range` rules in `docs/src/theme/skribble.css` and `crates/leptoskit_app/web/landing.css` in step with the files' character maps (the full faces list only what the subsets lack).
