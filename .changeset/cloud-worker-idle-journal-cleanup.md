---
"leptoskit_cloud_worker": patch
---

# Keep concurrent release jobs running through journal cleanup

The cluster worker now removes its empty job journal directory only when no assignments are active. Finishing one job can no longer remove the directory while another job is syncing its marker removal.
