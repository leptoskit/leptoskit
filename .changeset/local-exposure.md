---
"leptoskit_3d": minor
---

# See into the shade without losing the sky

A roof with the low sun behind it was either black, or the sky behind it white. Set `PostProcessConfig::local_exposure` to `Some(LocalExposure::natural())`, and shade is lifted while bright parts stay as they were, as a photographer does with a print. It goes by how bright the surroundings of each pixel are, so small contrasts stay and no edge gets a halo.

```rust
settings.post_process.hdr = true;
settings.post_process.local_exposure = Some(LocalExposure::natural());
```

- **`LocalExposure`** holds the settings, in stops: a `LiftCurve` of up to eight points, the most and the least that anything changes by, how much small contrasts grow, and how far surroundings reach.
- It is off by default, and needs `hdr` and `RenderTier::Modern`. It costs about 0.25 ms a frame at 2560×1440 on an M4.

`PostProcessConfig` has a new field, so code that writes it out in full needs `..PostProcessConfig::default()`. A native app needs a host built with this version before its interface sends `Op::SetPostProcess`.
