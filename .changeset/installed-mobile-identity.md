---
"leptoskit_bridge_ffi": patch
"leptoskit_cli": patch
---

# Check the installed app before opening mobile updates

Generated iOS and Android hosts now compare an enabled release track with the installed package identifier, version, build number and platform. If they differ or the host cannot read the identity, the app runs its bundled guest without checking for updates or activating a staged release. Rollout checks report that the service is unavailable so the app cannot mistake an identity failure for disabled protection.
