---
"leptoskit_native": patch
"leptoskit_wasm": patch
---

# Keep busy screens running

An app no longer stops with "render work limit exceeded; reload the guest" when one action changes many parts of a screen, such as a dashboard whose lists and conditions all follow the same data. The screen is now updated once per action, however many parts of it changed, and reordering a long list no longer counts every row again for each row that moves.

A guest that calls `commit` several times in one entry shows the tree as the last of them left it.
