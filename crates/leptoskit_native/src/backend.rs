//! The mutation stream the diff produces, and the backend contract that
//! consumes it.
//!
//! This is the React Native Fabric model: the renderer never touches widgets
//! directly. It commits a list of mutations — create, update props, update
//! layout, insert, remove, delete — and the platform backend applies them to
//! real widgets in one batched transaction.

use leptoskit_yoga::NodeId;

use crate::props::NativeKind;
use crate::props::NativeProps;
use crate::props::SharedTextMeasurer;

#[cfg(feature = "serde")]
mod limits;

/// One change to the native widget tree.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Mutation {
	/// Creates a widget.
	Create {
		/// The id of the created widget.
		id: NodeId,
		/// The widget kind.
		kind: NativeKind,
		/// The initial properties, boxed so that the small mutations (layout,
		/// insert, remove, delete) do not take a whole set of props' space.
		props: Box<NativeProps>,
	},
	/// Updates a widget's properties.
	UpdateProps {
		/// The id of the widget.
		id: NodeId,
		/// The full replacement properties, boxed as in `Create`.
		props: Box<NativeProps>,
	},
	/// Updates a widget's frame after layout.
	UpdateLayout {
		/// The id of the widget.
		id: NodeId,
		/// The x offset within the parent.
		x: f32,
		/// The y offset within the parent.
		y: f32,
		/// The border-box width.
		width: f32,
		/// The border-box height.
		height: f32,
	},
	/// Inserts a child into a parent at an index.
	InsertChild {
		/// The parent widget id.
		parent: NodeId,
		/// The child widget id.
		child: NodeId,
		/// The insertion index.
		index: usize,
	},
	/// Removes a child from its parent.
	RemoveChild {
		/// The parent widget id.
		parent: NodeId,
		/// The child widget id.
		child: NodeId,
	},
	/// Deletes a widget that no longer has a parent.
	Delete {
		/// The id of the deleted widget.
		id: NodeId,
	},
}

/// A batch of mutations produced by one commit.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MutationList {
	mutations: Vec<Mutation>,
}

impl MutationList {
	/// An empty list.
	pub fn new() -> Self {
		Self::default()
	}

	/// An empty list with pre-allocated capacity.
	pub fn with_capacity(capacity: usize) -> Self {
		Self {
			mutations: Vec::with_capacity(capacity),
		}
	}

	/// Appends a mutation.
	pub fn push(&mut self, mutation: Mutation) {
		self.mutations.push(mutation);
	}

	/// Extends from another list.
	pub fn extend(&mut self, other: MutationList) {
		self.mutations.extend(other.mutations);
	}

	/// The mutations, in application order.
	pub fn mutations(&self) -> &[Mutation] {
		&self.mutations
	}

	/// The number of mutations in the batch.
	pub fn len(&self) -> usize {
		self.mutations.len()
	}

	/// Whether the batch is empty.
	pub fn is_empty(&self) -> bool {
		self.mutations.is_empty()
	}

	/// Consumes the list into its mutations.
	pub fn into_mutations(self) -> Vec<Mutation> {
		self.mutations
	}

	/// The widget this batch moves keyboard focus to: the last one created
	/// or updated with a [`focus_request`](crate::RareProps::focus_request)
	/// that the batch does not also delete.
	///
	/// The surface sends a request with the commit that makes it and leaves
	/// it out of every later one, so a backend moves focus here once it has
	/// applied the batch and needs no memory of earlier requests.
	pub fn focus_target(&self) -> Option<NodeId> {
		let mut asked = Vec::new();

		for mutation in &self.mutations {
			match mutation {
				Mutation::Create { id, props, .. } | Mutation::UpdateProps { id, props }
					if props.focus_request.is_some() =>
				{
					asked.push(*id);
				}
				Mutation::Delete { id } => asked.retain(|asked| asked != id),
				_ => {}
			}
		}

		asked.pop()
	}
}

