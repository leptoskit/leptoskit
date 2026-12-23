//! The scroll container and content window around a virtualizer's items.

use std::sync::Arc;

use leptoskit_native::Element;
use leptoskit_native::EventOutcome;
use leptoskit_native::LayoutRect;
use leptoskit_native::NativeEvent;
use leptoskit_native::NativeEventSlot;
use leptoskit_native::Role;
use leptoskit_native::components::ScrollView;
use leptoskit_native::components::View;
use leptoskit_yoga::Dimension;
use leptoskit_yoga::FlexDirection;
use leptoskit_yoga::PositionType;
use leptoskit_yoga::Rect;

use crate::InvalidEstimate;
use crate::VirtualItem;
use crate::Virtualizer;

/// The axis a [`VirtualList`] scrolls along.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Axis {
	/// Items stack top to bottom and the list scrolls vertically.
	#[default]
	Vertical,
	/// Items run start to end and the list scrolls horizontally.
	Horizontal,
}

/// A scroll container that renders one virtualized window of items.
///
/// The list is the renderer side of a [`Virtualizer`]: a
/// [`ScrollView`](leptoskit_native::components::ScrollView) whose content is
/// sized to the virtualizer's total, with each item of the current window
/// placed at its offset and sized to its size along the axis. Build it from
/// the current state; `on_scroll` receives the container's offset along the
/// axis whenever it scrolls, which the screen feeds back into the virtualizer
/// before rebuilding with the new window.
///
/// The container is a `list` and every item a `listitem` that carries its
/// position in the whole list (`aria-posinset` and `aria-setsize`), so a
/// screen reader announces "item 4,001 of 10,000" rather than the size of
/// the window. Name the list with `aria_label` on the returned element, as
/// with any list.
///
/// Each item is keyed by its index, and the list recycles its rows the way
/// `RecyclerView` and `FlashList` do: when the window moves, a row that
/// scrolled in takes over the widgets of one that scrolled out, and the rows
/// that stayed keep theirs. A scroll by one row rewrites one row and creates
/// nothing, however long the list. Since a widget moves from item to item,
/// keep per-item state in the screen's data rather than in the row. Style
/// the list with Tailwind classes like any component.
///
/// Like [`ListView`](leptoskit_native::components::ListView), the list grows
/// to fill a bounded parent, and as in React Native that growth also opens up
/// a parent column whose height comes from its content. To give the list a
/// fixed size beside other content — the size its virtualizer is told — add
/// `grow-0` with it: `.class("h-[400px] grow-0")`.
///
/// `item` runs for every item in the window on every render. An item built
/// with [`Element::memo`] keeps its row while it stays in place; when every
/// item is a pure function of a few values, [`MemoVirtualList`] skips a kept
/// window without calling `item` at all.
///
/// ```
/// use leptoskit_native::components::Text;
/// use leptoskit_native::components::View;
/// use leptoskit_virtual::Axis;
/// use leptoskit_virtual::VirtualList;
/// use leptoskit_virtual::VirtualOptions;
/// use leptoskit_virtual::Virtualizer;
///
/// let mut virtualizer = Virtualizer::new(VirtualOptions::fixed(100, 40.0));
/// virtualizer.set_viewport(200.0);
///
/// let list = VirtualList(
/// 	&virtualizer,
/// 	Axis::Vertical,
/// 	|_| (),
/// 	|item| View().child(Text(format!("Row {}", item.index))),
/// )
/// .expect("a fixed estimate is valid");
/// assert_eq!(list.kind, leptoskit_native::NativeKind::ScrollView);
/// // The content holds the five rows the 200-unit viewport shows.
/// assert_eq!(list.children[0].children.len(), 5);
/// ```
#[track_caller]
pub fn VirtualList(
	virtualizer: &Virtualizer,
	axis: Axis,
	on_scroll: impl Fn(f64) + Send + Sync + 'static,
	item: impl Fn(&VirtualItem) -> Element,
) -> Result<Element, InvalidEstimate> {
	let items = virtualizer.items()?;
	let total_size = virtualizer.total_size()?;
	let set_size = aria_count(virtualizer.count());
	// The rows go in with one `children` call, which reserves the list once
	// and writes each row straight into it, instead of moving the content
	// element through a `child` call per row.
	let content = content_sized(total_size, axis)
		.recycle_children()
		.children(
			items
				.iter()
				.map(|virtual_item| row(virtual_item, axis, set_size, item(virtual_item))),
		)
		// A scroll within the window keeps every row, and with them the
		// content: the guest skips the whole window instead of matching a
		// stand-in per row.
		.memo_children((axis == Axis::Vertical, total_size.to_bits()));

	Ok(scroll_container(axis, on_scroll, content))
}

