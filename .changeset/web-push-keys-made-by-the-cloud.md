---
"leptoskit_notifications": minor
"leptoskit_cloud": minor
"leptoskit_cloud_notifications": minor
"leptoskit_cli": patch
---

# Web push needs no keys on LeptosKit Cloud

Each environment with hosted notifications now gets a Web Push key pair of its own when it deploys. You no longer generate one or set any `LEPTOSKIT_NOTIFICATIONS_WEB_PUSH_*` variables, and a pair you already set is still used.

- `browser::EnrollOptions::from_service()` asks the notifications service which public key to subscribe with, wherever the service runs. The new `web_push_key` query answers the same to your server.
- On LeptosKit Cloud, a push provider that is only half set up turns off that provider alone. The inbox and the other providers keep working, and `lk cloud notifications` says what is missing. Before, the whole service stopped for that environment.
- A service you run yourself still refuses to start when a provider is half set up. Its message about `LEPTOSKIT_NOTIFICATIONS_APNS_ENVIRONMENT` no longer repeats the value.
- `PushConfig::each_from_vars` and `PushRuntime::build_each` read each provider on its own, for a host that serves many apps.