/// The platform contract: one method per mutation, applied in batch order.
///
/// Implementations map each call onto real widgets — `UIView`s, Android
/// views, `NSView`s — and never render HTML.
pub trait NativeBackend {
	/// Caps undrained batches in recording backends, retaining any stricter
	/// existing limit. Sandbox hosts call this before guest execution;
	/// ordinary widget backends do not retain a mutation log.
	fn limit_mutation_log(&mut self, _bytes: usize) {}

	/// Whether this backend shows `Modal` and `Popover` as overlays of its
	/// own: a sheet, a popup window, a layer drawn last.
	///
	/// Such a backend is told the real kind, and an open overlay's frame is
	/// in viewport coordinates. Every other backend is given a plain `View`
	/// whose frame, relative to its parent as usual, covers the viewport or
	/// sits beside the anchor. That shows the overlay in the right place
	/// over the siblings before it, without the rest of what an overlay
	/// does: an ancestor that clips or scrolls still cuts it off, the screen
	/// behind stays usable, and nothing asks to dismiss it.
	fn presents_overlays(&self) -> bool {
		false
	}

	/// Whether an open popover stays where it was shown when the page around
	/// its anchor scrolls. The surface then gives it a new frame at each
	/// scroll; see [`NativeSurface::follow_scroll`](crate::NativeSurface::follow_scroll).
	///
	/// Only a backend that [presents overlays](Self::presents_overlays) is
	/// asked, and most platforms move a popover with its anchor themselves.
	fn popovers_stay_put(&self) -> bool {
		false
	}

	/// How much of a scroll view's width the bar beside its content takes, in
	/// layout units. Such a bar shows while there is more content than the
	/// view is high, and the content is laid out in what is left, as in a
	/// browser. Zero where bars float over the content.
	fn scroll_bar_width(&self) -> f32 {
		0.0
	}

	/// A terminal recording error, checked by sandbox hosts after rendering
	/// and before entering the guest again. Ordinary widget backends have none.
	fn render_error(&self) -> Option<&'static str> {
		None
	}

	/// Whether a Rive image is actually onscreen, including native scrolling.
	/// Hosts should suspend their display callback while the window is
	/// inactive.
	fn rive_visible(&self, _id: NodeId) -> bool {
		true
	}

	/// Uploads borrowed premultiplied RGBA into a native image widget.
	/// Returning false reports unsupported presentation; the buffer cannot be
	/// retained.
	fn present_rive(&mut self, _id: NodeId, _frame: &leptoskit_rive::Frame<'_>) -> bool {
		false
	}
	/// Applies a whole mutation batch.
	///
	/// The default forwards each mutation to the individual methods, which is
	/// correct for every backend; override it only to wrap the batch in a
	/// platform transaction.
	fn apply(&mut self, mutations: &MutationList) {
		for mutation in mutations.mutations() {
			self.apply_one(mutation);
		}
	}

	/// Applies an owned mutation batch, allowing recording backends to take
	/// ownership of the batch without cloning every `NativeProps`.
	fn apply_owned(&mut self, mutations: MutationList) {
		self.apply(&mutations);
	}

	/// Applies a single mutation.
	fn apply_one(&mut self, mutation: &Mutation) {
		match mutation {
			Mutation::Create { id, kind, props } => self.create(*id, *kind, props),
			Mutation::UpdateProps { id, props } => self.update_props(*id, props),
			Mutation::UpdateLayout {
				id,
				x,
				y,
				width,
				height,
			} => self.update_layout(*id, *x, *y, *width, *height),
			Mutation::InsertChild {
				parent,
				child,
				index,
			} => self.insert_child(*parent, *child, *index),
			Mutation::RemoveChild { parent, child } => self.remove_child(*parent, *child),
			Mutation::Delete { id } => self.delete(*id),
		}
	}

	/// Creates a widget.
	fn create(&mut self, id: NodeId, kind: NativeKind, props: &NativeProps);

	/// Replaces a widget's properties.
	fn update_props(&mut self, id: NodeId, props: &NativeProps);

	/// Sets a widget's frame.
	fn update_layout(&mut self, id: NodeId, x: f32, y: f32, width: f32, height: f32);

	/// Inserts a child widget.
	fn insert_child(&mut self, parent: NodeId, child: NodeId, index: usize);

	/// Removes a child widget.
	fn remove_child(&mut self, parent: NodeId, child: NodeId);

	/// Deletes a widget.
	fn delete(&mut self, id: NodeId);

	/// The backend's immutable text-metric snapshot, used during layout.
	/// After changing the host font environment, call
	/// [`NativeSurface::refresh_text_measurer`](crate::NativeSurface::refresh_text_measurer)
	/// to replace existing snapshots and invalidate cached measurements.
	fn text_measurer(&self) -> SharedTextMeasurer;

	/// Applies the host's explicit color scheme to platform control chrome.
	/// Backends without native appearance support keep the default no-op.
	fn set_dark_mode(&mut self, _dark: bool) {}
}

