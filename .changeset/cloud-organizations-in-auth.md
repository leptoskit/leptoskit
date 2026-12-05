---
"leptoskit_cloud": minor
---

# Cloud's organisations live in auth's tables

An organisation's slug, name, and who is in it with what role are now auth's rows (`auth.organizations`, `auth.memberships`, and `auth.invitations`), so single sign-on, directory sync, verified domains, and setup links can work on them. What only the cloud knows about each, its plan and whose personal organisation it is, is in the new `tenants` table, with the same ID, and every table that names an organisation points at `auth.organizations`. A viewer is auth's built-in `member`.

The cloud makes its own checks and reads and writes auth's tables as the system, in the request's transaction. The operations answer as before.

One migration for each dialect copies the rows. A membership whose account has gone, and an invitation to an address auth wouldn't keep, are left behind. An invitation whose inviter has gone keeps no inviter.
