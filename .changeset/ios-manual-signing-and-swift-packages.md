---
"leptoskit_cli": patch
---

# Sign an iPhone release by hand with Swift packages

`leptoskit build --release --platform ios` with manual signing failed when a plugin's Swift package carried resources, as RevenueCat's does:

```text
error: RevenueCat_RevenueCat does not support provisioning profiles, but provisioning profile Notes App Store has been manually specified.
```

The team, identity and profile went to every target in the build. Now only the app's own target gets them. Automatic signing works as before, and an app whose plugins use CocoaPods still needs it.