/// A backend that records every mutation instead of touching widgets.
///
/// Used by tests, snapshot suites, and the wasm host's recording mode.
#[derive(Default)]
pub struct HeadlessBackend {
	log: Vec<Mutation>,
	measurer: Option<SharedTextMeasurer>,
	overlays: bool,
	fixed_popovers: bool,
	scroll_bar_width: f32,
	#[cfg(feature = "serde")]
	log_budget: Option<limits::LogBudget>,
}

impl std::fmt::Debug for HeadlessBackend {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("HeadlessBackend")
			.field("log", &self.log)
			.finish_non_exhaustive()
	}
}

impl HeadlessBackend {
	/// A backend that records mutations and measures text with the
	/// approximation.
	pub fn new() -> Self {
		Self::default()
	}

	/// Records `Modal` and `Popover` as a backend that presents overlays
	/// itself is told of them; see [`NativeBackend::presents_overlays`].
	#[must_use]
	pub fn presenting_overlays(mut self) -> Self {
		self.overlays = true;
		self
	}

	/// Presents overlays, and leaves an open popover where it is when a page
	/// scrolls; see [`NativeBackend::popovers_stay_put`].
	#[must_use]
	pub fn with_popovers_that_stay_put(mut self) -> Self {
		self.overlays = true;
		self.fixed_popovers = true;
		self
	}

	/// Lays scroll views out as a backend whose scroll bars take `width` from
	/// the content; see [`NativeBackend::scroll_bar_width`].
	#[must_use]
	pub fn with_scroll_bars(mut self, width: f32) -> Self {
		self.set_scroll_bar_width(width);
		self
	}

	/// Changes what [`Self::with_scroll_bars`] set, as plugging in a mouse
	/// does on macOS. Call
	/// [`NativeSurface::scroll_bars_changed`](crate::NativeSurface::scroll_bars_changed)
	/// after it.
	pub fn set_scroll_bar_width(&mut self, width: f32) {
		self.scroll_bar_width = width;
	}

	/// Limits undrained mutation batches by their JSON byte size. Exceeding
	/// the limit stops recording and sets [`NativeBackend::render_error`];
	/// callers must discard the failed renderer rather than apply partial
	/// output.
	#[cfg(feature = "serde")]
	#[must_use]
	pub fn with_log_limit(mut self, bytes: usize) -> Self {
		self.limit_mutation_log(bytes);
		self
	}

	/// Overrides the text measurer.
	#[must_use]
	pub fn with_text_measurer(mut self, measurer: SharedTextMeasurer) -> Self {
		self.measurer = Some(measurer);
		self
	}

	/// Replaces the text measurer, for hosts that learn their fonts after
	/// creating the backend.
	pub fn set_text_measurer(&mut self, measurer: SharedTextMeasurer) {
		self.measurer = Some(measurer);
	}

	/// Every mutation applied so far.
	pub fn log(&self) -> &[Mutation] {
		&self.log
	}

