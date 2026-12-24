//! What UI Automation asks of a table: how large it is, where a cell is, and
//! which header stands over it.

use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Ole::SafeArrayCreateVector;
use windows::Win32::System::Ole::SafeArrayDestroy;
use windows::Win32::System::Ole::SafeArrayPutElement;
use windows::Win32::System::Variant::VT_UNKNOWN;

use super::*;

pub(super) fn is_table(role: Option<Role>) -> bool {
	matches!(role, Some(Role::Table | Role::Grid | Role::TreeGrid))
}

pub(super) fn is_cell(role: Option<Role>) -> bool {
	matches!(
		role,
		Some(Role::Cell | Role::GridCell | Role::ColumnHeader | Role::RowHeader)
	)
}

fn is_row(role: Option<Role>) -> bool {
	role == Some(Role::Row)
}

fn role(widget: &Widget) -> Option<Role> {
	widget.props.borrow().aria().role
}

/// The parts of a table inside `widget`, in order. A row may be in a group, a
/// scroll view, or a box that only places it.
fn parts(widget: &Widget, wanted: fn(Option<Role>) -> bool) -> Vec<Rc<Widget>> {
	let mut found = Vec::new();

	for child in widget.children.borrow().iter() {
		if wanted(role(child)) {
			found.push(Rc::clone(child));
		} else {
			found.extend(parts(child, wanted));
		}
	}

	found
}

/// The nearest part of a table around `widget`.
fn around(widget: &Widget, wanted: fn(Option<Role>) -> bool) -> Option<Rc<Widget>> {
	let parent = widget.parent.borrow().upgrade()?;

	if wanted(role(&parent)) {
		Some(parent)
	} else {
		around(&parent, wanted)
	}
}

/// A number the app gives for more rows or columns than are on the screen,
/// such as `aria-rowindex`.
fn number(widget: &Widget, name: &str) -> Option<i32> {
	let props = widget.props.borrow();

	props
		.aria()
		.extra
		.get(name)?
		.parse()
		.ok()
		.filter(|number| *number > 0)
}

/// The parts with their places, counted from 0, unless the app says.
fn placed(parts: Vec<Rc<Widget>>, name: &str) -> impl Iterator<Item = (i32, Rc<Widget>)> {
	(0..)
		.zip(parts)
		.map(move |(index, part)| (number(&part, name).map_or(index, |index| index - 1), part))
}

/// A cell and where it is in its table.
struct Cell {
	row: i32,
	column: i32,
	widget: Rc<Widget>,
}

fn cells(table: &Widget) -> impl Iterator<Item = Cell> {
	placed(parts(table, is_row), "aria-rowindex").flat_map(|(row, around_it)| {
		placed(parts(&around_it, is_cell), "aria-colindex").map(move |(column, widget)| Cell {
			row,
			column,
			widget,
		})
	})
}

fn table_around(cell: &Widget) -> Option<Rc<Widget>> {
	around(&*around(cell, is_row)?, is_table)
}

pub(super) fn is_in_table(cell: &Widget) -> bool {
	is_cell(role(cell)) && table_around(cell).is_some()
}

/// The headers of one kind in `table`, for the cells that `at` holds.
fn headers(
	table: &Widget,
	kind: Role,
	at: impl Fn(&Cell) -> bool,
) -> windows::core::Result<*mut SAFEARRAY> {
	let headers = cells(table)
		.filter(|cell| role(&cell.widget) == Some(kind) && at(cell))
		.map(|cell| cell.widget)
		.collect::<Vec<_>>();

	array(&headers)
}

/// All the text in a cell, which is its name, as in a browser.
pub(super) fn words(widget: &Widget) -> String {
	let mut words = Vec::new();

	for child in widget.children.borrow().iter() {
		let props = child.props.borrow();

		if props.aria().is_hidden() || props.hidden == Some(true) {
			continue;
		}

		let own = props
			.accessibility_label
			.as_deref()
			.or(props.text.as_deref());
		let said = own.map_or_else(|| self::words(child), str::to_owned);

		if !said.is_empty() {
			words.push(said);
		}
	}

	words.join(" ")
}

fn provider(widget: &Rc<Widget>) -> IRawElementProviderSimple {
	ElementProvider {
		widget: Rc::downgrade(widget),
		hwnd: widget.element_window(),
	}
	.into()
}

