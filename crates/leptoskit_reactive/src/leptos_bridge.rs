//! Transitional bridge between `leptoskit_reactive` and upstream
//! `reactive_graph` during the phased migration away from Leptos.
//!
//! Enabled strictly behind the optional `leptos-bridge` feature (used only by
//! transitional Leptos web / query integration — never by native Wasm guests).
//! Removed completely once `leptoskit_web` replaces the Leptos DOM renderer.

use std::sync::Arc;
use std::sync::Weak;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

use reactive_graph::graph::Observer as LeptosObserver;
use reactive_graph::signal::ArcTrigger;
use reactive_graph::traits::Notify;
use reactive_graph::traits::Track;

use crate::graph;
use crate::graph::AnySource;
use crate::graph::AnySubscriber;
use crate::graph::ReactiveNode;
use crate::graph::Source;
use crate::graph::Subscriber;
use crate::id::NodeId;
use crate::id::NodeKind;
use crate::sync::Mutex;
use crate::sync::RwLock;

struct BridgeSubscriber {
	trigger: ArcTrigger,
	source: Weak<dyn Source + Send + Sync>,
	last_notified_tx: AtomicU64,
}

impl BridgeSubscriber {
	fn notify_once_per_tx(&self) {
		let tx = graph::current_tx().0;
		if tx != 0 && self.last_notified_tx.swap(tx, Ordering::AcqRel) == tx {
			return;
		}
		self.trigger.notify();
	}
}

impl ReactiveNode for BridgeSubscriber {
	fn node_id(&self) -> NodeId {
		NodeId(0)
	}

	fn node_kind(&self) -> NodeKind {
		NodeKind::CustomSubscriber
	}

	fn mark_dirty(&self) {
		self.notify_once_per_tx();
	}

	fn mark_check(&self) {
		self.notify_once_per_tx();
	}

	fn mark_subscribers_check(&self) {}

	fn update_if_necessary(&self) -> bool {
		false
	}
}

impl Subscriber for BridgeSubscriber {
	fn add_source(&self, _source: AnySource) {}

	fn clear_sources(&self, _subscriber: &AnySubscriber) {}
}

/// The bridge subscriber of each tracked node, sorted by node id.
///
/// A sorted `Vec` rather than a hash map: node ids only grow, so a new entry
/// almost always goes at the end, and a browser client then carries no
/// hasher for it.
static BRIDGES: RwLock<Vec<(NodeId, Arc<BridgeSubscriber>)>> = RwLock::new(Vec::new());

/// Where `id`'s bridge is in `bridges`, or where it would go.
fn position(bridges: &[(NodeId, Arc<BridgeSubscriber>)], id: NodeId) -> Result<usize, usize> {
	bridges.binary_search_by_key(&id, |&(node, _)| node)
}

/// If a `reactive_graph` observer is currently active on this thread, subscribes
/// it to changes on `source` via a cached per-node [`ArcTrigger`].
pub(crate) fn track(source: &dyn Source, any_source: &dyn Fn() -> AnySource) {
	if LeptosObserver::get().is_none() {
		return;
	}

	let id = source.node_id();
	let existing = {
		let bridges = BRIDGES.read();
		position(&bridges, id)
			.ok()
			.map(|index| Arc::clone(&bridges[index].1))
	};
	let bridge = if let Some(bridge) = existing {
		bridge
	} else {
		let src = any_source();
		let mut bridges = BRIDGES.write();
		if bridges.len() >= 256 && bridges.len().is_power_of_two() {
			bridges.retain(|(_, entry)| entry.source.strong_count() > 0);
		}
		match position(&bridges, id) {
			Ok(index) => Arc::clone(&bridges[index].1),
			Err(index) => {
				let bridge = Arc::new(BridgeSubscriber {
					trigger: ArcTrigger::new(),
					source: src.1,
					last_notified_tx: AtomicU64::new(0),
				});
				let sub = AnySubscriber(
					Arc::as_ptr(&bridge) as usize,
					Arc::downgrade(&bridge) as Weak<dyn Subscriber + Send + Sync>,
				);
				source.add_subscriber(sub);
				bridges.insert(index, (id, Arc::clone(&bridge)));
				bridge
			}
		}
	};

	bridge.trigger.track();
}

