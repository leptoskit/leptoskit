---
"leptoskit": minor
"leptoskit_auth": minor
"leptoskit_cloud": patch
---

# Sign-in emails in your app's look

`.email_brand(brand)` on the `AuthBuilder` puts your name, colors, logo and footer on every email that sign-in sends. Without it they have the same layout in black and white. An app with its own `email_renderer` keeps the emails it writes.

The sign-in code is no longer in the subject or in the line an inbox shows after it, because a locked phone shows both. If your tests read the code from the end of the subject, use the new `mail.code()`, which finds it wherever it is. A custom `EmailRenderer` gets the new look for the emails it leaves to their defaults: `confirm_email_code`, `new_device_code`, `domain_code`, `organization_invitation` and `setup_link`. The first three no longer have their code in the subject.

LeptosKit Cloud's notice of a new sign-in now sets its advice apart, as its other notices do.
