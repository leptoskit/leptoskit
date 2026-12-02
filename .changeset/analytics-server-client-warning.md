---
"leptoskit_analytics": patch
---

# The server client builds without a warning

An app's server that turned on `server-client` without `derive` got a warning that a field of the client was never read. That field is only for typed events, so it now exists only with `derive`.
