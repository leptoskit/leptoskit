//! The rendered table: headers, rows, filter, and pagination as ARIA roles.

use std::fmt;
use std::sync::Arc;

use leptoskit_native::Element;
use leptoskit_native::Role;
use leptoskit_native::components::Status;
use leptoskit_native::components::Text;
use leptoskit_native::components::View;
use leptoskit_virtual::Axis;
use leptoskit_virtual::InvalidEstimate;
use leptoskit_virtual::VirtualList;
use leptoskit_virtual::Virtualizer;

use crate::Column;
use crate::SortDirection;
use crate::TableState;
use crate::for_filter;
use crate::for_header_press;
use crate::for_page;
use crate::rows;

/// The cell class headers and body cells share, so columns line up.
const CELL_CLASS: &str = "flex-1 min-w-0 px-2 py-1";

/// Formats the page status from the one-based page and the page count.
type PageStatus = Arc<dyn Fn(usize, usize) -> String + Send + Sync>;

/// Visual and layout options for [`DataTableWithOptions`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DataTableOptions {
	/// Keeps the header row pinned to the top of its scroll container via
	/// `position: sticky; top: 0; z-index: 10`.
	pub sticky_header: bool,
}

impl DataTableOptions {
	/// Default options (non-sticky header).
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	/// Enables or disables a sticky header row (`sticky top-0 z-10`).
	#[must_use]
	pub fn sticky_header(mut self, sticky: bool) -> Self {
		self.sticky_header = sticky;
		self
	}
}

/// The words a [`DataTable`] shows and announces, so a translated screen
/// translates its table too. [`Default`] is English.
///
/// ```
/// use std::sync::Arc;
///
/// use leptoskit_table::TableLabels;
///
/// let labels = TableLabels {
/// 	filter: "Filtrar filas".to_owned(),
/// 	previous_page: "Página anterior".to_owned(),
/// 	next_page: "Página siguiente".to_owned(),
/// 	page_status: Arc::new(|page, pages| format!("Página {page} de {pages}")),
/// 	ascending: "Orden ascendente".to_owned(),
/// 	descending: "Orden descendente".to_owned(),
/// };
/// assert_eq!((labels.page_status)(2, 5), "Página 2 de 5");
/// ```
#[derive(Clone)]
pub struct TableLabels {
	/// The filter field's placeholder and accessible name.
	pub filter: String,
	/// The previous-page button.
	pub previous_page: String,
	/// The next-page button.
	pub next_page: String,
	/// The live page status, from the one-based page and the page count.
	pub page_status: PageStatus,
	/// What screen readers say of the header that sorts from low to high.
	pub ascending: String,
	/// What screen readers say of the header that sorts from high to low.
	pub descending: String,
}

impl Default for TableLabels {
	fn default() -> Self {
		Self {
			filter: "Filter rows".to_owned(),
			previous_page: "Previous page".to_owned(),
			next_page: "Next page".to_owned(),
			page_status: Arc::new(|page, pages| format!("Page {page} of {pages}")),
			ascending: "Sorted ascending".to_owned(),
			descending: "Sorted descending".to_owned(),
		}
	}
}

impl fmt::Debug for TableLabels {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter
			.debug_struct("TableLabels")
			.field("filter", &self.filter)
			.field("previous_page", &self.previous_page)
			.field("next_page", &self.next_page)
			.field("ascending", &self.ascending)
			.field("descending", &self.descending)
			.finish_non_exhaustive()
	}
}

/// A table rendered from columns, data, and state, in the style of
/// `TanStack Table`'s materialization: headers that sort on press, cells from
/// the columns' readers (or custom [`Column::cell_view`] renderers), a global
/// filter field, and pagination when the state has a page size.
///
/// The grid is ARIA roles over the shared tree — `table`, `row`,
/// `columnheader`, `cell` — and sorted headers carry `aria-sort`. A
/// sortable header holds a button, so it is announced as both a column
/// header and a control, and the button says which way it sorts. Style it with Tailwind classes like any component;
/// build a custom grid from [`rows`](crate::rows) and the same roles when
/// this composition is not the one.
///
/// Every interaction proposes a whole next state — a header press runs
/// [`for_header_press`], typing [`for_filter`], a page turn [`for_page`] —
/// and `on_change` receives it. The screen stores it, exactly like every
/// controlled control:
///
/// ```
/// use leptoskit_table::Column;
/// use leptoskit_table::DataTable;
/// use leptoskit_table::TableLabels;
/// use leptoskit_table::TableState;
///
/// struct Planet {
/// 	name: &'static str,
/// 	moons: u8,
/// }
/// let data = [
/// 	Planet {
/// 		name: "Jupiter",
/// 		moons: 95,
/// 	},
/// 	Planet {
/// 		name: "Mars",
/// 		moons: 2,
/// 	},
/// ];
/// let columns =
/// 	[Column::new("name", "Name", |planet: &Planet| planet.name.to_owned()).sortable()];
///
/// let table = DataTable(
/// 	&columns,
/// 	&data,
/// 	&TableState::new(),
/// 	&TableLabels::default(),
/// 	|_next| (),
/// );
/// // The filter field, then the grid of a header row and two body rows.
/// assert_eq!(table.children.len(), 2);
/// assert_eq!(table.children[1].children.len(), 3);
/// ```
#[track_caller]
pub fn DataTable<T>(
	columns: &[Column<T>],
	data: &[T],
	state: &TableState,
	labels: &TableLabels,
	on_change: impl Fn(TableState) + Send + Sync + 'static,
) -> Element {
	DataTableWithOptions(
		columns,
		data,
		state,
		labels,
		&DataTableOptions::default(),
		on_change,
	)
}

