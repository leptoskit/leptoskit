---
"leptoskit_cli": patch
---

# Windows apps start and resize again

A generated Windows app stopped with "RefCell already mutably borrowed" as soon as its window got a size, which is when it opens. The runner in `windows/src/main.rs` held on to the app while it mounted it.

Apps that already exist keep their own `windows/src/main.rs`. In `install_viewport`, give the call to the plugins a statement of its own:

```rust
let pumped = plugins.borrow_mut().pump(&mut host.borrow_mut());
let result = pumped
	.map_err(|error| -> Box<dyn std::error::Error> { error.into() })
	.and_then(|()| remount(&window, &host.borrow(), &mounted));
```
