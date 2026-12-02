---
"leptoskit_admin_pages": minor
---

# Pages for the send list, results, and audiences

`Page::NotificationResults` and `Page::Audiences` join `Page::Notifications`, with `Section::Audiences` for the new rail entry. `model::notifications` describes them: `State<T>` (not configured, unreachable, missing, or connected), the send list's `SendList`, `Tab`, `TabLink` and `SendRow`, a send's `Results` and `Ledger`, and the audiences' `Catalogue` and its listings.

`Notifications::state` is now a `State<SendList>`, which holds the figures and the tab shown under them, and `Notifications` is `PartialEq` but no longer `Eq`.
