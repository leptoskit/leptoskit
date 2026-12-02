---
"leptoskit_admin": minor
---

# The admin writes a notification's draft

**Write a notification**, above the send list, starts a draft as the signed-in admin and opens it in the composer, at `…/notifications/campaigns/<id>/edit`. A draft's row opens there too. Every row has **Duplicate**, which copies a campaign or a send from your server into a new draft, and a draft's row has **Archive**, which asks first.

The composer holds the message: internal name, category, title and body with byte counters against the service's limits, an image, a link (warned about when it leaves your site), and under **Advanced** the sound, badge, priority, silent data, data as JSON, collapse key, push lifetime and Android channel. Beside it, proofs draw the message as an iOS lock screen, an Android shade, a web banner and an inbox row, each with the bytes the service would really send against the provider's limit, measured by `preview_push` as you type.

The draft saves itself once you stop typing. A save made from an old revision is refused and nothing is overwritten: the page says who changed it and when, and offers to read it again. Every change checks the session, the admin role and the `Compose` capability on the admin's server before the service is asked, and the token never reaches a page. Who it goes to, when, and sending come next.
