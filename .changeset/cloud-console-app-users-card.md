---
"leptoskit_cloud_app": minor
---

# An app users card on each environment's overview

An environment's overview at `/<org>/<project>/<env>` now sums up its app's users for owners, admins and developers, once something has shipped. The App users card shows how many users the app has, how many signed up and were active in the last 30 days, the ways people sign in, and who needs a second step. Its title opens the Users section, and its workings list the raw counts and settings. The sign-in settings are read-only here, since the app's `[auth]` settings in `leptoskit.toml` decide them.

The console asks the app's `/auth/operator/summary` through the cloud's operator routes (`Console::app_summary`), only in the browser and after the person's organisations and the environment's status have loaded.
