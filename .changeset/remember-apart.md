---
"leptoskit_auth_ui": patch
"leptoskit_native": minor
---

# Keep what a long-lived state remembers

The ready-made account, sign-in and organization pages could stop an app in the browser the second time they were drawn. Such a page makes its state the first time it's shown, and the screen being built then let go of the state's focus requests, because its next build didn't ask for them. The pages now keep them.

`leptoskit::remember::apart` does the same for a state of your own that a screen makes once and keeps:

```rust
let form = app.with(|| apart(Form::new));
```

What `Form::new` remembers, such as a `FocusRequest`, then lives as long as the owner `app`, not as long as the screen asks for it.
