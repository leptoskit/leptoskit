---
"leptoskit_native": minor
"leptoskit_bridge_ffi": minor
"leptoskit_android": minor
"leptoskit_platform_harmonyos": minor
"leptoskit_cli": minor
---

# Tell TalkBack about roles and states

In a generated Android app, TalkBack now hears each element's role, its place in a list, and whether it is checked, pressed, selected, expanded, required, invalid, or read-only. A person can expand and collapse a control with TalkBack's own actions. Dialogs announce themselves by name, and a named link or picture reads as one item.

Apps built on the `leptoskit_android` backend get the same. Before, that backend ignored every role, state, and live region, and swapped the expand and collapse actions.

`Status` and `Alert` announce their changes in generated apps without `aria_live`. HarmonyOS reads an element's description and value text, and a named link or picture as one item.
