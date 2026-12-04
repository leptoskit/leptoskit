---
"leptoskit_cloud": minor
"leptoskit_cloud_app": minor
---

# Cloud's devices show where they are

`LEPTOSKIT_CLOUD_LOCATION_HEADERS` tells the control plane which headers the edge in front of it says a request's city and country in: `cloudflare`, `vercel`, `cloudfront`, or two headers' names such as `x-geo-city,x-geo-country`. The account page's devices then show a place beside their address. `ControlConfig` gains `location_headers`, which `leptoskit_auth`'s `AuthBuilder::locate` reads. Set it only behind an edge that always sets those headers.
