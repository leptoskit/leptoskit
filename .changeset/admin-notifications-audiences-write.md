---
"leptoskit_admin": minor
"leptoskit_admin_pages": minor
---

# Write a notification from a row of Audiences

Every topic and attribute value on **Messaging → Audiences** offers **Write a notification to this** to who may write: it starts a draft already addressed to that topic, or to the people who hold that value. `compose_new` takes an optional `audience`, which the admin's server checks with `check_target` before anything is made.
