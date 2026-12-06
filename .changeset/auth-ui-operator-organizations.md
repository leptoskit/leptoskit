---
"leptoskit_auth": minor
"leptoskit_auth_ui": minor
"leptoskit": minor
---

# Drop-in Organizations and Organization screens

`leptoskit_auth_ui::operator::Organizations` lists an app's organizations for its operators, searched by name, slug or ID, 50 at a time, each with its slug, how many people are in it, and an Open that goes where the app says. `operator::Organization` shows one whole: its members (with Open, Make owner and Remove), waiting invitations, domains, sign-in policy, single sign-on, directory sync, and the setup link for its IT admin, which it makes or ends. Deleting it asks for its slug to be typed, and a change the server wants fresh proof for opens "Confirm it's you". Like `Users` and `User`, both take `.routes(…)`.

`OrganizationOverview::offers` says what a setup link can cover in the app: its domains always, single sign-on and directory sync when the app has them.
