---
"leptoskit_native": patch
---

# Read plain scroll offsets without the float parser

A native guest reads a scroll offset written as plain digits, such as `1234.5`, with one exact division when its digits fit an `f32`'s mantissa, and uses the full float parser only for other forms. The value is the same. In the native benchmark's screen guest, drag steps cost 0.4% to 1.6% fewer host instructions.
