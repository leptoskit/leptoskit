---
"leptoskit": minor
"leptoskit_game": minor
---

# Look around with the mouse without running into the edge of the window

A game can hold the mouse pointer in its window and read how far the mouse moves, so a camera that follows it is never stopped by the window's edge. It works in `GameWindow` on macOS, Windows, and Linux, and in `GameCanvas` in a browser.

```rust
// When the player clicks:
world.get_or_insert_default::<Pointer>().capture();

// In a system, in any stage:
let turn = world.get::<Pointer>().unwrap().motion() * 0.002;
```

Escape and going to another window give the pointer back, and `Pointer::is_captured` says so. A browser wants a click before it lets a page hold the pointer, so `capture` waits for one. Games that do not ask for the pointer behave as before.
