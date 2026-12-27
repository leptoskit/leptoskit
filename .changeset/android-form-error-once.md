---
"leptoskit_bridge_ffi": patch
---

# Say a form's error once on Android

When a form is sent with a mistake in it, the app usually moves focus to the field that is wrong. TalkBack then read the error twice: once on the field, and once more because the field's description had changed. A changed `aria_description` is now announced only while TalkBack is on that element, as for a column that is sorted another way.
