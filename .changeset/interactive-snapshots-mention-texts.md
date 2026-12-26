---
"leptoskit_cli": patch
"leptoskit_testing": patch
---

# An interactive snapshot says that there are texts

`lk device snapshot --interactive` prints only what can be acted on. It now ends with a line that says so when there are texts as well, and its hash changes when one of them does. Before, a page that answered a tap with a text looked unchanged, and an agent tapped a second time.
