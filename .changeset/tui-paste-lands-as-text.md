---
"leptoskit": minor
"leptoskit_tui": minor
---

# Paste lands as text; unhandled reports keep the session

A terminal app ran without bracketed paste mode, so whatever a person pasted reached the app as a burst of raw keystrokes: a Tab moved focus out of the field being typed into, Enter submitted it or pressed the button behind it, and an escape could dismiss an overlay — a paste of untrusted text could act as live interface input. The terminal now enables bracketed paste on setup and disables it on restore, and a paste is inserted into the focused field as literal text like typed characters, obeying the same caps (control characters never become text, read-only fields refuse it, `max_length` and date formats hold), or dropped when no field is focused. Separately, an input the backend does not route — a mouse release, the terminal's focus reports — made the host report the source as ended and stop the session; the event stream is now read on past them. The trade: `SourceEvent` is no longer `Copy` and gains a `Paste(String)` variant.