/// Minimum extent change (in layout points) before [`DynamicVirtualList`]
/// reports a newly measured item size, preventing subpixel oscillation loops.
const MEASURE_EPSILON: f64 = 0.5;

/// A virtual list for variable-size items that automatically measures each
/// rendered row's actual layout extent via [`Element::on_layout`].
///
/// Unlike [`VirtualList`], which locks each item's main-axis extent to the
/// virtualizer's current estimate, `DynamicVirtualList` lets each item size to
/// its content (`height: auto` vertically, `width: auto` horizontally) and
/// invokes `on_measure(index, size)` whenever layout produces a finite,
/// positive extent that differs from the item's recorded size by more than
/// half a point. The caller feeds that measurement back into
/// [`Virtualizer::measure`], shifting subsequent offsets accurately.
///
/// ```
/// use leptoskit_native::components::Text;
/// use leptoskit_native::components::View;
/// use leptoskit_virtual::Axis;
/// use leptoskit_virtual::DynamicVirtualList;
/// use leptoskit_virtual::VirtualOptions;
/// use leptoskit_virtual::Virtualizer;
///
/// let mut virtualizer = Virtualizer::new(VirtualOptions::fixed(100, 48.0));
/// virtualizer.set_viewport(240.0);
///
/// let list = DynamicVirtualList(
/// 	&virtualizer,
/// 	Axis::Vertical,
/// 	|_| (),
/// 	|_index, _size| (),
/// 	|item| View().child(Text(format!("Dynamic row {}", item.index))),
/// )
/// .expect("a fixed estimate is valid");
/// assert_eq!(list.children[0].children.len(), 5);
/// ```
#[track_caller]
pub fn DynamicVirtualList(
	virtualizer: &Virtualizer,
	axis: Axis,
	on_scroll: impl Fn(f64) + Send + Sync + 'static,
	on_measure: impl Fn(usize, f64) + Send + Sync + 'static,
	item: impl Fn(&VirtualItem) -> Element,
) -> Result<Element, InvalidEstimate> {
	let items = virtualizer.items()?;
	let total_size = virtualizer.total_size()?;
	let set_size = aria_count(virtualizer.count());
	let on_measure: Arc<dyn Fn(usize, f64) + Send + Sync> = Arc::new(on_measure);

	let content = content_sized(total_size, axis)
		.recycle_children()
		.children(items.iter().map(|virtual_item| {
			let index = virtual_item.index;
			let expected = virtual_item.size;
			let on_measure = Arc::clone(&on_measure);
			let report = move |rect: LayoutRect| {
				let measured = f64::from(match axis {
					Axis::Vertical => rect.height,
					Axis::Horizontal => rect.width,
				});
				if measured.is_finite()
					&& measured > 0.0
					&& (measured - expected).abs() > MEASURE_EPSILON
				{
					on_measure(index, measured);
				}
			};
			let row = placed_dynamic(virtual_item, axis)
				.key(index)
				.aria_pos_in_set(aria_count(index + 1))
				.aria_set_size(set_size);

			match axis {
				Axis::Vertical => row.on_layout(report).child(item(virtual_item)),
				Axis::Horizontal => {
					row.child(measured_sideways(item(virtual_item)).on_layout(report))
				}
			}
		}));

	Ok(scroll_container(axis, on_scroll, content))
}

