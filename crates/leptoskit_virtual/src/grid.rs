//! 2D virtualized grid container over separate row and column virtualizers.

use leptoskit_native::Element;
use leptoskit_native::EventOutcome;
use leptoskit_native::NativeEvent;
use leptoskit_native::NativeEventSlot;
use leptoskit_native::Role;
use leptoskit_native::components::ScrollView;
use leptoskit_native::components::View;
use leptoskit_yoga::Dimension;
use leptoskit_yoga::Overflow;
use leptoskit_yoga::PositionType;
use leptoskit_yoga::Rect;

use crate::InvalidEstimate;
use crate::VirtualItem;
use crate::Virtualizer;

/// One visible cell coordinate inside a 2D [`VirtualGrid`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VirtualCell {
	/// The row's virtual item (vertical index, offset, and height).
	pub row: VirtualItem,
	/// The column's virtual item (horizontal index, offset, and width).
	pub column: VirtualItem,
}

/// A 2D scroll container that virtualizes both rows and columns at once.
///
/// Only the visible `rows × columns` intersection is materialized: a
/// `10,000 × 100` spreadsheet viewport renders roughly a hundred cells rather
/// than a million. `on_scroll` receives `(offset_x, offset_y)` whenever the
/// container scrolls, which the screen feeds into `columns.scroll_to(x)` and
/// `rows.scroll_to(y)`.
///
/// Each visible row carries `role="row"` with `aria-rowindex`, and each cell
/// carries `role="gridcell"` with `aria-colindex`, while the container carries
/// `role="grid"`, `aria-rowcount`, and `aria-colcount`.
///
/// ```
/// use leptoskit_native::components::Text;
/// use leptoskit_virtual::VirtualGrid;
/// use leptoskit_virtual::VirtualOptions;
/// use leptoskit_virtual::Virtualizer;
///
/// let mut rows = Virtualizer::new(VirtualOptions::fixed(10_000, 40.0));
/// rows.set_viewport(200.0);
/// let mut cols = Virtualizer::new(VirtualOptions::fixed(100, 120.0));
/// cols.set_viewport(360.0);
///
/// let grid = VirtualGrid(
/// 	&rows,
/// 	&cols,
/// 	|_, _| (),
/// 	|cell| Text(format!("{},{}", cell.row.index, cell.column.index)),
/// )
/// .expect("fixed estimates are valid");
///
/// // 5 visible rows × 3 visible columns = 15 cells out of 1,000,000.
/// let content = &grid.children[0];
/// assert_eq!(content.children.len(), 5);
/// assert_eq!(content.children[0].children.len(), 3);
/// ```
#[track_caller]
pub fn VirtualGrid(
	rows: &Virtualizer,
	columns: &Virtualizer,
	on_scroll: impl Fn(f64, f64) + Send + Sync + 'static,
	cell: impl Fn(&VirtualCell) -> Element,
) -> Result<Element, InvalidEstimate> {
	let visible_rows = rows.items()?;
	let visible_cols = columns.items()?;
	let total_height = rows.total_size()?;
	let total_width = columns.total_size()?;
	let row_count = rows.count();
	let col_count = columns.count();

	let content = View()
		.with_style(|style| {
			style.width = Dimension::Points(total_width as f32);
			style.height = Dimension::Points(total_height as f32);
		})
		.recycle_children()
		.children(visible_rows.iter().map(|row_item| {
			View()
				.role(Role::Row)
				.key(row_item.index)
				.aria_attr("aria-rowindex", (row_item.index + 1).to_string())
				.with_style(|style| {
					style.position = PositionType::Absolute;
					style.inset = Rect::all_edges(
						Dimension::Points(row_item.start as f32),
						Dimension::Auto,
						Dimension::Auto,
						Dimension::Points(0.0),
					);
					style.width = Dimension::Points(total_width as f32);
					style.height = Dimension::Points(row_item.size as f32);
				})
				.recycle_children()
				.children(visible_cols.iter().map(|col_item| {
					let coord = VirtualCell {
						row: *row_item,
						column: *col_item,
					};
					View()
						.role(Role::GridCell)
						.key((row_item.index, col_item.index))
						.aria_attr("aria-colindex", (col_item.index + 1).to_string())
						.with_style(|style| {
							style.position = PositionType::Absolute;
							style.inset = Rect::all_edges(
								Dimension::Points(0.0),
								Dimension::Auto,
								Dimension::Auto,
								Dimension::Points(col_item.start as f32),
							);
							style.width = Dimension::Points(col_item.size as f32);
							style.height = Dimension::Points(row_item.size as f32);
						})
						.child(cell(&coord))
				}))
		}));

	Ok(ScrollView()
		.role(Role::Grid)
		.aria_attr("aria-rowcount", row_count.to_string())
		.aria_attr("aria-colcount", col_count.to_string())
		.with_style(|style| {
			style.flex_grow = 1.0;
			style.flex_shrink = 1.0;
			style.min_width = Dimension::Points(0.0);
			style.min_height = Dimension::Points(0.0);
			style.overflow_x = Some(Overflow::Scroll);
			style.overflow_y = Some(Overflow::Scroll);
		})
		.on(NativeEventSlot::Scroll, move |event| {
			if let NativeEvent::Scroll { offset_x, offset_y } = event {
				on_scroll(f64::from(*offset_x), f64::from(*offset_y));
			}

			EventOutcome::Handled
		})
		.child(content))
}
