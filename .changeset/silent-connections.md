---
"leptoskit_axum": patch
---

# Close connections that never ask for anything

A LeptosKit server now closes a connection that hasn't sent the headers of its first request within 30 seconds. The limit only worked for a request that had begun over HTTP/1. A client that connected and sent nothing, or that opened an HTTP/2 connection and never made a request, stayed connected for as long as it liked, and each one kept a socket and a file descriptor of the server. Such an HTTP/2 connection could also keep a server without a grace period from ever stopping.

Slow answers, uploads, WebSockets, and event streams aren't cut off, and an HTTP/2 connection can still be idle after its first request.
