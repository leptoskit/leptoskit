# Running the examples

Each example on [Examples](../examples.md) runs from its folder in the leptoskit repository. These are the commands, and what each one needs first.

## file_routes

Field is a complete app in the shape `leptoskit new` produces: one shared application, and runner projects for each platform. From the repository root:

```bash
cd examples/file_routes
leptoskit dev                        # the web app, rebuilding on change
leptoskit build --platform ios       # the six destinations all work
leptoskit plugin:router routes      # regenerate src/routes.rs after adding a screen
```

Its screens are files under `src/routes/`; the [file routes guide](../guide/10-file-routes.md) walks through every convention.

## gallery

```bash
cargo run -p gallery -- list                  # the screen names
cargo run -p gallery -- window dashboard      # open one in a real native window
cargo run -p gallery -- snapshot screenshots  # render every screen to PNG
```

`window` and `snapshot` draw with AppKit on macOS, GTK 4 on Linux, and Win32 controls on Windows. On macOS the snapshots are at 2x. On other platforms they say so and exit with an error.

The browser version renders the same eleven screens, with working controls. The leptoskit CLI builds and serves it, and rebuilds when a file changes:

```bash
cd examples/gallery
leptoskit dev
```

## observatory and postcard

```bash
cargo run -p observatory_example                       # open it in a macOS or Linux window
cargo run -p observatory_example -- snapshot sky.png   # render it to PNG on macOS or Linux
cargo run -p observatory_example -- summary            # print what a screen reader would read, anywhere
cargo run -p postcard_example -- summary ar            # the postcard, in Arabic
```

On macOS the window draws with AppKit and the snapshot is at 2x; on Linux both draw with GTK 4. On other platforms the window prints the summary instead, and `snapshot` exits with an error. The postcard opens in the language your `LANG` names when it has a translation, and in English otherwise. `summary` and `snapshot` take a tag, such as `pl` or `ja`, to choose one.

## scene3d

```bash
cd examples/scene3d
leptoskit dev                   # in the browser, with WebGPU or WebGL2
cargo test -p scene3d_example   # the screen, the model, and one drawn frame
```

## sketchnote

Sketchnote is a notebook page for the things that are quicker to draw than to describe. It opens on a walk written up with one sketch already in it. **Add a sketch** puts a fresh sheet where the caret is, the round buttons pick a colour, **Fine** and **Marker** pick a nib, and every stroke is one step of **Undo**.

```bash
cd examples/sketchnote
leptoskit dev                      # in the browser
cargo test -p sketchnote_example   # the screen, the page it ships, and the buttons
```

The page is one [canvist](https://github.com/canvist/canvist) editor from the `leptoskit_canvist` crate, with its `ink` feature. The editor draws itself in the browser only for now: the other platforms show the same screen around an empty view.

## Exact's examples

[Exact](https://github.com/expo/exact) publishes a set of example apps and a set of list benchmarks. The screens are in [`examples/exact`](https://github.com/leptoskit/leptoskit/tree/main/examples/exact). The game engine is not among them.

```bash
cargo run -p exact_examples -- caltrain    # the departure board, printed for a screen reader
cd examples/exact
leptoskit dev                              # the same screens in the browser
```

Add `?screen=shelf` (or any other name `cargo run -p exact_examples` prints) to open one screen. The summary command lays the tree out and prints it on macOS, Linux, and Windows. The browser shows the same screens. iOS, Android, the terminal, HarmonyOS, and the watches are not separate runners for this example. The benchmarks that follow Exact's published list workloads are `cargo run --release -p exact_bench`.

## harbor

```bash
cargo run -p harbor_example   # a short morning at the harbour, printed as a screen reader reads it
```

Its TypeScript client in `examples/harbor/clients/typescript` is generated. After changing a server function, run `leptoskit rpc generate` in `examples/harbor` to write it again.

## huddle

Huddle is a team chat with a task board, built to show every real-time piece at once: a sidebar whose private channels appear and vanish with their memberships, unread counts that agree with the messages, sending that shows at once and turns solid when the server has it, "Ada is typing…" and who's here, a board two people can rearrange at the same moment, an emailed invite that goes from _Sending…_ to _Email sent_, a reminder, a tip settled by a background job against a simulated service (with **Retry** when it fails), a bell, a summary, and an admin signing someone out everywhere.

```bash
cd examples/huddle
leptoskit dev                    # the server and the web app, at http://127.0.0.1:3000
leptoskit dev --platform macos   # the same app as native widgets, against the same server
```

Open it in two browser windows and sign in as two people with the development buttons, then type in one. The [example's readme](https://github.com/leptoskit/leptoskit/tree/main/examples/huddle) covers the iOS simulator, deploying it to Fly to try it across machines, and its load generator, which opens thousands of simulated clients and measures the time from a write committing to each client's update.

## release_lifecycle

```bash
cargo run -p leptoskit_codepush --example release_lifecycle
```

It prints each step of a release as it happens: the store build, a release staged and confirmed, a delta, a rejected release and its fallback, and a mirror to a bucket.
