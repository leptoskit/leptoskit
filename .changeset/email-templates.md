---
"leptoskit": minor
"leptoskit_email": minor
---

# Emails every app sends, ready to use

`leptoskit::email::templates` has a one-time code, a link to sign in or confirm an address, a welcome, an invitation, a security notice, a reminder, and a receipt or invoice with its lines. Fill in a small struct, call `.render(&brand)`, and send the subject, HTML and plain text it returns. `.words(&brand)` has the English words, to replace any of them or translate them all.