/// Removes the cached bridge subscriber for a disposed reactive node.
pub(crate) fn remove(node: NodeId) {
	let mut bridges = BRIDGES.write();
	if let Ok(index) = position(&bridges, node) {
		bridges.remove(index);
	}
}

/// Fallback to `reactive_graph::owner::provide_context` when no
/// `leptoskit_reactive::Owner` is active on the current thread.
pub(crate) fn provide_context<T: Send + Sync + 'static>(value: T) {
	reactive_graph::owner::provide_context(value);
}

/// Fallback to `reactive_graph::owner::use_context` when a context type is not
/// found on the active `leptoskit_reactive::Owner` ancestry.
pub(crate) fn use_context<T: Clone + 'static>() -> Option<T> {
	reactive_graph::owner::use_context::<T>()
}

/// Fallback to `reactive_graph::owner::on_cleanup` when no
/// `leptoskit_reactive::Owner` is active on the current thread.
pub(crate) fn on_cleanup(fun: impl FnOnce() + Send + 'static) {
	let slot = Mutex::new(Some(fun));
	reactive_graph::owner::on_cleanup(move || {
		if let Some(callback) = slot.lock().take() {
			callback();
		}
	});
}

#[cfg(test)]
mod tests {
	use std::sync::Arc;
	use std::sync::atomic::AtomicUsize;
	use std::sync::atomic::Ordering;

	use reactive_graph::effect::ImmediateEffect;
	use reactive_graph::owner::Owner as LeptosOwner;

	use crate::Get;
	use crate::Memo;
	use crate::RwSignal;
	use crate::Set;
	use crate::provide_context;
	use crate::untrack;
	use crate::use_context;

	#[test]
	fn leptos_effect_tracks_leptoskit_signal_and_memo() {
		let leptos_owner = LeptosOwner::new();
		let runs = Arc::new(AtomicUsize::new(0));
		let seen = Arc::new(AtomicUsize::new(0));

		leptos_owner.with(|| {
			let count = RwSignal::new(1_usize);
			let doubled = Memo::new(move |_| count.get() * 2);

			let runs_c = Arc::clone(&runs);
			let seen_c = Arc::clone(&seen);
			let _effect = ImmediateEffect::new_isomorphic(move || {
				runs_c.fetch_add(1, Ordering::SeqCst);
				seen_c.store(doubled.get(), Ordering::SeqCst);
			});

			assert_eq!(runs.load(Ordering::SeqCst), 1);
			assert_eq!(seen.load(Ordering::SeqCst), 2);

			count.set(4);
			assert_eq!(runs.load(Ordering::SeqCst), 2);
			assert_eq!(seen.load(Ordering::SeqCst), 8);
		});
	}

	#[test]
	fn untrack_suppresses_leptos_bridge_tracking() {
		let leptos_owner = LeptosOwner::new();
		let runs = Arc::new(AtomicUsize::new(0));

		leptos_owner.with(|| {
			let count = RwSignal::new(0_usize);
			let runs_c = Arc::clone(&runs);
			let _effect = ImmediateEffect::new_isomorphic(move || {
				runs_c.fetch_add(1, Ordering::SeqCst);
				let _ = untrack(|| count.get());
			});

			assert_eq!(runs.load(Ordering::SeqCst), 1);
			count.set(1);
			assert_eq!(runs.load(Ordering::SeqCst), 1);
		});
	}

	#[test]
	fn context_and_cleanup_bridge_under_leptos_owner() {
		let leptos_owner = LeptosOwner::new();
		let cleaned = Arc::new(AtomicUsize::new(0));

		leptos_owner.with(|| {
			// Context provided via reactive_graph is readable via leptoskit_reactive.
			reactive_graph::owner::provide_context("from-leptos".to_owned());
			assert_eq!(use_context::<String>().as_deref(), Some("from-leptos"));

			// Context provided via leptoskit_reactive without a leptoskit Owner
			// falls back to reactive_graph.
			provide_context(42_u32);
			assert_eq!(reactive_graph::owner::use_context::<u32>(), Some(42));
			assert_eq!(use_context::<u32>(), Some(42));

			let cleaned_c = Arc::clone(&cleaned);
			crate::on_cleanup(move || {
				cleaned_c.fetch_add(1, Ordering::SeqCst);
			});
		});

		assert_eq!(cleaned.load(Ordering::SeqCst), 0);
		leptos_owner.cleanup();
		assert_eq!(cleaned.load(Ordering::SeqCst), 1);
	}
}
