---
"leptoskit_rpc": minor
---

# Roll out HTTP protocol upgrades for older clients

Use `Server::protocol_support` to advertise a supported range and warn older clients before retiring a generation. Existing `ClientConfig` literals and `client::configure(config)` calls keep working on headerless v1. Once every server supports the new generation, opt in with `client::configure_http_protocol(config, 2)?`.
