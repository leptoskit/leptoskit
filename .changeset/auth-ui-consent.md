---
"leptoskit_auth_ui": minor
"leptoskit_auth": minor
"leptoskit": minor
---

# Drop-in consent and device screens

With the `idp` feature (on in `leptoskit` when `auth-ui` and `idp` are), `leptoskit_auth_ui` has the two screens "Sign in with your app" needs, in the look of the other drop-in screens. `Consent::new(request)` names the app asking, and the host it's served from when it signs in by URL. It lists what the app asks for, warns when it sends people back to their own device, and goes back to the app after either answer. `DeviceCode::new(user_code)` takes the code a CLI or a TV shows, or reads it from the device's link, then asks the same way. Someone signed out sees `SignIn` first. `Element::Permissions` and `Element::Permission` style the list of what an app asks for, and `Messages` has their words.

`leptoskit_auth::client::go_to` sends the browser to an address, such as back to the app a consent page answered.
