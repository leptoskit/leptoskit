---
"leptoskit_auth": minor
"leptoskit_auth_ui": patch
"leptoskit_cli": patch
"leptoskit_config": minor
---

# Confirm a password sign-in from a new device by email

A right password on a device that hasn't signed in to the account before, on an account with no second step, no longer signs in on its own: the server emails the person a sign-in code, saying which device and where it was, and answers `AuthError::NewDevice` (403 `new_device`). Entering the code with `verify_email_code` finishes signing in, and the device is known from then on. Accounts with a second step get that step instead, as before. Clerk calls this device trust.

Browsers are known by the `__Host-device` cookie they already had. Native apps now get a device key from the server in `Tokens::device_key` the first time they sign in on a device; the client keeps it in the secure store, past sign-out, and sends it as the `leptoskit-device` header (`DEVICE_KEY_HEADER`). Custom `Credentials` stores can implement `device_key`, which defaults to none.

`[auth.passwords] confirm_new_devices = false` (`PasswordOptions::confirm_new_devices`) turns it off. `EmailRenderer` gains `new_device_code`, which renders the built-in email unless you override it. The drop-in `SignIn` and the screens `lk generate auth --passwords` writes move to the code step with a message saying why.
