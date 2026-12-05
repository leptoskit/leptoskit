---
"leptoskit_auth_ui": minor
---

# Organization screens for verified domains and requests

`OrganizationProfile`'s General page lists the organization's verified domains for those with `domains:manage`. They add a domain and verify it with a code sent to an address there, or by adding the DNS record it shows and checking it. They choose how people there join: invitation only, join at once, or ask to join. They can also remove a domain. Its Members page lists requests to join, with Accept and Decline. `OrganizationSwitcher`'s menu suggests the organizations whose domains let the person in, with "Join" or "Request to join", and shows "Requested" until someone answers.

`Messages` gains the words for these, such as `domains_title`, `enrollment`, `domain_dns_hint`, `requests_title`, and `suggestions_title`.
