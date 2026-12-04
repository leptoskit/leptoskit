---
"leptoskit_cloud_app": minor
---

# An operator screen for invites, the waitlist and plan grants

While a cloud is invite-only, its operators now run admission from the console at `/operator`, which appears in the rail as **Operator** only for them. Anyone else gets the not-found page there, and their browser asks the server for none of it.

The **Invites** card issues an invite with a note, an optional address, a number of uses, an expiry and a plan from the catalogue for some days. The new code is shown once, in the mono face, with a copy button and the warning that it won't be shown again. The list shows each invite newest first with the start of its code, its uses, the plan it grants and when it expires, stamps the ones revoked, expired or used up, and revokes a live one after asking in its row.

The **Waitlist** card lists who is waiting, the longest first. **Let in** opens in the row to choose a plan and its days, and the card says what happened, including when the person was already in or kept the plan they had. Those let in sit in a quieter group below.

The **Plan grants** card grants an organisation a plan, says in plain words when there is no such organisation or plan or the organisation pays for one already, and lists the live grants, the soonest to end first, each taken away after asking in its row.
