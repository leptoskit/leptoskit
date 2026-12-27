//! Exact Yoga geometry with native child controls and retained GTK snapshots.

use std::cell::Cell;
use std::cell::RefCell;
use std::fmt::Write as _;
use std::rc::Rc;

use gtk::glib;
use gtk::graphene;
use gtk::gsk;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use leptoskit_native::Color;
use leptoskit_native::NativeProps;

type ResizeListener = Rc<dyn Fn(i32, i32)>;
type MapListener = Rc<dyn Fn(bool)>;

/// A frame inside a scroll view's content with at least this many children
/// draws only those near what the scroll view shows.
const CULLED_CHILDREN: usize = 16;

/// How long an animated scroll takes, in microseconds: a quarter second, as
/// Android's `smoothScrollTo` takes.
const SCROLL_DURATION_US: f64 = 250_000.0;

#[derive(Clone)]
pub(crate) struct Child {
	pub widget: gtk::Widget,
	pub rect: graphene::Rect,
	pub native: bool,
}

mod imp {
	use super::*;

	#[derive(Default)]
	pub struct Frame {
		pub(super) children: RefCell<Vec<Child>>,
		/// The index of the child placed last. Layout reports children in
		/// order, so the next one to place is usually just after it.
		pub(super) placed: Cell<usize>,
		pub(super) props: RefCell<NativeProps>,
		pub(super) extent: Cell<Option<(i32, i32)>>,
		pub(super) resize: RefCell<Option<ResizeListener>>,
		/// Told when GTK maps the frame, with `true`, or unmaps it. Signal
		/// handlers would do, but each costs a few thousand instructions to
		/// connect and to drop again, for every node.
		pub(super) map: RefCell<Option<MapListener>>,
		pub(super) last_size: Cell<(i32, i32)>,
		/// Popovers hanging from this frame. GTK leaves presenting them to
		/// the widget they hang from.
		pub(super) popovers: RefCell<Vec<gtk::Popover>>,
		/// The text a [`crate::text::Text`] frame draws.
		pub(super) text: RefCell<Option<Box<crate::text::Painter>>>,
		/// The horizontal and vertical scroll positions of the viewport this
		/// frame scrolls in, when it is a scroll view's content.
		pub(super) scrolled: RefCell<Option<[gtk::Adjustment; 2]>>,
		/// The frames inside this scroll view content that drew only some of
		/// their children, drawn again when it scrolls.
		pub(super) culling: RefCell<Vec<glib::WeakRef<super::Frame>>>,
		/// The scroll view content this frame last drew some children for.
		pub(super) scroller: glib::WeakRef<super::Frame>,
		/// Counts the scrolls given to the viewport this frame is the
		/// content of. An animated scroll stops once a later one starts.
		pub(super) scrolls: Cell<u64>,
	}

	#[glib::object_subclass]
	impl ObjectSubclass for Frame {
		type ParentType = gtk::Widget;
		type Type = super::Frame;

		const NAME: &'static str = "LeptoskitYogaFrame";

		fn class_init(klass: &mut Self::Class) {
			skip_unwatched_notify::<Self>(klass);
		}
	}

	impl Frame {
		/// What a scroll view shows of this frame, half a page more each
		/// way, or `None` when it draws all of its children.
		fn shown(&self) -> Option<graphene::Rect> {
			if self.scrolled.borrow().is_some() {
				return self.viewport_shown();
			}

			// Only a frame with many children gains from drawing some.
			if self.children.borrow().len() < CULLED_CHILDREN {
				return None;
			}

			let obj = self.obj();
			let mut ancestor = obj.parent();

			while let Some(widget) = ancestor {
				if let Some(scroller) = widget.downcast_ref::<super::Frame>()
					&& let Some(shown) = scroller.imp().viewport_shown()
				{
					let origin = scroller
						.compute_point(&*obj, &graphene::Point::new(shown.x(), shown.y()))?;

					if self.scroller.upgrade().as_ref() != Some(scroller) {
						self.scroller.set(Some(scroller));
						scroller.imp().culling.borrow_mut().push(obj.downgrade());
					}

					return Some(graphene::Rect::new(
						origin.x(),
						origin.y(),
						shown.width(),
						shown.height(),
					));
				}

				ancestor = widget.parent();
			}

			None
		}

