---
"leptoskit_canvist": minor
---

# Put the caret at the end of an editor's text

`CanvistState::move_to_end` puts the caret after the last letter, so somebody who opens a note to add to it can type at once. `CanvistState::move_to_start` puts it back at the beginning, where it is after `load`. Both work before the editor is on screen, take away whatever was selected, and return whether that changed anything.
