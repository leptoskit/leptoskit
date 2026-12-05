---
"leptoskit_auth": patch
"leptoskit_cloud": patch
---

# Disabling an account stops its cloud API tokens

An app can now register `OnDisableAccount` with `AuthBuilder::on_disable_account`, which runs in the transaction that disables an account, so rows the schema can't see can end with it. LeptosKit Cloud registers that hook: disabling an account revokes the API tokens it minted, with an entry in the audit log.

API-token authentication and live-connection leases also refuse a token whose creator's account is disabled, so a token minted before the disable stops working even if its revocation was missed, just as the account's sessions and CLI delegation already do.
