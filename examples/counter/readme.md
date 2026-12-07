# counter

The whole leptoskit stack in one binary: a component tree, Yoga layout, mutation diffing, headless event dispatch, and signed code push.

- **The interface** (`src/main.rs`): a column with a count and an increment button built with `View().class(…).child(Text(…))`.
- **The renderer**: a headless `NativeSurface` lays the tree out with Yoga, diffs each rebuild into native mutations, and dispatches a press to the button the way a platform shell does.
- **Code push**: the example packs a bundle into a signed release, just as an app ships an update over the air.

```bash
cargo run -p counter_example
```

See the [linting guide](https://leptoskit.dev/docs/guide/23-linting.html) for the rules and the [Builder UI reference](https://leptoskit.dev/docs/reference/view.html) for composing element trees.
