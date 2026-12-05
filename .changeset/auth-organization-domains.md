---
"leptoskit_auth": minor
"leptoskit_auth_ui": patch
"leptoskit_admin": patch
"leptoskit_config": minor
"leptoskit_cloud": patch
---

# Verified domains: people at a company join its organization

An organization can claim the email domain its people use, such as `acme.com`. Someone with the new `domains:manage` permission (owners and admins) adds it with `Auth::add_organization_domain` or `POST /auth/organizations/{id}/domains`, and proves it by an address there: one already confirmed on their account, or a code `send_domain_code` emails to one (`EmailRenderer::domain_code`) and `confirm_domain` takes. Or they prove the organization controls the domain with a DNS `TXT` record (`DomainInfo::record`, `check_domain_record`), read over DNS-over-HTTPS from Cloudflare's resolver unless `[auth.organizations] dns_resolver` names another; `AuthBuilder::domain_records` (`DomainRecords`, `DnsOverHttps`) reads records another way. Public email domains, such as `gmail.com`, and throwaway ones can't be claimed.

Each proven domain's `DomainEnrollment` says what people with a confirmed address there may do: nothing more (`manual`, the default), join at once with the default role (`automatic_invitation`), or ask to join (`automatic_suggestion`), which someone with `members:manage` accepts or declines. `GET /auth/organizations/suggestions` lists what a person may join, `POST /auth/organizations/{id}/join` joins or asks (`JoinOutcome`), and `GET /auth/organizations/{id}/requests` lists the requests. Someone declined or removed isn't offered the organization again by its domains until an invitation. Several organizations may have one domain, but once one proves it by DNS only its enrollment applies, and the latest DNS proof wins. The client has a query or a change for each: `organization_domains()`, `membership_requests()`, `organization_suggestions()`, `add_domain()`, `remove_domain()`, `set_domain_enrollment()`, `send_domain_code()`, `confirm_domain()`, `check_domain_record()`, `join_organization()`, `accept_membership_request()`, and `decline_membership_request()`.

Auth tables gain `organization_domains` and `membership_requests`, with event kinds for verifying and removing a domain and asking to join: run `lk db migration create` in apps with their own migrations. LeptosKit Cloud has its migration.
