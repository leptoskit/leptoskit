---
"leptoskit_auth": minor
"leptoskit": minor
---

# Operators find organizations and fix what owners can't

`Operator::search_organizations` finds organizations by name, slug or ID, 50 at a time (`GET /auth/operator/organizations?q=&before=`), and `Operator::organization_overview` shows one's members, invitations, domains, policy, single sign-on, directory and setup link (`GET /auth/operator/organizations/{id}`). `AccountOverview` lists the account's organizations.

Operators can change a member's role, remove a member, make or end the IT admin's setup link, and delete an organization (`POST /auth/operator/organizations/{id}/members/{account}/role`, `…/remove`, `…/setup-link`, `…/setup-link/revoke`, `…/delete`). Each change needs a fresh proof, goes through `OnOrganization`, keeps an owner, and never touches the operator's own membership. A platform's tokens name them as `manage_members`, `manage_setup_links` and `delete_organization`.
