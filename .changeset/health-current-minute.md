---
"leptoskit_admin": patch
"leptoskit_deploy_console": patch
---

# Show the minute under way on the Health page

In the first second of every minute, the admin's Health page and the deployment console left out the minute that had just begun, so an app with no older measurements showed none. `Service::last_hour` gives the hour up to a moment with that minute, and the analytics API's default range now holds it too. A range you ask for yourself still ends before its `to`.
