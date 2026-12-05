---
"leptoskit_auth": minor
"leptoskit_auth_ui": patch
"leptoskit_config": minor
---

# Choose which email addresses may sign up

`[auth.addresses]` (`AuthBuilder::addresses(auth::AddressRules { … })`) narrows which addresses may be used: `allow` names the only domains, `*.` domains, or addresses allowed, `block` names ones never allowed, `block_disposable` refuses the 10,000-odd throwaway domains of the bundled disposable-email-domains list (CC0) and the domains under them, and `block_subaddresses` refuses `+tag` addresses. Everything is allowed by default.

A refused address gets `AuthError::AddressNotAllowed` (`address_not_allowed`, saying why) wherever it enters: sending it a code, an emailed sign-up, adding it to an account, and a provider's sign-up, which needs an address the provider vouched for when there's an allow list. Accounts that exist keep signing in with passkeys, providers, and passwords. The drop-in sign-in screen words a provider sign-up refused this way.
