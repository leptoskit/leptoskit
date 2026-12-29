---
"leptoskit_3d": minor
---

# Things in the shade stand on the ground

A basket in the shade seemed to float, since the ground beneath it was as bright as the ground around it. Set `PostProcessConfig::contact_shadows` to `Some(ContactShadows::natural())`, and what is close to a surface keeps the sky's light from it: under feet, inside a hem, between folds of cloth.

```rust
settings.post_process.hdr = true;
settings.post_process.anti_aliasing = AntiAliasing::OverTime;
settings.post_process.contact_shadows = Some(ContactShadows::natural());
```

- **`ContactShadows::sky`** is how close something has to be, half a metre in `natural()`.
- **`ContactShadows::sun`** is how far each surface looks toward the sun, 20 cm in `natural()`. It finds the shadows of things that are too small for a shadow map, such as a wood shaving.
- It is off by default, and needs `AntiAliasing::OverTime`, a camera with perspective, and `Shading::Pbr`. It costs 0.6 to 0.8 ms a frame at 2560×1440 on an M4. A scene in which many leaves hide others takes less time than before.

`PostProcessConfig` has a new field, so code that writes it out in full needs `..PostProcessConfig::default()`. A native app needs a host built with this version before its interface sends `Op::SetPostProcess`.
