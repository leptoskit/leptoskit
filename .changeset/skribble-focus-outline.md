---
"leptoskit_skribble": minor
"leptoskit_native": minor
"leptoskit_bridge_ffi": patch
"leptoskit_appkit": patch
"leptoskit": patch
---

# Draw focus by hand on Skribble controls

A focused Skribble control now shows focus by redrawing its own hand-drawn outline in the focus colour with a heavier stroke, and no platform focus ring appears on it. Before, a focused `WiredInput` on macOS showed AppKit's crisp blue rounded ring around the real text field, inset inside the pen-drawn frame and over a bezelled fill of its own, so the field read as a box inside a box; browsers drew their outline the same way.

- `WiredInput` redraws its frame while the field holds focus. `WiredButton`, `WiredCheckbox`, `WiredRadio`, `WiredSwitch`, the map's zoom buttons and pressable pins redraw their outline after keyboard navigation and not after a click, as the web's `:focus-visible` does. Each takes a `focus` tone; the default, `focus::FOCUS`, is a blue ballpoint that keeps 3:1 against the paper in light and dark, drawn at twice the theme's line (at least 3 points). On a filled control the outline is drawn over a band of paper, so it stands apart from a fill close to the pen. The outline covers the control like its border does, so focus moves nothing.
- `leptoskit_skribble::focus` holds the rule and `FocusOutline`, which a control you draw yourself uses to follow it: put `indicator()` after the border and pass the focusable element through `control()`.
- `Element::draws_own_focus` says the app draws a control's focus indicator, so the platform draws none: the web sets `outline: none`, macOS turns off the field's or button's focus ring, iOS sets a focus effect that draws nothing, and Android turns off the default focus highlight. `Element::focus_indicator` marks the drawn indicator; the web shows it only while focus is inside its frame (`FocusIndicator::WhileFocused`) or the control has keyboard focus (`FocusIndicator::WhileFocusVisible`).
- The generated macOS app draws no bezel or fill of its own inside a text field the app paints (a background, border, or corners), as the AppKit backend and text areas already did, and reports focus when a field gains it rather than at the first keystroke.
- The AppKit backend turns a painted field's focus ring off only when the app draws its own, so a painted field without a drawn indicator keeps the system ring.
