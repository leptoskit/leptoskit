---
"leptoskit_native": patch
---

# Parse motion and grid classes only in apps that use them

Each class utility is tried against the utility families in turn, so a color class also ran the motion and grid parsers before reaching its own, and under the interpreter, which compiles a function whole the first time it runs, every app compiled both at startup. A cheap check of the prefixes every motion and grid utility starts with now comes first, and the parsers themselves run only for a utility that could be one. On the benchmark screen, which uses neither, starting the app and showing the feed costs 3.6% fewer host instructions. Parsing results are unchanged.
