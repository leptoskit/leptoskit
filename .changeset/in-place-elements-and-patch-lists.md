---
"leptoskit_native": minor
---

# Fill elements and patch lists in place

Three methods let a host that builds elements from another tree, as the Wasm host does from a guest's wire nodes, fill each element where it will stay instead of moving it through the builder: `Element::set_key` gives the key `Element::key` gives, `Element::try_add_class` appends classes as `Element::try_class` does and leaves them unchanged on an error, and `NativeSurface::try_patch_from` commits a list of patches as `try_patch` does, then empties the list and keeps its capacity for the next frame. Elements are large, and a list of them as long as a screen's rows is a large allocation.
