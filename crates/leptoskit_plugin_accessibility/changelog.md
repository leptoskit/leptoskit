# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.3](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.3) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_plugin_accessibility` was updated to 0.5.3 as part of group `release`.**

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-26)

### Features

#### Announcements and accessibility settings

_Owner:_ Ifiok Jr. · _Introduced in:_ [f5401f0](https://github.com/leptoskit/leptoskit/commit/f5401f00a03c53dba0c183c67eaec8e017c0a15f)

The new `leptoskit_plugin_accessibility` plugin has a screen reader say something that no element on the screen shows, and tells an app what the person chose for their device: a screen reader, less motion, bold text, more contrast, less transparency, and larger text. It works in iOS, Android, macOS, Windows, Linux, HarmonyOS, and browser apps, and terminal apps can read the settings.

```rust
let accessibility = Accessibility::new()?;
accessibility.announce("Link copied", Urgency::Polite).await?;

let settings = accessibility.snapshot().await?;
let autoplay = settings.reduce_motion != Some(true);
```

`watch` calls back after every change on iOS, Android, macOS, HarmonyOS, and in browsers. A setting that a platform doesn't tell apps about is `None`.
