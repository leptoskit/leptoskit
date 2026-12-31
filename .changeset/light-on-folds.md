---
"leptoskit": minor
"leptoskit_3d": minor
---

# Light follows the folds of clothes

A vertex turns with the bones it follows, and does not know that its neighbours go elsewhere. So a skirt that a knee lifts into a fold was lit as if it still hung flat.

`Asset::with_surface_normals` names the parts of a model whose light is to follow their surface, however bones and shapes move it:

```rust
let person = Asset::from_slice(&bytes)?.with_surface_normals(["Skirt", "Shawl"])?;
```

It works on every platform, with bump maps, and in every level of detail that asks for it. The shapes of such a part need no normals in the file. A name that is not in the file is an error, the new `LoadError::Part`.

Parts that are not named look as before and cost nothing. Adding up the shapes of a face takes a little less time than it did.
