---
"leptoskit_plugin_health": minor
---

# Read Huawei health data through Health Service Kit

The HarmonyOS side of the health plugin now calls Huawei's documented `healthStore`: it loads the kit from Huawei's SDK, initialises it, asks for the exact permissions, and reads in the stretches of 31 days Huawei allows. Phones also answer change tokens. It needs an application Huawei has approved and a `client_id` in the entry module's `module.json5`. It has been tested against a stand-in for the store, not on a device.
