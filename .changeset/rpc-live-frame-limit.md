---
"leptoskit_rpc": minor
---

# Limit concurrent Live frame uploads

Use `Live::frame_limit` to bound how many `POST /live/frames` requests a server handles at once, separately from open sessions. Call it twice to enforce both a local limit and one shared by multiple servers. Extra requests get HTTP 429 with `Retry-After: 1` before their body is read, and a limited body has 30 seconds to arrive. Frame uploads remain unlimited by default.
