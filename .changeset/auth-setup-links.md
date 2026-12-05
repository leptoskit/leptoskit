---
"leptoskit_auth": minor
"leptoskit": minor
"leptoskit_config": minor
"leptoskit_auth_ui": patch
"leptoskit_admin": patch
"leptoskit_cloud": patch
---

# Owners send their IT admin a setup link

Someone with `sso:manage` makes a setup link for their organization's IT admin with `Auth::create_setup_link`, after a fresh sign-in, naming what it sets up: the domains, single sign-on, directory sync, or several. It's emailed when it names an address and shown once either way, works for seven days, and replaces the organization's older link. `Auth::setup_link` reads it and `Auth::revoke_setup_link` ends it, at `GET`, `POST`, and `DELETE /auth/organizations/{id}/setup-link`.

The IT admin signs in and opens it: `POST /auth/setup/lookup` says what it asks, even signed out, and `POST /auth/setup/claim` opens it, each with the token in the body. The first person to open it holds it, and a link sent to an address needs that address confirmed. They then set up what it covers through the usual routes, without joining the organization, so the app's own membership checks keep its data from them. Removing domains and choosing how people there join stay the owners'. `POST /auth/organizations/{id}/setup/finish` ends the link when they're done.

`[auth.organizations] setup_page` (`/setup` by default) is the page the link opens, and `setup` can't name an app's role. `EmailRenderer::setup_link` renders the email. A new table, `auth.setup_links`, and four event kinds come with it: run the new migration.
