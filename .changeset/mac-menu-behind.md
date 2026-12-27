---
"leptoskit_appkit": patch
"leptoskit_bridge_ffi": patch
---

# Open context menus in Mac windows behind another

Up to macOS 26, a right click on a widget with `on_context_menu` did nothing while its window didn't have the keyboard, such as when another app was in front. Other apps open their menus there, and LeptosKit apps do now.
