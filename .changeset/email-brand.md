---
"leptoskit": minor
"leptoskit_email": minor
---

# Describe your brand once and get finished emails

`Brand::new("Harbor", Color::hex(0x1f5f8b))` is enough for an email that looks like your app: light and dark colors, text that is readable on any button color, a line round a button too pale to show on the card, a header with your name or logo, and a footer. `brand.email("Your export is ready")` lays out your own content in it, with parts such as `brand.heading`, `brand.button` and `brand.details`.

What people typed is escaped and stays on one line, and a web address in it isn't made into a link. Email addresses are left whole for people to copy, so a mail app may still link those, or a phone number. `WebUrl` takes only `http` and `https`. `Message::problems` says when Gmail would cut an email short.

`ThemedImg` shows one picture on a light page and another on a dark one.
