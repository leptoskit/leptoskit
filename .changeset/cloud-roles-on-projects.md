---
"leptoskit_cloud": minor
"leptoskit_cli": minor
---

# Give people roles on single Cloud projects

Someone in an organisation can now have a role on one project: admin, developer or viewer. It adds to their role in the organisation, and the stronger of the two counts.

- The new contributor role is for people from outside the team. A contributor sees only the projects they're given, and not who else is in the organisation.
- `lk cloud project access` lists who can see a project and why. `lk cloud project grant <email> --role developer` gives someone a role on it, and `lk cloud project revoke <email>` takes it back. `lk cloud org access` lists every such role in an organisation.
- `lk cloud org invite acme cy@example.com --role contributor --on web:developer` invites someone to the projects they're for. The email names them.
- A project's admins say who works on it, without being admins of the organisation.
- Each request now finds out what its caller may do with one database query. It took up to four before.

Run the Cloud migrations before upgrading.
