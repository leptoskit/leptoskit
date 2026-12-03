---
"leptoskit_native": patch
---

# Start native screens faster under the interpreter

The interpreter compiles a guest function whole the first time it runs, so rarely used code inside a hot function costs every app at startup. Two such paths now live in functions of their own: the JSON parsing of text, toggle, value, and key events, and the JSON tail of element properties the compact wire form has no field for, such as `test_id`. On the benchmark screen, showing the feed the first time costs 7% fewer host instructions and creating 1,000 cards 1% fewer; a screen whose elements set none of those properties also starts about 5 million host instructions sooner. Scrolling is unchanged.
