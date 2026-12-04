---
"leptoskit_auth_ui": minor
"leptoskit": minor
---

# Add the drop-in UserButton

`UserButton` is the signed-in person's picture, or their initials, like Clerk's `<UserButton />`. Pressing it opens a menu with their name and primary address, "Manage account", the app's own entries (`item` and `link`), and "Sign out". "Manage account" opens the `Account` page in a dialog, or runs the app's `manage_account`, such as going to a settings route. The app gives the person's name and picture with `name` and `picture`, and `show_name` shows the name beside the picture. The button shows nothing while no one is signed in, and the menu and dialog close when the person is signed out some other way.

New `Element` parts restyle the menu's top (`MenuHeader`, `MenuTitle`, `MenuDetail`) and the dialog (`Dialog`, `DialogClose`). New `Messages`: `account_menu`, `manage_account`, `close`.
