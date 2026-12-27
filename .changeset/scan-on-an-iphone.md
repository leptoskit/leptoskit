---
"leptoskit_plugin_dev_client": minor
---

# Scan the code from your computer on an iPhone

The LeptosKit app on an iPhone reads the QR code that `lk dev` and `lk review --phone` print. Before, only Android had a scanner, and on an iPhone you had to paste the address.

An iOS app with the `dev-client` plugin now needs a reason for the camera in its `Info.plist`. A build without one stops and says so:

```xml
<key>NSCameraUsageDescription</key>
<string>The camera reads the code that opens an app from your computer.</string>
```
