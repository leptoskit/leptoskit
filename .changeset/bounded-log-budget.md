---
"leptoskit_native": patch
---

# Bound the mutation log's size instead of serializing it

A `HeadlessBackend` with a mutation log limit, which every wasm host on Android, iOS, and macOS sets, no longer serializes each batch's props to JSON only to count its bytes. It charges a bound of the batch's size, which for plain props and list rows' ARIA takes a few field checks, and counts the log exactly only when the bounds reach the limit, so a recorder still fails at the same byte. In the native benchmark's screen guest, host instructions fall 3.8% for a ticker frame, 4.3% for creating 1,000 cards, 3.0% for marking them, 3.7% for jumps, 1.9% for fling scrolling, 1.0% for drag scrolling, and 1.3% for mount.
