---
"leptoskit_config": minor
"leptoskit_cli": minor
"leptoskit_notifications": patch
"leptoskit_plugin_notifications": patch
---

# Android push needs no google-services.json

An Android app that takes push had to carry a `google-services.json` from the Firebase console. The three values it needs can now go in `leptoskit.toml`:

```toml
[native.android]
push = true

[native.android.firebase]
project-id = "my-app-1a2b3"
app-id = "1:123456789012:android:0a1b2c3d4e5f"
api-key = "<your project's Android API key>"
```

None of them is a secret, and a flavor with its own package ID can set its own `app-id`. A value that Firebase never issues, such as an iOS app's id, stops the build and says which one it is.

An app that has the file keeps working without a change. With both the file and the table, the build stops and asks you to keep one.
