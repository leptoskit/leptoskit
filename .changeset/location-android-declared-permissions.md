---
"leptoskit_plugin_location": patch
---

# Compile the location plugin in generated Android hosts

The manifest lookup added with foreground-only mode returned the platform's `Array<out String!>` where `Array<String>` was declared, so a generated Android host that selected the location plugin failed to compile. The lookup now copies the declared permissions into an `Array<String>`.
