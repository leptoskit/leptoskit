---
"leptoskit_auth": minor
"leptoskit_auth_ui": minor
"leptoskit": minor
---

# Remember how this device signed in last

`leptoskit::auth::client::last_sign_in()` and `use_last_sign_in()` say how this device signed in last, as a `SignInMethod`: an emailed code, a password, a passkey, a provider such as `google`, or a wallet such as `Phantom`. Every first step that works keeps its way, in the browser's `localStorage` or a native app's secure store. It never leaves the device, and signing out keeps it.

`SignIn` puts that way first and marks it "Last used", so the person comes back the way they came before instead of making a second account. The words come from `Messages::last_used`.
