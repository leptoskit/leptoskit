//! The offline queue's copy on the device: the mutations and actions
//! dispatched while the connection was down, kept so they still go out if
//! the app closes before it comes back.
//!
//! In the browser it lives in `localStorage`, and in a native app in the
//! store plugin's settings file. A mutation is kept until it answers, with
//! the idempotency key it was dispatched with, so a replay after a restart
//! runs once; an action is forgotten as it goes out, so a restart never
//! sends it twice.

use std::sync::Arc;
use std::sync::Mutex;
use std::sync::PoisonError;

use leptoskit_query::BoxFuture;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;

/// The key the queue is kept under.
#[allow(dead_code, reason = "only the browser and native stores name it")]
pub(crate) const STORAGE_KEY: &str = "leptoskit.rpc.offline_queue";

/// Relative file path under the native filesystem plugin's `Data` root where
/// the compressed LKW v1 offline outbox is stored.
#[allow(dead_code, reason = "only the native guest store writes this path")]
pub(crate) const NATIVE_QUEUE_DIR: &str = "rpc";

/// Relative file path under the native filesystem plugin's `Data` root.
#[allow(dead_code, reason = "only the native guest store writes this path")]
pub(crate) const NATIVE_QUEUE_PATH: &str = "rpc/offline_queue.lkw";

/// Maximum number of calls kept in the offline outbox. When exceeded, the
/// oldest queued calls are dropped so storage cannot grow without bound.
pub const MAX_OFFLINE_QUEUE_CALLS: usize = 256;

/// Maximum approximate serialized payload bytes kept in the offline outbox
/// (`1 MiB`). When exceeded, the oldest queued calls are dropped.
pub const MAX_OFFLINE_QUEUE_BYTES: usize = 1024 * 1024;

#[expect(
	clippy::trivially_copy_pass_by_ref,
	reason = "serde's skip_serializing_if passes field references"
)]
fn is_false(value: &bool) -> bool {
	!*value
}

/// A call waiting for the connection, as the device keeps it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QueuedCall {
	/// Whether it is a mutation or an action.
	pub kind: QueuedKind,
	/// The operation's name.
	pub name: String,
	/// Its arguments.
	#[serde(default)]
	pub args: Value,
	/// A mutation's idempotency key, which makes its replay run once.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub key: Option<String>,
	/// A stamp of the identity that dispatched the call, so a client that
	/// starts or reconnects as somebody else drops it instead of sending it
	/// under the new identity. Records written before the stamp load as
	/// `None`, which only a client without credentials keeps.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub as_identity: Option<String>,
	/// Optional causal state token (for example an entity revision, `ETag`, or
	/// server version) observed when the call was queued. Checked by an
	/// installed [`OfflinePrecondition`] before replay so stale offline writes
	/// can be skipped cleanly instead of clobbering newer server state.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub seen_state: Option<String>,
	/// Whether this call has already been sent on an earlier connection
	/// attempt before an answer arrived.
	#[serde(default, skip_serializing_if = "is_false")]
	pub attempted: bool,
}

/// What kind of call a [`QueuedCall`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QueuedKind {
	/// A mutation: sent again until it answers.
	Mutation,
	/// An action: sent at most once.
	Action,
}

/// Evaluates whether a queued offline call is still valid to replay when the
/// live connection reconnects.
///
/// Returning `true` sends the call as usual. Returning `false` drops the call
/// from the outbox and fails any waiting caller with `409 Conflict`
/// (`code = "offline_precondition_failed"`).
pub trait OfflinePrecondition: Send + Sync + 'static {
	/// Returns `true` when `call` should still be replayed, or `false` to skip
	/// it because underlying state moved on while offline.
	fn allow_replay(&self, call: &QueuedCall) -> bool;
}

impl<F> OfflinePrecondition for F
where
	F: Fn(&QueuedCall) -> bool + Send + Sync + 'static,
{
	fn allow_replay(&self, call: &QueuedCall) -> bool {
		self(call)
	}
}

/// Approximate serialized byte cost of one queued call for enforcing
/// [`MAX_OFFLINE_QUEUE_BYTES`].
#[must_use]
pub(crate) fn estimate_call_bytes(call: &QueuedCall) -> usize {
	serde_json::to_vec(call).map_or(0, |bytes| bytes.len())
}

