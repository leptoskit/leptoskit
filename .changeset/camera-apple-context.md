---
"leptoskit_plugin_camera": patch
---

# Build the camera plugin in generated Apple hosts

The plugin's metadata declared `apple-context = true`, so generated iOS and macOS hosts constructed `CameraPlugin(context: context)` even though its Swift type only offers `init()`. Selecting the camera plugin made the generated host fail to compile. Dropping the declaration makes the registrants construct `CameraPlugin()`, and a new test checks every plugin's `apple-context` against its Swift initialiser.
