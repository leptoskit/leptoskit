---
"leptoskit_analytics": patch
---

# Limit live frame uploads in managed analytics

Managed collectors now handle up to two concurrent frame uploads to server-sent event sessions per collector and eight per process. Extra uploads receive HTTP 429 with a one-second retry delay, and each upload has 30 seconds to arrive. These slots are separate from live sessions and other requests. Self-hosted collectors are unchanged.
