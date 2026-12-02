---
"leptoskit_admin": minor
---

# The admin lists every send, its results, and audiences

**Messaging → Notifications** keeps its four figures and lists every send under them, on four tabs: **Drafts**, **Scheduled**, **Sent**, and **From your server** (`?tab=drafts`, `scheduled`, `sent`, `server`). Each row says its state with an icon and a word, names the campaign or your server's idempotency key, says who it went to in words ("Topic `news.sports`", "Everyone", "pro plan in GB"), when, how many it reached, how much was read, and who sent it. An empty tab says what fills it, with the code to do so.

A row opens its results, at `…/notifications/campaigns/<id>` or, for a send from your server, `…/notifications/sends/<key>`: the message, the fanout's progress, a ledger in people (matched, inbox row, read, opened, with people who opted out shown as the loss) and in devices (pushes on each platform, with why any failed in plain words), reads by the hour, and a campaign's trail of who did what. **Refresh** reads it again.

**Messaging → Audiences**, a new entry in the rail and the phone's tab bar, shows what a send can be addressed to: how many people the service knows, the topics with their subscribers, the attributes your app set with the values most people hold, and the categories with how many people opted out.

Every page checks the `Read` capability before the service is asked, and the token never reaches a page. Nothing can be composed or sent from the admin yet.
