---
"leptoskit_reactive": patch
---

# Shrink the reactive graph in browser clients

Single-threaded Wasm builds keep the graph's state behind the standard library's locks instead of `parking_lot`'s, so a browser client no longer carries the parking machinery that only threads need. `format_for_panic` formats the ring buffer directly, without registering a site for each event, and the Leptos bridge keeps its subscribers in a sorted list instead of a hash map. Tracking a read and storing a new node no longer compile once per value type. Native builds still use `parking_lot`, and the panic trail's text is unchanged. On the public website, the initial load falls from 184.3 KiB to 179.7 KiB brotli-compressed, back under its 180 KiB budget.
