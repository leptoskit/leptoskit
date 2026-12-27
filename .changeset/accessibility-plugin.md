---
"leptoskit_plugin_accessibility": minor
---

# Announcements and accessibility settings

The new `leptoskit_plugin_accessibility` plugin has a screen reader say something that no element on the screen shows, and tells an app what the person chose for their device: a screen reader, less motion, bold text, more contrast, less transparency, and larger text. It works in iOS, Android, macOS, Windows, Linux, HarmonyOS, and browser apps, and terminal apps can read the settings.

```rust
let accessibility = Accessibility::new()?;
accessibility.announce("Link copied", Urgency::Polite).await?;

let settings = accessibility.snapshot().await?;
let autoplay = settings.reduce_motion != Some(true);
```

`watch` calls back after every change on iOS, Android, macOS, HarmonyOS, and in browsers. A setting that a platform doesn't tell apps about is `None`.
