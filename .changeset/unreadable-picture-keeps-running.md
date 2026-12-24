---
"leptoskit_bridge_ffi": patch
"leptoskit_android": patch
---

# An unreadable picture no longer stops a released app

An `Image` whose file was gone, or whose source was a web address, a `data:` URL or a bad `asset://` path, replaced a whole iOS, Android or macOS app with the error screen, in release builds too. A release build now logs the source and leaves the image empty, as it did for a missing asset. A debug build still stops and names the source.

The generated iOS, Android and macOS apps also load a picture by its plain path, and Android by an `android.resource://` URI, as the guide says.