/// Trims oldest entries from the front of `calls` until both
/// [`MAX_OFFLINE_QUEUE_CALLS`] and [`MAX_OFFLINE_QUEUE_BYTES`] are satisfied.
/// Returns the number of evicted oldest calls.
pub(crate) fn enforce_queue_bounds(calls: &mut Vec<QueuedCall>) -> usize {
	let mut evicted = 0;

	if calls.len() > MAX_OFFLINE_QUEUE_CALLS {
		let drop_count = calls.len() - MAX_OFFLINE_QUEUE_CALLS;
		calls.drain(..drop_count);
		evicted += drop_count;
	}

	let mut sizes: Vec<usize> = calls.iter().map(estimate_call_bytes).collect();
	let mut total: usize = sizes.iter().copied().sum();
	let mut start = 0;

	while total > MAX_OFFLINE_QUEUE_BYTES && start < sizes.len() {
		total = total.saturating_sub(sizes[start]);
		start += 1;
	}

	if start > 0 {
		calls.drain(..start);
		sizes.drain(..start);
		evicted += start;
	}

	evicted
}

/// Encodes `calls` into a compact LKW v1 binary frame with Auto-LZ4
/// compression for persistent outbox storage.
///
/// # Errors
///
/// Returns an error string if serialization fails.
pub fn encode_queue_bytes(calls: &[QueuedCall]) -> Result<Vec<u8>, String> {
	crate::live::encode_wire_frame(calls)
}

/// Decodes a persisted outbox blob encoded with either [`encode_queue_bytes`]
/// (LKW v1 + Auto-LZ4) or legacy UTF-8 JSON.
///
/// # Errors
///
/// Returns an error string if `bytes` is neither a valid LKW v1 queue nor
/// valid JSON.
pub fn decode_queue_bytes(bytes: &[u8]) -> Result<Vec<QueuedCall>, String> {
	if bytes.is_empty() {
		return Ok(Vec::new());
	}

	if bytes.first() == Some(&leptoskit_wire::MAGIC) {
		return crate::live::decode_wire_frame(bytes);
	}

	serde_json::from_slice(bytes).map_err(|error| error.to_string())
}

/// Where the offline queue is kept between runs of the app.
///
/// [`ClientConfig::offline_queue`](super::ClientConfig::offline_queue)
/// picks the platform's own; [`MemoryQueue`] keeps it for a test, or for an
/// app that only wants the queue while it runs.
pub trait QueueStore: Send + Sync + 'static {
	/// What was kept, oldest first. Empty when nothing was, or it can't be
	/// read.
	fn load(&self) -> BoxFuture<'static, Vec<QueuedCall>>;

	/// Keeps `calls` in place of what was kept.
	fn save(&self, calls: Vec<QueuedCall>) -> BoxFuture<'static, ()>;
}

/// A queue kept in memory, shared by every clone: what a test hands one
/// client and then another, as an app that restarted would find it.
#[derive(Clone, Debug, Default)]
pub struct MemoryQueue(Arc<Mutex<Vec<QueuedCall>>>);

impl MemoryQueue {
	/// An empty queue.
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	/// What it holds now.
	#[must_use]
	pub fn calls(&self) -> Vec<QueuedCall> {
		self.0
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
			.clone()
	}
}

impl QueueStore for MemoryQueue {
	fn load(&self) -> BoxFuture<'static, Vec<QueuedCall>> {
		let calls = self.calls();
		Box::pin(std::future::ready(calls))
	}

	fn save(&self, calls: Vec<QueuedCall>) -> BoxFuture<'static, ()> {
		*self.0.lock().unwrap_or_else(PoisonError::into_inner) = calls;
		Box::pin(std::future::ready(()))
	}
}

/// This platform's own store: `localStorage` in the browser, the store
/// plugin in a native app, and none elsewhere.
pub(crate) fn platform_store() -> Option<Arc<dyn QueueStore>> {
	#[cfg(all(
		feature = "web",
		not(feature = "guest"),
		target_arch = "wasm32",
		target_os = "unknown"
	))]
	return Some(Arc::new(browser::LocalStorage));

	#[cfg(all(feature = "guest", target_arch = "wasm32"))]
	return Some(Arc::new(native::Settings));

	#[allow(unreachable_code, reason = "a platform with a store returned it above")]
	None
}

/// The queue in `localStorage`, under its own key, beside the app's own
/// settings.
#[cfg(all(
	feature = "web",
	not(feature = "guest"),
	target_arch = "wasm32",
	target_os = "unknown"
))]
mod browser {
	use leptoskit_query::BoxFuture;

	use super::QueueStore;
	use super::QueuedCall;
	use super::STORAGE_KEY;

	pub(super) struct LocalStorage;

	fn storage() -> Option<web_sys::Storage> {
		web_sys::window()?.local_storage().ok().flatten()
	}

	impl QueueStore for LocalStorage {
		fn load(&self) -> BoxFuture<'static, Vec<QueuedCall>> {
			let calls = storage()
				.and_then(|storage| storage.get_item(STORAGE_KEY).ok().flatten())
				.and_then(|text| serde_json::from_str(&text).ok())
				.unwrap_or_default();
			Box::pin(std::future::ready(calls))
		}

