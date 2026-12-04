---
"leptoskit_auth_ui": minor
"leptoskit_auth": patch
"leptoskit_cloud_app": patch
---

# Sign-in goes back to the app; connected apps listed

`SignIn::return_to` takes the sign-in page's `?return_to=`, such as `/oauth/authorize?…` when another app sent someone to sign in with yours, and goes there once they sign in, by any method. Only a path on your own site is followed. Someone already signed in is asked to continue or to sign in as someone else, so an app that asks people to sign in again can't loop. A provider sign-in comes back to the sign-in page with the same `?return_to=`, so a second step is finished there first.

A provider sign-in on its way back to a sign-in page whose `?return_to=` is `/oauth/authorize` now asks the provider for that request's `max_age`, and `prompt=login` with `login_after`, as one going straight there does.

With the `idp` feature, `Account`'s Security page lists the apps the person let use their account, after their devices: each app's name, the host it's served from when it names itself by a URL, what it may do, and when it was last used, with Disconnect. LeptosKit Cloud's console shows the CLI there once it signs in.