		/// What the viewport this frame scrolls in shows of it, half a page
		/// more each way, when it is a scroll view's content.
		fn viewport_shown(&self) -> Option<graphene::Rect> {
			let scrolled = self.scrolled.borrow();
			let [horizontal, vertical] = scrolled.as_ref()?;
			let (width, height) = (horizontal.page_size(), vertical.page_size());

			if width <= 0.0 || height <= 0.0 {
				return None;
			}

			Some(graphene::Rect::new(
				(horizontal.value() - width / 2.0) as f32,
				(vertical.value() - height / 2.0) as f32,
				(width * 2.0) as f32,
				(height * 2.0) as f32,
			))
		}

		fn mapped(&self, mapped: bool) {
			let listener = self.map.borrow().clone();

			if let Some(listener) = listener {
				listener(mapped);
			}
		}
	}

	impl ObjectImpl for Frame {
		fn dispose(&self) {
			for child in self.children.take() {
				child.widget.unparent();
			}

			for popover in self.popovers.take() {
				popover.unparent();
			}
		}
	}

	impl WidgetImpl for Frame {
		fn map(&self) {
			self.parent_map();
			self.mapped(true);
		}

		fn unmap(&self) {
			self.parent_unmap();
			self.mapped(false);
		}

		fn direction_changed(&self, previous: gtk::TextDirection) {
			self.parent_direction_changed(previous);

			if let Some(text) = self.text.borrow_mut().as_mut() {
				text.forget_layout();
				self.obj().queue_draw();
			}
		}

		fn contains(&self, x: f64, y: f64) -> bool {
			let obj = self.obj();
			let props = self.props.borrow();
			let bounds = graphene::Rect::new(0.0, 0.0, obj.width() as f32, obj.height() as f32);
			gsk::RoundedRect::from_rect(bounds, props.corner_radius.unwrap_or(0.0))
				.contains_point(graphene::Point::new(x as f32, y as f32))
		}

		fn measure(&self, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
			let size = self
				.extent
				.get()
				.map_or(0, |(width, height)| match orientation {
					gtk::Orientation::Horizontal => width,
					_ => height,
				});
			(size, size, -1, -1)
		}

		fn size_allocate(&self, width: i32, height: i32, _baseline: i32) {
			if let Some(text) = self.text.borrow().as_ref() {
				text.allocate(width);
			}

			for child in self.children.borrow().iter() {
				let rect = if child.native {
					graphene::Rect::new(0.0, 0.0, width as f32, height as f32)
				} else {
					child.rect
				};

				let target_width = rect.width().round().max(0.0) as i32;
				let target_height = rect.height().round().max(0.0) as i32;
				// Measure the width without a height constraint. GTK 4.14
				// answers a width-for-height query for a wrapping label with
				// a wider-than-allocated width, which then unwraps its text.
				let minimum_width = child.widget.measure(gtk::Orientation::Horizontal, -1).0;

				let allocated_width = minimum_width.max(target_width);
				let minimum_height = child
					.widget
					.measure(gtk::Orientation::Vertical, allocated_width)
					.0;
				let allocated_height = minimum_height.max(target_height);
				// GTK clamps native interiors to their toolkit minimum. The
				// zero-minimum outer frame clips tiny controls, preserving font
				// and chrome sizes instead of silently shrinking their
				// contents. Native controls center their text vertically, so
				// an oversized one is centered too: the clip then removes
				// chrome rather than the text Yoga measured.
				let overflow = if child.native {
					(allocated_height - target_height) / 2
				} else {
					0
				};

				let transform = gsk::Transform::new()
					.translate(&graphene::Point::new(rect.x(), rect.y() - overflow as f32));
				child
					.widget
					.allocate(allocated_width, allocated_height, -1, Some(transform));
			}

			for popover in self.popovers.borrow().iter() {
				popover.present();
			}

			if self.last_size.replace((width, height)) != (width, height)
				&& let Some(resize) = self.resize.borrow().clone()
			{
				let weak = self.obj().downgrade();
				glib::idle_add_local_once(move || {
					if let Some(frame) = weak.upgrade()
						&& frame.is_mapped()
						&& frame.imp().last_size.get() == (width, height)
					{
						resize(width, height);
					}
				});
			}
		}

