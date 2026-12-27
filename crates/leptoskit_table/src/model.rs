//! The table's state and the row pipeline over it: filter, sort, paginate.

use std::cmp::Ordering;
use std::num::NonZeroUsize;

use crate::Column;

/// Which way a sorted column runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortDirection {
	/// Smallest first.
	Ascending,
	/// Largest first.
	Descending,
}

/// One active sort: a column id and its direction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SortSpec {
	/// The sorted column's [`id`](Column::id).
	pub column: String,
	/// Which way the column runs.
	pub direction: SortDirection,
}

/// Everything a table does to its rows, owned by the screen like every other
/// leptoskit state: which columns are sorted, the global filter text, and the
/// page. Feed it back the results of
/// [`for_header_press`](crate::for_header_press),
/// [`for_multi_header_press`](crate::for_multi_header_press), and the other
/// reducers after storing them.
///
/// [`sorting`](Self::sorting) holds the primary sort, and
/// [`extra_sorts`](Self::extra_sorts) holds secondary tie-breaking sorts in
/// priority order. A `page_size` of `None` renders every filtered row on one
/// page.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TableState {
	/// The primary active sort, if any.
	pub sorting: Option<SortSpec>,
	/// Secondary tie-breaking sorts applied in priority order after `sorting`.
	pub extra_sorts: Vec<SortSpec>,
	/// The global filter's text; empty matches everything.
	pub filter: String,
	/// The zero-based page of filtered rows.
	pub page: usize,
	/// Rows per page, or no pagination.
	pub page_size: Option<NonZeroUsize>,
}

impl TableState {
	/// Unsorted, unfiltered, unpaginated.
	pub fn new() -> Self {
		Self::default()
	}

	/// Paginates by `page_size` rows, restarting from the first page. A page
	/// size of zero turns pagination off.
	#[must_use]
	pub fn with_page_size(mut self, page_size: usize) -> Self {
		self.page_size = NonZeroUsize::new(page_size);
		self.page = 0;
		self
	}

	/// Returns all active sort specs in priority order (primary followed by
	/// secondary tie-breakers).
	#[must_use]
	pub fn active_sorts(&self) -> Vec<&SortSpec> {
		let mut sorts =
			Vec::with_capacity(usize::from(self.sorting.is_some()) + self.extra_sorts.len());

		if let Some(primary) = &self.sorting {
			sorts.push(primary);
		}

		sorts.extend(self.extra_sorts.iter());
		sorts
	}

	/// Returns the active sort direction for `column_id`, whether it is the
	/// primary sort or a secondary tie-breaker.
	#[must_use]
	pub fn sort_direction(&self, column_id: &str) -> Option<SortDirection> {
		self.active_sorts()
			.into_iter()
			.find(|spec| spec.column == column_id)
			.map(|spec| spec.direction)
	}

	/// Returns the zero-based sort priority of `column_id` (`0` for primary,
	/// `1` for the first tie-breaker, etc.), or `None` if unsorted.
	#[must_use]
	pub fn sort_priority(&self, column_id: &str) -> Option<usize> {
		self.active_sorts()
			.into_iter()
			.position(|spec| spec.column == column_id)
	}
}

/// The state a header press proposes. The press cycles one column through
/// none → ascending → descending → none: pressing an unsorted column sorts it
/// ascending, pressing an ascending one sorts it descending, and pressing a
/// descending one clears the sort. Pressing another column starts it at
/// ascending and clears secondary sorts. Every change restarts from the first
/// page.
///
/// The reducer does not know the columns. A sort on a column that is not
/// [sortable](Column::is_sortable), or on an id no column carries, is inert:
/// [`rows`] keeps the source order and [`DataTable`](crate::DataTable) marks
/// no header. Offer presses only on sortable headers.
#[must_use]
pub fn for_header_press(state: &TableState, column_id: &str) -> TableState {
	let current = state
		.sorting
		.as_ref()
		.filter(|sort| sort.column == column_id)
		.map(|sort| sort.direction);

	let direction = match current {
		None => Some(SortDirection::Ascending),
		Some(SortDirection::Ascending) => Some(SortDirection::Descending),
		Some(SortDirection::Descending) => None,
	};

	TableState {
		sorting: direction.map(|direction| SortSpec {
			column: column_id.to_owned(),
			direction,
		}),
		extra_sorts: Vec::new(),
		filter: state.filter.clone(),
		page: 0,
		page_size: state.page_size,
	}
}

