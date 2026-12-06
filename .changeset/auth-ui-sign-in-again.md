---
"leptoskit_auth_ui": minor
---

# Sign in again the app's way

`provide_sign_in_again(f)` says how someone signs in again when a change needs a recent sign-in. "Confirm it's you" then shows **Sign in again**, which runs `f`, in place of **Sign out to sign in again**. An app whose sessions come from another site provides it, such as `leptoskit-admin`, which sends the person to sign in at its main site and back to the page they were on. The new message is `Messages::sign_in_again_elsewhere`.