		fn save(&self, calls: Vec<QueuedCall>) -> BoxFuture<'static, ()> {
			if let Some(storage) = storage() {
				if calls.is_empty() {
					let _ = storage.remove_item(STORAGE_KEY);
				} else if let Ok(text) = serde_json::to_string(&calls) {
					let _ = storage.set_item(STORAGE_KEY, &text);
				}
			}

			Box::pin(std::future::ready(()))
		}
	}
}

/// The queue in the native app's private filesystem (`StorageRoot::Data` at
/// `rpc/offline_queue.lkw`, compressed with LKW v1 + Auto-LZ4), migrating once
/// from the legacy `leptoskit_plugin_store` settings entry and falling back to
/// the store plugin when the filesystem plugin is not registered.
#[cfg(all(feature = "guest", target_arch = "wasm32"))]
mod native {
	use leptoskit_plugin_filesystem::StorageRoot;
	use leptoskit_plugin_filesystem::guest::Filesystem;
	use leptoskit_plugin_store::Change;
	use leptoskit_plugin_store::Save;
	use leptoskit_plugin_store::guest::Store;
	use leptoskit_query::BoxFuture;

	use super::NATIVE_QUEUE_DIR;
	use super::NATIVE_QUEUE_PATH;
	use super::QueueStore;
	use super::QueuedCall;
	use super::STORAGE_KEY;
	use super::decode_queue_bytes;
	use super::encode_queue_bytes;
	use super::enforce_queue_bounds;

	pub(super) struct Settings;

	async fn load_legacy_store() -> Vec<QueuedCall> {
		let Ok(store) = Store::new() else {
			return Vec::new();
		};
		match store.get(STORAGE_KEY).await {
			Ok(Some(value)) => serde_json::from_value(value).unwrap_or_default(),
			_ => Vec::new(),
		}
	}

	async fn save_legacy_store(calls: &[QueuedCall]) {
		let Ok(store) = Store::new() else {
			return;
		};
		let change = if calls.is_empty() {
			Change::Remove(STORAGE_KEY.to_owned())
		} else {
			match serde_json::to_value(calls) {
				Ok(value) => Change::Set(STORAGE_KEY.to_owned(), value),
				Err(_) => return,
			}
		};
		let _ = store.apply(&[change], Save::Commit).await;
	}

	async fn clear_legacy_store() {
		if let Ok(store) = Store::new() {
			let _ = store
				.apply(&[Change::Remove(STORAGE_KEY.to_owned())], Save::Commit)
				.await;
		}
	}

	async fn write_fs_queue(fs: Filesystem, calls: &[QueuedCall]) -> bool {
		let Ok(bytes) = encode_queue_bytes(calls) else {
			return false;
		};
		fs.mkdir_in(StorageRoot::Data, NATIVE_QUEUE_DIR)
			.await
			.is_ok() && fs
			.write_in(StorageRoot::Data, NATIVE_QUEUE_PATH, &bytes)
			.await
			.is_ok()
	}

	async fn load_from_fs(fs: Filesystem) -> Vec<QueuedCall> {
		if let Ok(bytes) = fs.read_in(StorageRoot::Data, NATIVE_QUEUE_PATH).await {
			return decode_queue_bytes(&bytes).unwrap_or_default();
		}

		// One-time migration from legacy store plugin.
		let mut legacy = load_legacy_store().await;
		if legacy.is_empty() {
			return Vec::new();
		}
		let _ = enforce_queue_bounds(&mut legacy);
		if write_fs_queue(fs, &legacy).await {
			clear_legacy_store().await;
		}
		legacy
	}

	impl QueueStore for Settings {
		fn load(&self) -> BoxFuture<'static, Vec<QueuedCall>> {
			Box::pin(send_wrapper::SendWrapper::new(async {
				if let Ok(fs) = Filesystem::new() {
					return load_from_fs(fs).await;
				}

				load_legacy_store().await
			}))
		}

		fn save(&self, mut calls: Vec<QueuedCall>) -> BoxFuture<'static, ()> {
			Box::pin(send_wrapper::SendWrapper::new(async move {
				let _ = enforce_queue_bounds(&mut calls);
				if let Ok(fs) = Filesystem::new() {
					if calls.is_empty() {
						let _ = fs.remove_in(StorageRoot::Data, NATIVE_QUEUE_PATH).await;
						clear_legacy_store().await;
						return;
					}
					if write_fs_queue(fs, &calls).await {
						clear_legacy_store().await;
						return;
					}
				}

				save_legacy_store(&calls).await;
			}))
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_queued_call_round_trips() {
		let call = QueuedCall {
			kind: QueuedKind::Mutation,
			name: "send".to_owned(),
			args: serde_json::json!({ "body": "hi" }),
			key: Some("k".to_owned()),
			as_identity: Some("5f4c".to_owned()),
			seen_state: Some("rev-42".to_owned()),
			attempted: true,
		};
		let text = serde_json::to_string(&call).unwrap();
		assert_eq!(serde_json::from_str::<QueuedCall>(&text).unwrap(), call);
		assert!(!text.contains("Bearer"), "the stamp is not the credential");
		assert!(platform_store().is_none());
	}

