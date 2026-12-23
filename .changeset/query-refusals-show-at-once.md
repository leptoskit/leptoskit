---
"leptoskit_query": minor
"leptoskit_rpc": minor
---

# Show a refused query's answer at once

A query that your own server answers with an error, such as "not found" or "you may not see this", now shows it straight away, as the guide says. The browser used to ask three more times over seven seconds first, with the page still loading. A lost connection is still tried again, and so is a gateway's error page.

`QueryScope::with_final_errors` does the same for your own scopes: name the errors that asking again won't change. `Retry::decide` still has the last word where you use it.
