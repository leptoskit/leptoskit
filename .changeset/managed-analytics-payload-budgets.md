---
"leptoskit_analytics": patch
---

# Bound queued and live events across Cloud collectors

Managed collectors in one process share 64 MiB for queued and in-flight event batches and 32 MiB for live event history. Each collector can use up to 4 MiB for each purpose, with smaller configured queue limits respected. A full queue asks clients to retry. A full live tail can omit events from the stream without affecting stored events.
