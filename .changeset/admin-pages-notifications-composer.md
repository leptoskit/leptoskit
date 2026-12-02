---
"leptoskit_admin_pages": minor
---

# The composer's page and operations

`Page::Composer` shows `model::notifications::Composer`: a `Draft` with its `MessageFields`, the service's `Limits`, and the `Proofs` the service measured, one `Meter` per `Provider`. A save answers `Saved`: the new revision, a conflict naming who changed the draft, or why it was refused.

`ops` adds the typed operations `ComposeNew`, `ComposeSave`, `ComposePreview`, `ComposeDuplicate` and `ComposeArchive`. With `ssr`, each runs against a `ComposePort`, the `Compose` implementation the admin's server puts in the call's context.

`SendList::compose` says whether the viewer may write, and `SendRow::source` names what a row's **Duplicate** copies. The crate now enables `leptoskit`'s `clock` feature, used to debounce saves and previews.
