---
"leptoskit_native": patch
---

# A focus request keeps its call site's handle

`FocusRequest::new` now remembers its handle by the caller's own location, so each call site keeps its own request whatever order a screen builds them in. Before, a branch appearing above a control could hand that control another control's request, and focus landed in the wrong place.
