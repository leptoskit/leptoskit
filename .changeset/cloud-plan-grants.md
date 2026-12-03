---
"leptoskit_cloud": minor
"leptoskit_cloud_app": minor
"leptoskit_cloud_platform": minor
"leptoskit_cli": minor
---

# Grant cloud plans, invite with a plan, and a trial

An operator can now put an organisation on a plan without payment: `lk cloud operator plan grant <org> --plan pro --days 30` for a month, or with no `--days` until `lk cloud operator plan revoke <org>`. `lk cloud operator plan list` shows every grant and when it ends. A grant outlasts the organisation's subscription: while it lasts the organisation stays on the granted plan, and when it ends, on its date or revoked, the organisation is on the plan its subscription pays for, or on `hobby`. Nothing is deleted when a plan ends; environments the new plan doesn't allow are put to sleep.

On a granted plan with a monthly price and no subscription paying, usage stops at what the plan includes, as it does on a free plan: deploys are refused, environments sleep, hosted pushes pause, and the spend cap can't be raised. A grant decides nothing once its date has passed, whether or not the sweeper has ended it yet.

A subscription is always charged for the plan it was started on, on Stripe and on Solana, never for a granted one, and no usage beyond a plan's allowance is charged for a calendar month in which the organisation held a grant or a trial, even after it ends or once a subscription starts that month. A plan with no monthly price is priced by agreement and keeps the catalogue's own limits; the default catalogue now has such a plan, `staff`, for operators to grant themselves.

Invites can carry a plan: `lk cloud operator invite issue --plan pro --plan-days 30` gives that plan to whoever redeems it, replacing a trial or an expired grant; an already-admitted organisation with a live non-trial grant or a running subscription keeps its plan and is refused with `plan_not_applied` without consuming a use.

A control plane can give every new personal organisation a trial with `LEPTOSKIT_CLOUD_TRIAL_PLAN` and `LEPTOSKIT_CLOUD_TRIAL_DAYS` (`[scaling] trial_plan` and `trial_days` in the platform config), once per person. It refuses to start with a trial plan its catalogue doesn't have. `lk cloud billing status` shows the grant or trial and when it ends.
