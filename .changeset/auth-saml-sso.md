---
"leptoskit_auth": minor
"leptoskit": minor
"leptoskit_auth_ui": patch
"leptoskit_cloud": patch
---

# Organizations sign their people in over SAML too

With `leptoskit_auth`'s new `saml` feature (`auth-saml` in `leptoskit`), an organization's single sign-on can speak SAML 2.0 as well as OpenID Connect. `SaveSsoConnection` has a `protocol` (`SsoProtocol::Oidc` or `SsoProtocol::Saml`). A SAML connection takes the identity provider's `metadata`, as its XML or the `https` URL it's published at, or its entity ID (`issuer`), `sso_url`, and signing `certificates` as PEM. Saving reads each certificate, and `SsoConnectionInfo` lists them (`SsoCertificate`: subject, SHA-256 fingerprint, and expiry). `OrganizationSso::saml` (`SamlServiceProvider`) gives what to type in at the provider: the app's entity ID, `/auth/sso/{organization}/metadata`, which serves the app's SAML metadata, and its ACS URL, the `/auth/callback/sso-{organization}` an OpenID Connect provider returns to. Switching protocols forgets the old identities, as a new issuer does.

The sign-in request goes by HTTP redirect. The signed response is posted back and checked strictly, in Rust, with no C library. It must answer this browser's request, once, and be sent to the ACS URL. It must be meant for the app's entity ID, come from the provider's, and be in force now. It must hold exactly one assertion, signed, or inside a signed response, by a key in the saved certificates. The person is read from that assertion only. With `trust_idp_mfa`, an authentication context of REFEDS MFA or Microsoft's `multipleauthn` counts as the second step, and sign-in gates see it as `amr: ["mfa"]`. Encrypted assertions, transient name IDs, and native apps aren't supported yet.

`SsoConnectionInfo::client_id` is now an `Option`: SAML connections have none. `auth.sso_connections` gains `protocol`, `sso_url`, and `certificates`, and its `client_id` may be empty: apps that export the auth tables need a migration (`lk db migration create`).
