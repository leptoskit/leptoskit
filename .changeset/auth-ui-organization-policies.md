---
"leptoskit_auth": minor
"leptoskit_auth_ui": minor
---

# Set and meet organization sign-in policies in the drop-ins

The organization page's General tab gets a "Sign-in policy" section, for those with `sso:manage`. It has three choices, and each one saves as it's made: sign in through the organization's single sign-on (offered while it's on), its members' two-step verification, and how often to sign in again. When the server wants a fresh sign-in first, the "Confirm it's you" step asks for it, as other changes there do.

`OrganizationSwitcher` shows what each organization asks of the session under its name. Choosing one asks for that: it goes to the organization's single sign-on, confirms it's them with a second step and then switches, or offers to sign in again. When the account has no second step yet, the menu says so. Joining by invitation or domain, in the menu or on `JoinOrganization`'s page, says what the organization asks before the session can work there. In that case `on_joined` doesn't run. `SignIn` drops "Email me a code instead" when the organization asks for its single sign-on.

The client gains the `organization_policy` query, and the `set_organization_policy` and `sign_in_through_organization` mutations.
