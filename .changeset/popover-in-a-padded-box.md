---
"leptoskit_bridge_ffi": patch
"leptoskit_native": patch
---

# Menus open beside their button on phones and Macs

In a generated iOS, Android or macOS app, a `Popover` inside a container with padding or a place of its own opened too far down and to the right, by as much as the container was from the corner of the screen. That is every `Menu` and `ComboBox`, whose button and list share a container. On Android the list could end up below the screen. `Flattener::for_backend` now picks the flattener that suits how a backend shows overlays.
