---
"leptoskit_cloud_platform": patch
---

# The database pooler follows its server's certificate

When the certificate of a LeptosKit Cloud cluster's Postgres server got the pooler's name, PgBouncer kept answering with the old one for up to ten hours. Apps that check the name were refused until then. `leptoskit-cloud-platform up` and `update` now wait for the new certificate and have the pooler load it, without a restart.
