//! Text bound to application state, kept up to date in its own DOM node.
//!
//! A bound label ([`Element::text_from`](crate::Element::text_from)) follows
//! the signals it reads. The screen around it is built without reading them,
//! so changing a label rewrites that one text node instead of rebuilding the
//! screen, as the native guest refreshes only the bindings whose signals
//! changed.
//!
//! Each label subscribes through a [`Slot`] rather than an effect: a list of a
//! thousand labels builds a thousand of them, and an effect's owner, channel,
//! and task cost more than the label it keeps. Slots whose signals changed are
//! read again together in one task.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::Weak;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

use leptos::tachys::html::attribute::Attribute;
use leptos::tachys::html::attribute::any_attribute::AnyAttribute;
use leptos::tachys::hydration::Cursor;
use leptos::tachys::renderer::types;
use leptos::tachys::view::Mountable;
use leptos::tachys::view::Position;
use leptos::tachys::view::PositionState;
use leptos::tachys::view::Render;
use leptos::tachys::view::RenderFlags;
use leptos::tachys::view::RenderHtml;
use leptos::tachys::view::add_attr::AddAnyAttr;
use leptos::tachys::view::strings::StringState;
use leptoskit_reactive::graph::AnySource;
use leptoskit_reactive::graph::AnySubscriber;
use leptoskit_reactive::graph::ReactiveNode;
use leptoskit_reactive::graph::Subscriber;
use leptoskit_reactive::graph::ToAnySubscriber;

use crate::reactive::Binding;

/// A text node showing what `binding` reads.
pub(super) struct BoundText(pub(super) Binding<String>);

/// The text node, and its place in [`LABELS`], which keeps it current.
pub(super) struct BoundTextState {
	index: usize,
	text: Rc<RefCell<StringState>>,
}

/// A label the slots refresh.
struct Label {
	slot: Arc<Slot>,
	binding: Binding<String>,
	text: Rc<RefCell<StringState>>,
}

/// Every mounted bound label, by index. A free index is reused by the next
/// label built.
struct Labels {
	labels: Vec<Option<Label>>,
	free: Vec<usize>,
}

/// Labels whose signals changed since the last refresh, and whether that
/// refresh is scheduled.
struct Queue {
	dirty: Vec<usize>,
	scheduled: bool,
}

thread_local! {
	static LABELS: RefCell<Labels> = const {
		RefCell::new(Labels {
			labels: Vec::new(),
			free: Vec::new(),
		})
	};
	static QUEUE: RefCell<Queue> = const {
		RefCell::new(Queue {
			dirty: Vec::new(),
			scheduled: false,
		})
	};
}

/// Rewrites every queued label whose value changed.
fn refresh() {
	let dirty = QUEUE.with_borrow_mut(|queue| {
		queue.scheduled = false;
		std::mem::take(&mut queue.dirty)
	});

	for index in dirty {
		// A label dropped since it was queued is skipped; one built in its
		// place since is read once more than it needed.
		let Some((slot, binding, text)) = LABELS.with_borrow(|labels| {
			labels
				.labels
				.get(index)
				.and_then(Option::as_ref)
				.map(|label| {
					(
						Arc::clone(&label.slot),
						label.binding.clone(),
						Rc::clone(&label.text),
					)
				})
		}) else {
			continue;
		};

		let value = slot.read(&binding);
		value.rebuild(&mut text.borrow_mut());
	}
}

/// The subscription for one label.
struct Slot {
	index: usize,
	/// Whether the label is queued. The web renderer has one thread; the flag
	/// is atomic because a subscriber must be `Sync`.
	queued: AtomicBool,
	sources: Mutex<Vec<AnySource>>,
	this: AnySubscriber,
}

impl Slot {
	fn new(index: usize) -> Arc<Self> {
		Arc::new_cyclic(|weak: &Weak<Self>| Self {
			index,
			queued: AtomicBool::new(false),
			sources: Mutex::new(Vec::new()),
			this: AnySubscriber(
				weak.as_ptr() as usize,
				Weak::clone(weak) as Weak<dyn Subscriber + Send + Sync>,
			),
		})
	}

	/// The value of `binding` now, subscribed to whatever it reads.
	///
	/// A slot keeps the signals its binding read before as well, so one that
	/// reads a signal only sometimes is read again for a change it no longer
	/// depends on, which costs a read and rewrites nothing.
	fn read(&self, binding: &Binding<String>) -> String {
		self.queued.store(false, Ordering::Relaxed);
		self.this.with_observer(|| binding.read())
	}

