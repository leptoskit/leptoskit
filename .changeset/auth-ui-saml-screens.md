---
"leptoskit_auth_ui": minor
"leptoskit_auth": patch
---

# Set up SAML single sign-on from the organization page

Where the server has SAML (`leptoskit_auth`'s `saml` feature), `OrganizationProfile`'s single sign-on form offers a choice of OpenID Connect or SAML. For SAML, it shows the app's entity ID and ACS URL to enter at the identity provider in place of the redirect URI. It then takes the provider's metadata, as its URL or XML, or its issuer, SSO URL, and signing certificate. A blank certificate keeps the ones saved. The connection lists each certificate's subject, SHA-256 fingerprint, and expiry, and warns when one has expired or expires within 30 days. `Messages` gains the words for these (`sso_protocol`, `sso_entity_id`, `sso_acs_url`, `sso_metadata`, `sso_certificate`, and others), with English defaults.

`SsoCertificate` gains `expired` and `expires_soon`: whether the certificate had expired, or expires within 30 days, when the server answered.
