---
"leptoskit_cloud_app": minor
---

# Users and Organisations sections for each environment

An environment's frame in the console now has two more sections, for owners, admins and developers: Users and Organisations. They show the app's own users and organisations, which live in the app's database, through the `leptoskit_auth_ui` operator screens reading the cloud's operator routes for the environment.

- `/<org>/<project>/<env>/users` searches the app's users, newest first. `/users/<user>` is a user's page, with the actions their auth allows. Signing in as a user asks why, and in production it waits for an answer.
- `/<org>/<project>/<env>/organizations` lists the app's organisations, and `/organizations/<organization>` is one with its members, domains, single sign-on, directory sync and setup links.
- A developer sees a production app's users but can't change them, and the page says an owner or an admin can. Billing members and viewers don't see the sections, and the pages say who does.
- An environment with nothing shipped has no users to show, so its pages give the command that ships to it.
- The environment switch keeps the section, and an address with an ID that isn't one is a 404.

The console's words call the app's `member` role "Member" on these pages, since only the console's own organisations call it "Viewer".