/// Like [`DataTable`], with explicit [`DataTableOptions`] (such as
/// [`DataTableOptions::sticky_header`]).
#[track_caller]
pub fn DataTableWithOptions<T>(
	columns: &[Column<T>],
	data: &[T],
	state: &TableState,
	labels: &TableLabels,
	options: &DataTableOptions,
	on_change: impl Fn(TableState) + Send + Sync + 'static,
) -> Element {
	let table = rows(data, columns, state);
	let on_change: Arc<dyn Fn(TableState) + Send + Sync> = Arc::new(on_change);

	let mut grid = View()
		.role(Role::Table)
		.class("flex-col w-full")
		.child(header_row(
			columns,
			state,
			labels,
			&on_change,
			options.sticky_header,
		));

	for row in &table.rows {
		grid = grid.child(body_row(columns, row));
	}

	let filter_field = filter_input(state, labels, &on_change);

	let screen = View()
		.class("flex-col gap-2 w-full")
		.child(filter_field)
		.child(grid);

	if state.page_size.is_none() {
		return screen;
	}

	let page_button = |label: &str, enabled: bool, page: usize| {
		let state = state.clone();
		let on_change = Arc::clone(&on_change);
		let total = table.total;
		Element::button(label)
			.enabled(enabled)
			.on_press(move || on_change(for_page(&state, total, page)))
			.class("px-2 py-1 rounded-md")
	};
	let page = table.page;

	screen.child(
		View()
			.class("flex-row gap-2 items-center")
			.child(page_button(
				&labels.previous_page,
				page > 0,
				page.saturating_sub(1),
			))
			.child(Status((labels.page_status)(
				table.page_number(),
				table.pages,
			)))
			.child(page_button(
				&labels.next_page,
				page + 1 < table.pages,
				page + 1,
			)),
	)
}

