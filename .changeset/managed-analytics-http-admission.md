---
"leptoskit_analytics": patch
---

# Limit concurrent HTTP requests to managed analytics collectors

Managed collectors now ask clients to retry when a collector or its host process is busy. Crash reports keep their own capacity even during large batch or function-name uploads. Request bodies have 30 seconds to arrive once reading starts. Self-hosted collectors are unchanged.
