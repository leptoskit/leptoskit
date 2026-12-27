---
"leptoskit_native": patch
"leptoskit_uikit": patch
---

# Say "Loading" in the app's language

Screen readers call an `ActivityIndicator` without a label, and a `LinearProgressIndicator` without a fraction, by the `loading` word an app gives with `provide_component_labels`. They said the English "Loading" in every language. In apps that host `leptoskit_uikit`, a progress bar keeps the `aria_value_text` its app gives it.
