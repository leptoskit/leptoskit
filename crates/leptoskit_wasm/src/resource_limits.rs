//! Fixed per-host budgets for initial allocations and subsequent guest growth.
//!
//! Each engine applies them through its own resource limiter, denying a
//! growth past them with the error that engine reports as a refused
//! allocation.

use crate::MAX_MEMORY_BYTES;
use crate::MAX_TABLE_ELEMENTS;

/// A fresh host always carries the same bounds, including unexported resources.
#[derive(Debug, Default)]
pub(crate) struct ResourceLimits;

impl ResourceLimits {
	/// Instances a host may create.
	pub(crate) const INSTANCES: usize = 1;
	/// Memories a host may create.
	pub(crate) const MEMORIES: usize = 1;
	/// Tables a host may create.
	pub(crate) const TABLES: usize = 2;

	/// Whether a memory may grow to `desired` bytes.
	pub(crate) const fn memory_allowed(desired: usize) -> bool {
		desired <= MAX_MEMORY_BYTES
	}

	/// Whether a table may grow to `desired` elements.
	pub(crate) const fn table_allowed(desired: usize) -> bool {
		desired <= MAX_TABLE_ELEMENTS
	}
}
