---
"leptoskit_query": minor
"leptoskit_rpc": minor
---

# Resilient live connections, subscription deduplication, and change-log epochs

Live clients now survive flaky networks, sleep/wake transitions, and rolling server restarts without hot reconnect loops or stale caches:

- Reconnects use equal-jitter exponential backoff (`250 ms` to `30 s`) guarded by a 30-second connection stability window, honor server `reconnect.after_ms` drain hints without penalizing backoff, pause cleanly when `OnlineManager` reports offline, and wake immediately when network or window focus returns.
- Half-open and silent sockets are detected via idle-only client `ping` heartbeats (zero pings while traffic flows), proactive unanswered-request probes after 1 second, and wake/resume replacement racing (`LiveClient::probe()`, focus return, or online recovery) that races a fresh socket beside a silent one after 150 ms while keeping healthy sockets intact.
- `ServerFrame::Welcome` and `Resume` now carry a server `epoch` (`Live::log_epoch`), forcing a full resync whenever the server restarts or swaps to a restored database with a different change log.
- Multiple `use_live` hooks watching the same query and arguments now share one server subscription and one in-place patched shadow value, avoid redundant HTTP fetches on cold opens when the live socket is open, and surface subscription errors onto the query handle via `QueryClient::set_query_error`.
- Browser SSE fallback now batches outbound client frames into bounded JSON array requests on `POST /live/frames`.