/// Like [`placed`], but leaves the height `Dimension::Auto` so variable
/// content lays out to its intrinsic extent before [`Element::on_layout`]
/// reports the measured size. Sideways, [`measured_sideways`] does that: a
/// box without a width has no side to be placed from.
fn placed_dynamic(virtual_item: &VirtualItem, axis: Axis) -> Element {
	let start = Dimension::Points(virtual_item.start as f32);
	let edge = Dimension::Points(0.0);

	View().role(Role::ListItem).with_style(|style| {
		style.position = PositionType::Absolute;
		match axis {
			Axis::Vertical => {
				style.inset = Rect::all_edges(start, edge, Dimension::Auto, edge);
			}
			Axis::Horizontal => {
				style.inset = from_start(edge, edge, start);
				style.width = Dimension::Points(virtual_item.size as f32);
				style.flex_direction = FlexDirection::Row;
			}
		}
	})
}

/// The box inside a sideways item's place that is as wide as the item
/// itself, whatever width the place expects.
fn measured_sideways(item: Element) -> Element {
	View()
		.with_style(|style| style.flex_shrink = 0.0)
		.child(item)
}

/// A virtual list whose items show nothing but what `deps` returns for
/// them, so a scroll that keeps the same items in the window skips the
/// window entirely: neither `item` nor anything about the rows runs.
///
/// This is [`VirtualList`] for items that are pure functions of a few
/// values, such as an index into data the screen holds still, or an id and
/// a version. Where `VirtualList` calls `item` for every row it shows on
/// every render, and a memoized item keeps only its own row, this list
/// hashes each item's dependencies and keeps the whole window while they,
/// and the window, are unchanged: about how a `FlatList` skips cells whose
/// data did not change. An item that scrolled in, or whose dependencies
/// changed, is built with `item`; the rest keep their widgets.
///
/// `deps` must name everything `item` shows, and everything its handlers
/// read when they are built: a stale dependency shows a stale row, like a
/// stale dependency list in React's `useMemo`. Renderers other than the
/// native guest build every item every time, so the choice changes how much
/// work a frame does, never what it shows.
///
/// ```
/// use leptoskit_native::components::Text;
/// use leptoskit_virtual::Axis;
/// use leptoskit_virtual::MemoVirtualList;
/// use leptoskit_virtual::VirtualOptions;
/// use leptoskit_virtual::Virtualizer;
///
/// let names = ["Ada", "Grace", "Katherine", "Margaret", "Radia"];
/// let mut virtualizer = Virtualizer::new(VirtualOptions::fixed(names.len(), 40.0));
/// virtualizer.set_viewport(80.0);
///
/// let list = MemoVirtualList(
/// 	&virtualizer,
/// 	Axis::Vertical,
/// 	|_| (),
/// 	|item| names[item.index],
/// 	|item| Text(names[item.index]),
/// )
/// .expect("a fixed estimate is valid");
/// // The content holds the two rows the 80-unit viewport shows.
/// assert_eq!(list.children[0].children.len(), 2);
/// ```
#[track_caller]
pub fn MemoVirtualList<D: std::hash::Hash>(
	virtualizer: &Virtualizer,
	axis: Axis,
	on_scroll: impl Fn(f64) + Send + Sync + 'static,
	deps: impl Fn(&VirtualItem) -> D,
	item: impl Fn(&VirtualItem) -> Element,
) -> Result<Element, InvalidEstimate> {
	let items = virtualizer.items()?;
	let total_size = virtualizer.total_size()?;
	let set_size = aria_count(virtualizer.count());
	// Rows of two lists from different call sites never stand for each
	// other, whatever their dependencies.
	let site = std::ptr::from_ref(std::panic::Location::caller()).addr();
	let window = Window {
		items: &items,
		deps: &deps,
	};

	let content = Element::memo(
		(
			site,
			axis == Axis::Vertical,
			total_size.to_bits(),
			set_size,
			window,
		),
		|| {
			content_sized(total_size, axis)
				.recycle_children()
				.children(items.iter().map(|virtual_item| {
					let item = Element::memo((site, deps(virtual_item)), || item(virtual_item));
					row(virtual_item, axis, set_size, item)
				}))
		},
	);

	Ok(scroll_container(axis, on_scroll, content))
}

/// The window a [`MemoVirtualList`] shows, hashed as each item's place in
/// the list and its dependencies.
struct Window<'a, F> {
	items: &'a [VirtualItem],
	deps: &'a F,
}

