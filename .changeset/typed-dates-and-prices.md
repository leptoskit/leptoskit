---
"leptoskit_l10n": minor
"leptoskit_l10n_codegen": minor
"leptoskit_cli": minor
---

# Write numbers, prices, and dates in every language

A message can say how to write a placeholder, and each language does it its own way: `{total, number, ::currency/EUR}` is `€1,234.50` in English and `1.234,50 €` in German. There are formats for grouped numbers, percentages, currencies, short forms such as `1.2K`, dates, and times, for more than 600 locales. Flutter's `format` and `optionalParameters` in an `@key` entry work too. A date is a `leptoskit_l10n::DateTime`, and the `chrono` feature converts `chrono`'s types into it.

Messages can use `selectordinal` for places such as `1st` and `22nd`, and `offset:` in a plural.

**Changed:** `#` in a plural now groups large numbers the way the language does, so 1500 items read `1,500 items`. Run `leptoskit l10n` to rewrite your module. A plain `{count}` still shows the number as it is.

**Fixed:** plurals chose the wrong form for some numbers in Belarusian, Lithuanian, Latvian, and Icelandic, and a `many` form in French, Italian, Spanish, Catalan, or Portuguese never showed. The rules now come straight from Unicode's CLDR 49 and pass every sample it publishes, and the `intl_pluralrules` dependency is gone.
