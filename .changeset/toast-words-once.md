---
"leptoskit_native": patch
---

# Let screen readers find a toast's words once

Going through a page with VoiceOver, TalkBack or a desktop screen reader met the words of a toast twice: on the toast, and in the invisible live region that announces it. The region even kept them once the toast was gone. `Toaster::poll` now empties `ToasterState::status` and `ToasterState::alert` a second after a toast has come, and they are empty when the last toast goes.
