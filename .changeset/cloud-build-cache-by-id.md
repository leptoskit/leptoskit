---
"leptoskit_cloud": minor
"leptoskit_cloud_worker": patch
"leptoskit_cli": patch
---

# Name build caches and collections by organisation ID

A build worker's caches are now named by the organisation's and project's IDs instead of their slugs: the folder that holds Cargo, sccache and BuildKit state (`tenants/org_<id>/project_<id>`), the remote S3 cache, and the fallback Dockerfile's cache mounts. A slug can be given up and taken by another organisation, and a cache named by it would have handed the new holder the last one's compiled output and private checkouts. `claim` sends the IDs with every build and publish as `tenant`, read from the job's row, so a build queued before a slug changed is named the same as one queued after. A job from a control plane that sends no IDs is still named by its slugs, apart from any ID's.

The upgrade costs each project one cold build on each worker; the caches named by slugs expire as any unused cache does, after 7 idle days by default.

Solana collection is now settled against the organisation ID a quote names. `reserve_solana_collection` and `record_solana_collection` take `organization_id` in place of the `organization` slug, and `lk cloud operator solana collect` sends it, so a slug that changes hands between quoting and recording never moves a payment to another organisation.
