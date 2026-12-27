---
"leptoskit_bridge_ffi": patch
---

# TalkBack says the page a "Next page" button led to

On Android 14 the last press on "Next page" switched the button off, and TalkBack said the name of the control that got focus instead of "Page 2 of 2". Focus goes straight to the control beside it now, without a stop at the first one on the page, and a live region that changes while focus moves is read out after the control. The same goes for a page that moves focus with `Element::focus_on` and changes a `Status` at once.
