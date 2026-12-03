---
"leptoskit_native": minor
"leptoskit_wasm": minor
---

# Send a native guest's styles packed when its host reads them

A native host now offers a guest the wire formats it reads through a new optional export, `leptoskit_wire_features(i64)`, which the host calls on load before any other entry point and the `guest` feature of `leptoskit_native` provides. Once offered `wire::WIRE_PACKED_STYLE`, a guest sends each element's style as `Style::write_packed` bytes rather than in the JSON tail. A bundle delivered by code push to a host that predates the export still sends JSON, and a host still reads guests that send JSON.

In the native benchmark's screen guest this cuts host CPU instructions by 10% for a scroll jump to unrelated offsets, 5% for mounting the feed, 4% for a flung scroll step, and 1% for a dragged one. A ticker frame and the card scenarios, whose elements carry classes rather than styles, cost about 1% more.
