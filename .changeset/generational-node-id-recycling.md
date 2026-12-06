---
"leptoskit": patch
"leptoskit_yoga": patch
"leptoskit_native": patch
"leptoskit_wasm": patch
---

# Generational NodeId recycling for native surfaces

Long-running native apps that replace views or scroll dynamic lists now recycle torn-down `leptoskit_yoga` and `NativeSurface` arena slots with incremented generations instead of leaking shadow slots until `MAX_RENDER_ALLOCATED_NODES` traps the guest. Stale `NodeId` handles are rejected by generation checks across layout, surface inspection, and event dispatch while keeping dense integer wire serialization unchanged.
