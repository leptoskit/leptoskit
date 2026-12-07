---
leptoskit_rpc: patch
---

# Compile Deflate only where an RPC call goes over HTTP

`Transport::WIRE_DEFLATE` and `ClientConfig::wire_deflate` now sit behind a new `deflate` feature, which `web`, `guest`, and `services` turn on, so browser apps, native guests, and servers keep them. `client` on its own sends nothing over HTTP, so it no longer compiles `flate2`: analytics' `ops` feature, which the admin and an app's server read through, stays free of the service's compression library again.
