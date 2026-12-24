---
"leptoskit_bridge_ffi": patch
---

# Keep roles on Android when a page follows another

An Android app makes the texts of a new page from those of the last one. Such a text lost what the app says of it, so after the first change of page TalkBack no longer called a heading a heading, and didn't stop there when a person moved from heading to heading. The same went for every other role and state on a text.
