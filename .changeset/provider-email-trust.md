---
"leptoskit_auth": minor
"leptoskit_config": minor
"leptoskit_cli": patch
---

# Believe only the addresses a provider can vouch for

Each sign-in provider now has an `email_trust`, which says which of its email addresses join an account already confirmed, and can make a sign-up ask about another account that has the address:

- `"authoritative"`: only addresses the provider hosts itself and says it checked. Google vouches for Gmail addresses and Google Workspace accounts' (whose ID token carries `hd`), as [Google advises](https://developers.google.com/identity/gsi/web/guides/verify-google-id-token). Apple vouches for `icloud.com`, `me.com`, `mac.com`, and Hide My Email (`privaterelay.appleid.com`) addresses. Only Google and Apple have this, and `AuthBuilder::build` refuses it on any other provider.
- `"verified"`: any address the provider says it checked: the ID token's `email_verified`, the API's flag, or, for Microsoft, the `xms_edov` optional claim.
- `"never"`: none.

Set it with `[auth.providers.<id>] email_trust` or `Provider::email_trust(EmailTrust::…)`.

**This changes what an existing app believes.** Google and Apple now default to `"authoritative"`, and every other provider to `"never"`. Before, every provider's flag was believed except Microsoft's, Facebook's, X's, Spotify's, Reddit's, Amazon's, Notion's, and TikTok's. A provider that checked an address once, when the account was made, still says so after the mailbox has changed hands, and some let an administrator set any address, so believing them let someone claim an address before its owner signed up. To keep the old behaviour for a provider, set `email_trust = "verified"` on it, for example for your company's own sign-in.

- An address the provider doesn't vouch for stays on the connected account. The person adds it with the emailed code from `add_email`. `IdentityInfo::email_confirmed` says whether a connected account's address is already one of the account's confirmed addresses, so an app can offer to add it.
- Addresses already on accounts stay where they are.
- `leptoskit auth doctor` says which addresses each provider vouches for. It warns when `email_trust = "verified"` is set on a provider that never says whether it checked an address.
