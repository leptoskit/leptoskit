---
"leptoskit_auth": minor
---

# Native apps sign in through SAML single sign-on

`start_native_provider` now takes an organization's SAML provider with `NativeStart::Browser`, so a native app signs in through SAML in the system browser, as with any other provider. The identity provider's response is too large for the app's return address, so the server keeps the first one posted, sealed with the sign-in, and sends the app only its state. `finish_native_provider` checks it when the app finishes with its binding, so a refused response reaches the app with its reason. Sign in with Apple on the device (`NativeStart::AppleId`) is still refused for SAML.