		fn snapshot(&self, snapshot: &gtk::Snapshot) {
			let obj = self.obj();
			let props = self.props.borrow();
			let bounds = graphene::Rect::new(0.0, 0.0, obj.width() as f32, obj.height() as f32);
			let rounded = gsk::RoundedRect::from_rect(bounds, props.corner_radius.unwrap_or(0.0));
			let clip = props.clip.unwrap_or(false) || props.corner_radius.unwrap_or(0.0) > 0.0;

			if clip {
				snapshot.push_rounded_clip(&rounded);
			}

			if let Some(color) = props.background {
				snapshot.append_color(&rgba(color), &bounds);
			}

			let shown = self.shown();

			for child in self.children.borrow().iter() {
				// A scroll view's content draws only the children near what
				// the viewport shows.
				let near = shown.is_none_or(|shown| {
					child
						.widget
						.compute_bounds(&*obj)
						.is_none_or(|bounds| bounds.intersection(&shown).is_some())
				});

				if near && child.widget.is_visible() {
					// Native controls may be allocated beyond the frame; clip
					// their chrome. A drawing paints past its frame unless the
					// frame itself clips, as on every platform.
					let clip_child = child.native
						&& !child.widget.is::<super::Frame>()
						&& !child.widget.is::<crate::vector::Vector>();

					if clip_child {
						snapshot.push_clip(&bounds);
					}

					obj.snapshot_child(&child.widget, snapshot);

					if clip_child {
						snapshot.pop();
					}
				}
			}

			// Text stays in its frame, as a native control does. A field's hint
			// goes over the field, which may have a background of its own.
			if let Some(text) = self.text.borrow_mut().as_mut() {
				snapshot.push_clip(&bounds);
				text.snapshot(obj.upcast_ref(), snapshot);
				snapshot.pop();
			}

			// Paint each edge independently so `border-t` / `border-l-2` match
			// the web and terminal. Uniform `border` still fills every side.
			if let Some(color) = props.border_color {
				let edges = props.border_edges();

				if edges.any() {
					snapshot.append_border(
						&rounded,
						&[edges.top, edges.right, edges.bottom, edges.left],
						&[rgba(color); 4],
					);
				}
			}

			if clip {
				snapshot.pop();
			}
		}
	}
}

