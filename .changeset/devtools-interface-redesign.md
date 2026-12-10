---
"leptoskit_cli": minor
---

# A redesigned DevTools interface

The interface the DevTools hub serves (and the browser panel frames) follows the project's design language in its "Working" register: the sketch and mono lettering, paper and ink tokens in light and dark, hairline rules, and state shown as an icon and a word as well as a colour. Highlights:

- Every list (queries, forms, state, calls, commits) sizes its columns from what it holds and cuts text at whole words, never mid-word, from 320px phones to wide windows and in the 1000×560 browser panel.
- Values and tree rows that differ on the app's other platforms are marked, and a toolbar button (or Alt+Up and Alt+Down) steps through them.
- Following a link (a commit's "just before it" call, another platform's value) adds a Back button, also on Alt+Left, that names where it goes.
- When the hub stops answering, a band says since when, keeps what was shown, refuses actions that wouldn't arrive, and reconnects on its own or on "Reconnect now".
- Commit profiling draws a median tick through every bar and keeps its figures after profiling stops; a call that failed says how.

The hub now serves TrueType and OpenType fonts with their own content types, for the interface's lettering.
