---
"leptoskit_auth": minor
"leptoskit_auth_ui": minor
---

# Ask why before signing in as someone

`operator_impersonate()` takes an `Impersonation`: the routes, the account, and a `reason`. When there's a reason, it goes as `{"reason": …}`, for routes that keep it, such as LeptosKit Cloud's. Cloud records it in its audit log and the account's activity, and needs one in production. An app's own operator routes take none, so the screens send none unless asked to.

The `User` operator screen gains `ask_why(AskWhy)`. With `AskWhy::Required`, "Sign in as them" asks why and waits for an answer. With `AskWhy::Optional`, it asks and goes on without one. `Messages` has the words: `operator_impersonate_reason` and `operator_impersonate_reason_hint`.
