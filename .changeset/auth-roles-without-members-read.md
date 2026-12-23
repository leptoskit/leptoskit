---
"leptoskit_auth": minor
"leptoskit_auth_ui": minor
---

# Let a role not see an organization's members

A role your app adds in `[auth.organizations.roles]` now has only the permissions you list for it. Before, every role could also see who is in the organization. List `members:read` for the roles that should keep it. The organization page leaves Members out for a role without it.

`OnOrganization` also hears `OrganizationChange::Accept` once someone has accepted an invitation, with the membership it gave them.
