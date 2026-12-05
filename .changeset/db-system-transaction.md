---
"leptoskit_db": minor
---

# A request's transaction can act as the system

`Tx::system(reason)` returns a `SystemTx`, which reads and writes in the same transaction while bypassing policies, as `Db::system` does for the pool. It's for the part of a request's work that its own checks allow but the request's rules wouldn't, such as keeping another pack's rows in step: that part commits or rolls back with the rest, and the audit log records the reason with the request's actor. Under row-level security, where Postgres filters the transaction as the request, it refuses.
