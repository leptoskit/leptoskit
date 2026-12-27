# Organizations

Many apps are used by teams: a company's workspace, a club's shared notes. An organization is that group. People make one, invite others by email, and give each member a role; the app scopes what it shows by the organization a session works in. Turn on `leptoskit`'s `auth-organizations` feature in the server's crate (or `leptoskit_auth`'s `organizations`), and add:

```toml
[auth.organizations]
self_serve = true # people make their own; false: only the app's code does
max_owned = 10 # the most one person may make and own
invitation_days = 7 # how long an invitation's link works
invitation_page = "/join" # the page it opens, with ?invitation=<token>
setup_page = "/setup" # the page a setup link opens, with ?setup=<token>
default_role = "member" # what an invitation gives unless it names a role
# Reads domains' DNS records.
dns_resolver = "https://cloudflare-dns.com/dns-query"

[auth.organizations.roles]
billing = ["billing:manage", "members:read"] # the app's own roles
member = ["projects:read"] # adds to a built-in role
```

`leptoskit generate auth` turns `auth-organizations` on for your server when the table is there, and mounts the [organization screens](#in-the-app): the switcher in the bar over the app, `/organization`, and `/join`.

Every organization has a name, a slug for its URLs (made from the name, or chosen), and an optional logo. Each member has one role, and a role is a set of permissions such as `projects:write`. Three are built in:

| Role     | May                                                                                                                                      |
| -------- | ---------------------------------------------------------------------------------------------------------------------------------------- |
| `owner`  | everything, including deleting the organization, making other owners, and setting up [single sign-on](single-sign-on.md) (`sso:manage`)  |
| `admin`  | change the organization (`organization:update`), its members (`members:manage`), and its [domains](#verified-domains) (`domains:manage`) |
| `member` | see who else is there (`members:read`), and what `[auth.organizations.roles]` gives it                                                   |

A role of the app's own has only what you list for it. Leave `members:read` out, such as for a contractor, and whoever has it doesn't see who else is in the organization.

Whoever makes one is its owner, and there's always at least one: the last owner can't leave, step down, or delete their account while anyone else is in it, and is told to make someone else an owner first. Only an owner makes someone an owner or changes an owner's role. The app checks its own permissions where it acts:

```rust
if !auth
	.organization_allows(me.account, project.organization_id, "projects:write")
	.await?
{
	return Err(AppError::Forbidden);
}
```

`OrganizationInfo::can` answers the same for the pages, from the permissions `GET /auth/organizations` lists. A [rule](rules.md) can keep an organization's rows to its members:

```rust
#[db::table(name = "projects")]
#[db::policy(select, |project, cx| cx.signed_in(|me| cx.exists(auth::Membership::query()
	.filter(|member| member.organization_id.eq(project.organization_id)
		& member.account_id.eq(me.account)))))]
pub struct Project {
	pub id: Id<Project>,
	#[db(on_delete = cascade)]
	pub organization_id: Id<auth::Organization>,
	pub name: String,
}
```

People read their own memberships and the organizations they're in; who else is in one comes from `auth.members`, since a rule on `memberships` that read `memberships` couldn't become Postgres row-level security.

## Keeping your own rows in step

An app often keeps its own row for each organization, such as its plan, or its own reasons to refuse a change, such as projects that must go before their organization does. `OnOrganization` hears every change auth makes to an organization or who's in it, wherever it comes from: a person on the pages, an [invitation](#invitations), a [domain](#verified-domains), [single sign-on](single-sign-on.md), or a [directory](single-sign-on.md#directory-sync). It runs in the transaction that makes the change, so what it writes lands with it, and an error rolls all of it back; `AuthError::organization_refused` tells the person why:

```rust
impl auth::OnOrganization for Workspace {
	async fn on_organization(
		tx: &Tx,
		organization: Id<auth::Organization>,
		actor: Option<Id<auth::Account>>,
		change: auth::OrganizationChange<'_>,
	) -> auth::Result<()> {
		match change {
			auth::OrganizationChange::Create { .. } => {
				NewWorkspace {
					id: organization.into(),
					plan: "free".into(),
				}
				.insert(tx)
				.await?;
			}
			auth::OrganizationChange::Delete => {
				if Project::query()
					.filter(|p| p.organization_id.eq(organization))
					.exists(tx)
					.await?
				{
					return Err(auth::AuthError::organization_refused(
						"delete its projects first",
					));
				}
			}
			auth::OrganizationChange::Leave { account, .. } => {
				ApiToken::query()
					.filter(|token| {
						token.organization_id.eq(organization)
							& token.created_by.eq(account)
					})
					.delete(tx)
					.await?;
			}
			_ => {}
		}
		Ok(())
	}
}

let auth = Auth::from_config(&db, &config)?
	.on_organization::<Workspace>()
	.build()?;
```

Each change says the organization as it will be (`Update` its name, slug and logo, `Invite` the address and role, `Join` the account, role, and what let them in as `Joining`, `Role` the old and new role, `Leave` the role they had and why as `Leaving`), and runs before auth writes it, so the tables still say what was; `Create` runs once the organization and its first owner exist, so your rows can point at it, and `Accept` once someone has accepted an invitation, so a row can point at their membership, such as what the invitation gives them in your app. `actor` is who's making the change, an [operator](operators.md#help-an-organization) included, or `None` for an identity provider, a directory, or the [platform hosting the app](operators.md#let-the-platform-hosting-it-help). Your own code's changes to the tables don't come through here, and neither do memberships an account's deletion ends (that's `OnDeleteAccount`'s) or a [merge](providers/readme.md#connecting-disconnecting-and-merging) moves (`OnMerge`'s).

## Changing them from your own code

An app with its own API for teams, as LeptosKit Cloud has for its command line, changes them from its own code with `auth::organization_rows`, which skips the checks people get, since the app has made its own, and keeps them in auth's tables, so [single sign-on](single-sign-on.md), [directories](single-sign-on.md#directory-sync), and [domains](#verified-domains) work on them too. The tables' rules let a request read only its own memberships and write none, so this part of the request acts as the system, in the request's own transaction:

```rust
let tx = db.begin().await?;
let system = tx.system("teams made through the app's API")?;
let rows = auth::organization_rows(&system);
let team = rows.create("acme", "Acme", me.account).await?;
rows.add_member(team.id, colleague, "billing").await?;
rows.invite(auth::InvitationRow {
	organization: team.id,
	email: &address,
	role: "member",
	token_hash: &sha256(&token),
	expires_at,
	invited_by: Some(me.account),
})
.await?;
tx.commit().await?;
```

It also renames (`rename`), changes roles (`set_role`), takes people out (`remove_member`, which stops their sessions working there and their domains offering it again), closes invitations (`close_invitation`), and deletes. Nothing here records an event or tells your `OnOrganization`: your code keeps its own records. An invitation's token hashes as auth's own do, so `invitation_page` opens either.

## Invitations

`auth.invite(&me, organization, &InviteMember { email, role }, &request)` emails a link to the address, which works once, for `invitation_days`, and only for whoever signs in with that address: someone signed in with another one is asked to sign in with it, or add it to their account, first. A newer invitation to the same address replaces the older one, an admin can revoke one, and the invitee can decline. The page the link opens reads the invitation with `POST /auth/invitations/link` to say who invited them to what, has them sign in (or sign up) with the address, and joins with `POST /auth/invitations/accept`. People signed in see invitations to any of their confirmed addresses at `GET /auth/invitations`, and join or decline from there. The email is `EmailRenderer::organization_invitation`, in the same layout as the others. An organization may send 50 an hour.

## Verified domains

An organization can claim the email domain its people use, such as `acme.com`, so they join without an invitation each. Someone with `domains:manage` adds it with `auth.add_organization_domain(&me, organization, "acme.com", &request)`, then proves it one of two ways, as [Clerk](https://clerk.com/docs/guides/organizations/domain-verification) and [WorkOS](https://workos.com/docs/authkit/domain-verification) each do one of:

- **An address there.** Adding a domain they have a confirmed address at proves it at once. Otherwise `send_domain_code` emails a code to an address there (`EmailRenderer::domain_code`), and `confirm_domain` takes it. This shows someone at the domain added it.
- **A DNS record.** `DomainInfo::record` names a `TXT` record, such as `_notes-challenge.acme.com` holding `notes-domain-verification=…`, and `check_domain_record` looks for it. This shows the organization controls the domain, which single sign-on will need. The records are read over [DNS-over-HTTPS](https://www.rfc-editor.org/rfc/rfc8484), from Cloudflare's resolver unless `dns_resolver` names another; `AuthBuilder::domain_records` reads them your own way.

Once a domain is proven, its enrollment says what someone with a confirmed address at exactly that domain (not `eu.acme.com`) may do:

| Enrollment             | They                                                                                            |
| ---------------------- | ----------------------------------------------------------------------------------------------- |
| `manual` (the default) | need an invitation, as everyone else does                                                       |
| `automatic_invitation` | see it at `GET /auth/organizations/suggestions` and join at once, with the default role         |
| `automatic_suggestion` | see it, and ask to join; someone with `members:manage` accepts or declines at `…/{id}/requests` |

`POST /auth/organizations/{id}/join` (`auth.join_organization`) joins or asks, as the domain says. Someone declined, or removed from the organization, isn't offered it again by its domains; an invitation brings them back. Public email domains, such as `gmail.com`, and throwaway ones can't be claimed, and an organization may have ten domains.

Anyone at a company may set up their own organization with its domain, so several organizations may have the same one. Once one proves it by DNS, only that organization's enrollment applies, and the others see `owned_elsewhere`; if another later proves it by DNS too, DNS says who controls the domain now, and the latest proof wins.

## Single sign-on and directory sync

An organization can have its people sign in at its company's identity provider, over OpenID Connect or SAML, and let that provider add, change, and turn off its members over SCIM. Its owner can hand that setup to the company's IT admin with a setup link. [Single sign-on](single-sign-on.md) covers all three.

## Sign-in policies

Some companies want everyone who works in their organization to come in through their identity provider, with a second step, or not on a sign-in from last week. An organization's policy says so, as [WorkOS's organization policies](https://workos.com/docs/authkit/organization-policies) and [Stytch's organization settings](https://stytch.com/docs/multi-tenant-auth/enterprise-ready/org-management/configure-auth-methods) do. Someone with `sso:manage` sets it after a [fresh sign-in](providers/readme.md#a-fresh-sign-in-for-a-dangerous-action):

```rust
auth.set_organization_policy(
	&me,
	organization,
	&OrganizationPolicy {
		require_sso: true, // through its single sign-on, while that's on
		require_second_step: true, // their own, or the provider's where it's trusted
		session_hours: Some(12), // signed in within the last 12 hours
	},
	&request,
)
.await?;
```

`POST /auth/organizations/{id}/policy` does the same, and `GET` reads it. Asking for single sign-on needs it turned on, and a policy the person setting it wouldn't meet themselves is refused, saying what to do first, so nobody shuts themselves out by accident.

The policy holds for each session, not each person. Someone who signed in another way stays a member, and their list of organizations says what their session lacks in each, as `OrganizationInfo::needs`: `OrganizationNeed::SingleSignOn` with the provider to start, `SecondStep` (with whether they have one to use, or must set one up), or `SignInAgain`. Until they do it, choosing the organization answers `organization_policy`, `auth.active_organization` says the session works in none, and the organization's routes refuse it. Leaving is always allowed. An owner may still come in another way with a second step, so an identity provider that breaks can't lock everyone out. When single sign-on is asked for, `POST /auth/sso/lookup` says so (`SsoRoute::required`), and the drop-in sign-in screen offers only the provider for addresses at the organization's domains.

The drop-in screens handle all of it. The organization page's General tab has a "Sign-in policy" section for those with `sso:manage`, each choice saving as it's made. The `OrganizationSwitcher` lists what each organization asks under its name, and choosing one asks for it: it goes to the organization's single sign-on, opens the "Confirm it's you" step, or offers to sign in again. A second step the account hasn't set up is named in the menu. Joining by invitation or domain says the same when the session can't work there yet. From the client, `organization_policy()` and `set_organization_policy()` read and set the policy, and `sign_in_through_organization()` starts the single sign-on a need names and comes back to the same page.

`auth.active_organization` checks the policy for the organization a session works in. For any other, such as the organization a row belongs to, ask `auth.organization_needs(&me, organization)` before acting on `auth.organization_allows`, which knows the person but not the session.

## The organization a session works in

Each session works in one organization, or in none. Making or joining one switches to it; `POST /auth/session/organization` (`auth.choose_organization`) switches between them, and a new sign-in starts where the person's last session was. `GET /auth/session` says which, with the role and permissions there, so the pages scope what they show by it. A session whose person leaves or is removed works in none again.

## What stays, and what goes

Deleting an organization (an owner, after a [fresh sign-in](providers/readme.md#a-fresh-sign-in-for-a-dangerous-action)) deletes its memberships and invitations, and sessions working in it work in none. Point the app's own rows at `auth::Organization` with a foreign key, and they go as it says. Deleting an account deletes the organizations it was alone in. Merging accounts moves the other account's memberships; where both were in one, the merged account keeps its role, or becomes an owner if the other account was one. The audit trail records making, deleting, joining, leaving, being removed, role changes, invitations, asking to join, setting up or removing single sign-on, making a directory token or removing the directory, the directory turning someone off or back on, making, ending, opening, or finishing with a setup link, and changing the sign-in policy, each naming the organization, and verifying or removing a domain, naming it.

The routes, all for the signed-in person: `GET`/`POST /auth/organizations`; `GET`/`PATCH`/`DELETE /auth/organizations/{id}`; `GET …/{id}/members`; `PATCH`/`DELETE …/{id}/members/{account}`; `POST …/{id}/leave`; `GET`/`POST …/{id}/invitations` and `DELETE …/{id}/invitations/{invitation}`; `GET`/`POST …/{id}/domains`, `PATCH`/`DELETE …/{id}/domains/{domain}`, and `POST …/{id}/domains/{domain}/code`, `/confirm` or `/check`; `POST …/{id}/join`; `GET …/{id}/requests` and `POST …/{id}/requests/{request}/accept` or `/decline`; `GET`/`POST`/`DELETE …/{id}/sso`, with `oauth`; `GET`/`POST …/{id}/policy`; `GET /auth/organizations/roles` and `GET /auth/organizations/suggestions`; `GET /auth/invitations`, `POST /auth/invitations/link`, `POST /auth/invitations/accept`, and `POST /auth/invitations/{invitation}/accept` or `/decline`; and `GET`/`POST /auth/session/organization`. Only `POST /auth/sso/lookup` works signed out, besides `POST /auth/invitations/link`. They exist only when the app has organizations.

## In the app

The [sign-in client](screens.md) has a query or a change for each route, the same in the browser, in native apps, and while the server renders a page: `use_organizations()` and `use_active_organization()` read them, `members()`, `organization_invitations()`, `my_invitations()`, `organization_domains()`, `membership_requests()`, `organization_suggestions()` and `organization_sso()` are query scopes, and `create_organization()`, `choose_organization()`, `invite_member()`, `accept_invitation()`, `add_domain()`, `join_organization()`, `save_organization_sso()`, `sso_lookup()` and the rest are mutations that refresh what they change. `ActiveOrganization::can("projects:write")` tells a page whether to show a button.

The drop-in `OrganizationSwitcher` shows the organization the session works in, with its logo or initials. Its menu has "Manage organization", which opens `OrganizationProfile` (below) in a dialog unless the app goes to its own route, switches to the person's other organizations or to their personal account, lists the invitations waiting for them with "Join", suggests the organizations whose [verified domains](#verified-domains) let them in, with "Join" or "Request to join", and makes a new organization in a dialog:

```rust
use leptoskit::auth_ui::OrganizationSwitcher;

fn header() -> Element {
	View()
		.class("flex-row items-center justify-between p-4")
		.child(
			OrganizationSwitcher::new()
				.manage_organization(|| navigate("/organization"))
				.on_switch(|_| navigate("/"))
				.into_view(),
		)
		.child(UserButton::new().into_view())
}
```

Turn off `personal_account(false)` when everything in the app belongs to an organization, and `create_organization(false)` when `self_serve` is off. It draws with the same appearance as the other screens, and `Element::OrganizationButton` and `Element::OrganizationLogo` take more classes.

`OrganizationProfile` is the organization's own page, for the one the session works in. Each person sees only what their role lets them change: a member sees who's there, an admin manages everyone but the owners, and only an owner makes or changes an owner.

- **General** changes the name, short name, and logo, and leaves the organization. An owner can delete it once they type its name and [prove it's them](two-step.md#sensitive-actions-step-up).
- **Verified domains**, for someone with `domains:manage`: adding a domain, verifying it with a code sent to an address there or by showing the DNS record to add and checking it, choosing how people there join, and removing it.
- **Single sign-on**, for someone with `sso:manage` in an app with `oauth`: it shows the redirect URI to register at the provider, takes the provider's name, issuer, client ID, and secret, and whether its second step counts, then turns [single sign-on](single-sign-on.md) on or off, edits it, or removes it. It asks them to [prove it's them](two-step.md#sensitive-actions-step-up) when the sign-in is old.
- **SAML**, where the server has `saml`: it shows the entity ID and ACS URL to enter at the provider instead, and takes the provider's metadata URL or XML, or its issuer, SSO URL, how it takes sign-in requests, and signing certificate. It lists each saved certificate's fingerprint and expiry, and says when one expires within 30 days. See [SAML](single-sign-on.md#over-saml).
- **Directory sync**, where the server has `scim`, for the same people: it shows the SCIM base URL, makes a token and shows it once until they say they've copied it, lists the token's last characters, when the provider last synced, and how many people it keeps, and makes a new token or turns sync off once they confirm. See [directory sync](single-sign-on.md#directory-sync).
- **IT admin setup** makes a [setup link](single-sign-on.md#setup-links) for whichever of those the server offers. They choose its parts, may give the IT admin's address to email it to, and see the link once until they say they've copied it. Then the page shows who it's for or who opened it, what it sets up, until when, and End.
- **Members**, for someone with `members:read`, lists who's in the organization with their roles, answers requests to join with Accept or Decline, invites people by email with a role from `GET /auth/organizations/roles`, and revokes invitations no one has answered.

Add the app's own pages, such as billing, after Members:

```rust
use leptoskit::auth_ui::OrganizationProfile;

fn organization() -> Element {
	OrganizationProfile::new()
		.page("Billing", |organization| billing(organization.id))
		.on_left(|| navigate("/"))
		.into_view()
}
```

`JoinOrganization` is the page an invitation's link opens, at `invitation_page`. It says who invited the person to what, and as what, then offers Join and Decline. Someone signed out sees the invitation above the sign-in screen, and signing in (or up) with the invited address brings them back to Join:

```rust
use leptoskit::auth_ui::JoinOrganization;

fn join(invitation: Option<&str>) -> Element {
	JoinOrganization::new(invitation).on_joined(|_| navigate("/")).into_view()
}
```

`OrganizationSetup` is the page a [setup link](single-sign-on.md#setup-links) opens, at `setup_page`. It says who asked the IT admin to set up what, for which organization, and that they won't join it, then offers Start. Someone signed out sees the link above the sign-in screen. Once they've opened it, the page shows only the sections the link covers, the same ones `OrganizationProfile` shows, without removing domains or choosing how people at them join, and "I'm done", which ends the link:

```rust
use leptoskit::auth_ui::OrganizationSetup;

fn setup(setup: Option<&str>) -> Element {
	OrganizationSetup::new(setup).on_done(|| navigate("/")).into_view()
}
```
