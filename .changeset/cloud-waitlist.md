---
"leptoskit_cloud": minor
"leptoskit_cli": minor
---

# A waitlist for invite-only clouds

On an invite-only cloud, someone who has signed in without an invite can now join a waitlist with `lk cloud waitlist join`, using the email address they verified. Joining again keeps their place, and `lk cloud whoami` says whether they are still waiting.

Operators see everyone who joined, oldest first, with `lk cloud operator waitlist list`, and let someone in with `lk cloud operator waitlist admit <id>`. That admits the account, makes the person's organisation on the trial, or on a plan the operator names with `--plan pro --days 30`, and mails them that they're in. Someone who joined and then redeemed an invite or accepted an organisation's invitation is shown as in already. A plan named on admission is a grant like any other: it is never given to an organisation a subscription pays for, never replaces a plan an operator or an invite already granted, and while it lasts no usage beyond its allowance is charged. Someone who is in already another way is only marked in, with no plan and no second mail; the command says when either happens.

Accepting an organisation's invitation from two places at once now answers both the same, instead of refusing one with a conflict.
