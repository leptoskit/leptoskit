---
"leptoskit_native": minor
---

# Keep unchanged children in a subtree patch

`Element::kept(kind, key)` stands, inside a `SourcePatch::Subtree`, for the committed child with that key and kind. The surface puts the committed child back in its place, wherever the new child list moves it, and keeps its widgets and everything below them without resolving or comparing them again. A kept child is resolved again only when what it inherits from its parent changes. A patch whose stand-in names no committed child of that kind, or sits under a new element, is declined, and the caller commits in full. `Element::is_kept` tells a stand-in from a full element.
