---
"leptoskit_cloud_platform": minor
"leptoskit_cloud_runtime": minor
"leptoskit_cloud_worker": minor
---

# Let apps on LeptosKit Cloud check their Postgres server

An app that uses `leptoskit_db` now connects to the managed Postgres of a LeptosKit Cloud cluster. It checks the server's certificate, which CloudNativePG signs with an authority of the cluster's own. Nothing told the app of that authority, so it stopped at startup with `InvalidCertificate(UnknownIssuer)`.

Every process that is given `DATABASE_URL` now finds the authority's certificates in `/etc/leptoskit/postgres-ca/ca.crt`, and the variable `PGSSLROOTCERT` names that file. `leptoskit_db` and libpq read it by themselves. A process that sets `PGSSLROOTCERT` itself keeps its own.

CloudNativePG renews the authority about a week before its 90 days are over. For a dedicated database, running apps get the new file by themselves. For the shared one, operators bring it in: `leptoskit-cloud-platform update` copies it to the cluster's worker, which gives it to running apps without a deployment. A cluster that isn't updated in that week needs `Secret/cluster-worker-postgres-ca` copied from `Secret/shared-ca` again. Otherwise clients that check the authority's own dates, such as libpq, refuse to connect once the old one ends.

The certificate of a server behind a pooler is now good for the pooler's name too. Operators apply the platform's addons once to add it. CloudNativePG issues the new certificate without a restart.
