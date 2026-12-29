---
"leptoskit": minor
"leptoskit_game": minor
"leptoskit_3d": patch
"leptoskit_native": minor
---

# A game's frame costs what moves, not what is there

A level can hold tens of thousands of still things. Before, a game worked out every one of them again in every frame: where it is, whether it changed, and how to draw it. Now it does so once, and after that a frame only finds out which of them the camera sees, and which of them cast a shadow in it. You don't have to change or mark anything.

- Moving parents still move their children, and what glides between two steps still glides. The picture is the same.
- When nothing has changed and the camera stands still, the last frame's draws are used again.
- 3D scenes with ink lines, relief print, or the soft shadow under each model are drawn as before. In those, how a model looks depends on how large it is in the view. Shadow maps are fine.

The interface over a window's game is built in every frame. Wrap what seldom changes in `Element::memo`, and it is left alone until a value it shows changes:

```rust
.hud(|world| {
	let coins = world.get::<Purse>().map_or(0, |purse| purse.coins);
	Element::memo(coins, || Text(format!("{coins} coins")).class("text-white"))
})
```

`NativeSurface::set_root_with` and `try_set_root_with` do the same for a host of your own: they take a function that builds the tree, and keep its memoized parts.

With several `DirectionalLight3d` in the world, the sun is now the one whose `Entity` compares lowest, as with cameras. Before, it could change when entities gained or lost components.

A host that skips memoized elements could lose the label of a repeated row when two siblings had the same key. The second is now built afresh, as `Element::key` says.
