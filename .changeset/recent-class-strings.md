---
"leptoskit_native": patch
---

# Find recently used class strings without hashing them

`Tailwind::parse` looks for a class string it has parsed in a small table placed by the string's length and end bytes before hashing the whole string into its map. Inside the native guest's interpreter, a cached `.class(...)` call costs about a third less, and the ticker benchmark's frames about 4% less.
