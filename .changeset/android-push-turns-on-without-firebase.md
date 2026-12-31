---
"leptoskit_cli": minor
"leptoskit_config": minor
"leptoskit_notifications": minor
---

# Android push needs no Firebase project

An Android app gets pushes with `[native.android] push = true` alone. Without Firebase settings, the generated app takes them through Google Play services, as Chrome does, and `native::enroll` asks the notifications service for the key it needs. App code doesn't change. Before, a build with no Firebase settings stopped with an error.

When Google drops a phone's address, `native::reconcile` replaces it at the next launch and removes the old one. It learns that from the new `push_endpoint_summary` query, which answers one of a person's own devices.

A send's `android` options reach these phones too: the channel, color, icon, and tag. An image isn't shown, and silent data messages don't arrive.

The service needs Web Push set up, which LeptosKit Cloud does by itself. The phone needs Google Play services, and Google documents this route for browsers only, so keep the inbox as the place where every notification can be found. An app with Firebase settings works as before.