/// The state a multi-column header press (e.g. Shift+click) proposes.
///
/// Unlike [`for_header_press`], other active sort columns stay intact:
/// - if `column_id` is not sorted, appends it as `Ascending` (becoming primary
///   when no sort is active, or a secondary tie-breaker otherwise);
/// - if `column_id` is `Ascending`, flips it to `Descending` in place;
/// - if `column_id` is `Descending`, removes it and promotes the next sort if
///   the primary column was removed.
///
/// Every change restarts from the first page.
#[must_use]
pub fn for_multi_header_press(state: &TableState, column_id: &str) -> TableState {
	let mut specs: Vec<SortSpec> = state.active_sorts().into_iter().cloned().collect();

	if let Some(pos) = specs.iter().position(|spec| spec.column == column_id) {
		match specs[pos].direction {
			SortDirection::Ascending => specs[pos].direction = SortDirection::Descending,
			SortDirection::Descending => {
				specs.remove(pos);
			}
		}
	} else {
		specs.push(SortSpec {
			column: column_id.to_owned(),
			direction: SortDirection::Ascending,
		});
	}

	let mut iter = specs.into_iter();
	let sorting = iter.next();
	let extra_sorts = iter.collect();

	TableState {
		sorting,
		extra_sorts,
		filter: state.filter.clone(),
		page: 0,
		page_size: state.page_size,
	}
}

/// The state a new filter text proposes: the first page of the new matches.
#[must_use]
pub fn for_filter(state: &TableState, text: impl Into<String>) -> TableState {
	TableState {
		sorting: state.sorting.clone(),
		extra_sorts: state.extra_sorts.clone(),
		filter: text.into(),
		page: 0,
		page_size: state.page_size,
	}
}

/// The state a page turn proposes, clamped to the filtered rows' pages.
#[must_use]
pub fn for_page(state: &TableState, total_filtered: usize, page: usize) -> TableState {
	let pages = page_count(total_filtered, state.page_size);
	TableState {
		sorting: state.sorting.clone(),
		extra_sorts: state.extra_sorts.clone(),
		filter: state.filter.clone(),
		page: page.min(pages - 1),
		page_size: state.page_size,
	}
}

/// How many pages `total` filtered rows occupy: always at least one, so an
/// empty table still has a page to show.
#[must_use]
pub fn page_count(total: usize, page_size: Option<NonZeroUsize>) -> usize {
	match page_size {
		Some(size) => total.div_ceil(size.get()).max(1),
		None => 1,
	}
}

/// The rows a table shows: the current page, and the counts the controls
/// need.
///
/// The pipeline is the `TanStack` order: filter, then sort, then paginate. A
/// row matches the filter when any column's cell matches that column's
/// filter rule — cell text containing the query, case-insensitively, unless
/// the column overrides it. The sort is a stable comparison of the filtered
/// rows across all active sort columns in priority order, so equal keys keep
/// their source order.
#[derive(Debug)]
pub struct TableRows<'a, T> {
	/// The rows on the current page.
	pub rows: Vec<&'a T>,
	/// The rows the filter kept.
	pub total: usize,
	/// How many pages the filtered rows occupy.
	pub pages: usize,
	/// The zero-based page shown: the state's page, clamped to `pages`, so a
	/// page past the end after the data shrank shows the last page.
	pub page: usize,
}

impl<T> TableRows<'_, T> {
	/// The one-based page number, for display.
	#[must_use]
	pub fn page_number(&self) -> usize {
		self.page + 1
	}
}

/// Resolves the rows a table shows for `data` under `state`.
pub fn rows<'a, T>(data: &'a [T], columns: &[Column<T>], state: &TableState) -> TableRows<'a, T> {
	let mut kept: Vec<&T> = if state.filter.is_empty() {
		data.iter().collect()
	} else {
		let query_lowercase = state.filter.to_lowercase();
		data.iter()
			.filter(|row| {
				columns
					.iter()
					.any(|column| column.matches(row, &state.filter, &query_lowercase))
			})
			.collect()
	};

	let active: Vec<(&Column<T>, SortDirection)> = state
		.active_sorts()
		.into_iter()
		.filter_map(|spec| {
			columns
				.iter()
				.find(|column| column.id == spec.column && column.is_sortable())
				.map(|column| (column, spec.direction))
		})
		.collect();

	match active.as_slice() {
		[] => {}
		[(column, direction)] => {
			column.sort(&mut kept, *direction);
		}
		many => {
			let prepared: Vec<_> = many
				.iter()
				.filter_map(|(column, direction)| column.prepare_sort(&kept, *direction))
				.collect();
			if !prepared.is_empty() {
				let mut order: Vec<usize> = (0..kept.len()).collect();
				order.sort_by(|&left, &right| {
					for key in &prepared {
						let ord = key.compare(&kept, left, right);
						if ord != Ordering::Equal {
							return ord;
						}
					}

					Ordering::Equal
				});
				kept = order.into_iter().map(|idx| kept[idx]).collect();
			}
		}
	}

	let total = kept.len();
	let pages = page_count(total, state.page_size);
	let page = state.page.min(pages - 1);

	let rows = match state.page_size {
		Some(size) => {
			let start = page * size.get();
			let end = start.saturating_add(size.get()).min(total);
			kept[start..end].to_vec()
		}
		None => kept,
	};

	TableRows {
		rows,
		total,
		pages,
		page,
	}
}
