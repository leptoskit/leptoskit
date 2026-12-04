//! One node's [`Bindings`] subscribed to the signals they read.
//!
//! A refresh reads a binding again only when a signal it read changed, so a
//! frame that changes nothing costs nothing per bound node, and a frame that
//! changes one label reads that label alone. The slot is the observer while
//! the bindings are read, as a [`RegionSlot`](super::region::RegionSlot) is
//! while a list builds its rows.

#![allow(
	clippy::missing_const_for_thread_local,
	reason = "the initializer is already const; Clippy reports a false positive on Linux"
)]

use std::sync::Arc;
use std::sync::Mutex;
use std::sync::Weak;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

use reactive_graph::graph::AnySource;
use reactive_graph::graph::AnySubscriber;
use reactive_graph::graph::ReactiveNode;
use reactive_graph::graph::Source;
use reactive_graph::graph::Subscriber;
use reactive_graph::graph::ToAnySubscriber;
use reactive_graph::graph::WithObserver;

use crate::local::local;
use crate::props::Color;
use crate::reactive::Binding;
use crate::reactive::Bindings;

local! {
	/// Nodes whose bindings read a signal that changed since the last
	/// refresh, each listed once.
	static DIRTY: std::cell::RefCell<Vec<i64>> = std::cell::RefCell::new(Vec::new());
}

/// Node ids whose bindings may read a new value now.
pub(super) fn drain_dirty() -> Vec<i64> {
	DIRTY.with_borrow_mut(std::mem::take)
}

/// How many signals a slot follows before a new build of its node starts
/// it over: a label built again with closures that read other signals each
/// time would otherwise collect them all.
const KEPT_SOURCES: usize = 16;

/// The bindings a slot reads.
struct Reads {
	text: Option<Binding<String>>,
	background: Option<Binding<Color>>,
}

/// The subscription for one bound node.
pub(super) struct BindingSlot {
	id: i64,
	/// Behind a lock because a subscriber must be `Sync`; the guest has one
	/// thread.
	reads: Mutex<Reads>,
	/// Whether the node is listed in [`DIRTY`]. The guest has one thread;
	/// the flag is atomic because a subscriber must be `Sync`.
	queued: AtomicBool,
	sources: Mutex<Vec<AnySource>>,
	this: AnySubscriber,
}

impl BindingSlot {
	/// Subscribes the bindings of node `id`.
	pub(super) fn new(id: i64, bindings: &Bindings) -> Arc<Self> {
		Arc::new_cyclic(|weak: &Weak<Self>| {
			let subscriber = AnySubscriber(
				weak.as_ptr() as usize,
				Weak::clone(weak) as Weak<dyn Subscriber + Send + Sync>,
			);
			Self {
				id,
				reads: Mutex::new(Reads {
					text: bindings.text.clone(),
					background: bindings.background.clone(),
				}),
				queued: AtomicBool::new(false),
				sources: Mutex::new(Vec::new()),
				this: subscriber,
			}
		})
	}

	/// Whether this slot subscribed `bindings` rather than the ones an
	/// earlier build of the node had.
	pub(super) fn reads(&self, bindings: &Bindings) -> bool {
		let reads = self.lock_reads();
		same(reads.text.as_ref(), bindings.text.as_ref())
			&& same(reads.background.as_ref(), bindings.background.as_ref())
	}

	/// Follows the bindings a new build of the node made, keeping the
	/// signals the old ones read: a view built again after every event makes
	/// new closures that mostly read the same signals, and subscribing them
	/// afresh each time cost a tap a third more. The caller reads the slot
	/// next, which subscribes whatever else the new bindings read.
	pub(super) fn rebind(&self, bindings: &Bindings) {
		*self.lock_reads() = Reads {
			text: bindings.text.clone(),
			background: bindings.background.clone(),
		};

		let crowded = self
			.sources
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner)
			.len() > KEPT_SOURCES;

		if crowded {
			self.clear();
		}
	}

	fn lock_reads(&self) -> std::sync::MutexGuard<'_, Reads> {
		self.reads
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner)
	}

	/// Whether a signal the bindings read changed since they were read.
	pub(super) fn queued(&self) -> bool {
		self.queued.load(Ordering::Relaxed)
	}

	/// The bound values now, subscribed to whatever the bindings read.
	///
	/// A binding keeps the signals it read before as well: one that reads a
	/// signal only sometimes is read again for a change it no longer
	/// depends on, which costs a read and sends nothing.
	pub(super) fn read(&self) -> (Option<String>, Option<Color>) {
		self.queued.store(false, Ordering::Relaxed);
		// The closures run without the lock, so a binding may read anything.
		let (text, background) = {
			let reads = self.lock_reads();
			(reads.text.clone(), reads.background.clone())
		};
		self.this.with_observer(|| {
			(
				text.as_ref().map(Binding::read),
				background.as_ref().map(Binding::read),
			)
		})
	}

	fn queue(&self) {
		if !self.queued.swap(true, Ordering::Relaxed) {
			DIRTY.with_borrow_mut(|dirty| dirty.push(self.id));
		}
	}

	fn clear(&self) {
		let sources = std::mem::take(
			&mut *self
				.sources
				.lock()
				.unwrap_or_else(std::sync::PoisonError::into_inner),
		);

		for source in sources {
			source.remove_subscriber(&self.this);
		}
	}
}

fn same<T>(left: Option<&Binding<T>>, right: Option<&Binding<T>>) -> bool {
	match (left, right) {
		(Some(left), Some(right)) => left.same(right),
		(None, None) => true,
		_ => false,
	}
}

impl Drop for BindingSlot {
	fn drop(&mut self) {
		self.clear();
	}
}

impl ToAnySubscriber for BindingSlot {
	fn to_any_subscriber(&self) -> AnySubscriber {
		self.this.clone()
	}
}

impl ReactiveNode for BindingSlot {
	fn mark_dirty(&self) {
		self.queue();
	}

	fn mark_check(&self) {
		self.queue();
	}

	fn mark_subscribers_check(&self) {}

	fn update_if_necessary(&self) -> bool {
		false
	}
}

impl Subscriber for BindingSlot {
	fn add_source(&self, source: AnySource) {
		let mut sources = self
			.sources
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner);

		if !sources.iter().any(|known| known == &source) {
			sources.push(source);
		}
	}

	fn clear_sources(&self, _subscriber: &AnySubscriber) {
		self.clear();
	}
}
