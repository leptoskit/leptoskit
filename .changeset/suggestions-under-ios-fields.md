---
"leptoskit_bridge_ffi": minor
"leptoskit_uikit": patch
---

# iOS: suggestions lie on the page, and fields say more

In generated iOS apps, a popover that leaves the keyboard with its field, such as the list of a `ComboBox`, now lies on the page under the field. iOS showed it over the whole screen before: VoiceOver left the keyboard after each letter that opened it and couldn't go back to the field, and the list could sit behind the keyboard. It now takes the side of the field that has room, scrolls when it is longer than that, and follows the field when the page scrolls.

`Element::focus_on` takes VoiceOver along to a text field, so a form can lead a person to what is wrong in it. Only the keyboard went there before. A `ColorPicker` is called what the app calls it instead of "Color", and the placeholder of an empty `TextArea` is read with the field instead of after it.

After a press on a radio button, a tab or a segment, VoiceOver says that it is the selected one now, as it does in Apple's own apps.

An empty landmark, such as the place toasts appear in, no longer hides the page behind it from VoiceOver.