/// A virtualized data table backed by [`leptoskit_virtual::VirtualList`].
///
/// Renders a sticky header row (`sticky top-0 z-10`) above a virtualized body
/// that materializes only the rows intersecting `virtualizer`'s viewport —
/// scaling cleanly to 50,000+ rows while preserving filtering, multi-column
/// sorting, and custom [`Column::cell_view`] cell renderers.
///
/// ```
/// use leptoskit_table::Column;
/// use leptoskit_table::TableLabels;
/// use leptoskit_table::TableState;
/// use leptoskit_table::VirtualizedDataTable;
/// use leptoskit_virtual::VirtualOptions;
/// use leptoskit_virtual::Virtualizer;
///
/// let data: Vec<usize> = (0..10_000).collect();
/// let columns = [Column::new("id", "ID", |n: &usize| n.to_string()).sortable()];
/// let mut virtualizer = Virtualizer::new(VirtualOptions::fixed(data.len(), 36.0));
/// virtualizer.set_viewport(360.0);
///
/// let table = VirtualizedDataTable(
/// 	&columns,
/// 	&data,
/// 	&TableState::new(),
/// 	&TableLabels::default(),
/// 	&virtualizer,
/// 	|_| (),
/// 	|_| (),
/// )
/// .expect("fixed estimate is valid");
///
/// // Filter input + table container (sticky header + virtualized list of 10 rows).
/// assert_eq!(table.children.len(), 2);
/// let grid = &table.children[1];
/// assert_eq!(grid.children.len(), 2);
/// assert_eq!(grid.children[1].children[0].children.len(), 10);
/// ```
#[track_caller]
pub fn VirtualizedDataTable<T>(
	columns: &[Column<T>],
	data: &[T],
	state: &TableState,
	labels: &TableLabels,
	virtualizer: &Virtualizer,
	on_scroll: impl Fn(f64) + Send + Sync + 'static,
	on_change: impl Fn(TableState) + Send + Sync + 'static,
) -> Result<Element, InvalidEstimate> {
	let table = rows(data, columns, state);
	let on_change: Arc<dyn Fn(TableState) + Send + Sync> = Arc::new(on_change);

	let mut body = VirtualList(virtualizer, Axis::Vertical, on_scroll, |item| {
		let row = if let Some(row) = table.rows.get(item.index) {
			body_row(columns, row)
		} else {
			View().role(Role::Row).class("flex-row")
		};

		// Rows count from one, and the first is the header.
		row.aria_attr("aria-rowindex", (item.index + 2).to_string())
	})?
	.role(Role::RowGroup);

	// The list calls each box it places an item of a list. Here they hold the
	// rows of a table, which may have nothing with a meaning of its own between
	// them and the table.
	for placed in body
		.children
		.iter_mut()
		.flat_map(|content| &mut content.children)
	{
		let aria = placed.props.aria_mut();
		aria.role = Some(Role::Presentation);
		aria.pos_in_set = None;
		aria.set_size = None;
	}

	let grid = View()
		.role(Role::Table)
		.aria_attr("aria-rowcount", (table.rows.len() + 1).to_string())
		.class("flex-col flex-1 min-h-0 w-full")
		.child(header_row(columns, state, labels, &on_change, true).aria_attr("aria-rowindex", "1"))
		.child(body);

	let filter_field = filter_input(state, labels, &on_change);

	Ok(View()
		.class("flex-col gap-2 flex-1 min-h-0 w-full")
		.child(filter_field)
		.child(grid))
}

fn filter_input(
	state: &TableState,
	labels: &TableLabels,
	on_change: &Arc<dyn Fn(TableState) + Send + Sync>,
) -> Element {
	let state = state.clone();
	let on_change = Arc::clone(on_change);
	Element::text_input()
		.aria_label(labels.filter.clone())
		.placeholder(labels.filter.clone())
		.value(state.filter.clone())
		.on_change(move |text| on_change(for_filter(&state, text)))
		.class("h-8 rounded-md px-2")
}

fn body_row<T>(columns: &[Column<T>], row: &T) -> Element {
	let mut cells = View().role(Role::Row).class("flex-row");

	for column in columns {
		cells = cells.child(
			View()
				.role(Role::Cell)
				.class(CELL_CLASS)
				.child(column.render_cell(row)),
		);
	}

	cells
}

/// The header row: one `columnheader` per column. A sortable column's header
/// holds a button that proposes the next sort, and sorted columns carry
/// `aria-sort` with a visual mark that screen readers skip. Only some screen
/// readers say `aria-sort`, and none on a native platform, so the button is
/// described in words too.
fn header_row<T>(
	columns: &[Column<T>],
	state: &TableState,
	labels: &TableLabels,
	on_change: &Arc<dyn Fn(TableState) + Send + Sync>,
	sticky: bool,
) -> Element {
	// Centered, so plain headers line up with the sort buttons beside them.
	let mut row = View().role(Role::Row).class(if sticky {
		"flex-row items-center font-semibold sticky top-0 z-10"
	} else {
		"flex-row items-center font-semibold"
	});

	for column in columns {
		if !column.is_sortable() {
			row = row.child(
				Text(column.header.clone())
					.role(Role::ColumnHeader)
					.class(CELL_CLASS),
			);
			continue;
		}

		let press = {
			let state = state.clone();
			let on_change = Arc::clone(on_change);
			let id = column.id.clone();
			move || on_change(for_header_press(&state, &id))
		};
		// The header names itself: native backends do not name a container
		// from its children's text the way browsers do.
		let header = View()
			.role(Role::ColumnHeader)
			.aria_label(column.header.clone())
			.class(CELL_CLASS)
			.class("flex-row items-center gap-1");
		let button = Element::button(column.header.clone()).on_press(press);
		let sorted = state
			.sort_direction(&column.id)
			.map(|direction| match direction {
				SortDirection::Ascending => ("▲", "ascending", &labels.ascending),
				SortDirection::Descending => ("▼", "descending", &labels.descending),
			});

		row = row.child(match sorted {
			Some((mark, value, words)) => header
				.aria_attr("aria-sort", value)
				.child(button.aria_description(words.clone()))
				.child(Text(mark).aria_hidden(true)),

			None => header.child(button),
		});
	}

	row
}
