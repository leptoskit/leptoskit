---
"leptoskit_notifications": major
"leptoskit_admin_pages": patch
---

# Prefix the notifications service's tables

Four of the notifications service's tables had names an app could easily have used for one of its own. They are renamed:

| Before                 | After                               |
| ---------------------- | ----------------------------------- |
| `notifications`        | `notification_messages`             |
| `sends`                | `notification_sends`                |
| `wakes`                | `notification_wakes`                |
| `category_preferences` | `notification_category_preferences` |

Apps pick the rename up on their next migrate: the service's migration `prefix_notification_tables` renames the tables in place when it starts, on SQLite and on Postgres, and every row stays where it was. Nothing is copied. On Postgres the indexes and constraints are renamed too, which takes a moment however large the tables are. SQLite can't rename an index, so there the migration builds the renamed tables' indexes again; on a large database, writes wait while it does. A hosted service on LeptosKit Cloud renames them the next time it opens your database.

Nothing changes for code that calls the service. If you wrote SQL of your own against the service's database, such as a report or a dashboard query, change it to the new names. It fails against the old ones once the service has started on this version.

The admin's Workings now names the `notification_sends` row.
