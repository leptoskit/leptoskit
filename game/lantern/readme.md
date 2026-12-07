# lantern

A minimal `leptoskit_game` example: a drifting 3D lantern simulated in Rust with a leptoskit builder HUD overlay drawn over the wgpu scene.

## What it shows

- Gameplay in a `leptoskit::game::Game` implementation (`setup` and fixed-step `tick`) with deterministic headless simulation tests (`Sim::<Lantern>`).
- A leptoskit builder HUD (`hud`) that reads published game values (`world.number("x")`) and posts actions back into the simulation (`post("restart")`).

## Run it

```bash
cargo run -p lantern
cargo test -p lantern
```

Or launch it through the CLI with `leptoskit game`.
