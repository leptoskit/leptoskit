//! An element's children, matched to the ones the DOM shows by key.
//!
//! A screen is built again for every change, and a virtual list that scrolls
//! by a row shows the same rows, one further along. Tachys matches a `Vec`'s
//! children by position, so each row the list kept was rewritten with its
//! neighbour's text, colour, and place, and the browser restyled and
//! repainted all of them. Here a child with a [key](crate::Element::key)
//! keeps the DOM node of the child that had its key, as the native renderers
//! do ([`crate::keyed`]): a scroll by one row builds or recycles one row,
//! moves none of the others, and rewrites nothing that did not change.
//! Children without a key still match by position.
//!
//! A [memoized](crate::Element::memo) child is rendered only once it is
//! matched: a node that last showed the same memo, under the same
//! [`MemoKey`], is kept as it is, so a scroll that keeps a row neither
//! renders nor compares it.

use leptos::prelude::AnyView;
use leptos::tachys::html::attribute::Attribute;
use leptos::tachys::html::attribute::any_attribute::AnyAttribute;
use leptos::tachys::hydration::Cursor;
use leptos::tachys::renderer::Rndr;
use leptos::tachys::renderer::types;
use leptos::tachys::ssr::StreamBuilder;
use leptos::tachys::view::Mountable;
use leptos::tachys::view::Position;
use leptos::tachys::view::PositionState;
use leptos::tachys::view::Render;
use leptos::tachys::view::RenderFlags;
use leptos::tachys::view::RenderHtml;
use leptos::tachys::view::add_attr::AddAnyAttr;
use leptos::tachys::view::any_view::AnyViewState;

use super::Deferred;
use super::MemoKey;
use super::sheet;
use crate::keyed::Slot;
use crate::keyed::plan;
use crate::keyed::stable;

/// One child: its view, or a memoized element not rendered yet.
pub(super) enum Child {
	View(AnyView),
	Deferred(Box<Deferred>),
}

impl Child {
	fn key(&self) -> Option<MemoKey> {
		match self {
			Self::View(_) => None,
			Self::Deferred(deferred) => Some(deferred.key()),
		}
	}

	fn into_view(self) -> AnyView {
		match self {
			Self::View(view) => view,
			Self::Deferred(deferred) => deferred.render(),
		}
	}

	/// Shows the child in `state`, the node it was matched to, which last
	/// showed the memo `shown`: left as it is when the child is the same
	/// memo under the same key.
	fn rebuild(self, state: &mut AnyViewState, shown: &mut Option<MemoKey>) {
		let key = self.key();

		if key.is_some() && *shown == key {
			return;
		}

		*shown = key;
		self.into_view().rebuild(state);
	}
}

/// An element's children, each with the key and kind it is matched by.
pub(super) struct Children {
	slots: Vec<Slot>,
	views: Vec<Child>,
	/// Whether children that left hand their nodes to children that
	/// arrived: see [`Element::recycle_children`](crate::Element::recycle_children).
	recycle: bool,
}

impl Children {
	pub(super) fn new(slots: Vec<Slot>, views: Vec<Child>, recycle: bool) -> Self {
		debug_assert_eq!(slots.len(), views.len());
		Self {
			slots,
			views,
			recycle,
		}
	}

	/// Every child's view, rendering any memoized child, for a render that
	/// does not match children to nodes.
	fn into_views(self) -> Vec<AnyView> {
		self.views.into_iter().map(Child::into_view).collect()
	}
}

/// The children the DOM shows, in order, the memo each last showed, and the
/// placeholder after them that new children are placed before.
pub(super) struct ChildrenState {
	slots: Vec<Slot>,
	states: Vec<AnyViewState>,
	memos: Vec<Option<MemoKey>>,
	marker: types::Placeholder,
}

impl Render for Children {
	type State = ChildrenState;

	fn build(self) -> Self::State {
		sheet::batch(|| {
			let memos = self.views.iter().map(Child::key).collect();
			ChildrenState {
				slots: self.slots,
				states: self
					.views
					.into_iter()
					.map(|child| child.into_view().build())
					.collect(),
				memos,
				marker: Rndr::create_placeholder(),
			}
		})
	}

	fn rebuild(self, state: &mut Self::State) {
		sheet::batch(|| self.show(state));
	}
}

