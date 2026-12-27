---
"leptoskit_db": patch
---

# Keep writes after an abandoned transaction

A request that was given up just as its transaction started, such as when a client disconnected, could hand its Postgres connection back to the pool still inside that transaction. A later write outside a transaction on that connection reported success but wasn't committed, and could be lost. The connection is now closed instead. An in-memory SQLite database no longer loses its tables the same way.
