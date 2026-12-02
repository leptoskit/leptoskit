---
"leptoskit_cloud_app": patch
---

# Add the LeptosKit mark as the Cloud console favicon

The console's pages had an empty tab icon (`href="data:,"`). Every page now links the three-shape mark as an `image/svg+xml` favicon, served from `/_leptoskit/favicon.svg`, so the tab shows the brand even before any client build is installed.
