---
"leptoskit_auth": patch
---

# Read Keycloak's SAML metadata

Setting up SAML single sign-on from Keycloak's metadata failed with "the identity provider wants signed sign-in requests". Keycloak's metadata says that of every realm, whether or not the app's client needs them, so metadata that asks for signed requests is now read like any other. The app still doesn't sign its requests: an identity provider that does insist on them shows its own error at the test sign-in.
