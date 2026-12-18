---
"leptoskit_cloud": minor
---

# Add generated app assets to source archives

`archive::pack_with_app_assets` adds explicit in-memory, non-executable files relative to an app directory to a deterministic source archive without reading them from disk. Generated paths follow the archive's path, secret, ignore, always-excluded, collision, and size rules, and the legacy pack functions produce unchanged archives.
