---
"leptoskit_bridge_ffi": patch
"leptoskit_uikit": patch
---

# Lead VoiceOver back when an overlay closes

On iOS VoiceOver started again at the top of the page after a dialog, a sheet, a menu or a popover had closed. It goes back to the control that opened it now, unless the app sends it somewhere else, as it does with a new page or `Element::focus_on`.

- In a dialog that opens on one of its buttons VoiceOver starts at the title, as in the alerts of the system. It said the name of the button and nothing of the question.
- A `Tooltip` lies on the page and is read out once. It was a popover that VoiceOver moved into, with the rest of the page out of reach.
- A sheet keeps clear of a camera on one side of the screen, as on a folded iPhone Duo.
- An overlay that opens again starts where it did the first time, and not where VoiceOver was when it closed.
