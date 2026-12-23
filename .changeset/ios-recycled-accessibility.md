---
"leptoskit_bridge_ffi": patch
---

# Let VoiceOver find a reused view on iOS

A view or label that was hidden with `aria_hidden`, or had a role or a disabled state, kept that after it left the screen and passed it to the next element that got the same view. Once a loading placeholder had come and gone, VoiceOver could skip whole parts of later pages, or read a heading as dimmed. What VoiceOver reads now always follows the element on screen, also when an element stops hiding its content.
