---
"leptoskit_native": minor
"leptoskit_bridge_ffi": patch
"leptoskit_android": patch
"leptoskit_appkit": patch
"leptoskit_uikit": patch
"leptoskit_windows": patch
"leptoskit_tui": patch
---

# Half-ticked checkboxes on every platform

`Checkbox(false).indeterminate(true)` stands for several other boxes of which some are ticked. Only the web and Linux showed it. Now every platform does, and its screen reader says that the box is mixed. A press proposes the opposite of the box's own value, as on the web.

VoiceOver on iOS also says it in the user's language for a control you drew yourself with `aria_checked` or `aria_pressed`, where it read the English word "mixed".

TalkBack has no word of its own for such a box and called it "not checked". It now says "Partially checked", or what the app puts in the new `partially_checked` of `ComponentLabels`.
