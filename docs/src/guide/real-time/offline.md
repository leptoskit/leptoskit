# Offline and reconnecting

A live screen has to come through a lost connection: what was written while it was down, and what changed while it was away.

## Working offline

On a phone, the network comes and goes. A message sent in a tunnel should go out when the train comes out, once, in order. Turn on the offline queue when you configure the client:

```rust
rpc::client::configure(ClientConfig::new().offline_queue(true));
```

With it on, mutations and actions dispatched while the connection is down wait, in the order they were dispatched, and go out when it comes back. The queue is also kept on the device, so what was dispatched before the app closed goes out the next time it starts:

- **In the browser**, in `localStorage`, under the page's origin.
- **In native apps**, in the store plugin's settings file. Grant the app the `store` plugin.

A mutation is replayed with the idempotency key it was dispatched with, so if its first send did reach the server before the network went, the replay runs nothing twice. An action can't be made safe to repeat, so it is kept only until it is sent: an app that closes while an action is in flight never sends it again.

A queued change belongs to the account that dispatched it. Each one is stamped with who queued it, so an app that starts or reconnects as somebody else drops what they queued instead of sending it under the new account, and the calls waiting on those fail. Refreshing the same sign-in's token keeps what is queued.

`use_live_status()` shows what is happening, for a banner:

```rust
let status = use_live_status();
let banner = move || {
	let status = status.get();
	match status.state {
		LiveState::Reconnecting { .. } if status.queued > 0 => {
			Some(format!("{} changes waiting", status.queued))
		}
		LiveState::Reconnecting { .. } => Some("Reconnecting…".to_owned()),
		_ => None,
	}
};
```

`state` is `Connecting`, `Live { version }`, `Reconnecting { attempt, next_in }`, or `Offline` (no live connection in this build, as while the server renders). `queued` counts the mutations and actions still waiting for an answer.

Without the offline queue, a mutation sent while the connection is down goes over HTTP straight away, and fails if that can't get through either.

## Reconnecting

The connection reconnects with exponential backoff and full jitter, from 250 ms to 30 seconds. It **resumes** rather than starting over: it tells the server the version it had reached and the queries it holds, and the server sends one update with only the results that changed while it was away. A phone that drops off the network for a few seconds gets back a few rows, not every list on every screen.

The server keeps the change log for a while, then prunes it (`Db::prune_changes`). A client that was away longer than that gets every result again, which is always correct, just bigger. Pending mutations are re-sent with the same request id — the receipts behind `#[rpc::mutation]` make a re-send run once.

In the browser, if the WebSocket fails to connect twice in a row, the client switches to server-sent events and HTTP posts for the rest of the page's life. Nothing in the app changes: the same hooks, the same updates, the same resume. Native apps always use the WebSocket, through the WebSocket plugin, because their HTTP plugin can't stream a response.

A deployment can drain its connections: call `live.drain()` on `SIGTERM` and every connection receives `reconnect { after_ms }` with jitter, so the new instances don't all get the same reconnect storm. Because clients resume, a deploy costs each one only what changed during the restart.
