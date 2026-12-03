---
"leptoskit_plugin_single_instance": patch
---

# Release the instance lock when its guard drops

Dropping an `InstanceGuard` now unlocks the identity before closing its descriptor. On macOS and Linux a lock belongs to the open file description, and a child forked by a concurrent subprocess spawn briefly inherits that description. Closing the guard's descriptor alone left the identity locked until the child exec'd, so a relaunch in that window believed another instance was running and exited as a second launch.
