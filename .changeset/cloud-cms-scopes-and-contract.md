---
"leptoskit_cloud": minor
---

# Add CMS token scopes, hosted CMS contract, and RBAC

Add `Permission::{CmsRead, CmsDraft, CmsPublish, CmsManage}`, least-privilege API token scopes (`cms_read`, `cms_draft`, `cms_publish`), `HostedService::Cms`, and `leptoskit_cloud::cms` (`EditorialRole::{Editor, Author}`, spend-cap write-pause quotas, `_leptoskit-zone.<apex>` subdomain verification, and pinned `Source::Template` resolution). Also authorize `publish_native_release` callers before validating the release manifest payload.
