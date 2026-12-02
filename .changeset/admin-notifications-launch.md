---
"leptoskit_admin": minor
---

# The composer schedules, tests, and sends a notification

The composer's delivery card sends a draft now, at a date and time in a time zone you pick, or at the same time on each person's clock, with an optional expiry. The admin's server turns the wall time into the moment it goes, and refuses a time that has passed, a zone that isn't one, or an expiry before it shows. The zone you pick is remembered in the `admin_zone` cookie.

**Test on my devices** pushes the saved draft to the devices you enrolled in the notifications service, and says what happened on each. `AdminBuilder::notification_person` says who a signed-in admin is in the service, from their `MainSiteAccount`; by default, the person whose id is their main-site account id.

The review card lists what will happen and sends it. Sending needs the send role; a broadcast also needs the broadcast role, the count typed, and a sign-in at your site within five minutes. The audience is counted again first, and a send whose audience grew by more than a tenth since it was reviewed is refused. Pressing twice sends once. A scheduled campaign's results page can cancel it.
