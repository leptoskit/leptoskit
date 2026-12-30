//! One [`For`](crate::reactive::For) or [`Show`](crate::reactive::Show)
//! subscribed to the signals its children read.
//!
//! The slot is the observer while those children are built, so a change queues
//! this container and nothing above it. The tree applies the queue when it
//! settles, after the turn that wrote the signal, rather than inside the
//! write: a handler can update several signals and the list rebuilds once.

#![allow(
	clippy::missing_const_for_thread_local,
	reason = "the initializer is already const; Clippy reports a false positive on Linux"
)]

use std::sync::Arc;
use std::sync::Weak;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

use leptoskit_reactive::graph::AnySource;
use leptoskit_reactive::graph::AnySubscriber;
use leptoskit_reactive::graph::ReactiveNode;
use leptoskit_reactive::graph::SourceSet;
use leptoskit_reactive::graph::Subscriber;
use leptoskit_reactive::graph::ToAnySubscriber;
use leptoskit_reactive::sync::Mutex;

use crate::Element;
use crate::reactive::Region;
use crate::reactive::guest_render_scope;

thread_local! {
	static DIRTY: std::cell::RefCell<Vec<i64>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Node ids whose regions changed since the last settle, in the order they
/// changed. A region that has not run since is listed once.
pub(super) fn drain_dirty() -> Vec<i64> {
	DIRTY.with(|dirty| std::mem::take(&mut *dirty.borrow_mut()))
}

/// The subscription for one region node.
pub(super) struct RegionSlot {
	id: i64,
	render: crate::reactive::RegionRender,
	/// Whether the region is listed in [`DIRTY`] since it last ran. The guest
	/// has one thread; the flag is atomic because a subscriber must be `Sync`.
	queued: AtomicBool,
	sources: Mutex<SourceSet>,
	this: AnySubscriber,
}

impl RegionSlot {
	/// Subscribes `region` as the children of node `id`.
	pub(super) fn new(id: i64, region: Region) -> Arc<Self> {
		Arc::new_cyclic(|weak: &Weak<Self>| {
			let subscriber = AnySubscriber(
				weak.as_ptr() as usize,
				Weak::clone(weak) as Weak<dyn Subscriber + Send + Sync>,
			);
			Self {
				id,
				render: region.into_render(),
				queued: AtomicBool::new(false),
				sources: Mutex::new(SourceSet::default()),
				this: subscriber,
			}
		})
	}

	/// The children now, subscribed to whatever the closure reads.
	///
	/// Binding reads inside the closure stay untracked: a label that changes
	/// is a refresh, not a new row.
	pub(super) fn evaluate(&self) -> Vec<(u64, Element)> {
		self.queued.store(false, Ordering::Relaxed);
		self.clear();
		let render = Arc::clone(&self.render);
		self.this.with_observer(|| guest_render_scope(|| render()))
	}

	/// Whether a signal the children read changed since they were built.
	pub(super) fn queued(&self) -> bool {
		self.queued.load(Ordering::Relaxed)
	}

	fn queue(&self) {
		if !self.queued.swap(true, Ordering::Relaxed) {
			DIRTY.with(|dirty| dirty.borrow_mut().push(self.id));
		}
	}

	fn clear(&self) {
		let sources = self.sources.lock().take();

		for source in sources {
			source.remove_subscriber(&self.this);
		}
	}
}

impl Drop for RegionSlot {
	fn drop(&mut self) {
		self.clear();
	}
}

impl ToAnySubscriber for RegionSlot {
	fn to_any_subscriber(&self) -> AnySubscriber {
		self.this.clone()
	}
}

impl ReactiveNode for RegionSlot {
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

impl Subscriber for RegionSlot {
	fn add_source(&self, source: AnySource) {
		self.sources.lock().insert(source);
	}

	fn clear_sources(&self, _subscriber: &AnySubscriber) {
		self.clear();
	}
}
