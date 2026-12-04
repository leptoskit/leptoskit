---
"leptoskit_auth_ui": minor
"leptoskit": minor
---

# Manage passkeys and two-step on the Account page

The `Account` page's Security page now covers every way the person signs in, above their devices:

- **Password**, when the server takes passwords: set one, change it (which signs out other devices), or remove it. The rules show under the field, and an empty, short or long password is caught before it's sent.
- **Passkeys**, each named ("1Password"), with when it was created and last used and whether it's synced. Add one, rename it in place, or remove it.
- **Two-step verification**: set up an authenticator app from a QR code drawn on the device (or the setup key, in groups of four), turn it on with a code from it, or turn it off. Backup codes show how many are left and can be made again. New codes, from the first second factor or made again, show once with "I've saved them".

Every change goes through "Confirm it's you" when the server asks for it. Closing a passkey prompt shows no error. New `Element` parts `QrCode`, `Secret` and `Codes` take classes like the rest, and `Messages` gains the words for these sections.
