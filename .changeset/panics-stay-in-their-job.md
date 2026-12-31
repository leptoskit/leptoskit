---
"leptoskit_axum": patch
"leptoskit_rpc": patch
---

# A panic no longer stops a job worker or a connection

A background job that panicked ended the worker that ran it, for good. With the default four workers, four such jobs stopped all background work until the server restarted, and the jobs themselves said "running" forever. Now a job that panics fails like any other: it is retried, runs its `on_failure` when it gives up, and its worker takes the next job. A panic in an `on_failure` no longer stops a worker either, and is tried again.

A route that panicked closed the connection without an answer, which a proxy turned into a 502. `serve`, `serve_router`, `serve_listener`, and the variants that take a `GracefulShutdown` now answer `500 Internal Server Error`, and the connection stays open. Performance monitoring counts it as an error.

A panic's message can quote the data being handled, so neither the job's error nor the response repeats it. It is in the server's log, as before.
