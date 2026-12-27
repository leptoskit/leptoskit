---
"leptoskit_native": minor
---

# Translate the words built into components

`Pagination`, `Sheet`, `Breadcrumb` and toasts say a few words of their own: "Previous", "Next", "Close", and names for screen readers such as "Dismiss notification". An app can now give them in its own language, once, where it starts:

```rust
provide_component_labels(move || ComponentLabels {
	previous: l10n.previous().to_owned(),
	next: l10n.next().to_owned(),
	..ComponentLabels::default()
});
```

They stay English in an app that provides none.
