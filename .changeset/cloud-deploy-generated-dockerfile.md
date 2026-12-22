---
"leptoskit_cli": minor
---

# Deploy whole apps without a Dockerfile

`lk deploy` now generates a Dockerfile for an app that has none and sends it with the source, so the hosted build includes the browser bundle and the app's services. Before, such an app was built as its server alone. Nothing is written to your project, and a Dockerfile of your own is still used as it is. If one can't be generated, `lk deploy` says why.
