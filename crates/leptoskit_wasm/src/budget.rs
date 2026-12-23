//! What a guest may ask the host to hold and to do.
//!
//! The guest's own memory and instructions are what limit an app. The host
//! holds and does more for a guest than the guest itself does, but in
//! proportion, so none of these limits is one that an app reaches first: they
//! stop a module that keeps asking without keeping anything itself. What a
//! host holds survives refueling; only work is replenished.

use super::DEFAULT_FUEL_BUDGET;
use super::HostTrap;
use super::MAX_MEMORY_BYTES;
use super::host_trap;

/// Maximum live wire nodes, including detached and implicitly created ones.
/// A guest built with leptoskit keeps over half a kilobyte for each, so
/// [`MAX_MEMORY_BYTES`] holds fewer.
pub const MAX_RENDER_NODES: usize = 1 << 20;
/// Maximum sum of retained property payloads for all live nodes, as large as
/// the memory a guest writes them from. Compact Rive updates also retain the
/// original scene's payload. Counting input conservatively covers unknown
/// fields and whitespace.
pub const MAX_RENDER_PROPERTY_BYTES: usize = MAX_MEMORY_BYTES;
/// Host work per entry point, in bytes plus a fixed cost per node operation:
/// about a nanosecond each, as an instruction of the guest's own is.
///
/// It matches [`DEFAULT_FUEL_BUDGET`], and what the host does is in proportion
/// to what the guest asked for, which costs the guest more to work out than
/// the host to do. So only a guest that asks for the same thing forever
/// reaches it: an app runs out of fuel first.
pub const MAX_RENDER_WORK: u64 = DEFAULT_FUEL_BUDGET;
/// Maximum JSON bytes retained in an undrained headless mutation queue: a few
/// complete renders of the largest app, since one entry may render more than
/// once. A platform drains the queue after every turn.
pub const MAX_RENDER_MUTATION_BYTES: usize = 4 * MAX_MEMORY_BYTES;

#[derive(Debug)]
pub(super) struct RenderBudget {
	pub property_bytes: usize,
	/// [`MAX_RENDER_NODES`], unless a test lowers it.
	pub max_nodes: usize,
	/// [`MAX_RENDER_PROPERTY_BYTES`], unless a test lowers it.
	pub max_property_bytes: usize,
	/// [`MAX_RENDER_WORK`], unless a test lowers it.
	pub max_work: u64,
	remaining_work: u64,
	failure: Option<&'static str>,
}

impl Default for RenderBudget {
	fn default() -> Self {
		Self {
			property_bytes: 0,
			max_nodes: MAX_RENDER_NODES,
			max_property_bytes: MAX_RENDER_PROPERTY_BYTES,
			max_work: MAX_RENDER_WORK,
			remaining_work: MAX_RENDER_WORK,
			failure: None,
		}
	}
}

impl RenderBudget {
	pub fn error(&self) -> Option<&'static str> {
		self.failure
	}

	pub fn stop(&mut self, message: &'static str) {
		self.failure.get_or_insert(message);
	}

	pub fn reject(&mut self, message: &'static str) -> HostTrap {
		self.stop(message);
		host_trap(message)
	}

	pub fn refuel(&mut self) -> Result<(), HostTrap> {
		if let Some(error) = self.failure {
			return Err(host_trap(error));
		}

		self.remaining_work = self.max_work;
		Ok(())
	}

	pub fn charge(&mut self, bytes: usize) -> Result<(), HostTrap> {
		if let Some(error) = self.failure {
			return Err(host_trap(error));
		}

		let bytes = bytes as u64;

		if bytes > self.remaining_work {
			return Err(self.reject(
				"the app never stopped updating its interface; look for a loop that renders forever",
			));
		}

		self.remaining_work -= bytes;
		Ok(())
	}
}

#[cfg(test)]
mod tests;
