---
leptoskit_plugin_http: patch
---

# The HTTP plugin always applies its own limits

The plugin decodes compressed responses itself, within `max_body_bytes` and a limit on the compressed bytes. In an app where another crate turned on `reqwest`'s own decoding, such as one with `leptoskit_rpc`'s service client, that decoding came first: the limit on the compressed bytes was skipped, and a response to a request with its own `Accept-Encoding` came back decoded. The plugin now turns `reqwest`'s decoding off.