	/// A record written before the stamp or causal fields existed loads cleanly.
	#[test]
	fn a_record_without_a_stamp_loads_as_unscoped() {
		let call: QueuedCall = serde_json::from_str(
			r#"{"kind":"mutation","name":"send","args":{"body":"hi"},"key":"k"}"#,
		)
		.unwrap();
		assert_eq!(call.as_identity, None);
		assert_eq!(call.seen_state, None);
		assert!(!call.attempted);
	}

	#[test]
	fn a_memory_queue_is_shared_by_its_clones() {
		let queue = MemoryQueue::new();
		let other = queue.clone();
		futures::executor::block_on(queue.save(vec![QueuedCall {
			kind: QueuedKind::Action,
			name: "charge".to_owned(),
			args: Value::Null,
			key: None,
			as_identity: None,
			seen_state: None,
			attempted: false,
		}]));
		assert_eq!(other.calls().len(), 1);
		let loaded = futures::executor::block_on(other.load());
		assert_eq!(loaded, queue.calls());
	}

	#[test]
	fn lkw_queue_codec_compresses_and_decodes_legacy_json() {
		let calls: Vec<QueuedCall> = (0..64)
			.map(|index| QueuedCall {
				kind: QueuedKind::Mutation,
				name: "append_note".to_owned(),
				args: serde_json::json!({
					"channel": "engineering",
					"body": format!("repeated offline message payload number {index} with shared text"),
				}),
				key: Some(format!("key-{index}")),
				as_identity: Some("deadbeef12345678".to_owned()),
				seen_state: Some(format!("v{index}")),
				attempted: index % 2 == 0,
			})
			.collect();

		let json_bytes = serde_json::to_vec(&calls).unwrap();
		let wire_bytes = encode_queue_bytes(&calls).unwrap();
		assert_eq!(wire_bytes.first(), Some(&leptoskit_wire::MAGIC));
		assert!(
			wire_bytes.len() < json_bytes.len() / 2,
			"LKW+LZ4 outbox ({} B) should compress well below JSON ({} B)",
			wire_bytes.len(),
			json_bytes.len(),
		);
		assert_eq!(decode_queue_bytes(&wire_bytes).unwrap(), calls);
		// Legacy JSON blobs decode transparently for one-time migration.
		assert_eq!(decode_queue_bytes(&json_bytes).unwrap(), calls);
		assert!(decode_queue_bytes(&[]).unwrap().is_empty());
	}

	#[test]
	fn queue_bounds_evict_oldest_by_count_and_bytes() {
		let mut calls: Vec<QueuedCall> = (0..(MAX_OFFLINE_QUEUE_CALLS + 10))
			.map(|index| QueuedCall {
				kind: QueuedKind::Mutation,
				name: format!("m-{index}"),
				args: serde_json::json!({ "i": index }),
				key: Some(format!("k-{index}")),
				as_identity: None,
				seen_state: None,
				attempted: false,
			})
			.collect();
		let evicted = enforce_queue_bounds(&mut calls);
		assert_eq!(evicted, 10);
		assert_eq!(calls.len(), MAX_OFFLINE_QUEUE_CALLS);
		assert_eq!(calls[0].name, "m-10");

		let large = "x".repeat(400 * 1024);
		let mut heavy = vec![
			QueuedCall {
				kind: QueuedKind::Mutation,
				name: "old-heavy".to_owned(),
				args: serde_json::json!({ "blob": large }),
				key: Some("k1".to_owned()),
				as_identity: None,
				seen_state: None,
				attempted: false,
			},
			QueuedCall {
				kind: QueuedKind::Mutation,
				name: "mid-heavy".to_owned(),
				args: serde_json::json!({ "blob": large }),
				key: Some("k2".to_owned()),
				as_identity: None,
				seen_state: None,
				attempted: false,
			},
			QueuedCall {
				kind: QueuedKind::Mutation,
				name: "new-heavy".to_owned(),
				args: serde_json::json!({ "blob": large }),
				key: Some("k3".to_owned()),
				as_identity: None,
				seen_state: None,
				attempted: false,
			},
		];
		let evicted_heavy = enforce_queue_bounds(&mut heavy);
		assert_eq!(evicted_heavy, 1);
		assert_eq!(heavy.len(), 2);
		assert_eq!(heavy[0].name, "mid-heavy");
		assert_eq!(heavy[1].name, "new-heavy");
	}
}