glib::wrapper! {
	pub struct Frame(ObjectSubclass<imp::Frame>)
		@extends gtk::Widget, @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

/// Skips notifying a change to a property nobody watches.
///
/// Subclassing in Rust gives every class `notify` and
/// `dispatch_properties_changed` hooks of its own, and with them the object
/// system emits `notify` for each change even when nothing listens. GTK
/// changes a widget's parent, root and state several times while showing
/// it, and each change cost a few thousand instructions. Neither hook is
/// overridden here, so the class takes its parent's back.
#[allow(unsafe_code)]
pub(crate) fn skip_unwatched_notify<T: ObjectSubclass>(klass: &mut T::Class) {
	// SAFETY: a class struct begins with its parent's and so with
	// `GObjectClass`. GLib initializes a parent class before its subclass,
	// and glib records it in `type_data` before calling `class_init`.
	unsafe {
		let parent = &*T::type_data()
			.as_ref()
			.parent_class()
			.cast::<glib::gobject_ffi::GObjectClass>();
		let class = &mut *std::ptr::from_mut(klass).cast::<glib::gobject_ffi::GObjectClass>();
		class.notify = parent.notify;
		class.dispatch_properties_changed = parent.dispatch_properties_changed;
	}
}

/// Lets a widget be a [`Frame`] with a role and CSS name of its own.
pub(crate) trait FrameImpl: WidgetImpl {}

// SAFETY: `Frame` keeps GLib's default class and instance structs, so a
// subclass's structs begin with `Frame`'s, as `IsSubclassable` requires.
#[allow(unsafe_code)]
unsafe impl<T: FrameImpl> IsSubclassable<T> for Frame {}

impl Frame {
	/// Changes the text this frame draws, making its painter when first
	/// needed.
	pub(crate) fn paint_text<R>(&self, change: impl FnOnce(&mut crate::text::Painter) -> R) -> R {
		change(
			self.imp()
				.text
				.borrow_mut()
				.get_or_insert_with(Box::default),
		)
	}

	pub fn set_resize_listener(&self, listener: impl Fn(i32, i32) + 'static) {
		self.imp().resize.replace(Some(Rc::new(listener)));
	}

	/// Moves each adjustment of the viewport this frame is the content of to
	/// its value. When `animated`, and the frame is on screen, they move over
	/// a quarter second, easing out, as Android's `smoothScrollTo` and
	/// UIKit's animated `setContentOffset` do: GTK animates no adjustment of
	/// its own. Returns whether they moved already.
	///
	/// The animation stops when another scroll is given, or when something
	/// else, such as the person's own scrolling, moves an adjustment.
	pub(crate) fn scroll(&self, targets: [(gtk::Adjustment, f64); 2], animated: bool) -> bool {
		let imp = self.imp();
		let scroll = imp.scrolls.get().wrapping_add(1);
		imp.scrolls.set(scroll);

		if !animated || !self.is_mapped() {
			for (adjustment, value) in &targets {
				adjustment.set_value(*value);
			}

			return true;
		}

		let from = targets.each_ref().map(|(adjustment, _)| adjustment.value());
		let shown = Cell::new(from);
		let start = Cell::new(None);
		self.add_tick_callback(move |frame, clock| {
			let moved = targets
				.iter()
				.zip(shown.get())
				.any(|((adjustment, _), value)| (adjustment.value() - value).abs() > 0.5);

			if frame.imp().scrolls.get() != scroll || moved {
				return glib::ControlFlow::Break;
			}

			let now = clock.frame_time();
			let begun = start.get().unwrap_or(now);
			start.set(Some(begun));
			let progress = ((now - begun) as f64 / SCROLL_DURATION_US).min(1.0);
			let eased = 1.0 - (1.0 - progress).powi(3);
			let mut values = from;

			for (((adjustment, to), from), value) in targets.iter().zip(from).zip(&mut values) {
				adjustment.set_value((to - from).mul_add(eased, from));
				// The adjustment keeps the value within its range.
				*value = adjustment.value();
			}

			shown.set(values);

			if progress < 1.0 {
				glib::ControlFlow::Continue
			} else {
				glib::ControlFlow::Break
			}
		});

		false
	}

	/// Draws only the children near what `viewport` shows of this frame, its
	/// content, and draws again whenever it scrolls.
	///
	/// GTK draws every child a frame snapshots: the Cairo renderer draws the
	/// text of a thousand cards to show the twenty in view, and every
	/// renderer takes a snapshot of all of them.
	pub(crate) fn draw_shown(&self, viewport: &gtk::Viewport) {
		let (Some(horizontal), Some(vertical)) = (viewport.hadjustment(), viewport.vadjustment())
		else {
			return;
		};

		for adjustment in [&horizontal, &vertical] {
			let weak = self.downgrade();
			adjustment.connect_value_changed(move |_| {
				if let Some(frame) = weak.upgrade() {
					frame.scrolled();
				}
			});
			let weak = self.downgrade();
			adjustment.connect_changed(move |_| {
				if let Some(frame) = weak.upgrade() {
					frame.scrolled();
				}
			});
		}

		self.imp().scrolled.replace(Some([horizontal, vertical]));
	}

	/// Draws this scroll view content again, and every frame in it that drew
	/// only some of its children.
	fn scrolled(&self) {
		self.queue_draw();
		self.imp().culling.borrow_mut().retain(|weak| {
			let Some(frame) = weak.upgrade() else {
				return false;
			};
			// A frame since moved out of this content is drawn whole again
			// or for its new scroll view.
			let inside = frame.imp().scroller.upgrade().as_ref() == Some(self);

			if inside {
				frame.queue_draw();
			}

			inside
		});
	}

	/// Calls `listener` with `true` each time GTK maps this frame, and with
	/// `false` each time it unmaps it.
	pub(crate) fn set_map_listener(&self, listener: impl Fn(bool) + 'static) {
		self.imp().map.replace(Some(Rc::new(listener)));
	}

	pub fn new() -> Self {
		glib::Object::new()
	}

	/// A frame whose subtree is presented only through its parent's
	/// accessible label, such as a Pressable's content. GTK never presents
	/// this role or its descendants, and unlike the hidden state, which newer
	/// GTK releases reset whenever a widget maps, the role is permanent.
	pub fn decorative() -> Self {
		glib::Object::builder()
			.property("accessible-role", gtk::AccessibleRole::None)
			.build()
	}

	pub fn put(
		&self,
		widget: &impl IsA<gtk::Widget>,
		rect: graphene::Rect,
		index: usize,
		native: bool,
	) {
		let widget = widget.as_ref();
		let next = self
			.imp()
			.children
			.borrow()
			.get(index)
			.map(|child| child.widget.clone());
		widget.insert_before(self, next.as_ref());
		let mut children = self.imp().children.borrow_mut();
		let index = index.min(children.len());
		children.insert(
			index,
			Child {
				widget: widget.clone(),
				rect,
				native,
			},
		);
		self.queue_allocate();
	}

	pub fn remove(&self, widget: &impl IsA<gtk::Widget>) {
		let widget = widget.as_ref();
		let mut children = self.imp().children.borrow_mut();

		// Children usually go last to first.
		if let Some(index) = children.iter().rposition(|child| child.widget == *widget) {
			children.remove(index);
		}

		drop(children);

		if widget.parent().as_ref() == Some(self.upcast_ref()) {
			widget.unparent();
		}

		self.queue_allocate();
	}

	/// Makes a popover this frame's own, placed in this frame's coordinates.
	pub(crate) fn hang(&self, popover: &gtk::Popover) {
		popover.set_parent(self);
		self.imp().popovers.borrow_mut().push(popover.clone());
	}

	/// Lets go of a popover hung with [`Frame::hang`].
	pub(crate) fn unhang(&self, popover: &gtk::Popover) {
		self.imp()
			.popovers
			.borrow_mut()
			.retain(|hung| hung != popover);

		if popover.parent().as_ref() == Some(self.upcast_ref()) {
			popover.unparent();
		}
	}

	pub fn position(&self, widget: &impl IsA<gtk::Widget>, rect: graphene::Rect) {
		let imp = self.imp();
		let mut children = imp.children.borrow_mut();
		// Start after the child placed last and wrap around: placing the
		// children of a long list in order then finds each at once.
		let start = imp.placed.get().saturating_add(1).min(children.len());
		let found = (start..children.len())
			.chain(0..start)
			.find(|&index| children[index].widget == *widget.as_ref());

		if let Some(index) = found {
			children[index].rect = rect;
			imp.placed.set(index);
		}

		drop(children);
		self.queue_allocate();
	}

	pub fn style(&self, props: &NativeProps) {
		// GTK picking clips against its CSS padding box, whereas GSK clips
		// snapshots. Set the same radius in both paths so rounded corners
		// reject pointer input as well as invisible pixels.
		let radius = self.imp().props.borrow().corner_radius;

		if radius != props.corner_radius {
			if let Some(class) = corner_class(radius) {
				self.remove_css_class(&class);
			}

			if let Some(class) = corner_class(props.corner_radius) {
				round(&self.display(), props.corner_radius.unwrap_or(0.0));
				self.add_css_class(&class);
			}
		}

		self.imp().props.replace(props.clone());
		self.set_opacity(f64::from(props.opacity.unwrap_or(1.0)));
		self.set_visible(!props.hidden.unwrap_or(false));
		self.set_sensitive(props.enabled.unwrap_or(true));
		self.set_overflow(
			if props.clip.unwrap_or(false) || props.corner_radius.unwrap_or(0.0) > 0.0 {
				gtk::Overflow::Hidden
			} else {
				gtk::Overflow::Visible
			},
		);
		self.queue_draw();
	}

	/// The props this frame last drew with.
	#[cfg(test)]
	pub(crate) fn props(&self) -> NativeProps {
		self.imp().props.borrow().clone()
	}

	/// The size last given to [`Self::set_extent`].
	pub fn extent(&self) -> Option<(i32, i32)> {
		self.imp().extent.get()
	}

	pub fn set_extent(&self, width: i32, height: i32) {
		self.imp().extent.set(Some((width, height)));
		self.queue_resize();
	}
}

impl Default for Frame {
	fn default() -> Self {
		Self::new()
	}
}

thread_local! {
	static CORNERS: RefCell<Corners> = RefCell::default();
}

/// The stylesheet on each display that rounds frames, and the radii it has
/// a rule for.
///
/// A frame takes a class from it rather than a stylesheet of its own. GTK
/// keeps a style cascade for each widget with its own stylesheet; it shares
/// no computed style with any other widget, so every child of a rounded
/// card had its style computed afresh, and dropping a cascade searches the
/// signal handlers of all the others.
#[derive(Default)]
struct Corners {
	sheets: Vec<(gtk::gdk::Display, gtk::CssProvider)>,
	/// The radii, as their bits, in order.
	radii: Vec<u32>,
}

/// The class that gives a frame `radius` pixel corners, if it has any.
fn corner_class(radius: Option<f32>) -> Option<String> {
	radius
		.filter(|radius| *radius > 0.0)
		.map(|radius| format!("leptoskit-corner-{}", radius.to_bits()))
}

/// Makes sure `display`'s stylesheet has a rule for corners `radius` pixels
/// round. A new rule restyles every widget, which happens once for each
/// radius an app uses.
fn round(display: &gtk::gdk::Display, radius: f32) {
	CORNERS.with_borrow_mut(|corners| {
		let bits = radius.to_bits();
		let mut changed = match corners.radii.binary_search(&bits) {
			Ok(_) => false,
			Err(index) => {
				corners.radii.insert(index, bits);
				true
			}
		};

		if !corners.sheets.iter().any(|(sheet, _)| sheet == display) {
			let provider = gtk::CssProvider::new();
			gtk::style_context_add_provider_for_display(
				display,
				&provider,
				gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
			);
			corners.sheets.push((display.clone(), provider));
			changed = true;
		}

		if changed {
			let mut css = String::new();

			for bits in &corners.radii {
				let _ = writeln!(
					css,
					".leptoskit-corner-{bits} {{ border-radius: {}px; }}",
					f32::from_bits(*bits)
				);
			}

			for (_, provider) in &corners.sheets {
				provider.load_from_data(&css);
			}
		}
	});
}

pub(crate) fn rgba(color: Color) -> gtk::gdk::RGBA {
	gtk::gdk::RGBA::new(
		f32::from(color.red()) / 255.0,
		f32::from(color.green()) / 255.0,
		f32::from(color.blue()) / 255.0,
		f32::from(color.alpha()) / 255.0,
	)
}
