---
"leptoskit_db": minor
"leptoskit_cloud": minor
"leptoskit_cloud_app": minor
---

# Add cross-replica cloud coordination and rate limiting

Adds Postgres `LISTEN/NOTIFY` cross-replica worker wakeups and optional database-backed distributed rate limiting so multi-replica LeptosKit Cloud control planes stay responsive and enforce shared rate budgets across pods.

- **Postgres channel pub/sub (`leptoskit_db`):** adds `Db::notify_channel`, `Db::listen_channel`, and `ChannelListener` with validated channel names, TLS and TCP keepalives, exponential reconnect backoff, and SQLite no-op behaviour.
- **Cross-replica worker wakeups (`leptoskit_cloud`):** wakes workers waiting in `claim` across replicas over the `leptoskit_cloud_jobs` Postgres channel whenever jobs are queued or recovered, keeping the 1s `POLL` interval as a resilience fallback.
- **Distributed rate limiting (`leptoskit_cloud`, `leptoskit_cloud_app`):** adds the `rate_limit_windows` table (SQLite and Postgres migrations), `ControlConfig::distributed_throttle` (`LEPTOSKIT_CLOUD_DISTRIBUTED_THROTTLE`, default `false`) with local shard short-circuiting and atomic fixed-window upserts across HTTP, live WebSocket, and payment-page throttles, plus bounded expired-window pruning in `jobs::sweep`.
