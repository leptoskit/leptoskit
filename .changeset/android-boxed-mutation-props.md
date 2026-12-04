---
"leptoskit_android": patch
---

# The Android backend takes the boxed mutation props

`Mutation::Create` and `Mutation::UpdateProps` hold their props as `Box<NativeProps>`. The Android backend unwraps them where it keeps a widget's props for its event callbacks and boxes them where it builds a mutation, as every other backend does, so an Android app builds against the boxed mutations. The widget host receives exactly the same JSON as before.
