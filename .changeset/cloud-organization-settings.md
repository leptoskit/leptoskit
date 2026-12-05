---
"leptoskit_cloud": minor
"leptoskit_cloud_app": minor
---

# Cloud organisations get single sign-on and directory sync

Each organisation has a settings page in the console, `/<org>/settings/organization`, with an **Organisation** item in the rail. It is leptoskit's drop-in organization page in the console's look: the name and slug, verified domains, single sign-on over OpenID Connect or SAML, directory sync over SCIM, a setup link for the organisation's IT admin, leaving, and deleting, then the members, their roles, requests to join, and invitations. Each person sees and changes what their role lets them.

An invitation's link opens `/organizations/join?invitation=…`, and a setup link opens `/organizations/setup?setup=…`, each after signing in. Invitations sent with `lk cloud` link there too, and those sent from the settings page are the cloud's own branded mail.

The control plane turns on auth's organization routes for these, with the cloud's rules on top:

- only the console's Organisations page and `lk cloud org create` make an organisation;
- only an owner renames one, to a slug the console can route, and not while a deployment is under way;
- one is deleted only after its projects and any subscription that would charge again, and someone's own organisation only with their account;
- joining, by invitation, a verified domain, single sign-on, or a directory, lets someone into an invite-only cloud;
- someone who leaves or is removed takes their API tokens and their invitations with them, and someone whose role drops takes the invitations they could no longer send.

Each change is in the audit log, by the system when an identity provider or a directory made it.