	fn queue(&self) {
		if self.queued.swap(true, Ordering::Relaxed) {
			return;
		}

		let schedule = QUEUE.with_borrow_mut(|queue| {
			queue.dirty.push(self.index);
			!std::mem::replace(&mut queue.scheduled, true)
		});

		if schedule {
			leptos::task::spawn_local(async { refresh() });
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

impl Drop for Slot {
	fn drop(&mut self) {
		self.clear();
	}
}

impl ToAnySubscriber for Slot {
	fn to_any_subscriber(&self) -> AnySubscriber {
		self.this.clone()
	}
}

impl ReactiveNode for Slot {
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

impl Subscriber for Slot {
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

/// Subscribes `binding` in a new slot, making its text node with `make`.
fn follow(binding: Binding<String>, make: impl FnOnce(String) -> StringState) -> BoundTextState {
	let index = LABELS.with_borrow_mut(|labels| {
		labels.free.pop().unwrap_or_else(|| {
			labels.labels.push(None);
			labels.labels.len() - 1
		})
	});
	let slot = Slot::new(index);
	let text = Rc::new(RefCell::new(make(slot.read(&binding))));

	LABELS.with_borrow_mut(|labels| {
		labels.labels[index] = Some(Label {
			slot,
			binding,
			text: Rc::clone(&text),
		});
	});

	BoundTextState { index, text }
}

impl Drop for BoundTextState {
	fn drop(&mut self) {
		// Taken out before it drops: dropping the slot unsubscribes it, which
		// must not happen while the labels are borrowed.
		let label = LABELS.with_borrow_mut(|labels| {
			labels.free.push(self.index);
			labels.labels.get_mut(self.index).and_then(Option::take)
		});
		drop(label);
	}
}

impl Render for BoundText {
	type State = BoundTextState;

	fn build(self) -> Self::State {
		follow(self.0, String::build)
	}

	/// A screen rebuilt around the label keeps its text node and its slot: the
	/// same binding keeps its subscription, and a new one takes over the slot,
	/// writing the node only when its value differs.
	fn rebuild(self, state: &mut Self::State) {
		let slot = LABELS.with_borrow_mut(|labels| {
			let label = labels.labels.get_mut(state.index)?.as_mut()?;

			if label.binding.same(&self.0) {
				return None;
			}

			label.binding = self.0.clone();
			Some(Arc::clone(&label.slot))
		});

		if let Some(slot) = slot {
			slot.clear();
			let value = slot.read(&self.0);
			value.rebuild(&mut state.text.borrow_mut());
		}
	}
}

impl AddAnyAttr for BoundText {
	type Output<SomeNewAttr: Attribute> = Self;

	fn add_any_attr<NewAttr: Attribute>(self, _attr: NewAttr) -> Self::Output<NewAttr> {
		self
	}
}

impl RenderHtml for BoundText {
	type AsyncOutput = Self;
	type Owned = Self;

	const MIN_LENGTH: usize = 0;

	fn dry_resolve(&mut self) {}

	fn resolve(self) -> impl Future<Output = Self::AsyncOutput> + Send {
		std::future::ready(self)
	}

	fn to_html_with_buf(
		self,
		buf: &mut String,
		position: &mut Position,
		flags: RenderFlags,
		extra_attrs: Vec<AnyAttribute>,
	) {
		leptoskit_reactive::untrack(|| self.0.read()).to_html_with_buf(
			buf,
			position,
			flags,
			extra_attrs,
		);
	}

	fn hydrate<const FROM_SERVER: bool>(
		self,
		cursor: &Cursor,
		position: &PositionState,
	) -> Self::State {
		follow(self.0, |value| {
			value.hydrate::<FROM_SERVER>(cursor, position)
		})
	}

	fn into_owned(self) -> Self::Owned {
		self
	}
}

impl Mountable for BoundTextState {
	fn unmount(&mut self) {
		self.text.borrow_mut().unmount();
	}

	fn mount(&mut self, parent: &types::Element, marker: Option<&types::Node>) {
		self.text.borrow_mut().mount(parent, marker);
	}

	fn insert_before_this(&self, child: &mut dyn Mountable) -> bool {
		self.text.borrow().insert_before_this(child)
	}

	fn elements(&self) -> Vec<types::Element> {
		Vec::new()
	}
}