impl<D: std::hash::Hash, F: Fn(&VirtualItem) -> D> std::hash::Hash for Window<'_, F> {
	fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
		state.write_usize(self.items.len());

		for item in self.items {
			state.write_usize(item.index);
			state.write_u64(item.start.to_bits());
			state.write_u64(item.size.to_bits());
			(self.deps)(item).hash(state);
		}
	}
}

/// The `listitem` around `item`, kept with it while the row stays where it
/// was and `item` comes from [`Element::memo`], so a scroll neither builds
/// nor compares the rows it keeps.
fn row(virtual_item: &VirtualItem, axis: Axis, set_size: u32, item: Element) -> Element {
	let deps = (
		axis == Axis::Vertical,
		virtual_item.index,
		virtual_item.start.to_bits(),
		virtual_item.size.to_bits(),
		set_size,
	);
	Element::memo_around(deps, item, |item| {
		placed(virtual_item, axis)
			.key(virtual_item.index)
			.aria_pos_in_set(aria_count(virtual_item.index + 1))
			.aria_set_size(set_size)
			.child(item)
	})
}

/// The scroll container around a list's `content`, reporting its offset
/// along `axis` to `on_scroll`.
fn scroll_container(
	axis: Axis,
	on_scroll: impl Fn(f64) + Send + Sync + 'static,
	content: Element,
) -> Element {
	ScrollView()
		.role(Role::List)
		.with_style(|style| {
			// Fill a bounded parent, like the ListView helper: a virtual list
			// that shrinks to its content would render every item at once.
			style.flex_grow = 1.0;
			style.flex_shrink = 1.0;
			style.min_width = Dimension::Points(0.0);
			style.min_height = Dimension::Points(0.0);
		})
		.on(NativeEventSlot::Scroll, move |event| {
			if let NativeEvent::Scroll { offset_x, offset_y } = event {
				on_scroll(f64::from(match axis {
					Axis::Vertical => *offset_y,
					Axis::Horizontal => *offset_x,
				}));
			}

			EventOutcome::Handled
		})
		.child(content)
}

/// The content view, which owns the total size along the axis and fills the
/// container across it: its items are all absolutely placed, so nothing else
/// would give it a cross-axis size. It is plain layout, so the items read as
/// the list's own.
fn content_sized(total_size: f64, axis: Axis) -> Element {
	let total = Dimension::Points(total_size as f32);
	let fill = Dimension::Percent(1.0);

	View().with_style(|style| match axis {
		Axis::Vertical => {
			style.flex_direction = FlexDirection::Column;
			style.height = total;
			style.width = fill;
		}
		Axis::Horizontal => {
			style.flex_direction = FlexDirection::Row;
			style.width = total;
			style.height = fill;
		}
	})
}

/// The `listitem` that holds one item at its offset: sized to the item along
/// the axis and stretched across it, so the window math and the layout agree.
fn placed(virtual_item: &VirtualItem, axis: Axis) -> Element {
	let start = Dimension::Points(virtual_item.start as f32);
	let size = Dimension::Points(virtual_item.size as f32);
	let edge = Dimension::Points(0.0);

	View().role(Role::ListItem).with_style(|style| {
		style.position = PositionType::Absolute;
		match axis {
			Axis::Vertical => {
				style.inset = Rect::all_edges(start, edge, Dimension::Auto, edge);
				style.height = size;
			}
			Axis::Horizontal => {
				style.inset = from_start(edge, edge, start);
				style.width = size;
			}
		}
	})
}

/// Insets that put a box of a given width `start` from where a line starts:
/// the left, or the right in a right-to-left language. With a width, one of
/// the two sides is one too many, and layout drops the one a line ends at.
pub(crate) const fn from_start(
	top: Dimension,
	bottom: Dimension,
	start: Dimension,
) -> Rect<Dimension> {
	Rect::all_edges(top, start, bottom, start)
}

/// A count as ARIA carries it, saturating past `u32::MAX` items.
fn aria_count(count: usize) -> u32 {
	u32::try_from(count).unwrap_or(u32::MAX)
}
