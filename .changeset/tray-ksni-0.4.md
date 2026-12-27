---
"leptoskit_plugin_tray": patch
---

# Upgrade the Linux tray backend to ksni 0.4

The Linux tray now uses `ksni` 0.4 on zbus 6, clearing RUSTSEC-2026-0724. Tray behavior is unchanged; click and menu callbacks ignore the activation token the backend now supplies.
