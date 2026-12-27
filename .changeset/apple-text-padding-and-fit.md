---
"leptoskit_appkit": patch
"leptoskit_bridge_ffi": patch
"leptoskit_native": minor
"leptoskit_uikit": patch
---

# Fit text, switches and corners to their boxes

- **Padding on text:** padding and borders set directly on a `Text`, `TextInput`, `PasswordInput`, `NumberInput` or `TextArea` now move the text in from the edges on iOS, Android and macOS. Before, the box grew but the text stayed at its edge. `NativeSurface` passes the space to backends as the new `content_insets` property. Padding given as a percentage still takes its space in layout but does not move the text.
- **Cut-off text on iOS:** text no longer loses its top or bottom after a screen change. A reused label kept the line height of the text it showed before.
- **Switches on iOS:** generated apps scale a `Switch` to the space layout gives it, as `leptoskit_uikit` does, so the wider iOS 26 switch no longer runs past its row.
- **`rounded-full` on macOS:** generated apps limit a corner radius to half the view's shorter side. Before, a larger radius made the view disappear.
- **Text fields on macOS:** a field taller than its text centres the text and the placeholder.
- **Placeholders:** on iOS and macOS a placeholder is a faded version of the field's own text colour, so it stays readable on dark fields.
- **Pressables and VoiceOver:** generated iOS apps left every `Pressable` out of VoiceOver. It is now one button named by its label, on iOS and macOS, unless the app hides it with `aria_hidden`. One that the app stops hiding comes back, and `leptoskit_uikit` no longer shows VoiceOver a hidden one.
- **The `switch` role:** a `Pressable` with this role is reported as the system's own switch, on or off, on iOS and macOS. Before, iOS and generated Mac apps ignored the role, and `leptoskit_appkit` reported a group.
- **Popovers on macOS:** a popover opened again while it was still fading out now stays open.
