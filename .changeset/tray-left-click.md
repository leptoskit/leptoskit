---
"leptoskit_plugin_tray": minor
---

# Keep a tray icon's menu for the right click

`TrayHost::set_menu_on_left_click(id, false)` opens the menu on a right click only, so a left click can show something else, such as a panel. Left clicks still arrive as events. On Linux the desktop already works that way.
