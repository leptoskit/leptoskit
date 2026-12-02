---
"leptoskit_admin": minor
"leptoskit_admin_pages": minor
"leptoskit_cli": minor
---

# The admin reads your notifications service

The admin has a **Messaging** area, in the rail and in the phone's tab bar, with a **Notifications** page. Connect it with `lk admin serve --notifications-url <address>` and `LEPTOSKIT_SERVICE_NOTIFICATIONS_TOKEN` (or `LEPTOSKIT_SERVICE_NOTIFICATIONS_URL`), or with `.notifications(NotificationsService::new(url, token))` on the builder. The admin's server calls the service as the app, as your site's server does, and the token never reaches a page.

Once connected, the page shows four figures read from the service: the people a send to everyone reaches, the people with a live device on APNs, FCM and Web Push, the sends of the last seven days, and how much of the last 30 days' inbox rows were read. Before it's connected it names the variables to set, and when the service doesn't answer it says so instead of guessing.

`.notification_roles(NotificationRoles::default())` sets who may read, compose, send, and broadcast. By default the admin roles may read, compose and send, and sending to everyone or to more than 10,000 people also needs `notifications.broadcast`, a role your site gives nobody until you decide who should have it. `Admin::may` and `NotificationRoles::needed_to_send` answer those questions for the screens that send.

`leptoskit_admin_pages` gains `Page::Notifications`, `Section::Notifications` and the `model::notifications` types the page is drawn from.
