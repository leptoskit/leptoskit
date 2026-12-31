---
"leptoskit_plugin_notifications": minor
---

# An Android app can get pushes without a Firebase project

The notifications plugin can now ask Google Play services for a Web Push address, as Chrome does, and show what arrives while the app is closed. A tap opens the app with the notification's link. Ask with `register_web_push` and your server's VAPID public key; the answer is the new `RemoteState::WebPush`, or a code that says why this phone can't: `play-services-missing` or `play-services-refused`.

The phone needs Google Play services, Google documents this for browsers only, and delivery isn't guaranteed, so keep an inbox and tell people when their phone can't get pushes. The push setup guide has the manifest lines it needs.

An app that ships `google-services.json` behaves as before. `RemoteState` has a new variant, so an exhaustive `match` on it needs another arm.
