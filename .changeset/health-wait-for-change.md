---
"leptoskit_cli": minor
"leptoskit_plugin_health": minor
---

# Hear about new health data on iOS and watchOS

`guest::Health::wait_for_change` waits until any of the given types is written to, and says which. HealthKit wakes the app in the background for it, so generated iOS apps call `HealthPlugin.registerLaunchHandlers()` at launch and are signed with the HealthKit background delivery entitlement. A project with its own `App.swift` adds the call to `application(_:didFinishLaunchingWithOptions:)`. Other platforms answer `Unavailable`.