	/// About how many bytes the recorded mutations serialize to, erring on the
	/// high side, for a host that drains them sooner when there are many. Zero
	/// without a log limit, which is what counts them.
	#[cfg(feature = "serde")]
	pub fn undrained_bytes(&self) -> usize {
		self.log_budget.as_ref().map_or(0, limits::LogBudget::spent)
	}

	/// Clears the log.
	pub fn clear(&mut self) {
		self.log.clear();

		#[cfg(feature = "serde")]
		if let Some(budget) = &mut self.log_budget {
			budget.drain();
		}
	}

	/// Transfers recorded mutations to an external native widget host.
	pub fn take_log(&mut self) -> Vec<Mutation> {
		#[cfg(feature = "serde")]
		if let Some(budget) = &mut self.log_budget {
			budget.drain();
		}

		std::mem::take(&mut self.log)
	}
}

impl NativeBackend for HeadlessBackend {
	fn scroll_bar_width(&self) -> f32 {
		self.scroll_bar_width
	}

	fn presents_overlays(&self) -> bool {
		self.overlays
	}

	fn popovers_stay_put(&self) -> bool {
		self.fixed_popovers
	}

	#[cfg(feature = "serde")]
	fn limit_mutation_log(&mut self, bytes: usize) {
		if let Some(budget) = &mut self.log_budget {
			budget.restrict(bytes, &self.log);
		} else {
			let mut budget = limits::LogBudget::new(bytes);
			budget.admit(&[], &self.log);
			self.log_budget = Some(budget);
		}
	}

	fn render_error(&self) -> Option<&'static str> {
		#[cfg(feature = "serde")]
		if self
			.log_budget
			.as_ref()
			.is_some_and(limits::LogBudget::exceeded)
		{
			return Some("render mutation limit exceeded; reload the guest");
		}

		None
	}

	fn apply(&mut self, mutations: &MutationList) {
		#[cfg(feature = "serde")]
		if let Some(budget) = &mut self.log_budget
			&& !budget.admit(&self.log, mutations.mutations())
		{
			return;
		}

		self.log.reserve(mutations.len());

		for mutation in mutations.mutations() {
			self.apply_one(mutation);
		}
	}

	fn apply_owned(&mut self, mutations: MutationList) {
		#[cfg(feature = "serde")]
		if let Some(budget) = &mut self.log_budget
			&& !budget.admit(&self.log, mutations.mutations())
		{
			return;
		}

		let batch = mutations.into_mutations();

		if self.log.is_empty() {
			self.log = batch;
		} else {
			self.log.extend(batch);
		}
	}

	fn create(&mut self, id: NodeId, kind: NativeKind, props: &NativeProps) {
		self.log.push(Mutation::Create {
			id,
			kind,
			props: Box::new(props.clone()),
		});
	}

	fn update_props(&mut self, id: NodeId, props: &NativeProps) {
		self.log.push(Mutation::UpdateProps {
			id,
			props: Box::new(props.clone()),
		});
	}

	fn update_layout(&mut self, id: NodeId, x: f32, y: f32, width: f32, height: f32) {
		self.log.push(Mutation::UpdateLayout {
			id,
			x,
			y,
			width,
			height,
		});
	}

	fn insert_child(&mut self, parent: NodeId, child: NodeId, index: usize) {
		self.log.push(Mutation::InsertChild {
			parent,
			child,
			index,
		});
	}

	fn remove_child(&mut self, parent: NodeId, child: NodeId) {
		self.log.push(Mutation::RemoveChild { parent, child });
	}

	fn delete(&mut self, id: NodeId) {
		self.log.push(Mutation::Delete { id });
	}

	fn text_measurer(&self) -> SharedTextMeasurer {
		static DEFAULT_MEASURER: std::sync::LazyLock<SharedTextMeasurer> =
			std::sync::LazyLock::new(|| {
				std::sync::Arc::new(crate::props::ApproxTextMeasurer::new())
			});

		self.measurer
			.clone()
			.unwrap_or_else(|| std::sync::Arc::clone(&DEFAULT_MEASURER))
	}
}
