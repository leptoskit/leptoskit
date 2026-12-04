---
"leptoskit_native": minor
---

# A mutation batch takes a sixteenth of the memory

`Mutation::Create` and `Mutation::UpdateProps` now hold their props as `Box<NativeProps>`. Every mutation took the space of the largest one, 672 bytes, so a batch of frame updates and child inserts copied whole sets of props it did not carry each time the batch grew or moved; a mutation is now 40 bytes. Code that builds these two mutations wraps the props in `Box::new`; code that reads them is unchanged, and the JSON a backend receives is the same. In the native screen benchmark this cuts host CPU instructions by 1.6%.
