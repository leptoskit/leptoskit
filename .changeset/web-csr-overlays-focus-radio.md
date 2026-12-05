---
"leptoskit_web": patch
---

# Restore browser overlays, focus, and radio scoping

`leptoskit_web`'s browser renderer now executes the post-commit pass flagged by `TreeScan` after every mount, hydration, and reactive patch:

- `Modal` dialogs open and close in the browser's top layer (`showModal()` / `close()`), trap Tab focus inside the dialog, focus `initial_focus` elements, and dispatch `NativeEvent::Dismiss` on Escape (`cancel`), browser-initiated `close`, and backdrop clicks.
- `Popover` surfaces synchronize with `showPopover()` / `hidePopover()`, position beside their anchor with RTL mirroring and viewport scroll/resize tracking, bind anchor buttons with `popoverTargetAction="hide"`, and dispatch `NativeEvent::Dismiss` on light-dismiss `toggle`.
- `focused`, `focus_request`, `scroll_offset`, and `reveal` directives run in browser post-commit passes, respecting `prefers-reduced-motion`.
- Unnamed `Radio` inputs carrying `data-lk-radio-group` receive per-root scoped `name` attributes and restore sibling checked state on controlled updates, while preserving any explicit `name` attribute.
