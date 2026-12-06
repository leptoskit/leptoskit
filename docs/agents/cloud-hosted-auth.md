# Cloud manages sign-in for its apps

Approved on 2026-12-06, with the three recommendations below. It follows decision 2 of the [auth brief](./auth-best-in-class.md).

## What it is

Each environment of a project in the Cloud console gets a **Users** section. There the project's team can find the app's users and help them. It also shows the app's organizations, each with its single sign-on, directory sync, sign-in policy and setup links. The users stay in the app's own database. Cloud reads and changes them through the app's own auth, the same way `leptoskit-admin` does today.

## What the others do

- **Clerk** has a Users page for each instance. A user's row menu has "Impersonate user", which opens the app in a new tab. Impersonation sessions time out after 10 minutes of inactivity, last 30 minutes at most, and are free 5 times a month ([impersonation](https://clerk.com/docs/guides/users/impersonation.md)). Its team roles are Owner, Admin, Developer, Support and Viewer. A Developer can impersonate only in development instances, and Support manages users and organizations but not configuration ([team access](https://clerk.com/docs/guides/dashboard/manage-team-access.md)). It charges for users past its free tier ([pricing](https://clerk.com/pricing)).
- **WorkOS** has "Invite IT contact" on an organization's dashboard page. It makes one setup link covering domains, SSO, directory sync and log streams, sent by email or copied. Only one link is active at a time, and a link lasts 30 days or until setup is done ([setup link from the dashboard](https://workos.com/docs/admin-portal/a-setup-link-from-workos-dashboard), [one link per organization](https://workos.com/changelog/streamlined-admin-portal-setup-links)).
- **Supabase** has Authentication › Users for each project ([managing users](https://supabase.com/docs/guides/auth/managing-user-data)).

## What we'd build

1. **An environment frame in the console.** The console has no project or environment pages yet: a project's card links nowhere. Users is the first section under `/<org>/<project>/<env>/`, so this frame comes first. Notifications' console section is waiting on the same frame.
2. **Users** at `/<org>/<project>/<env>/users`. You can search by email, name or ID, with the newest users first and pages of results. A user's page shows their addresses, connected accounts, passkeys, two-step verification, devices, activity and organizations. The actions are disable (with a reason and an end date), enable, unlock, reset two-step, sign out everywhere, delete and impersonate.
3. **Organizations** at `/<org>/<project>/<env>/organizations`. Each organization's page shows its members and their roles, its domains, its SSO connection and last test, its directory sync, and its sign-in policy. From there you can create a setup link for the organization's IT admin (emailed or copied) or revoke one, change a member's role, or remove a member.
4. **An overview card** for the environment. It shows how many users the app has, the sign-ups and active users of the last 30 days, and which sign-in methods `[auth]` turns on. That last part is read-only, because it lives in `leptoskit.toml`.

## How Cloud reaches the app's users

- **The calls.** Cloud's control plane calls the environment's own `/auth/operator/*` routes over HTTPS. Each call carries a token that Cloud signs for that one environment, lasts two minutes, and names the Cloud member. Each release passes the app Cloud's issuer and the environment's ID, and the app's auth trusts Cloud's keys only when they're set, and only on the operator routes. No shared secret sits in the app.
- **The app's rules still hold.** Every action runs in the app's own auth, so its hooks (`OnDeleteAccount`, `OnOrganization`) and rules still apply. The app's activity names the actor, for example "LeptosKit Cloud: Ana Lima".
- **Data.** Users' data passes through the control plane but isn't stored or logged there. Cloud's audit records who did what to which account ID.
- **Rejected options.** Cloud writing the app's database directly would skip the app's hooks, and every read would need a cluster worker job. A hosted auth service for apps would give up the point of leptoskit auth: the users live in the app's own database, with no per-user price.

## Who can do what

| Cloud role                                                       | Owner | Admin | Developer          | Billing, Viewer |
| ---------------------------------------------------------------- | ----- | ----- | ------------------ | --------------- |
| See users and organizations                                      | yes   | yes   | yes                | no              |
| Disable, unlock, reset, sign out, change roles, make setup links | yes   | yes   | outside production | no              |
| Delete a user, or impersonate in production                      | yes   | yes   | no                 | no              |

Any change needs a sign-in within the last 5 minutes, as the admin asks today. API tokens get a `users` scope with the CLI, which reads and changes nothing.

## Work in `leptoskit_auth`

- **Platform operators.** The app's auth verifies Cloud's token: keys from the issuer, cached; the audience must be the environment; the token expires quickly and can be used once. The result is an `Operator` acting for the platform. Events gain the actor's name. That's an auth table change, so Cloud and Huddle need migrations and the demo's format moves up.
- **Gaps in the operator API.** Paging (search stops at 50 today), sign out everywhere, organizations for operators (list one or all, members, roles, setup links, delete), and a read-only summary of the `[auth]` settings and counts.
- **Shared screens.** The admin's Users screens move into `leptoskit_auth_ui` as operator drop-ins, so `leptoskit-admin` and Cloud's console share them, as they already share the organization screens.

## Order of work

Each step is its own PR:

1. ~~auth: platform operator tokens and the actor's name~~ (feature `platform`: `AuthBuilder::platform`, `LEPTOSKIT_PLATFORM_ISSUER`, `LEPTOSKIT_PLATFORM_AUDIENCE` and `LEPTOSKIT_PLATFORM_NAME`; tokens in the `leptoskit-platform` header, of type `lk-platform+jwt`, signed with a key from the issuer's discovery document, for one deployment and one operation, used once through the rate limiter, five minutes at most; `actor_name` on events and `impersonator_name` on sessions; one migration, demo format 26).
2. ~~auth: operators get organizations, paging, sign out everywhere, and the settings summary~~ (#1358: `Operator::search_before`, `sign_out_everywhere`, `summary` and `PlatformOperation::SignOut`; then `search_organizations`, `organization_overview`, `set_member_role`, `remove_member`, `create_setup_link`, `revoke_setup_link` and `delete_organization` under `/auth/operator/organizations`, with `PlatformOperation::ManageMembers`, `ManageSetupLinks` and `DeleteOrganization`, and `AccountOverview::organizations`; no schema change).
3. ~~auth_ui: operator drop-ins (Users, User, Organizations, Organization), moved from the admin, and the admin switches to them~~ (#1361, #1363; the admin mounts them at `/users` and `/organizations` and passes their calls on at `{BASE}/api/operator/*` with the admin's own token; `auth_ui::provide_sign_in_again` sends a stale sign-in to the main site's fresh sign-in).
4. ~~Cloud: each release gets the issuer and environment ID; the control plane gains `users` operations that pass calls through, with permissions, audit and the fresh sign-in~~ (`LEPTOSKIT_PLATFORM_*` in every release; `/api/<org>/<project>/<env>/operator/…` passes the auth_ui operator screens' calls on with a two-minute token from `Idp::sign_jwt`; permissions `view_users`, `manage_users`, `manage_production_users`, `delete_users`; a reason for production impersonation in `ImpersonationReason`; audit actions `user.*` and `user_organization.*`, written before the call).
5. ~~Cloud console: the environment frame (project overview and an environment switch)~~ (`/<org>/<project>` lists the environments with their scale; `/<org>/<project>/<env>` sits in `routes/(console)/[org]/[project]/[env]/_layout.rs`, which `screens::environment::frame` draws: the project, the environment switch that keeps the page (`switch_href`), and a row of sections once there's more than the overview; the overview shows what the cluster last reported and the scale).
6. ~~Cloud console: the Users and Organizations sections~~ (`/<org>/<project>/<env>/users`, `/users/<user>`, `/organizations` and `/organizations/<organization>` under the environment frame, drawn by `screens::users` with the `leptoskit_auth_ui` operator drop-ins at `operator_routes(..)`; sections show for roles with `view_users`; production impersonation asks why with `AskWhy::Required`), and the overview's App users card (item 4 above) from `/auth/operator/summary`.
7. `lk cloud users`, in four PRs:
   1. ~~idp, auth_ui, Cloud, CLI: a device can ask for a recent sign-in~~ (#1384: `max_age` on `/oauth/device_authorization`, so approving with an older proof answers `step_up_required` or `reauthenticate`; the tokens' `auth_time` is the latest proof, a step-up included; `ConfirmItsYou` and the device page; `lk cloud login --fresh`; demo format 27).
   2. ~~CLI: users commands~~ (`lk cloud users summary | list | show | activity | disable | enable | unlock | reset-two-step | sign-out | delete | impersonate`, through `/api/<org>/<project>/<env>/operator/…` with the person's own token; a change that answers `step_up_required` or `reauthenticate` asks the browser to confirm it's you and tries again once, in a terminal only).
   3. ~~CLI: organisations commands~~ (`lk cloud users orgs list | show | set-role | remove-member | setup-link | revoke-setup-link | delete`; an organisation by ID or slug, a member by ID or address from the organisation's own members; a setup link without parts named covers what the organisation's `offers` say).
   4. ~~API tokens: a `users` scope~~ (`TokenScope::Users` grants `view_users` alone: a token reads users and organisations and changes nothing, because every change needs a recent sign-in; its platform token names "API token <name> of <maker>" with `auth_time` 0, so the app refuses a change too).

## Decisions

1. **Who sees an app's users.** Decided: owners, admins and developers, but not billing or viewers. Developers can change users only outside production.
2. **Impersonation in production.** Decided: owners and admins can do it, after typing a reason that both Cloud's audit and the app's activity record. No monthly cap.
3. **Price.** Decided: included in every plan, with no per-user charge, because the users live in the app's own database.

## Honest limits

- An environment whose live release came before this has no platform route, so the page asks you to ship again.
- An environment scaled to zero starts up before it can answer.
- An app without `[auth]` has no Users section.
