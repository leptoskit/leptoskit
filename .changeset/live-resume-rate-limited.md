---
"leptoskit_rpc": patch
---

# Resumed live queries pay the rate limits too

A live connection that reconnects and resumes its queries with a `hello` frame could name any query the server knows, and the server ran each one without counting it against the caller's rate limit or checking the server's guards — so a client past its allowance, or an anonymous one, could keep starting queries for free by sending `hello` frames instead of `sub` frames. Over the control plane's `/live` WebSocket or the `/live/frames` fallback, one connection could drive far more query executions per second than the rate limits allow.

Each query a resume names is now admitted exactly as a fresh subscription is: counted against the server's rate limit (including the distributed one on LeptosKit Cloud) and checked by every guard, before it runs. A query the rate refuses answers as that query's error in the resume transition, and the queries that were admitted still resume, so a reconnecting app keeps working.
