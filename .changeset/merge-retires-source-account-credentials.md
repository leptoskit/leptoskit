---
"leptoskit_auth": patch
"leptoskit_cloud": patch
---

# Merging an account away retires its cloud credentials

An app's `OnMerge` now runs when a merge moves only the login, not just when it brings the account's data, so an app whose rows the schema can't see can resolve them in the merge's transaction. LeptosKit Cloud registers that hook: merging an account revokes the API tokens it minted and the invitations it had pending, moves its memberships and their roles to the surviving account (whose own role stands when it's the stronger one), carries its personal organisation on as a team's, and moves its operator, cloud grant, and waitlist rows to the survivor.

API-token authentication also stops answering for a token whose creator's account is gone, so no credential outlives the account that minted it even if older rows were left behind by an earlier merge.
