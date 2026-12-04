---
"leptoskit_auth": minor
"leptoskit_auth_ui": minor
---

# Organization switcher, and organizations in the client

`leptoskit_auth`'s client has a query or a change for each organization route, the same in the browser, in native apps, and while the server renders a page: `use_organizations()`, `use_active_organization()`, `members()`, `organization_invitations()`, `my_invitations()`, and `invitation()` read them, and `create_organization()`, `update_organization()`, `delete_organization()`, `set_member_role()`, `remove_member()`, `leave_organization()`, `invite_member()`, `revoke_invitation()`, `accept_invitation()`, `accept_my_invitation()`, `decline_invitation()`, and `choose_organization()` change them and refresh what they touch. The new `GET /auth/session/organization` answers which organization the session works in, and `ActiveOrganization::can` checks a permission, with an owner allowed everything.

`leptoskit_auth_ui` adds `OrganizationSwitcher`, like Clerk's `<OrganizationSwitcher />`: the organization the session works in, with its logo or initials, and a menu that switches to the person's other organizations or their personal account, joins the ones they were invited to, and makes a new one in a dialog. `.manage_organization(..)` adds the app's own settings entry, `.on_switch(..)` runs after a switch, and `Element::OrganizationButton` and `Element::OrganizationLogo` take more classes.
