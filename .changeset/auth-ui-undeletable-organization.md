---
"leptoskit_auth_ui": minor
---

# Apps can keep an organization from being deleted

`OrganizationProfile::undeletable(why)` keeps the drop-in organization page from offering to delete the organization. Its owner reads `why` where the button would be, such as for an organization that goes with its owner's account.
