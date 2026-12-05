---
"leptoskit_auth": minor
---

# Change organizations from the app's own code

`organization_rows(&connection)` (`OrganizationRows`) changes organizations, members, and invitations from the app's own code, on its own connection or transaction, as Clerk's Backend API and WorkOS's Organizations API do beside their screens: `create`, `rename`, `delete`, `add_member`, `set_role`, `remove_member` (which stops the person's sessions working there and its domains offering it to them again), `invite` (`InvitationRow`, with the app's own token, hashed as auth's are, so the invitation page opens it), and `close_invitation`. It skips the checks people get, records no event, and doesn't call `OnOrganization`, since the app makes its own checks and keeps its own records. The tables' rules let a request write none of them, so a request's part runs on `Tx::system`.
