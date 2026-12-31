---
"leptoskit_rpc": patch
---

# Reconnecting live queries never miss an update

A live query that reconnected at the moment another write landed could miss that write, and keep showing the old result until the next change to the same rows. The server had read the new result, saw nothing to report yet, and then took it for something the client already had.

The server now checks what has been committed since before it assumes a reconnecting client is up to date, and sends the whole result when it can't be sure. A client that missed nothing still gets the next change as a small patch.