/// The elements as UI Automation takes them, which frees the array.
fn array(widgets: &[Rc<Widget>]) -> windows::core::Result<*mut SAFEARRAY> {
	let length = u32::try_from(widgets.len()).map_err(|_| E_INVALIDARG)?;
	// SAFETY: A vector of interface pointers with a valid length.
	let array = unsafe { SafeArrayCreateVector(VT_UNKNOWN, 0, length) };

	if array.is_null() {
		return Err(E_OUTOFMEMORY.into());
	}

	for (index, widget) in (0..).zip(widgets) {
		let element: IUnknown = provider(widget).cast()?;

		// SAFETY: The index is within the vector made above, which takes a
		// reference of its own to the element.
		if let Err(error) =
			unsafe { SafeArrayPutElement(array, &raw const index, element.as_raw()) }
		{
			// SAFETY: Nothing else has the array yet.
			let _ = unsafe { SafeArrayDestroy(array) };

			return Err(error);
		}
	}

	Ok(array)
}

impl ElementProvider_Impl {
	/// This cell in its table.
	fn cell(&self) -> windows::core::Result<(Rc<Widget>, Cell)> {
		let widget = living(&self.widget)?;

		table_around(&widget)
			.and_then(|table| {
				let cell = cells(&table).find(|cell| cell.widget.id == widget.id)?;

				Some((table, cell))
			})
			.ok_or_else(|| HRESULT(UIA_E_NOTSUPPORTED as i32).into())
	}
}

impl IGridProvider_Impl for ElementProvider_Impl {
	fn GetItem(&self, row: i32, column: i32) -> windows::core::Result<IRawElementProviderSimple> {
		if !(0..self.RowCount()?).contains(&row) || !(0..self.ColumnCount()?).contains(&column) {
			return Err(E_INVALIDARG.into());
		}

		let table = living(&self.widget)?;

		// A long table has only some of its rows. An empty error is a null
		// element, which is no failure.
		cells(&table)
			.find(|cell| (cell.row, cell.column) == (row, column))
			.map(|cell| provider(&cell.widget))
			.ok_or_else(windows::core::Error::empty)
	}

	fn RowCount(&self) -> windows::core::Result<i32> {
		let table = living(&self.widget)?;

		Ok(number(&table, "aria-rowcount").unwrap_or_else(|| {
			cells(&table)
				.map(|cell| cell.row + 1)
				.max()
				.unwrap_or_default()
		}))
	}

	fn ColumnCount(&self) -> windows::core::Result<i32> {
		let table = living(&self.widget)?;

		Ok(number(&table, "aria-colcount").unwrap_or_else(|| {
			cells(&table)
				.map(|cell| cell.column + 1)
				.max()
				.unwrap_or_default()
		}))
	}
}

impl ITableProvider_Impl for ElementProvider_Impl {
	fn GetRowHeaders(&self) -> windows::core::Result<*mut SAFEARRAY> {
		headers(&*living(&self.widget)?, Role::RowHeader, |_| true)
	}

	fn GetColumnHeaders(&self) -> windows::core::Result<*mut SAFEARRAY> {
		headers(&*living(&self.widget)?, Role::ColumnHeader, |_| true)
	}

	fn RowOrColumnMajor(&self) -> windows::core::Result<RowOrColumnMajor> {
		Ok(RowOrColumnMajor_RowMajor)
	}
}

impl IGridItemProvider_Impl for ElementProvider_Impl {
	fn Row(&self) -> windows::core::Result<i32> {
		Ok(self.cell()?.1.row)
	}

	fn Column(&self) -> windows::core::Result<i32> {
		Ok(self.cell()?.1.column)
	}

	fn RowSpan(&self) -> windows::core::Result<i32> {
		Ok(1)
	}

	fn ColumnSpan(&self) -> windows::core::Result<i32> {
		Ok(1)
	}

	fn ContainingGrid(&self) -> windows::core::Result<IRawElementProviderSimple> {
		Ok(provider(&self.cell()?.0))
	}
}

/// A header isn't told as its own, or a screen reader would say it twice.
impl ITableItemProvider_Impl for ElementProvider_Impl {
	fn GetRowHeaderItems(&self) -> windows::core::Result<*mut SAFEARRAY> {
		let (table, cell) = self.cell()?;

		headers(&table, Role::RowHeader, |header| {
			header.row == cell.row && header.column != cell.column
		})
	}

	fn GetColumnHeaderItems(&self) -> windows::core::Result<*mut SAFEARRAY> {
		let (table, cell) = self.cell()?;

		headers(&table, Role::ColumnHeader, |header| {
			header.column == cell.column && header.row != cell.row
		})
	}
}
