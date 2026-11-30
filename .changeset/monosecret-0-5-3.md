---
"release": patch
---

# MonoSecret 0.5.3

`leptoskit` builds against the `monosecret` 0.5.3 client, and the Cloud release tooling installs the matching CLI release. `setup/scripts/install_cloud_release_tools.sh` now pins `monosecret-x86_64-unknown-linux-gnu-v0.5.3.tar.gz` by SHA-256, and the operator guide and local fixture name the same exact pin. The release wrapper still accepts MonoSecret 0.5.0 or newer, so an existing operator installation keeps working until it is upgraded.
