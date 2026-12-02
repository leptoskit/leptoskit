---
"leptoskit_auth": patch
"leptoskit_cloud_app": minor
---

# Name, rename and remove passkeys in the console

The Cloud console's account page now asks for a passkey's name before the browser asks for the passkey, starting from the name the server would give it ("Passkey on Firefox on macOS"). Each passkey has a pencil button that renames it in place, with the server's rules (1 to 100 characters) checked before anything is sent, and a bin button that asks "Remove …?" in the row before removing it. Both icon buttons keep a 44-pixel target, the focus ring and a spoken name such as "Remove Work laptop". Focus moves into a field when it opens and back to the button that opened it when it closes; `Enter` saves and `Escape` cancels. While the browser asks for the passkey, the page says so.

Adding a passkey no longer waits for the "A passkey was added" email. `leptoskit_auth` sends its security notices (a passkey, authenticator, wallet, password or provider added or removed) without holding up the answer, so a slow mail server no longer keeps the page waiting after the person has confirmed. The notice is still sent, and a mailer that delivers at once, such as the development mailbox, has delivered it before the answer goes.