impl Children {
	/// Shows these children in `state`, keeping each node matched to a
	/// child and building the rest.
	fn show(self, state: &mut ChildrenState) {
		let Self {
			slots,
			views,
			recycle,
		} = self;

		// Most rebuilds keep every child where it was.
		if slots == state.slots {
			for ((child, node), shown) in views
				.into_iter()
				.zip(&mut state.states)
				.zip(&mut state.memos)
			{
				child.rebuild(node, shown);
			}

			return;
		}

		let reused = plan(&state.slots, &slots, recycle);
		// The kept children that need not move: the longest run whose
		// previous places already increase.
		let order: Vec<usize> = reused.iter().flatten().copied().collect();
		let mut keep = stable(&order).into_iter();
		let mut previous: Vec<Option<(AnyViewState, Option<MemoKey>)>> = state
			.states
			.drain(..)
			.zip(state.memos.drain(..))
			.map(Some)
			.collect();
		let mut states = Vec::with_capacity(views.len());
		let mut memos = Vec::with_capacity(views.len());
		let mut stays = Vec::with_capacity(views.len());

		for (child, reuse) in views.into_iter().zip(reused) {
			if let Some((mut node, mut shown)) = reuse.and_then(|old| previous[old].take()) {
				child.rebuild(&mut node, &mut shown);
				states.push(node);
				memos.push(shown);
				stays.push(keep.next().unwrap_or(false));
			} else {
				memos.push(child.key());
				states.push(child.into_view().build());
				stays.push(false);
			}
		}

		for (mut gone, _) in previous.into_iter().flatten() {
			gone.unmount();
		}

		// Each child that moved or is new goes just before the next child
		// that stayed, front to back, so the children between two that
		// stayed keep their order, and a list built from nothing is
		// appended in order, as a `Vec`'s is.
		let mut anchor = stays.iter().position(|&stays| stays);

		for index in 0..states.len() {
			if stays[index] {
				anchor = stays[index + 1..]
					.iter()
					.position(|&stays| stays)
					.map(|offset| index + 1 + offset);
				continue;
			}

			match anchor {
				Some(next) => {
					let (head, tail) = states.split_at_mut(next);

					if !tail[0].insert_before_this(&mut head[index]) {
						Rndr::try_mount_before(&mut head[index], state.marker.as_ref());
					}
				}
				None => {
					Rndr::try_mount_before(&mut states[index], state.marker.as_ref());
				}
			}
		}

		state.slots = slots;
		state.states = states;
		state.memos = memos;
	}
}

impl Mountable for ChildrenState {
	fn unmount(&mut self) {
		for state in &mut self.states {
			state.unmount();
		}

		self.marker.unmount();
	}

	fn mount(&mut self, parent: &types::Element, marker: Option<&types::Node>) {
		for state in &mut self.states {
			state.mount(parent, marker);
		}

		self.marker.mount(parent, marker);
	}

	fn insert_before_this(&self, child: &mut dyn Mountable) -> bool {
		self.states
			.iter()
			.any(|state| state.insert_before_this(child))
			|| self.marker.insert_before_this(child)
	}

	fn elements(&self) -> Vec<types::Element> {
		self.states.iter().flat_map(Mountable::elements).collect()
	}
}

/// Attributes added to every child leave the children matched by position,
/// as a `Vec` of them is: the renderer adds none.
impl AddAnyAttr for Children {
	type Output<SomeNewAttr: Attribute> = <Vec<AnyView> as AddAnyAttr>::Output<SomeNewAttr>;

	fn add_any_attr<NewAttr: Attribute>(self, attr: NewAttr) -> Self::Output<NewAttr> {
		self.into_views().add_any_attr(attr)
	}
}

/// The markup is a `Vec`'s, so a server render hydrates either way.
impl RenderHtml for Children {
	type AsyncOutput = Self;
	type Owned = Self;

	const MIN_LENGTH: usize = 0;

	fn dry_resolve(&mut self) {
		for child in &mut self.views {
			if let Child::View(view) = child {
				view.dry_resolve();
			}
		}
	}

	async fn resolve(self) -> Self::AsyncOutput {
		let mut views = Vec::with_capacity(self.views.len());

		for child in self.views {
			views.push(Child::View(child.into_view().resolve().await));
		}

		Self { views, ..self }
	}

	fn html_len(&self) -> usize {
		self.views
			.iter()
			.map(|child| match child {
				Child::View(view) => view.html_len(),
				Child::Deferred(_) => 0,
			})
			.sum()
	}

	fn to_html_with_buf(
		self,
		buf: &mut String,
		position: &mut Position,
		flags: RenderFlags,
		extra_attrs: Vec<AnyAttribute>,
	) {
		self.into_views()
			.to_html_with_buf(buf, position, flags, extra_attrs);
	}

	fn to_html_async_with_buf<const OUT_OF_ORDER: bool>(
		self,
		buf: &mut StreamBuilder,
		position: &mut Position,
		flags: RenderFlags,
		extra_attrs: Vec<AnyAttribute>,
	) {
		self.into_views()
			.to_html_async_with_buf::<OUT_OF_ORDER>(buf, position, flags, extra_attrs);
	}

	fn hydrate<const FROM_SERVER: bool>(
		self,
		cursor: &Cursor,
		position: &PositionState,
	) -> Self::State {
		let memos = self.views.iter().map(Child::key).collect();
		let states = sheet::batch(|| {
			self.views
				.into_iter()
				.map(|child| child.into_view().hydrate::<FROM_SERVER>(cursor, position))
				.collect()
		});
		let marker = cursor.next_placeholder(position);
		position.set(Position::NextChild);

		ChildrenState {
			slots: self.slots,
			states,
			memos,
			marker,
		}
	}

	async fn hydrate_async(self, cursor: &Cursor, position: &PositionState) -> Self::State {
		let mut states = Vec::with_capacity(self.views.len());
		let memos = self.views.iter().map(Child::key).collect();

		for child in self.views {
			states.push(child.into_view().hydrate_async(cursor, position).await);
		}

		let marker = cursor.next_placeholder(position);
		position.set(Position::NextChild);

		ChildrenState {
			slots: self.slots,
			states,
			memos,
			marker,
		}
	}

	fn into_owned(self) -> Self::Owned {
		self
	}
}
