---
"leptoskit_cloud_worker": patch
---

# Wait for a database role's old sessions to end when its password changes

When the worker gives a tenant's database role a new password, it ends the sessions opened with the old one. It now waits up to five seconds for each to exit, as it already did for a database's sessions before a restore. Before, it only signalled them, so a session could still be open after the step reported them ended.
