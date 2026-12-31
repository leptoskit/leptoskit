---
"leptoskit_3d": minor
---

# The picture adjusts to the dark, as eyes do

With one exposure for a whole game, a hut was black inside, or the beach outside it was white. Set `PostProcessConfig::adaptation` to `Some(Adaptation::natural())`, and the picture opens up under a roof within a second and a half, and closes again outside within half of one.

```rust
settings.post_process.adaptation = Some(Adaptation::natural());
```

- The exposure that you set stays where it starts from. While the middle of the picture is within `Adaptation::band`, no pixel changes, so an open view keeps its sky.
- `Adaptation::limits` are the most stops it closes and opens by, and `Adaptation::point` is a place that counts as much as the middle, such as the face of the person who is speaking.
- The sun, a lamp, and people who walk by hardly count. After a jump of the camera, the first picture is right already. `Renderer::cut` tells it of a jump that is too short to notice.
- It is off by default, works with WebGL2 too, and costs 0.09 ms a frame at 2560×1440 on an M4.

It takes the place of `PostProcessConfig::auto_exposure`, which still works and does nothing while `adaptation` is set. `PostProcessConfig` has a new field, so code that writes it out in full needs `..PostProcessConfig::default()`. A native app needs a host built with this version before its interface sends `Op::SetPostProcess`.
