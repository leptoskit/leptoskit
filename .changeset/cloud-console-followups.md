---
"leptoskit_cloud_app": patch
---

# Console details after the operator screen

- Granting a plan, taking one away or letting someone in on one now updates the plan the top bar, the rail and the billing page show without a reload, including when the organisation is the operator's own.
- Changing your username no longer leaves the console asking the server for the old one: what it held under the old name is dropped before anything is asked for again.
- The code sheet after signing in by email no longer says "We sent another code" when only one was sent. It says "another" only after you ask for another.
- The operator page has a quiet **Refresh** button at the top that asks again for the invites, the waitlist and the plan grants, so someone who joins the waitlist in another browser shows up without a reload. The lists are also asked for again when the tab comes back into view.
- The questions asked in a row before removing a passkey, revoking an invite or taking a grant away now span the row, with the confirming button and Cancel together on one line under them, on a phone as on a desktop. Escape cancels each of them, and focus goes back to the bin.
