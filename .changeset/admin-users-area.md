---
"leptoskit_admin": minor
"leptoskit_admin_pages": minor
---

# The admin's Users area helps people with their accounts

The admin has a **Users** area: search the main site's accounts by address or ID, open one to see how it signs in, its devices with places, and its recent activity, and act on it as support: disable it with a reason for a while or until enabled, enable it, unlock it, reset its two-step verification, delete it once its address is typed, or sign in as its owner for an hour to see what they see.

- The admin keeps no copy of the accounts. It calls the main site's `/auth/operator/*` routes with the signed-in admin's own access token, so the main site checks they're one of its operators on every call.
- Turn it on with `MainSite::operate(true)`, or `lk admin serve --operate`, once the admin's registration has the `operate` scope. The admin then asks for the scope and keeps the token, sealed, beside its session. Until then the area explains what to set.
- Every change asks for a sign-in at the main site from the last five minutes first, as a broadcast does. Operators' own accounts offer nothing to do, and what support did shows in the account's activity as **by support**.
- Each card's Workings drawer shows the call behind it and the `Operator` method that does the same from the main site's code.
- The confirm sheet can keep its line of text for every choice (`Ask::for_every_choice`), for a reason asked whatever the period.
