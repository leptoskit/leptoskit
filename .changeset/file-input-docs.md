---
"leptoskit_native": patch
"leptoskit_cli": patch
---

# Say where `FileInput` works

The documentation said that `FileInput` opens a document picker in desktop and mobile apps. It draws nothing there. It now says so, and names `leptoskit_plugin_document_picker`, which opens the system's picker in iOS, Android, and macOS apps.
