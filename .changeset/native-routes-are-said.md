---
"leptoskit_router": minor
"leptoskit_native": minor
"leptoskit_appkit": minor
"leptoskit_bridge_ffi": minor
"leptoskit_gtk": minor
"leptoskit_tui": minor
"leptoskit_windows": minor
---

# Native apps say which screen you came to

Going to another screen, or back, said nothing to someone who doesn't see it. Now the new screen's level 1 heading is where a screen reader goes. On iOS and Android, VoiceOver and TalkBack move to it. On macOS, Windows and Linux the screen reader says it, and in a terminal the cursor waits on it. A press on a tab leaves the screen reader on the tab, as in a phone's own tab bars.

`Element::focus_on` does the same for any `Text` on a computer, where it did nothing before. A router of your own can provide `leptoskit_native::Arrival` as context for the same effect.
