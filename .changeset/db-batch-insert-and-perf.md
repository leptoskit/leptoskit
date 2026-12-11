---
"leptoskit_db": minor
---

# Add batch insert_many and SQLite/Postgres tuning

Add `leptoskit_db::insert_many` to insert a batch of rows in insertion order with dialect-safe multi-row `INSERT … VALUES … RETURNING …` chunking (up to 900 bind parameters per statement on SQLite and 60,000 on Postgres, wrapped in a single transaction when multiple chunks are needed). Tables with hooks, slugs, audit logging, supertypes, or access policies run through the single-row insert path inside one transaction so every invariant is preserved.

File-backed SQLite connections now also set `PRAGMA temp_store = MEMORY` and `PRAGMA cache_size = -16000`, and pooled Postgres connections enable TCP keepalives (30s idle, 10s interval, 3 retries) matching dedicated session connections.
