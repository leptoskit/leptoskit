---
"leptoskit_native": patch
"leptoskit_wasm": patch
---

# Patch elements in place instead of copying them

An incremental commit copied each patched element, about 1 KB, roughly thirteen times on its way into the committed tree: into a sorted list, out of it, around placeholders, and again for each `Result` and list it passed through. The surface now sorts its patches by index and swaps each element into place, the wasm host builds each changed region's element inside the patch the surface reads, and checking a single node no longer allocates. In the native benchmark's screen guest, a jump to an unrelated scroll offset and a ticker frame each cost 4.8% fewer host CPU instructions, and the other scenarios cost up to 1% fewer.
