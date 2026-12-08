---
leptoskit_cli: patch
---

# Keep saved traces in the order they were saved

A trace saved in the same millisecond as the one before it now gets a later id, so `lk trace list` shows it first. Before, the two ids tied and the list fell back to their names, which put them in the wrong order on Windows, where the clock is coarse.
