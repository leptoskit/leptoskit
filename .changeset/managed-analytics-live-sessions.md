---
"leptoskit_analytics": patch
---

# Limit live sessions in managed analytics

Managed collectors now allow up to four concurrent dashboard sessions per collector and 32 per process across WebSockets and server-sent events. Additional connections receive HTTP 429 with a one-second retry delay. Existing sessions can still send frames. Self-hosted collectors are unchanged.
