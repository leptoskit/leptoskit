---
"leptoskit_auth": minor
"leptoskit_auth_ui": minor
---

# The organization page sets up directory sync

`OrganizationProfile`'s General page has a Directory sync section, under single sign-on, for someone with `sso:manage` where the server has `scim`. It shows the SCIM base URL to enter at the identity provider and makes the token after a fresh sign-in. The token is shown once, until they say they've copied it. The section lists the token's last characters, when the provider last synced, and how many people it keeps, active or not. It makes a new token or turns sync off once they confirm. On a server without `scim` the section isn't there.

The client has `organization_directory()`, `create_directory_token()`, and `remove_directory()`, with `Api::organization_directory` for a custom client. While the server renders, a server without `scim` answers `not_found`, as its routes do. `Messages` has the section's words, from `directory_title` to `directory_turned_off`.
