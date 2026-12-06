---
"leptoskit_auth": minor
"leptoskit_cloud": patch
---

# Ask an organization's members to sign in its way

An organization's owners can now say how its members must have signed in for a session to work in it: through its single sign-on (`require_sso`, while that's on), with a second step (`require_second_step`), or within some hours (`session_hours`, 1 to 720). `Auth::organization_policy` and `set_organization_policy` read and set it for those with `sso:manage`, after a fresh sign-in, at `GET` and `POST /auth/organizations/{id}/policy`. A policy that would shut out the person setting it is refused, saying what to do first.

The policy holds for each session, as WorkOS's organization policies do. Someone who signed in another way stays a member: `OrganizationInfo::needs` says what their session lacks (`OrganizationNeed::SingleSignOn`, `SecondStep`, or `SignInAgain`), choosing the organization answers `organization_policy`, `Auth::active_organization` says the session works in none, and the organization's routes refuse it until it does what's asked. Leaving is always allowed. An owner may still come in another way with a second step, so an identity provider that breaks can't lock everyone out. `Auth::my_organizations` lists a person's organizations with what each asks of their session, and `Auth::organization_needs` checks one for the app's own routes. `SsoRoute::required` tells the sign-in screen an organization asks for its single sign-on.

Sessions keep the organization whose single sign-on signed them in (`sso_organization_id`), and organizations keep their policy, so apps generate a migration.
