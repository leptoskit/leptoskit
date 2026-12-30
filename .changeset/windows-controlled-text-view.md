---
"leptoskit_windows": minor
---

# Opt-in controlled Win32 `TextView`, close veto, and callback retirement

Add an opt-in controlled `TextView` attachable to a `TextArea` control via `WindowsBackend::attach_text_view`, preserving exact UTF-16 text and line endings, full-width directed selections, bounded deferred clipboard/IME `BulkText` payloads, and deterministic epoch-based revocation of stale edit intents.

Also add `WindowsWindow::set_close_listener`, `clear_close_listener`, `request_close`, and `callbacks_retired` (along with `WindowsBackend::clear_listeners` and `has_active_callbacks`) so hosts can veto `WM_CLOSE` and confirm listener release deterministically.
