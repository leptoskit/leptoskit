# Single sign-on

With [organizations](organizations.md) and the `oauth` feature on, an organization can have its people sign in at their company's identity provider, such as Okta, Microsoft Entra ID, or Google Workspace, over [OpenID Connect](https://openid.net/specs/openid-connect-core-1_0.html), as [WorkOS](https://workos.com/docs/sso) and [Clerk's enterprise connections](https://clerk.com/docs/authentication/enterprise-connections/overview) do.

Someone with `sso:manage`, which only owners have unless `[auth.organizations.roles]` gives it to another role, reads `auth.organization_sso(&me, organization)` for the redirect URI to register at the provider, then saves the issuer, client ID, and secret the provider gives, after a [fresh sign-in](providers/readme.md#a-fresh-sign-in-for-a-dangerous-action):

```rust
let sso = auth
	.save_organization_sso(&me, organization, &SaveSsoConnection {
		name: "Okta".into(),
		issuer: "https://acme.okta.com".into(),
		client_id: "0oa…".into(),
		client_secret: Some(secret), // None keeps the one saved
		enabled: true,
		trust_idp_mfa: false,
		..SaveSsoConnection::default()
	}, &request)
	.await?;
```

Saving reads the issuer's discovery document, so a mistyped issuer fails at once with `sso_issuer`. A new issuer or client ID forgets the identities the old one gave, since another client's subjects may name other people; each person signs in again and joins the account with their address. The issuer is the organization's to choose, so the server reaches it only over `https`, at public addresses: never `localhost`, a private or link-local address (a cloud's metadata service among them), or a name that resolves to one. The secret is kept sealed with the server's keys.

It signs people in only for the domains the organization [proved by DNS](organizations.md#verified-domains), since those are the ones it controls. `POST /auth/sso/lookup` (`auth.sso_for_email`) says where someone typing such an address signs in, and the provider flow starts with the provider it names, `sso-` and the organization's ID, as with any other provider. The drop-in `SignIn` asks before it sends a code: someone at such a domain sees that the organization signs them in with its provider, with "Continue with Okta", "Email me a code instead", and "Use a different address". In an app without single sign-on, the lookup's `404` sends the code without asking again. When they come back:

- The address the provider vouched for must be at one of those domains, or the sign-in is refused (`organization_refused`), so an organization's provider can't sign anyone in elsewhere.
- The identity it gave is kept; the first time, it joins the account with that address, confirmed, or a new account is made. Another account that named the address without proving it loses it, since the organization controls the domain.
- They join the organization with the default role if they weren't in it, and the session works in it.
- The account's own [second step](two-step.md) is still asked for. With `trust_idp_mfa`, the provider's word counts instead, when its ID token's `amr` ([RFC 8176](https://www.rfc-editor.org/rfc/rfc8176)) says `mfa` or two kinds of factor, such as `pwd` and `otp`; the session then has two.

Single sign-on only signs people in: it can't be connected to an account from Connected accounts. Turning it off (`enabled: false`) or removing it (`DELETE /auth/organizations/{id}/sso`) leaves its people to sign in the other ways the app offers.

## Testing a connection

Before turning a connection on, test it, as [WorkOS](https://workos.com/docs/sso/test-sso) and [Clerk](https://clerk.com/changelog/2026-02-23-test-enterprise-connections) let you. `auth.test_organization_sso(&me, organization, Some("/settings/organization"), &request)` (`POST /auth/organizations/{id}/sso/test`) starts a sign-in through the connection, on or off, for anyone who may set it up, an IT admin with a [setup link](#setup-links) among them. The browser signs in at the identity provider, as anyone, and comes back to the page it started from with `auth=sso_tested` (`ProviderOutcome::SsoTested`). No one is signed in to the app, no account or identity is made, and nothing else changes. What happened is kept with the connection until its issuer, client, certificates, or protocol change, as `SsoConnectionInfo::last_test`:

- `error`: why it failed, for whoever is setting it up: what the provider refused (`access_denied` usually means the app isn't assigned to that person there), or what in its answer didn't check out, such as a signature, an audience, or a missing address.
- `email`, `subject`, and `domain_verified`: who the provider said signed in, its ID for them, and whether that address is at one of the organization's [verified domains](organizations.md#verified-domains), read when the test is shown, so verifying the domain afterwards counts.
- `mfa`: whether it said it asked for a second factor, which counts with `trust_idp_mfa`.
- `claims`: the names of the claims or SAML attributes it sent (never their values), to see what it maps.

In the client, `test_organization_sso()` starts it and leaves the page. The drop-in single sign-on section has a Test button beside the connection, shows the last result, and asks for a test before a connection that's off is turned on. Each test is recorded on the account that ran it (`EventKind::SsoTested`).

## Over SAML

Many companies' identity providers speak [SAML 2.0](https://docs.oasis-open.org/security/saml/v2.0/saml-core-2.0-os.pdf) rather than OpenID Connect, or only it, such as Active Directory Federation Services. With `leptoskit_auth`'s `saml` feature (`auth-saml` in `leptoskit`), a connection can be SAML instead. `organization_sso` then also says what to type in at the identity provider (`OrganizationSso::saml`):

- **Entity ID** (also called the audience or identifier): `https://notes.example/auth/sso/{organization}/metadata`. It's also where the app's metadata is, for a provider that reads it.
- **ACS URL** (also called the reply or single sign-on URL): the same `/auth/callback/sso-{organization}` an OpenID Connect provider returns to. The response is posted there.

Then save the identity provider's metadata, as its XML or the `https` URL it publishes it at. It gives the entity ID, where and how the provider takes sign-in requests, and the certificates it signs with. Or give those yourself:

```rust
let sso = auth
	.save_organization_sso(
		&me,
		organization,
		&SaveSsoConnection {
			name: "Okta".into(),
			protocol: SsoProtocol::Saml,
			metadata: Some(
				"https://acme.okta.com/app/exk1/sso/saml/metadata".into(),
			),
			enabled: true,
			..SaveSsoConnection::default()
		},
		&request,
	)
	.await?;
```

Saving reads each certificate. `SsoConnectionInfo::certificates` lists each one's subject, SHA-256 fingerprint and expiry, so you can compare them with what the provider shows, and says whether it has expired or expires within 30 days (`expired`, `expires_soon`). A key's signatures still count after its certificate expires, but the provider is likely to change keys around then. Give two certificates while the provider rotates its key. Saving again with `sso_url` and `certificates` left out keeps them. Switching between OpenID Connect and SAML, or to another entity ID, forgets the identities the old one gave, as a new issuer does.

The sign-in goes the same way. The app sends the browser to the provider with a sign-in request ([HTTP-Redirect binding](https://docs.oasis-open.org/security/saml/v2.0/saml-bindings-2.0-os.pdf)), which [every identity provider must take](https://docs.oasis-open.org/security/saml/v2.0/saml-conformance-2.0-os.pdf). Some list only HTTP POST in their metadata, such as Google Workspace. For those, `SsoConnectionInfo::sso_binding` is `SamlBinding::Post`, and the browser goes first to `GET /auth/sso/request`, a page on your site that posts the request to the provider. The request rides in that page's address sealed with the server's keys, so the page posts only a request your server made, to the provider it was made for, until the sign-in expires. To choose the binding yourself, set `SaveSsoConnection::sso_binding`. The provider posts its signed response back. The response is checked by a strict subset of SAML and [XML signatures](https://www.w3.org/TR/xmldsig-core1/) written in Rust, with no C library. These checks close the paths behind SAML's best-known bypasses, such as [ruby-saml's parser differentials](https://github.blog/security/vulnerability-research/sign-in-as-anyone-bypassing-saml-sso-authentication-with-parser-differentials/):

- The XML is read once, by one parser. A DTD, a comment, or two elements with the same `ID` is refused.
- The response must answer the request this browser just made (`InResponseTo`). It's used once.
- It must be sent to this app's ACS URL (`Destination` and `Recipient`), be meant for its entity ID (the audience), come from the provider's entity ID (the issuer), and be valid now, give or take a minute.
- It must hold exactly one assertion, signed (or inside a signed response) with RSA or ECDSA and SHA-256 or stronger, by a key in one of the saved certificates. A key the response carries is ignored.
- Who signed in is read from that very assertion. The subject's `NameID` is the identity. The address comes from an `email`, `mail`, or `emailaddress` attribute (WS-Federation's and LDAP's names count), or from the `NameID` when it's an address. A transient `NameID` is refused, since it names the person differently each time. Encrypted assertions aren't supported yet.

With `trust_idp_mfa`, the provider's word that it asked for a second factor counts when the assertion's authentication context is [REFEDS MFA](https://refeds.org/profile/mfa) or Microsoft's `multipleauthn` (in the context or in Entra ID's `authnmethodsreferences`). Sign-in gates see the assertion's claims: `name_id`, `authn_context`, the attributes under `attributes`, and `amr: ["mfa"]` when that's so.

A fresh sign-in (`ProviderOptions::fresh`) asks the provider to sign the person in again (`ForceAuthn`), and refuses an assertion whose `AuthnInstant` is older than its `max_age`. A native app signs in through SAML in the system browser, as with [any provider](native.md). The response the provider posts is too large to pass back to the app in its return address, so the server keeps it with the sign-in, the first one posted, and sends the app only the state. The app then finishes with its binding, which only it holds, and the response is checked then.

## Directory sync

With `leptoskit_auth`'s `scim` feature (`auth-scim` in `leptoskit`), an organization's identity provider can add its people, change them, and turn them off over [SCIM 2.0](https://www.rfc-editor.org/rfc/rfc7644), as [WorkOS's directory sync](https://workos.com/docs/directory-sync) and [Clerk's](https://clerk.com/changelog/2026-04-16-directory-sync.md) do. Someone with `sso:manage` reads `auth.organization_directory(&me, organization)` (`GET /auth/organizations/{id}/directory`) for the base URL to enter at the provider, `https://notes.example/auth/scim/{organization}/v2`, then makes its token after a [fresh sign-in](providers/readme.md#a-fresh-sign-in-for-a-dangerous-action):

```rust
let made = auth.create_directory_token(&me, organization, &request).await?;
// Shown this once: paste it into the provider as the bearer token.
println!("{}", made.token); // lkscim_…
```

`POST /auth/organizations/{id}/directory/token` does the same. Only the token's hash is kept, and making another replaces it at once. `DirectoryInfo` says the token's last characters, when the provider last called, and how many people it keeps, active or not. `DELETE /auth/organizations/{id}/directory` turns sync off: the token stops working and the directory's users are forgotten, while the accounts and memberships stay as they are.

The endpoint takes what [Okta](https://developer.okta.com/docs/guides/scim-provisioning-integration-prepare/main/) and [Entra ID](https://learn.microsoft.com/en-us/entra/identity/app-provisioning/use-scim-to-provision-users-and-groups) send. That covers discovery (`ServiceProviderConfig`, `ResourceTypes`, `Schemas`) and `Users`: listed in pages with `eq` filters joined by `and` on `userName`, `externalId`, `id`, `active` or `emails.value`, then made, read, replaced (`PUT`), patched, and deleted. Entra ID's quirks are read as it sends them: capitalised ops, `active` as the string `"False"`, dotted names in a value with no path, and `emails[type eq "work"].value`. A token may come with or without `Bearer`. Errors use SCIM's error schema, and each directory may make 1,200 requests a minute. A provider set to push groups is told they aren't synced (`501`), so turn off group provisioning. `Auth::scim` answers a `ScimRequest`, for a server on another framework.

Provisioning follows [single sign-on](#single-sign-on)'s rule: the directory vouches only for addresses at the domains the organization [proved by DNS](organizations.md#verified-domains). An active user is joined to the account that has the user's address there, confirmed, or a new account is made with it, and the account joins the organization with the default role. A user with no such address is refused with `400`, and the provider shows why. Passwords the provider sends are never kept. The account still signs in the ways the app offers, single sign-on among them.

Turning a user off, with `active: false` or by deleting it, cuts the person's access:

- An account the organization manages, one whose primary address is at its domains, is disabled, and its sessions end. It keeps its membership and role, and turning the user back on enables it. An account an operator disabled stays disabled.
- Any other account leaves the organization instead, and keeps working elsewhere. Turning the user back on has it rejoin with the default role. The organization's last owner isn't taken out this way, since an organization keeps an owner.

The drop-in [`OrganizationProfile`](organizations.md#in-the-app) sets it up on its General page, under single sign-on. In the client, `organization_directory()` reads it, `create_directory_token()` makes a token, and `remove_directory()` turns sync off.

## Setup links

An organization's owner rarely runs its identity provider. A setup link lets them hand the work to the company's IT admin, who sets up what it covers without joining the organization, as [WorkOS's Admin Portal](https://workos.com/docs/admin-portal/guide) links do. Someone with `sso:manage` makes one after a [fresh sign-in](providers/readme.md#a-fresh-sign-in-for-a-dangerous-action), naming its parts: the domains, single sign-on, directory sync, or several:

```rust
let made = auth
	.create_setup_link(
		&me,
		organization,
		&CreateSetupLink {
			email: Some("it@acme.com".into()),
			parts: SetupParts {
				sso: true,
				directory: true,
				..SetupParts::default()
			},
		},
		&request,
	)
	.await?;
// https://notes.example/setup?setup=lksetup_…, emailed to it@acme.com
println!("{}", made.link);
```

`POST /auth/organizations/{id}/setup-link` does the same, `GET` reads the link while it works, and `DELETE` ends it. The link is the app's `setup_page` with the token as its `setup` parameter. It's emailed when it names an address, and shown once either way. It works for seven days, and an organization has one at a time: a new one ends the old.

The IT admin signs in, or signs up with an emailed code, and opens it. `POST /auth/setup/lookup` (`auth.setup_invitation`) says what it asks, even signed out, and `POST /auth/setup/claim` (`auth.claim_setup_link`) opens it. Both take the token in their body, so it stays out of request logs. The first person to open it holds it, and only they may use it after. A link sent to an address needs that address confirmed on their account. They then set up what it covers through the usual routes: proving domains, but not removing them or choosing how people there join, which stay the owners'; single sign-on; and directory sync. Each change is theirs in the audit trail, behind the same fresh-sign-in checks as an owner's. The answer, `SetupAccess`, shows the organization with the `setup` role and the permissions its parts need.

Holding a link isn't a membership: `auth.memberships` never lists the IT admin, so the app's own checks of who's in the organization keep its data from them. The link ends when they say they're done (`POST /auth/organizations/{id}/setup/finish`), when an owner ends it or makes another, or when its week is up.

The drop-in [`OrganizationProfile`](organizations.md#in-the-app) makes and ends links on its General page, and [`OrganizationSetup`](organizations.md#in-the-app) is the page they open. In the client, `setup_link()` reads an organization's link, `create_setup_link()` makes one, and `revoke_setup_link()` ends it; `setup_invitation()` reads what a link asks, with `access`, the organization as the IT admin sets it up, once it's theirs, `claim_setup_link()` opens it, and `finish_setup()` ends it when they're done.
