---
"leptoskit_auth": minor
"leptoskit_auth_ui": minor
"leptoskit_cli": minor
---

# IT admins set up an organization from its setup link

`OrganizationProfile`'s General page has an "IT admin setup" section for members with `sso:manage`. They choose what the link sets up, of the domains, single sign-on, and directory sync the server offers, and may give the IT admin's address to email it to. "Make a link" asks them to confirm it's them when the sign-in is old. The link is shown once, until they say they've copied it. Then the section says who it's for or who opened it, what it sets up, and until when, with End.

`OrganizationSetup` is the page the link opens, at `setup_page`. It says who asked the IT admin to set up what, and that they won't join the organization, with the sign-in screen first for someone signed out, then Start. Once they've opened it, it shows only the sections the link covers, the same ones the organization page shows, without removing domains or choosing who joins through them, and "I'm done", which ends the link. `lk generate auth` mounts it at `/setup` for `[auth.organizations]`.

The client has `setup_link()`, `create_setup_link()`, `revoke_setup_link()`, `setup_invitation()`, `claim_setup_link()`, and `finish_setup()`, with `Api::setup_link` and `Api::setup_invitation` for a custom client. `SetupInvitation::access` is the organization as the IT admin sets it up, once the link is theirs. `Messages` has the words, from `setup_link_title` to `setup_finished`, and `SetupPart` names each part.
