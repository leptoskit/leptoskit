---
"leptoskit_rpc": minor
---

# Share connection limits across Live transports

Use `Live::connection_limit` to share a semaphore across WebSocket and server-sent event sessions. Call it twice to enforce both a local limit and one shared by multiple servers. Live connections remain unlimited by default.
