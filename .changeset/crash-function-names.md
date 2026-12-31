---
"leptoskit_analytics": minor
"leptoskit_axum": patch
"leptoskit_cli": minor
"leptoskit_config": minor
---

# Crash reports name the functions of a release build

A release web build has no function names in it, so a crash report from a browser said `wasm-function[812]`. With this setting, the build writes the names to `dist/function-names`:

```toml
[bundle]
function_names = true
```

Your server sends the file to the analytics service when it starts, with `analytics.send_function_names(&site_root)`. Crash reports then name the functions, and a crash in one function is one issue in every version.

Browsers can't download the names: `leptoskit_axum::static_files` refuses the file. The client grows by about 30 bytes, which say which build it is.
