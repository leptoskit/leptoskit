---
"leptoskit_auth": minor
"leptoskit_auth_ui": minor
"leptoskit_cloud": patch
---

# Send SAML sign-in requests by HTTP POST

An identity provider whose metadata offers only HTTP POST for sign-in requests, as Google Workspace's and Secureworks' do, can now be set up from its metadata, which was refused before. The browser goes to `GET /auth/sso/request`, a page on the app's own site that posts the request to the identity provider. What it posts rides in its address sealed with the server's keys, so it posts only a request the server made, to the identity provider it was made for, while the sign-in lasts. Metadata that offers HTTP redirect too is still read that way, since SAML's conformance rules require every identity provider to take it, and it needs no page.

`SamlBinding` (`redirect` or `post`) says which. `SsoConnectionInfo::sso_binding` shows it, and `SaveSsoConnection::sso_binding` sets it; left out, it follows where the SSO URL came from. Changing it forgets the last test sign-in. `sso_connections` gains `sso_binding`: generate a migration.

The single sign-on form in `OrganizationProfile`, and on the setup link's page, has a "Sign-in requests" choice under the SSO URL, and a connection that posts its requests says so. `Messages` has the words, from `sso_binding_label` to `sso_requests_posted`.
