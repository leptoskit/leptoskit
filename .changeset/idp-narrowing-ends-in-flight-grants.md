---
"leptoskit_idp": patch
---

# Taking a scope away now ends the sign-ins waiting on it

When an app's developer or registration manager takes scopes away, the app loses them from every connected person straight away, as the portal promises. Codes and device codes issued before the change could still be traded for tokens carrying the removed scopes, and a consent screen or device approval left waiting could put a removed scope back into someone's grant after it had been taken away.

Now the update deletes the app's untraded authorization codes, pending consents, and unpolled device codes that carried a removed scope, so none of them can mint it later. Traded codes stay, so a replayed code still ends the sign-in it started. As a second line of defence, no new refresh-token family carries a scope the app no longer registers or the person no longer grants, and approving a waiting consent or device code refuses scopes the app may no longer ask for.

This matters only where apps can lose scopes: the developer portal and dynamic client registration, both off by default. The cloud control plane doesn't turn either on.
