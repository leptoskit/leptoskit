# carousel

Five hundred shapes and one dancer: the worked example for running `leptoskit_game` in real time, in a desktop window and in a browser.

Four rings of shapes turn around a skinned character on a stand, and four rows behind them stand still. The sun casts shadows. The panel in the corner is leptoskit components, and says what each frame costs. **Turn back** sends the rings the other way.

## Run it

```bash
cargo run --release -p carousel   # a window: macOS, Windows, Linux
cargo test -p carousel            # without one

cd game/carousel
leptoskit dev --platform web      # the browser: WebGPU, or WebGL2 where there is none
```

Add `?backend=webgl` to the page's address to draw with WebGL2 in a browser that has WebGPU too.

## Measure it

```bash
cargo run --release -p carousel -- --measure 600
```

This times 600 frames after 120 to warm up, prints the median and the 95th percentile, and closes. In the browser, `?measure=600` prints the same table to the console. `cpu` and `gpu` are what a frame costs. `interval` is the time between frames, and the display sets it whenever the game keeps up. Keep the window in view: a covered game is paused, so it is not measured.

## Where things are

- [`src/lib.rs`](src/lib.rs): the game and its interface. The window and the page run them unchanged.
- [`src/main.rs`](src/main.rs): the window.
- [`src/web.rs`](src/web.rs): the page.
- [`src/meter.rs`](src/meter.rs): reading `RenderStats`.
