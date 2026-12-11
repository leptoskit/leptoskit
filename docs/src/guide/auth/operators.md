# Operators

Support staff need to look someone up, see what that person sees, and act: disable an account, let it in again, unlock it, reset two-step verification for someone who lost their phone, or delete it. Operators do that, and the admin's Users area is built on them. An operator is anyone with one of the `[auth] operator_roles` (`["admin"]` by default), as the app's [roles hook](two-step.md#require-it) says:

```toml
[auth]
operator_roles = ["admin", "support"]
```

```rust
let operator = auth.operator(&me).await?; // `AuthError::NotAllowed` for anyone else
let found = operator.search("ada@").await?; // part of an address, or an account's ID
let ada = operator.overview(found[0].id).await?; // addresses, factors, passkeys, devices, activity
operator
	.disable(ada.id, "chargebacks", Some(next_week), &request)
	.await?;
```

A search lists 50 accounts, newest first; `operator.search_before(query, Some(last.id))` reads the next 50. `operator.summary()` gives the app at a glance (`auth::AuthSummary`): how many accounts it has, how many signed up and how many used a session in the last 30 days, and the ways in it offers.

`Operator` also enables, unlocks, resets two-step verification (`reset_two_step`), signs someone out on every device (`sign_out_everywhere`), deletes (through the app's [`OnDeleteAccount`](screens.md#let-them-delete-their-account), which may still refuse), and signs in as the account (below). Reading needs only the role. Each change also needs the operator to have stepped up in the last five minutes (`auth::OPERATOR_WINDOW`), or, without a second factor, to have signed in that recently; it never touches an operator's account, the operator's own included (`AuthError::OperatorRefused`); and the audit trail names the operator as the event's actor. The account's owner sees the entry marked `by_operator` in their [recent activity](screens.md#show-what-happened-lately), without the operator's device or whereabouts. A disabled account's sessions end at once and it can't sign in; `until` lets it in again by itself, and the reason is for other operators, not shown to its owner.

The same actions are routes, for an admin on another site: `GET /auth/operator/accounts?q=` (with `&before=` for the next page), `GET /auth/operator/accounts/{id}` (and `/activity`), `GET /auth/operator/summary`, and `POST /auth/operator/accounts/{id}/` + `disable`, `enable`, `unlock`, `reset-two-step`, `sign-out`, `delete`, or `impersonate`. They exist only while someone can be an operator. Called with the operator's own access token from [`leptoskit::idp`](../25-sign-in-with-your-app.md), the token needs the `operate` scope (`auth::OPERATE_SCOPE`), and a change needs its sign-in to be under five minutes old.

The drop-in screens put them on a page. `auth_ui::operator::Users` lists the accounts with a search field, whether each is disabled or locked, and Open; `auth_ui::operator::User` shows one account whole, with its addresses, how it signs in, where it's signed in, its organizations, and its activity naming who did each change, and the buttons for each action. Each asks before it acts, disabling asks why and for how long, deleting asks for the account's address to be typed, and a change the server wants fresh proof for opens "Confirm it's you". An operator's account only shows.

```rust
use leptoskit::auth_ui::operator::User;
use leptoskit::auth_ui::operator::Users;

let list = Users::new()
	.on_open(|account| navigate(&format!("/support/{account}")));
let page = User::new(account)
	.on_deleted(|| navigate("/support"))
	.on_organization(|organization| {
		navigate(&format!("/support/organizations/{organization}"))
	});
```

Both read this site's `/auth/operator` routes. `.routes("/admin/api/operator")` reads them through another path instead, such as an admin site's that passes them on to the main site. In the client, `operator_accounts()`, `operator_account()`, `operator_activity()`, `operator_change()`, and `operator_impersonate()` call them, and take that path as their first part (`client::OPERATOR_ROUTES` for this site's own).

## Help an organization

With [organizations](organizations.md), operators help them too, as [WorkOS's dashboard](https://workos.com/docs/admin-portal/a-setup-link-from-workos-dashboard) does. `operator.search_organizations(query, before)` finds them by part of a name or slug, or by ID, 50 at a time, newest first (`auth::OrganizationSummary`). `operator.organization_overview(id)` shows one's members, waiting invitations, domains, sign-in policy, single sign-on connection, directory, and setup link (`auth::OrganizationOverview`), and an account's overview lists the organizations it's in.

The changes are the ones an organization's people can't always make for themselves: `set_member_role`, such as making someone an owner after the last one left; `remove_member`; `create_setup_link` and `revoke_setup_link`, for its IT admin; and `delete_organization`. Each goes through the app's [`OnOrganization`](organizations.md#keeping-your-own-rows-in-step), with the operator's account as `actor`. An organization keeps an owner, and operators can't change their own memberships (`AuthError::OperatorRefused`), so helping never makes them one. A setup link an operator makes names the app, not them, in its email and to the organization. The routes are `GET /auth/operator/organizations?q=` (with `&before=`), `GET /auth/operator/organizations/{id}`, and `POST /auth/operator/organizations/{id}/` + `members/{account}/role` (with `{"role": "owner"}`), `members/{account}/remove`, `setup-link` (with what `POST /auth/organizations/{id}/setup-link` takes), `setup-link/revoke`, or `delete`.

The drop-in `auth_ui::operator::Organizations` lists them with a search field, and `auth_ui::operator::Organization` shows one whole: its members with Open (`.on_account(..)`), Make owner and Remove, its waiting invitations, domains, sign-in policy, single sign-on and directory sync, and its setup link, made or ended there. Deleting it asks for its slug to be typed. The client calls are `operator_organizations()`, `operator_organization()`, `operator_organization_change()`, and `operator_create_setup_link()`; an overview's `offers` says what a setup link can cover in this app.

## Sign in as someone

To see exactly what a person sees, `operator.impersonate(account, &request)` (or `POST …/impersonate`) gives a link to this site's `/auth/impersonate` that works once, for a minute, in a browser already signed in here as that operator. Following it ends the operator's own session and starts one as the account that lasts an hour (`auth::IMPERSONATION_LIFETIME`) however it's used. `GET /auth/session` says `impersonated: true`, so the pages can show a banner, and every event the session causes names the operator. It never counts as a fresh sign-in or a second factor, so it can't change how the account signs in, its addresses, or delete it (`AuthError::OperatorRefused`). Signing out ends it.

## Let the platform hosting it help

When the app runs on a platform such as LeptosKit Cloud, the platform's team can find and help the app's people from its own console, as the Users pages of [Clerk's](https://clerk.com/docs/guides/users/impersonation) and [Supabase's](https://supabase.com/docs/guides/auth/managing-user-data) dashboards do, while the people stay in the app's own database. Turn on `leptoskit`'s `auth-platform` feature in the server's crate (or `leptoskit_auth`'s `platform`). `Auth::from_config` then trusts the platform that `LEPTOSKIT_PLATFORM_ISSUER` and `LEPTOSKIT_PLATFORM_AUDIENCE` name (and `LEPTOSKIT_PLATFORM_NAME`, or the issuer's host), which LeptosKit Cloud sets for each release. Elsewhere, name it yourself:

```rust
let auth = Auth::builder(&db, keys)
	.platform(auth::Platform {
		issuer: "https://cloud.leptoskit.dev".into(),
		// This deployment, as the platform names it.
		audience: "env_01JH…".into(),
		name: "LeptosKit Cloud".into(),
	})
	.build()?;
```

The platform calls the same `/auth/operator` routes, with a token in the `leptoskit-platform` header (`auth::PLATFORM_HEADER`). The token is a JWS of type `lk-platform+jwt`, signed with a key the issuer's OpenID discovery document publishes. Its claims (`auth::PlatformClaims`) name this deployment as `aud`, one `operation` (`read`, `disable`, `enable`, `unlock`, `reset_two_step`, `sign_out`, `delete`, `impersonate`, and for organizations `manage_members`, `manage_setup_links`, or `delete_organization`), the person (`sub` and `name`), when they last signed in at the platform (`auth_time`), and, if they gave one, a `reason`. Each token works once and lives five minutes at most. One from another issuer, for another deployment or operation, used before, or out of time answers `401` with `platform_token`. The routes exist while the app trusts a platform, even with no operators of its own.

The person acting for the platform follows an operator's rules. A change needs them to have signed in at the platform in the last five minutes, never touches an operator's account, and goes through the app's own hooks, such as `OnDeleteAccount`. The audit trail names them as the platform does, such as "LeptosKit Cloud: Ana Lima", in `actor_name`, which operators see in an account's activity. The account's owner sees only `by_operator`. The platform's impersonation link needs no session here: it ends the browser's own session, if it has one, and keeps the reason as the event's detail.
