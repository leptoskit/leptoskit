---
"leptoskit_plugin_dev_client": minor
---

# Connect the LeptosKit app beyond your Wi-Fi

The LeptosKit app takes the address of a computer in the same Tailscale network, by its `.ts.net` name or its `100.64.0.0/10` address, on iOS and Android. The Rust part of the `dev-client` plugin allowed these already, but the Swift and Kotlin parts still refused them.

It also takes a public address, when that is a name with `https`. A code from the internet doesn't open by itself: the app names the host, and you press **Connect** if you trust whoever sent it. `leptoskit_plugin_dev_client::public_host` tells the two kinds apart, for an app of your own with this plugin.
