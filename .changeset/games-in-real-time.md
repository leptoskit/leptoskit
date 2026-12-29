---
"leptoskit": minor
"leptoskit_game": minor
"leptoskit_3d": minor
---

# Games run in real time, in a window and in the browser

A game built with `GameApp` can now be played. `GameWindow` runs it in a desktop window on macOS, Windows, and Linux, and `GameCanvas` runs it in a page's `<canvas>` with WebGPU, or with WebGL2 where the browser has none. The picture goes straight to the screen, so the CPU no longer waits for each frame and copies it back.

```rust
GameWindow::new(app)
	.title("Lighthouse")
	.hud(|world| Text(score(world)).class("text-white"))
	.run()?;
```

Turn on the new `game-window` feature for the window, or `game` with `web` for the browser. The interface over the game is ordinary leptoskit components: the page's DOM on the web, and drawn over the picture in a window.

- The simulation runs at a fixed step, and what it moves is drawn smoothly between steps at any refresh rate.
- The game pauses while it is hidden, follows the size and pixel density of its window or canvas, and carries on after losing the GPU.
- Entities stay in the 3D scene between frames, and only changes are sent. A character's clip plays on instead of starting again on every frame: add `Animation3d(Play::new("walk"))` to an entity.
- `RenderStats` in the world says what each frame cost on the CPU and the GPU, and what it drew.
- `Render3dSettings::resolution` draws the 3D picture with fewer pixels than the screen has, and can change while the game runs. If you build `Render3dSettings` without `..Render3dSettings::default()`, add the field.

Three faults in 3D scenes are fixed. Chrome's WebGPU rejected the mesh shader, so a scene drew no models there. GPU frame times could be far too low on Apple GPUs. Multisampled targets no longer take memory of their own on GPUs that can keep them in tile memory.
