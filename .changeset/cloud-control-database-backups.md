---
"leptoskit_cloud_platform": patch
---

# Back up the control plane's own database every day

`Cluster/control`, which holds a cloud's accounts, projects and deployments, archived its write-ahead log but never had a full backup, so it couldn't be restored from what was archived. It has a `ScheduledBackup` now, at 02:30 every day. Every database also gets its first full backup as soon as its schedule is there, where it had to wait for the first night.
