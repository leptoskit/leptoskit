---
"leptoskit_auth": minor
"leptoskit_auth_ui": minor
"leptoskit_cli": minor
---

# Organization switcher, organization page, and join page

`leptoskit_auth`'s client has a query or a change for each organization route, the same in the browser, in native apps, and while the server renders a page: `use_organizations()`, `use_active_organization()`, `members()`, `organization_invitations()`, `my_invitations()`, and `invitation()`, and `organization_roles()` read them, and `create_organization()`, `update_organization()`, `delete_organization()`, `set_member_role()`, `remove_member()`, `leave_organization()`, `invite_member()`, `revoke_invitation()`, `accept_invitation()`, `accept_my_invitation()`, `decline_invitation()`, and `choose_organization()` change them and refresh what they touch. The new `GET /auth/session/organization` answers which organization the session works in, `GET /auth/organizations/roles` (`Auth::organization_roles`, `RoleInfo`) lists the roles to choose from with the default one marked, and `ActiveOrganization::can` checks a permission, with an owner allowed everything.

`leptoskit_auth_ui` adds `OrganizationSwitcher`, like Clerk's `<OrganizationSwitcher />`: the organization the session works in, with its logo or initials, and a menu that switches to the person's other organizations or their personal account, joins the ones they were invited to, and makes a new one in a dialog. "Manage organization" opens `OrganizationProfile` in a dialog, or runs `.manage_organization(..)`, `.on_switch(..)` runs after a switch, and `Element::OrganizationButton` and `Element::OrganizationLogo` take more classes.

`OrganizationProfile`, like Clerk's `<OrganizationProfile />`, is the organization's page: General changes its name, short name and logo, leaves it, and deletes it for an owner who types its name and confirms it's them; Members lists everyone with their roles, invites people by email with a role, and revokes unanswered invitations, each as far as the person's role allows; `.page(..)` adds the app's own pages. `JoinOrganization` is the page an invitation's link opens: who invited them to what, then Join or Decline, with the sign-in screen first for someone signed out.

With `[auth.organizations]`, `lk generate auth` puts `OrganizationSwitcher` in the bar over the app and adds `/organization` and `/join` routes (or `auth::screens().organization()` and `.join(invitation)` for apps without the file router).
