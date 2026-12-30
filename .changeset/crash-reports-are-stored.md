---
"leptoskit_analytics": minor
---

# The analytics service stores and groups crash reports

The analytics service takes crash reports at `POST v1/crashes`, groups the ones with the same cause, and deletes each 90 days after it happened. `LEPTOSKIT_ANALYTICS_CRASH_DAYS` changes how long, and `0` turns crash reports off.

A report can't carry a crash's message, which often quotes what someone was doing. It has no field for free text, and the service refuses a report with a field it doesn't know. An event named `$exception` is refused too, because other libraries put the message in it.

The app's server reads and manages crashes with `crash_issues`, `crash_issue`, `set_crash_status`, and `delete_crash`. Resolving one takes the version with the fix, and it opens again when that version or a newer one crashes the same way.

The service adds two tables, `crash_issues` and `crash_reports`, when it starts.
