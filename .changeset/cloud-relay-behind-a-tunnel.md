---
"leptoskit_cloud_platform": patch
---

# Let the review relay answer behind a tunnel

A cloud whose edge is a Cloudflare tunnel answered every request for `relay.<apps domain>` and for a shared review with 404, because its route only took requests that came in over TLS. It takes the ones from the tunnel now.
