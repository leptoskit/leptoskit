---
"leptoskit_cloud": minor
"leptoskit_cli": minor
---

# A waitlist for invite-only clouds

On an invite-only cloud, someone who has signed in without an invite can now join a waitlist with `lk cloud waitlist join`, using the email address they verified. Joining again keeps their place, and `lk cloud whoami` says whether they are still waiting.

Operators see everyone who joined, oldest first, with `lk cloud operator waitlist list`, and let someone in with `lk cloud operator waitlist admit <id>`. That admits the account, makes the person's organisation on the trial, or on a plan the operator names with `--plan pro --days 30`, and mails them that they're in. Someone who joined and then redeemed an invite is shown as in already.
