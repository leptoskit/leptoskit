---
"leptoskit": minor
"leptoskit_game": minor
---

# Text over a game has the size you give it

The interface of a `GameWindow` drew all its text in one size, in plain strokes, eight points from the edge of its box. It now follows the size, line-height, and alignment classes, wraps to its box, and is sharp on displays of any density. A button's title is in the middle.

It is written in Skribble Noto, which has the letters of Western and Central Europe and of West African languages such as Efik, Ibibio, Igbo, and Yoruba. A game can bring a typeface of its own:

```rust
GameWindow::new(app).font(include_bytes!("../assets/Lettering.ttf"))?
```

Only builds with the `game-window` feature contain the typeface, which is 48 KB. A game in a browser has its interface in the page, and does not change.
