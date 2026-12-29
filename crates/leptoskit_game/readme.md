# leptoskit_game

<!-- {=crateBadges|replace:"CRATE_NAME":"leptoskit_game"} -->

<p align="center">
  <a href="https://crates.io/crates/leptoskit_game"><img alt="crates.io" src="https://img.shields.io/crates/v/leptoskit_game.svg"></a>
  <a href="https://docs.rs/leptoskit_game"><img alt="docs.rs" src="https://docs.rs/leptoskit_game/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/blob/main/Cargo.toml"><img alt="MSRV" src="https://img.shields.io/badge/MSRV-1.95.0-blue.svg"></a>
  <a href="https://opensource.org/license/unlicense"><img alt="License: Unlicense" src="https://img.shields.io/badge/license-Unlicense-blue.svg"></a>
</p>

<!-- {/crateBadges} -->

<!-- {=gameSummary} -->

High-performance 3D and 2D game engine for leptoskit combining a safe-Rust Archetype ECS, modular `GameApp` schedules, physics, and `wgpu` rendering in a desktop window or a browser canvas with ordinary leptoskit builder components (`View`, `Text`, `Button`, Tailwind) as HUDs and menus over the game world.

<!-- {/gameSummary} -->

A game is a leptoskit app with a world behind the interface.

Gameplay stays Rust, and menus, HUDs, and buttons are ordinary leptoskit components (`View`, `Text`, `Button`). Nothing here is a second UI language or a second compiler.

To play a game in real time, build a `GameApp` and run it in a desktop window with `GameWindow` (the `window` feature) or in a page's `<canvas>` with `GameCanvas` (the `web` feature). The simulation keeps a fixed step, and the picture goes straight to the screen. The sample is `game/carousel`.

To run one for a number of frames without a window, implement `Game`: `setup` builds the world, and `tick` advances it. On a desktop the host commits the interface through `NativeSurface`, the same mutation plan the native backends apply, and draws the resulting boxes over a wgpu picture of the world. On the web the interface is the page's DOM.

The picture is the canvas renderer (Vulkan on Linux, Metal on Apple, Direct3D 12 on Windows). A machine with no adapter gets the same frame from a CPU painter, and the run report says which one drew it.

Apps opt in with the `game` feature on `leptoskit`, and `game-window` for the window. The crate is not part of the default build. `leptoskit game run` builds and runs a game crate; the sample is `game/lantern`.
