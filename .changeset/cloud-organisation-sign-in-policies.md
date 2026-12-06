---
"leptoskit_cloud": patch
"leptoskit_cloud_app": patch
---

# Hold Cloud's own checks to an organisation's policy

When an organisation asks its members to sign in through its single sign-on, with a second step, or again every few hours, Cloud's own operations on that organisation now ask for it too. A browser session that doesn't meet the policy gets `organization_policy` with what it asks, as the drop-in pages do. API tokens and the command line are held to the organisation's roles, not to its sign-in policy.

Setup links for an organisation's IT admin now come in Cloud's own email, with the organisation, what the link sets up, who asked and how long it works. The sign-in sheet drops "Email me a code instead" when the organisation asks for its single sign-on. The console's drop-in organisation pages say "organisation" throughout.
