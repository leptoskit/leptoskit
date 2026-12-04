---
"leptoskit_native": minor
---

# Send ARIA props packed to hosts that read them

A native host now also offers `wire::WIRE_PACKED_ARIA`. Once offered, a guest sends an element's ARIA properties as packed bytes, after a second presence word that the new `wire::BINARY_MAGIC_EXTENDED` lead byte announces, instead of serializing them into the binary format's JSON tail for the host to parse back. A virtual list row, which sets a role and its place in the set, then sends no JSON at all. A guest that is not offered the feature, such as one delivered by code push to an older host, still sends JSON, and hosts still read it.

In the native benchmark's screen guest this cuts host CPU instructions by 7.5% for a scroll jump to unrelated offsets, 3.6% for a flung scroll step, and 1.8% for a dragged one. A ticker frame and the card scenarios, which set no ARIA, cost about 0.4% more, from code generation around the encoder in the guest.
