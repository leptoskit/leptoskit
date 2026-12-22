---
"leptoskit_bridge_ffi": minor
"leptoskit_cli": patch
---

# Install iOS and Android updates at the next cold start

When `codepush.json` carries a release `track` object, the generated iOS and Android hosts drop the update bar. Each launch picks one release and keeps it for the whole process, so rotating, reopening a scene, or resuming from the background never swaps the running code or loses what the user typed. After the first confirmed screen, the host checks once in the background and stores any newer release. It installs at the next cold start, as a trial that rolls back if its first screen fails.

While a release waits, a small dismissible card says it installs the next time the app opens. It follows the system's colours and text size, never takes focus, and offers no restart. Configurations without a `track` keep the update bar unchanged.
