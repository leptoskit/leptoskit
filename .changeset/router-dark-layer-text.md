---
"leptoskit_router": patch
---

# Stack sheets and modals keep readable text in dark

The stack navigator's sheet and modal layers set their text colour with their background (`text-slate-900`, `dark:text-slate-100`), so a screen they present no longer inherits the platform's default dark text on the dark layer.
