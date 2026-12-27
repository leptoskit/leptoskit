---
"leptoskit_rpc": patch
---

# Reconnect new live clients when the server drains

WebSocket and server-sent event clients now receive the reconnect request even when the server starts draining immediately after welcoming them.
