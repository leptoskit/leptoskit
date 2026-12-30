//! <!-- {=wasmSummary|trim|linePrefix:"//! ":true} -->
//!
//! This is what makes the shipped app a shell: the interface arrives as Wasm, renders
//! through the same renderer, and can be replaced without a store update. The generated
//! iOS, Android, macOS, Windows, and Linux hosts embed it.
//!
//! <!-- {/wasmSummary} -->
//!
//! This is the piece that makes code push work like React Native's: the app
//! shipped through the store is a thin native shell, and the *interface* is a
//! wasm module fetched over the air. The host runs that module in
//! `wasmi` — a pure interpreter that needs no JIT compilation — and drives a
//! [`NativeSurface`] through a versioned ABI.
//!
//! With the `compiled` feature, a host can instead run the guest the app
//! shipped with as machine code compiled when the app was built
//! (`WasmHost::from_precompiled`, on Wasmtime), which costs roughly half the
//! work. A guest fetched over the air, and every guest on iOS, stays on the
//! interpreter.
//!
//! # The ABI
//!
//! The module imports host functions from the `leptoskit` module. Ids are
//! `i64`s the module chooses; pointers, lengths, and indices are `i32`s
//! read as unsigned.
//!
//! - `node_create(id, kind)` — create a widget
//! - `node_set_props(id, ptr, len)` — set props from JSON in wasm memory
//! - `node_insert(parent, child, index)` — attach a child
//! - `node_remove(parent, child)` — detach a child
//! - `node_delete(id)` — destroy a widget
//! - `commit()` — hand the assembled tree to the renderer
//!
//! The module exports:
//!
//! - `memory` — its linear memory;
//! - `leptoskit_main()` — build and commit the initial tree;
//! - `leptoskit_event(id, kind, ptr, len) -> i32` — rebuild after an event and
//!   return `1` when the event was handled. `ptr`/`len` point at a JSON payload
//!   for change, submit, scroll, toggle, value-change, and key events, and are
//!   `0` otherwise. Toggle payloads are `{"checked":true}`; value-change
//!   payloads are `{"value":0.5}`, with a JSON boolean and number respectively;
//!   key payloads are
//!   `{"key":"p","ctrl":true,"alt":false,"shift":false,"meta":false}`, where a
//!   host that predates `meta` leaves it out and the module reads it as
//!   `false`. On a device whose shortcuts use ⌘ the payload also has
//!   `"command":true`. A module that predates key events answers them `0`,
//!   unhandled;
//! - `leptoskit_alloc(len) -> ptr` — *optional*, but required to receive
//!   payload events: without it those dispatches fail with
//!   [`WasmError::MissingExport`]. It returns a non-zero pointer to `len`
//!   writable bytes;
//! - `leptoskit_viewport(width: f32, height: f32)` — *optional*. When present,
//!   the host reports the viewport in layout units before `leptoskit_main` and
//!   again whenever it changes, for applications that decide by size;
//! - `leptoskit_wire_features(features: i64)` — *optional*. When present, the
//!   host calls it on load, before any other entry point, with the
//!   [`wire::READ_FEATURES`](leptoskit_native::wire::READ_FEATURES) it reads
//!   beyond the formats every host reads. A module sends a feature only once
//!   offered it, so a bundle delivered by code push still renders on an older
//!   host. `leptoskit_native`'s `guest` feature exports it;
//! - `leptoskit_abi_version() -> i32` — *optional*. When present, the host
//!   calls it on load and refuses a module whose answer differs from
//!   [`ABI_VERSION`]. Modules that omit it are assumed to speak the current
//!   version;
//! - `leptoskit_clock(unix_ms: i64)` — *optional*. The module has no clock of
//!   its own, so when this is present the host calls it with the wall clock, in
//!   milliseconds since the Unix epoch, before every other entry point.
//!   `leptoskit_query`'s `guest` feature exports it. Hosts and modules that
//!   predate it skip it;
//! - `leptoskit_system_back() -> i32` — *optional*. The platform's Back, such
//!   as Android's Back gesture or button, reaches it through
//!   [`WasmHost::system_back`]. It returns `1` when the module went back, so
//!   the platform stays where it is, and `0` when there was nothing to go back
//!   to, so the platform leaves. The host then calls `leptoskit_flush`, when
//!   present, and commits what changed. A module without it never handles Back;
//! - `leptoskit_panic_info() -> i64` — *optional*. Returns a packed `(ptr, len)`
//!   describing the last guest panic (pointer in the high 32 bits, byte length
//!   in the low 32 bits; `0` when no panic has been recorded). After a trap,
//!   the host invokes it with a small fuel allowance and reads the UTF-8
//!   payload from linear memory (JSON `{"message", "file", "line", "column"}`
//!   or plain text) to attach it to the trace outcome. No new import is
//!   required, so older hosts continue to load newer guests. `leptoskit_native`'s
//!   `guest` feature exports it automatically.
//!
//! Timers are a reserved bridge plugin, `leptoskit.timer`, rather than a new
//! import. [`WasmHost::enable_timers`] registers it; [`WasmHost::pump_timers`]
//! completes due sleeps on the host thread and wakes the guest. A host that
//! does not enable it leaves the plugin unregistered, so a guest's
//! `leptoskit_bridge::guest::sleep` returns `Unavailable` instead of resolving
//! early; code push can therefore ship timer-using bundles to older hosts.
//!
//! Each guest entry point is fuel-metered; exhausting the instruction budget
//! surfaces as [`WasmError::OutOfFuel`]. Host calls and rendering have separate
//! costs and are not a frame-time guarantee.
//! Each host also permits one linear memory up to [`MAX_MEMORY_BYTES`] and
//! two tables up to [`MAX_TABLE_ELEMENTS`] each. Oversized initial allocations
//! and growth beyond those budgets trap with
//! [`WasmError::ResourceLimitExceeded`]. These limits apply before the module's
//! start function and throughout its lifetime.
//!
//! ## Tree rules
//!
//! The host keeps the wire tree a tree, and traps the offending call
//! otherwise:
//!
//! - `node_insert` *moves* a child that already has a parent, exactly like the
//!   DOM's `insertBefore`: the child is detached first, then inserted. An
//!   `index` past the end appends.
//! - `node_insert` refuses to put a node inside itself or one of its own
//!   descendants, and refuses to nest deeper than [`MAX_TREE_DEPTH`].
//! - `node_delete` destroys one node and detaches it from its parent; its
//!   children become parentless and must be reattached or deleted.
//! - `commit` renders the single parentless node as the root, once the guest
//!   returns: a guest that commits several times in one call shows the last,
//!   and edits after it wait for the next. Committing with more than one
//!   parentless node traps, and committing with no nodes at all leaves the
//!   previous interface on screen.
//!
//! What an app shows is limited by the memory it may use and by the
//! instructions it may run in one entry. The host has limits of its own on
//! live nodes ([`MAX_RENDER_NODES`]), on the property bytes it keeps for them
//! ([`MAX_RENDER_PROPERTY_BYTES`]), and on the work it does for one entry
//! ([`MAX_RENDER_WORK`]), each set where a guest that keeps its own tree runs
//! out of memory or instructions first. Exceeding one traps and disables
//! further guest entry until the host is reloaded.
//!
//! ## Memory ownership
//!
//! The module owns its memory. `node_set_props` copies the bytes during the
//! call, so the module may reuse them as soon as it returns. Event payloads
//! are written into a buffer the module handed out from `leptoskit_alloc`;
//! the host never frees it, so the module reclaims it once `leptoskit_event`
//! returns.
#![doc(
	html_logo_url = "https://raw.githubusercontent.com/leptoskit/leptoskit/main/docs/src/assets/icon.svg"
)]
#![doc(
	html_favicon_url = "https://raw.githubusercontent.com/leptoskit/leptoskit/main/docs/src/assets/mark.svg"
)]

use std::collections::HashMap;
use std::collections::HashSet;
use std::collections::VecDeque;
use std::collections::hash_map::Entry;

use leptoskit_native::Element;
use leptoskit_native::EventOutcome;
use leptoskit_native::HeadlessBackend;
use leptoskit_native::HoverTracking;
use leptoskit_native::NativeBackend;
use leptoskit_native::NativeEvent;
use leptoskit_native::NativeKind;
use leptoskit_native::NativeSurface;
use leptoskit_yoga::NodeId;

mod budget;
mod engine;
mod imports;
mod incremental;
mod plugins;
pub mod replay;
mod resource_limits;
mod shims;

mod trace;

pub use budget::MAX_RENDER_MUTATION_BYTES;
pub use budget::MAX_RENDER_NODES;
pub use budget::MAX_RENDER_PROPERTY_BYTES;
pub use budget::MAX_RENDER_WORK;
pub use plugins::PluginPolicy;
pub use trace::RecordOptions;

/// Fast non-cryptographic hasher for internal wire-id maps.
#[derive(Default)]
pub(crate) struct FastHasher(u64);

impl std::hash::Hasher for FastHasher {
	#[inline]
	fn write(&mut self, bytes: &[u8]) {
		for &byte in bytes {
			self.0 = (self.0.rotate_left(5) ^ u64::from(byte)).wrapping_mul(0x517c_c1b7_2722_0a95);
		}
	}

	#[inline]
	fn write_i64(&mut self, value: i64) {
		self.0 = (self.0.rotate_left(5) ^ (value as u64)).wrapping_mul(0x517c_c1b7_2722_0a95);
	}

	#[inline]
	fn finish(&self) -> u64 {
		self.0
	}
}

pub(crate) type FastHash = std::hash::BuildHasherDefault<FastHasher>;

/// The ABI version this host speaks.
pub const ABI_VERSION: u32 = 1;

/// A node's properties as the host reads them from the guest.
pub use leptoskit_native::wire::WireNode;

/// The payload delivered with a text-change or submit event.
#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct WireEvent {
	/// A string value, for change and submit events.
	#[serde(default)]
	pub value: String,
}

/// The event kind codes crossing the ABI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventKind {
	/// Activation.
	Press,
	/// Content changed.
	Change,
	/// Content submitted.
	Submit,
	/// Focus gained.
	Focus,
	/// Focus lost.
	Blur,
	/// Scrolled.
	Scroll,
	/// A boolean control proposed a checked state.
	Toggle,
	/// A numeric control proposed a finite value.
	ValueChange,
	/// A key was pressed while focus was inside the target.
	Key,
	/// The person asked a modal or popover to close.
	Dismiss,
	/// A raw pointer down, move, up, or cancel event.
	Pointer,
	/// A pointer entered or left the widget's bounds.
	Hover,
	/// A mouse wheel or trackpad scroll delta event.
	Wheel,
	/// A context menu was requested at a viewport point.
	ContextMenu,
	/// The widget's laid-out rectangle changed.
	Layout,
	/// A host gesture recognizer fired for a serialized gesture spec.
	Gesture,
}

impl EventKind {
	/// The ABI code for the kind.
	pub fn code(self) -> i32 {
		match self {
			Self::Press => 0,
			Self::Change => 1,
			Self::Submit => 2,
			Self::Focus => 3,
			Self::Blur => 4,
			Self::Scroll => 5,
			Self::Toggle => 6,
			Self::ValueChange => 7,
			Self::Key => 8,
			Self::Dismiss => 9,
			Self::Pointer => 10,
			Self::Hover => 11,
			Self::Wheel => 12,
			Self::ContextMenu => 13,
			Self::Layout => 14,
			Self::Gesture => 15,
		}
	}

	/// Decodes an ABI event kind code into an [`EventKind`], if recognized.
	#[must_use]
	pub const fn from_code(code: i32) -> Option<Self> {
		match code {
			0 => Some(Self::Press),
			1 => Some(Self::Change),
			2 => Some(Self::Submit),
			3 => Some(Self::Focus),
			4 => Some(Self::Blur),
			5 => Some(Self::Scroll),
			6 => Some(Self::Toggle),
			7 => Some(Self::ValueChange),
			8 => Some(Self::Key),
			9 => Some(Self::Dismiss),
			10 => Some(Self::Pointer),
			11 => Some(Self::Hover),
			12 => Some(Self::Wheel),
			13 => Some(Self::ContextMenu),
			14 => Some(Self::Layout),
			15 => Some(Self::Gesture),
			_ => None,
		}
	}

	/// Human-readable event kind name.
	#[must_use]
	pub const fn name(self) -> &'static str {
		match self {
			Self::Press => "press",
			Self::Change => "change",
			Self::Submit => "submit",
			Self::Focus => "focus",
			Self::Blur => "blur",
			Self::Scroll => "scroll",
			Self::Toggle => "toggle",
			Self::ValueChange => "value_change",
			Self::Key => "key",
			Self::Dismiss => "dismiss",
			Self::Pointer => "pointer",
			Self::Hover => "hover",
			Self::Wheel => "wheel",
			Self::ContextMenu => "context_menu",
			Self::Layout => "layout",
			Self::Gesture => "gesture",
		}
	}
}

/// The deepest wire tree the host accepts, counting the root as level one.
///
/// Assembly validates this bound before constructing nested elements. Later
/// rendering stages recurse through the tree, so the limit also bounds their
/// stack usage. Real interfaces sit far below it.
pub const MAX_TREE_DEPTH: usize = 256;

/// The fuel granted to each wasm entry point unless
/// [`WasmHost::set_fuel_budget`] overrides it: several seconds of work, so a
/// slow turn finishes, yet an infinite loop in a bad bundle gives up.
pub const DEFAULT_FUEL_BUDGET: u64 = 10_000_000_000;

/// The linear-memory ceiling per host: 512 MiB (8,192 WebAssembly pages).
///
/// The single-memory limit makes this a total linear-memory budget, including
/// memories the guest does not export. A guest takes memory as it needs it, so
/// this is what the largest app may use, not what any app does. Interpreter
/// metadata and host-side allocations are separate from this budget.
pub const MAX_MEMORY_BYTES: usize = 512 * 1024 * 1024;

/// The element ceiling for each of a host's two permitted tables.
///
/// Rust guests can use both an indirect-function table and an externref table.
pub const MAX_TABLE_ELEMENTS: usize = 65_536;

/// How many non-timer plugin requests a host may hold while it drains timers.
///
/// A host that installs its own plugin router takes these with
/// [`WasmHost::take_routed_request`]. Unclaimed requests fail rather than
/// grow without bound.
const MAX_ROUTED_REQUESTS: usize = 64;

/// How many non-timer cancellations a host may hold while it drains timers.
const MAX_ROUTED_CANCELLATIONS: usize = 64;

/// How many requests or cancellations one timer turn moves.
const TIMER_TURN: usize = 64;

/// The whole tree under a committed root, assembled because nothing usable was
/// committed before, the root changed, or the tree resolves relationships.
#[derive(Debug)]
struct Assembled {
	tree: Element,
	structure: incremental::Structure,
}

#[derive(Debug, Default, Clone)]
struct HostNode {
	kind: Option<NativeKind>,
	wire: WireNode,
	property_bytes: usize,
	/// Original payload bound retained while compact updates reuse its scene.
	rive_bytes: usize,
	parent: Option<i64>,
	children: Vec<i64>,
	dirty_props: bool,
	dirty_structure: bool,
	/// What the last patch plan that walked through the node learned of its
	/// ancestors (see `HostState::patch_walk`).
	walk: incremental::Walk,
}

/// Nodes changed since a commit, each as the commit left it.
type Uncommitted = HashMap<i64, Option<Box<HostNode>>, FastHash>;

/// What the host accumulates between `node_*` calls and a `commit`.
///
/// `children` and `parent` always describe a forest: every node has at most
/// one parent and no node is its own ancestor.
#[derive(Debug, Default)]
struct HostState {
	plugins: leptoskit_bridge::Bridge,
	plugin_policy: Option<PluginPolicy>,
	resolved_plugin_names: HashMap<u32, String>,
	nodes: HashMap<i64, HostNode, FastHash>,
	budget: budget::RenderBudget,
	/// Every node without a parent; a commit renders the only one.
	roots: HashSet<i64, FastHash>,
	/// Nodes whose props changed since the last commit (deduped via
	/// `HostNode::dirty_props`).
	dirty_props: Vec<i64>,
	/// Nodes whose kind or child list changed since the last commit (deduped
	/// via `HostNode::dirty_structure`).
	dirty_structure: Vec<i64>,
	/// The tree the surface last committed.
	committed: incremental::Committed,
	/// Whether the committed tree declares accessibility relationships, so
	/// the next commit must be complete.
	relationships: bool,
	/// The root the guest last committed, until the host renders it. A
	/// commit only asks: the host renders once, when the guest returns,
	/// however many times it was asked meanwhile.
	requested: Option<i64>,
	/// The nodes the guest changed after that commit, as the commit left
	/// them, or `None` for one that did not exist; see [`Self::preserve`].
	uncommitted: Uncommitted,
	commits: u32,
	/// The notional length of the wasm-bindgen externref table, grown by
	/// [`shims`] when a guest links wasm-bindgen's runtime.
	externref_table: i32,
	/// How many reporting shim calls [`shims`] has logged, so a guest calling
	/// one in a loop cannot flood the device log.
	reported_shims: u32,
	/// Dense wire id table indexed by committed `NodeId::index()`, resynced
	/// after commits and environment changes.
	wire_by_node: Vec<Option<i64>>,
	/// The incremental planner's record of the committed nodes with a change
	/// below them, empty between commits and kept for its capacity.
	changed_below: HashSet<i64, FastHash>,
	/// Which patch plan is running, so a node's [`HostNode::walk`] answers
	/// only for the plan that wrote it.
	walk_stamp: u32,
	/// The nodes one walk passed, kept for its capacity.
	walked: Vec<i64>,
	/// The regions a patch plan found, and whether each is a subtree, kept
	/// for its capacity.
	planned_regions: Vec<(i64, bool)>,
	/// A node's props as `node_set_props` decodes them, before they are
	/// swapped into the node, which leaves its old props here until the
	/// next decode.
	decoded: WireNode,
	/// The last applied patches' lists, empty and kept for their capacity:
	/// a list of elements as long as a screen's rows is a large allocation.
	patch_lists: incremental::WirePatches,
	/// Gesture recognizer callbacks fired by the host surface's gesture arena,
	/// drained and delivered to the Wasm guest after each pointer/advance step.
	gesture_events:
		std::sync::Arc<std::sync::Mutex<Vec<(i64, leptoskit_native::GestureCallbackEvent)>>>,
	/// Wire feature bitmask offered to the guest on load.
	wire_features: u64,
	/// Active trace recorder or replayer. `None` by default so normal execution
	/// pays a single branch and zero allocations.
	trace: Option<trace::Session>,
}

impl HostState {
	/// Keeps node `id` as the last commit left it, before a call changes it.
	///
	/// A commit shows the tree as it was when the guest called it, but the
	/// host renders only once the guest returns. A guest that commits last,
	/// as one built with leptoskit does, keeps nothing.
	#[inline]
	fn preserve(&mut self, id: i64) {
		if self.requested.is_some() {
			self.preserve_now(id);
		}
	}

	#[cold]
	#[inline(never)]
	fn preserve_now(&mut self, id: i64) {
		if let Entry::Vacant(entry) = self.uncommitted.entry(id) {
			entry.insert(self.nodes.get(&id).cloned().map(Box::new));
		}
	}

	/// Puts back the nodes changed after the commit being rendered, and
	/// returns them as the guest left them, for [`Self::replay`].
	fn rewind(&mut self) -> Uncommitted {
		let mut edits = std::mem::take(&mut self.uncommitted);

		if edits.is_empty() {
			return edits;
		}

		self.exchange(&mut edits);
		let Self {
			nodes,
			dirty_props,
			dirty_structure,
			..
		} = self;
		dirty_props.retain(|id| nodes.get(id).is_some_and(|node| node.dirty_props));
		dirty_structure.retain(|id| nodes.get(id).is_some_and(|node| node.dirty_structure));

		edits
	}

	/// Applies the edits [`Self::rewind`] returned again. Every node they
	/// touch counts as changed since the commit just rendered.
	fn replay(&mut self, mut edits: Uncommitted) {
		if edits.is_empty() {
			return;
		}

		self.exchange(&mut edits);

		for id in edits.into_keys() {
			let Some(node) = self.nodes.get_mut(&id) else {
				continue;
			};
			node.dirty_props = true;
			node.dirty_structure = true;
			self.dirty_props.push(id);
			self.dirty_structure.push(id);
		}

		// A commit that could not be rendered leaves its own changes listed.
		for dirty in [&mut self.dirty_props, &mut self.dirty_structure] {
			dirty.sort_unstable();
			dirty.dedup();
		}
	}

	/// Swaps each of `kept` with the node the tree holds under its id.
	fn exchange(&mut self, kept: &mut Uncommitted) {
		for (&id, kept) in kept {
			let current = match kept.take() {
				Some(node) => self.nodes.insert(id, *node),
				None => self.nodes.remove(&id),
			};
			*kept = current.map(Box::new);
		}
	}

	#[inline]
	fn mark_dirty_structure(&mut self, id: i64) {
		if let Some(node) = self.nodes.get_mut(&id)
			&& !node.dirty_structure
		{
			node.dirty_structure = true;
			self.dirty_structure.push(id);
		}
	}

	#[inline]
	fn set_wire_by_node(&mut self, index: usize, wire: i64) {
		if self.wire_by_node.len() <= index {
			self.wire_by_node.resize(index + 1, None);
		}

		self.wire_by_node[index] = Some(wire);
	}

	#[inline]
	fn clear_wire_by_node(&mut self, index: usize, expected_wire: i64) {
		if let Some(slot) = self.wire_by_node.get_mut(index)
			&& *slot == Some(expected_wire)
		{
			*slot = None;
		}
	}

	#[inline]
	fn wire_for_node(&self, index: usize) -> Option<i64> {
		self.wire_by_node.get(index).copied().flatten()
	}

	/// Detaches `child` from its parent, if it has one.
	fn detach(&mut self, child: i64) {
		if self.requested.is_some() {
			self.preserve_now(child);

			if let Some(parent) = self.nodes.get(&child).and_then(|node| node.parent) {
				self.preserve_now(parent);
			}
		}

		let Some(parent) = self
			.nodes
			.get_mut(&child)
			.and_then(|node| node.parent.take())
		else {
			return;
		};
		self.roots.insert(child);
		self.mark_dirty_structure(parent);

		if let Some(parent_node) = self.nodes.get_mut(&parent) {
			if parent_node.children.last() == Some(&child) {
				parent_node.children.pop();
			} else if let Some(pos) = parent_node.children.iter().rposition(|&e| e == child) {
				parent_node.children.remove(pos);
			}

			// Moving a wide subtree between parents must not retain every
			// parent's historical maximum child capacity.
			if parent_node.children.is_empty() {
				parent_node.children = Vec::new();
			} else if parent_node.children.capacity() >= 16
				&& parent_node.children.len() <= parent_node.children.capacity() / 4
			{
				parent_node.children.shrink_to_fit();
			}
		}
	}

	fn check_nodes(&mut self, additional: usize) -> Result<(), HostTrap> {
		if additional > self.budget.max_nodes - self.nodes.len() {
			return Err(self.budget.reject(
				"the app put more than a million elements on the screen; reload the guest",
			));
		}

		Ok(())
	}

	fn sibling_count(&self, child: i64) -> usize {
		self.nodes
			.get(&child)
			.and_then(|node| node.parent)
			.and_then(|parent| self.nodes.get(&parent))
			.map_or(0, |parent| parent.children.len())
	}

	/// [`Self::assemble`] with the same budget a guest's `commit` pays.
	fn assemble_checked(&mut self, root: i64) -> Result<Assembled, HostTrap> {
		self.budget
			.charge(self.nodes.len() * 256 + self.budget.property_bytes)?;
		self.assemble(root)
	}

	/// Assembles and validates the whole tree under `root`.
	fn assemble(&mut self, root: i64) -> Result<Assembled, HostTrap> {
		let (tree, structure, _) = self.assemble_subtree(root, false, None)?;
		tree.validate()
			.map_err(|error| host_trap(error.to_string()))?;
		Ok(Assembled { tree, structure })
	}
}

/// Errors raised by the host.
#[derive(Debug, thiserror::Error)]
pub enum WasmError {
	/// The module could not be compiled or instantiated.
	#[error("could not compile the wasm module: {0}")]
	Compile(String),
	/// The module, or a host function it called, trapped.
	#[error("host call failed: {0}")]
	Trap(String),
	/// The module does not export what the ABI requires.
	#[error("missing export `{0}`; the module does not implement the leptoskit ABI")]
	MissingExport(String),
	/// The module declares an ABI version this host does not speak.
	#[error("the module speaks leptoskit ABI version {found}, but this host speaks {expected}")]
	AbiMismatch {
		/// [`ABI_VERSION`].
		expected: u32,
		/// What the module's `leptoskit_abi_version` returned.
		found: u32,
	},
	/// The module ran out of fuel.
	#[error("the module exhausted its fuel budget")]
	OutOfFuel,
	/// An initial allocation, resource count, or growth request was refused.
	#[error("the module exceeded its resource limits")]
	ResourceLimitExceeded,
}

/// Which engine runs a host's guest; see [`WasmHost::engine`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Engine {
	/// The wasmi interpreter, which runs any wasm module on every platform.
	Interpreted,
	/// Machine code compiled before the app shipped, run by Wasmtime; see
	/// [`WasmHost::from_precompiled`].
	Compiled,
}

/// Compiles a guest's wasm to the machine code
/// [`WasmHost::from_precompiled`] loads, for the Rust target triple `target`,
/// such as `x86_64-unknown-linux-gnu`.
///
/// The code uses only the features every CPU of that target has, so it runs
/// on any of them; only the same version of this crate, built with the same
/// target, can load it.
#[cfg(feature = "precompile")]
pub fn precompile(wasm: &[u8], target: &str) -> Result<Vec<u8>, WasmError> {
	engine::precompile(wasm, target)
}

/// Compiles a guest's wasm to machine code for iOS (`aarch64-apple-ios` or
/// `aarch64-apple-ios-sim`) with explicit bounds checks enabled (no signal
/// traps or guard-page virtual reservations).
///
/// iOS forbids runtime `mmap(PROT_EXEC)` deserialization of `.cwasm` files on
/// stock App Store devices, so apps that do not require over-the-air code push
/// should prefer direct-native compilation (`leptoskit_native::DirectHost`),
/// while static-AOT iOS toolchains can consume the precompiled ARM64 artifact
/// produced here.
#[cfg(feature = "precompile")]
pub fn precompile_ios(wasm: &[u8], simulator: bool) -> Result<Vec<u8>, WasmError> {
	let target = if simulator {
		"aarch64-apple-ios-sim"
	} else {
		"aarch64-apple-ios"
	};
	engine::precompile(wasm, target)
}

/// Compiles a guest like [`precompile`], for an app to package beside its
/// wasm and load with [`WasmHost::packaged`]: the machine code, after a
/// header naming the wasm it came from, so a different guest, such as one
/// code push delivered later, never runs it.
#[cfg(feature = "precompile")]
pub fn package(wasm: &[u8], target: &str) -> Result<Vec<u8>, WasmError> {
	let code = engine::precompile(wasm, target)?;
	let mut package = Vec::with_capacity(PACKAGE_HEADER + code.len());
	package.extend_from_slice(&PACKAGE_MAGIC);
	package.extend_from_slice(&fingerprint(wasm));
	package.extend_from_slice(&code);

	Ok(package)
}

/// What starts every [`package`]: its format and version.
#[cfg(feature = "compiled")]
const PACKAGE_MAGIC: [u8; 8] = *b"LKGUEST1";

/// The bytes before a package's machine code: its magic and the fingerprint
/// of the wasm it was compiled from.
#[cfg(feature = "compiled")]
const PACKAGE_HEADER: usize = PACKAGE_MAGIC.len() + 16;

/// A fingerprint of a guest's wasm: XXH3's 128-bit hash, which tells
/// guests apart but is not a signature.
#[cfg(feature = "compiled")]
fn fingerprint(wasm: &[u8]) -> [u8; 16] {
	xxhash_rust::xxh3::xxh3_128(wasm).to_le_bytes()
}

/// Why [`WasmHost::packaged`] interprets a guest it was given machine code
/// for.
#[cfg(feature = "compiled")]
enum Unpackaged {
	/// The machine code came from another guest, as it does after code push
	/// replaced the guest the app shipped with.
	OtherGuest,
	/// The package or its machine code can't be read, for this reason.
	Unreadable(String),
}

/// The machine code in `package` when it was compiled from `wasm`.
#[cfg(feature = "compiled")]
fn packaged_code<'a>(package: &'a [u8], wasm: &[u8]) -> Result<&'a [u8], Unpackaged> {
	let (header, code) = package
		.split_at_checked(PACKAGE_HEADER)
		.ok_or_else(|| Unpackaged::Unreadable("it is too short to be a package".to_owned()))?;

	if header[..PACKAGE_MAGIC.len()] != PACKAGE_MAGIC {
		return Err(Unpackaged::Unreadable(
			"it is not a package this version reads".to_owned(),
		));
	}

	if header[PACKAGE_MAGIC.len()..] != fingerprint(wasm) {
		return Err(Unpackaged::OtherGuest);
	}

	Ok(code)
}

/// A host-side trap, for errors raised inside imported functions. The host's
/// own bookkeeping raises it without naming an engine; each engine turns it
/// into its own error where an import returns.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
struct HostTrap(String);

impl From<HostTrap> for WasmError {
	fn from(trap: HostTrap) -> Self {
		Self::Trap(trap.0)
	}
}

/// Why a host import stops the guest: a trap with a message, or the entry
/// point's fuel running out while the host charged for a copy.
#[derive(Debug)]
enum Fault {
	Trap(HostTrap),
	OutOfFuel,
}

impl From<HostTrap> for Fault {
	fn from(trap: HostTrap) -> Self {
		Self::Trap(trap)
	}
}

/// What a host import reaches of the guest that called it, whichever engine
/// runs it.
trait Access {
	/// The host's state.
	fn state(&self) -> &HostState;
	/// The host's state, to change.
	fn state_mut(&mut self) -> &mut HostState;
	/// The guest's exported memory, `None` when it exports none, beside the
	/// host's state.
	fn split(&mut self) -> (Option<&mut [u8]>, &mut HostState);
	/// Takes `fuel` from what the entry point has left, failing with
	/// [`Fault::OutOfFuel`] when that is not enough.
	fn charge_fuel(&mut self, fuel: u64) -> Result<(), Fault>;
}

fn host_trap(message: impl Into<String>) -> HostTrap {
	HostTrap(message.into())
}

/// Puts the import a host trap came from in front of its message.
fn in_import(import: &str, trap: &HostTrap) -> HostTrap {
	host_trap(format!("{import}: {}", trap.0))
}

/// What a failed call into the guest's `export` becomes: a trap names the
/// export in front of its message, so it reads `leptoskit_event:
/// node_set_props: …`. The other kinds say nothing of where they happened, so
/// that is logged.
fn in_export(export: &str, error: WasmError) -> WasmError {
	match error {
		WasmError::Trap(message) => WasmError::Trap(format!("{export}: {message}")),
		other => {
			log::error!(target: leptoskit_log::target::WASM, "{export}: {other}");
			other
		}
	}
}

/// Names the import whose tree could not be rendered. A commit is rendered
/// after the guest returns, so no engine names it.
fn in_commit(trap: &HostTrap) -> HostTrap {
	host_trap(format!("commit: {trap}"))
}

/// Runs one wasm app against a native backend.
pub struct WasmHost<B: NativeBackend> {
	identity: HostIdentity,
	surface: NativeSurface<B>,
	/// The guest and the engine that runs it.
	runtime: engine::Runtime,
	/// The reserved timer plugin, registered only when the host offers real
	/// sleeps; see [`Self::enable_timers`].
	timer_plugin: Option<leptoskit_bridge::PluginId>,
	timer: Option<leptoskit_bridge::timer::host::TimerScheduler>,
	/// Immediate routing failures also need a guest wake, without a deadline.
	routed_replies_pending: bool,
	/// A bounded pump yielded with more routing or guest work to drain.
	timer_routing_pending: bool,
	/// Retained so a replaced guest keeps the same timer wake.
	timer_wake: Option<std::sync::Arc<dyn Fn() + Send + Sync>>,
	/// Non-timer requests collected while [`Self::pump_timers`] routes work.
	routed_requests: VecDeque<leptoskit_bridge::Request>,
	/// Non-timer cancellations collected by the same pump.
	routed_cancelled: VecDeque<leptoskit_bridge::CallId>,
	/// A failure from reporting the viewport, which cannot fail its caller;
	/// the next [`Self::start`] or [`Self::dispatch`] returns it.
	deferred: Option<WasmError>,
	/// Fuel granted per wasm entry point.
	fuel_budget: u64,
	/// Nesting depth of `NativeEvent::Layout` feedback passes, capped to
	/// prevent infinite layout-event loops from buggy guests.
	layout_depth: u8,
}

/// Opaque interpreter identity, stable across moves and retained completions.
///
/// Cloning a handle retains only its identity token, never the interpreter.
/// Compare this identity and the current Bridge identity when binding work:
/// [`WasmHost::plugins`] permits replacing or moving the entire transport.
///
/// ```compile_fail,E0423
/// use leptoskit_wasm::HostIdentity;
/// let identity = HostIdentity(std::sync::Arc::new(()));
/// ```
#[derive(Debug, Clone)]
pub struct HostIdentity(std::sync::Arc<()>);

impl PartialEq for HostIdentity {
	fn eq(&self, other: &Self) -> bool {
		std::sync::Arc::ptr_eq(&self.0, &other.0)
	}
}

impl Eq for HostIdentity {}

impl WasmHost<HeadlessBackend> {
	/// A host over the recording backend, for tests and tooling.
	pub fn headless(wasm: &[u8]) -> Result<Self, WasmError> {
		Self::new(HeadlessBackend::new(), wasm)
	}

	/// Drains committed changes for an embedding platform's widget adapter.
	pub fn take_mutations(&mut self) -> Vec<leptoskit_native::Mutation> {
		self.surface.backend_mut().take_log()
	}

	/// Creates a headless host configured to replay a trace deterministically.
	pub(crate) fn headless_for_replay(
		wasm: &[u8],
		wire_features: u64,
		fuel_budget: u64,
		replayer: trace::Replayer,
	) -> Result<Self, WasmError> {
		let runtime = engine::Runtime::load_with_features(
			wasm,
			engine::Validation::OnFirstCall,
			wire_features,
		)?;
		let mut host = Self::with_runtime(HeadlessBackend::new(), runtime);
		host.fuel_budget = fuel_budget;
		host.runtime.state_mut().trace = Some(trace::Session::Replaying(Box::new(replayer)));
		Ok(host)
	}
}

impl<B: NativeBackend> WasmHost<B> {
	/// Compiles the module, links the host functions, and checks the module's
	/// declared ABI version when it exports one.
	///
	/// Each host is limited to one instance, one memory of at most
	/// [`MAX_MEMORY_BYTES`], and two tables of at most [`MAX_TABLE_ELEMENTS`]
	/// each. Budget violations return
	/// [`WasmError::ResourceLimitExceeded`].
	pub fn new(backend: B, wasm: &[u8]) -> Result<Self, WasmError> {
		let runtime = engine::Runtime::load(wasm, engine::Validation::OnFirstCall)?;
		Ok(Self::with_runtime(backend, runtime))
	}

	/// Loads a guest compiled to machine code by [`precompile`], to run on
	/// Wasmtime rather than the interpreter, under the same imports, limits,
	/// and fuel as one from [`Self::new`].
	///
	/// Wasmtime refuses a guest compiled by another version, with other
	/// settings, or for CPU features this machine lacks, with
	/// [`WasmError::Compile`]; fall back to the guest's wasm with
	/// [`Self::new`] then.
	///
	/// # Safety
	///
	/// `bytes` must be exactly what [`precompile`] produced, packaged with
	/// the app. Machine code runs as it is, so bytes from anywhere else, such
	/// as a code-push download, can do anything the app can.
	#[cfg(feature = "compiled")]
	#[allow(unsafe_code)]
	pub unsafe fn from_precompiled(backend: B, bytes: &[u8]) -> Result<Self, WasmError> {
		// SAFETY: the caller upholds the same contract.
		let runtime = unsafe { engine::Runtime::load_precompiled(bytes) }?;
		Ok(Self::with_runtime(backend, runtime))
	}

	/// Loads the guest an app shipped: the machine code in `package`, which
	/// `package` (the function) compiled from `wasm`, when this build can run
	/// it, else `wasm`, as [`Self::new`] would.
	///
	/// Without the `compiled` feature, `package` is ignored, so a runner
	/// passes whatever it packaged either way. A package from another guest,
	/// such as the one shipped before code push replaced it, and machine code
	/// Wasmtime refuses, such as code another version of this crate compiled,
	/// are logged and skipped.
	///
	/// # Safety
	///
	/// `package`, when given, must be what `package` produced, packaged with
	/// the app; see [`Self::from_precompiled`]. Its header is checked, but
	/// its machine code runs as it is.
	#[allow(unsafe_code)]
	pub unsafe fn packaged(
		backend: B,
		wasm: &[u8],
		package: Option<&[u8]>,
	) -> Result<Self, WasmError> {
		#[cfg(feature = "compiled")]
		if let Some(package) = package {
			let loaded = packaged_code(package, wasm).and_then(|code| {
				// SAFETY: the caller upholds the same contract.
				unsafe { engine::Runtime::load_precompiled(code) }
					.map_err(|error| Unpackaged::Unreadable(error.to_string()))
			});

			match loaded {
				Ok(runtime) => return Ok(Self::with_runtime(backend, runtime)),
				Err(Unpackaged::OtherGuest) => {
					log::info!(
						target: leptoskit_log::target::WASM,
						"running the guest's wasm: its packaged machine code is from another guest"
					);
				}
				Err(Unpackaged::Unreadable(error)) => {
					log::warn!(
						target: leptoskit_log::target::WASM,
						"running the guest's wasm: its packaged machine code did not load: {error}"
					);
				}
			}
		}

		#[cfg(not(feature = "compiled"))]
		let _ = package;

		Self::new(backend, wasm)
	}

	fn with_runtime(mut backend: B, runtime: engine::Runtime) -> Self {
		backend.limit_mutation_log(MAX_RENDER_MUTATION_BYTES);

		Self {
			identity: HostIdentity(std::sync::Arc::new(())),
			surface: NativeSurface::new(backend),
			runtime,
			timer_plugin: None,
			timer: None,
			routed_replies_pending: false,
			timer_routing_pending: false,
			timer_wake: None,
			routed_requests: VecDeque::new(),
			routed_cancelled: VecDeque::new(),
			deferred: None,
			fuel_budget: DEFAULT_FUEL_BUDGET,
			layout_depth: 0,
		}
	}

	/// Replaces the running guest with another module, keeping the surface
	/// and the widgets it committed. `leptoskit dev` uses this to reload an
	/// interface without reopening its window.
	///
	/// The new guest gets a fresh interpreter, identity, and plugin transport,
	/// so register and grant plugins again, then call [`Self::start`] before
	/// returning to the event loop. Its first commit is diffed against the
	/// replaced guest's widgets, so controls that did not change stay on
	/// screen. Until it commits, those widgets deliver events to no guest. A
	/// module that fails to compile or link leaves the running guest
	/// untouched. The new guest runs under the same resource limits as one
	/// from [`Self::new`].
	pub fn replace_guest(&mut self, wasm: &[u8]) -> Result<(), WasmError> {
		let mut runtime = engine::Runtime::load(wasm, engine::Validation::UpFront)?;
		let timers = self.timer_plugin.is_some();

		if let Some(timer) = self.timer.take() {
			timer.close();
		}

		let active_trace = self.runtime.state_mut().trace.take();
		runtime
			.state_mut()
			.plugin_policy
			.clone_from(&self.runtime.state().plugin_policy);

		if let Some(mut session) = active_trace {
			if let trace::Session::Recording(recorder) = &mut session {
				recorder.record(leptoskit_trace::Input::ReplaceGuest {
					guest_sha256: leptoskit_trace::sha256_hex(wasm),
					wire_features: runtime.state().wire_features,
				});
			}

			runtime.state_mut().trace = Some(session);
		}

		self.timer_plugin = None;
		self.routed_replies_pending = false;
		self.timer_routing_pending = false;
		self.routed_requests.clear();
		self.routed_cancelled.clear();
		self.identity = HostIdentity(std::sync::Arc::new(()));
		self.runtime = runtime;
		self.deferred = None;

		self.layout_depth = 0;

		if timers {
			self.enable_timers()?;
		}

		Ok(())
	}

	/// Starts recording every host-to-guest input and observation into an
	/// in-memory bounded buffer. Recording is off by default; until this is
	/// called, boundary crossings pay only a single branch with no allocation.
	pub fn start_recording(&mut self, options: RecordOptions) {
		let wire_features = self.runtime.state().wire_features;
		let recorder = trace::Recorder::new(options, ABI_VERSION, wire_features, self.fuel_budget);
		self.runtime.state_mut().trace = Some(trace::Session::Recording(Box::new(recorder)));
	}

	/// Whether trace recording is currently active on this host.
	pub fn is_recording(&self) -> bool {
		matches!(
			self.runtime.state().trace,
			Some(trace::Session::Recording(_))
		)
	}

	/// Stops recording and returns the completed [`Trace`](leptoskit_trace::Trace),
	/// or `None` if recording was not active.
	pub fn take_trace(&mut self) -> Option<leptoskit_trace::Trace> {
		self.take_trace_inner(None)
	}

	/// Stops recording and returns the completed [`Trace`](leptoskit_trace::Trace)
	/// with an optional caller note when no failure occurred.
	pub fn take_trace_with_note(
		&mut self,
		note: impl Into<String>,
	) -> Option<leptoskit_trace::Trace> {
		self.take_trace_inner(Some(note.into()))
	}

	fn take_trace_inner(&mut self, note: Option<String>) -> Option<leptoskit_trace::Trace> {
		let session = self.runtime.state_mut().trace.take()?;

		match session {
			trace::Session::Recording(recorder) => Some(recorder.finish(note)),
			other @ trace::Session::Replaying(_) => {
				self.runtime.state_mut().trace = Some(other);
				None
			}
		}
	}

	/// Reads the optional `leptoskit_panic_info` export after a trap.
	pub fn read_panic_info(&mut self) -> Option<leptoskit_trace::GuestPanic> {
		let bytes = self.runtime.read_panic_info()?;
		trace::decode_panic_info(&bytes)
	}

	fn record_input(&mut self, input: leptoskit_trace::Input) {
		if let Some(trace::Session::Recording(recorder)) = &mut self.runtime.state_mut().trace {
			recorder.record(input);
		}
	}

	fn finish_call<T>(&mut self, result: Result<T, WasmError>) -> Result<T, WasmError> {
		let Err(error) = result else {
			return result;
		};

		if matches!(
			self.runtime.state().trace,
			Some(trace::Session::Recording(_))
		) {
			let panic = if matches!(error, WasmError::Trap(_)) {
				self.read_panic_info()
			} else {
				None
			};

			if let Some(trace::Session::Recording(recorder)) = &mut self.runtime.state_mut().trace {
				let step = recorder.last_step();

				let (outcome, reason) = match &error {
					WasmError::Trap(message) => (
						leptoskit_trace::Outcome::Trap {
							step,
							message: message.clone(),
							panic,
						},
						leptoskit_trace::CaptureReason::Trap,
					),
					WasmError::OutOfFuel => (
						leptoskit_trace::Outcome::OutOfFuel { step },
						leptoskit_trace::CaptureReason::OutOfFuel,
					),
					WasmError::ResourceLimitExceeded => (
						leptoskit_trace::Outcome::ResourceLimit { step },
						leptoskit_trace::CaptureReason::ResourceLimit,
					),
					other => (
						leptoskit_trace::Outcome::Trap {
							step,
							message: other.to_string(),
							panic: None,
						},
						leptoskit_trace::CaptureReason::Trap,
					),
				};

				recorder.set_outcome(outcome, reason);
			}
		}

		Err(error)
	}

	/// Which engine runs the guest.
	pub fn engine(&self) -> Engine {
		self.runtime.engine()
	}

	/// Identifies this interpreter without retaining its guest state or a
	/// borrow.
	pub fn identity(&self) -> HostIdentity {
		self.identity.clone()
	}

	/// The renderer surface, for layout queries and backend access.
	pub fn surface(&self) -> &NativeSurface<B> {
		&self.surface
	}

	/// Mutable access to the renderer surface, for hosts that repaint or
	/// otherwise drive the backend between commits.
	pub fn surface_mut(&mut self) -> &mut NativeSurface<B> {
		&mut self.surface
	}

	/// Terminal rendering diagnostic. Environment updates stop once this is
	/// set; guest entry points also return the error. Reload the host to
	/// recover.
	pub fn render_error(&self) -> Option<&'static str> {
		self.runtime
			.state()
			.budget
			.error()
			.or_else(|| self.surface.backend().render_error())
	}

	/// Whether native Rive scenes need a display callback after a guest commit.
	#[cfg(all(feature = "rive", not(target_arch = "wasm32")))]
	pub fn rive_needs_frame(&self) -> bool {
		self.render_error().is_none() && self.surface.rive_needs_frame()
	}

	/// Whether this host owns any Rive widgets, including paused ones.
	#[cfg(all(feature = "rive", not(target_arch = "wasm32")))]
	pub fn has_rive_players(&self) -> bool {
		self.surface.has_rive_players()
	}

	/// Drops every Rive player on the calling thread, the one that created
	/// them, before the host is handed to another thread to drop.
	#[cfg(all(feature = "rive", not(target_arch = "wasm32")))]
	pub fn release_rive_players(&mut self) {
		self.surface.release_rive_players();
	}

	/// Advances host-owned scenes without consuming guest fuel or entering its
	/// interpreter. The caller schedules display callbacks only while true.
	#[cfg(all(feature = "rive", not(target_arch = "wasm32")))]
	pub fn tick_rive(
		&mut self,
		elapsed: std::time::Duration,
		environment: leptoskit_native::RiveEnvironment,
	) -> Result<bool, leptoskit_native::RiveError> {
		if self.render_error().is_some() {
			return Ok(false);
		}

		self.surface.tick_rive(elapsed, environment)
	}

	/// Presents borrowed native frames through a platform embedding's image
	/// adapter, without passing pixels through the guest or JSON protocol.
	#[cfg(all(feature = "rive", not(target_arch = "wasm32")))]
	pub fn tick_rive_with(
		&mut self,
		elapsed: std::time::Duration,
		environment: leptoskit_native::RiveEnvironment,
		presenter: &mut impl leptoskit_native::RivePresenter,
	) -> Result<bool, leptoskit_native::RiveError> {
		if self.render_error().is_some() {
			return Ok(false);
		}

		self.surface.tick_rive_with(elapsed, environment, presenter)
	}

	/// Lays the interface out again after the scroll bars of the backend
	/// have changed; see [`NativeSurface::scroll_bars_changed`].
	pub fn scroll_bars_changed(&mut self) {
		if self.render_error().is_none() {
			self.surface.scroll_bars_changed();
		}
	}

	/// Updates the viewport and re-evaluates retained responsive utilities.
	/// Any replacement widgets keep their original guest event targets.
	///
	/// A module that exports `leptoskit_viewport` hears the new size too, and
	/// commits whatever it renders for it. A trap there leaves the interface
	/// as it was, and the next [`Self::start`] or [`Self::dispatch`] returns
	/// the error.
	pub fn set_viewport(&mut self, width: f32, height: f32) {
		if self.render_error().is_some() {
			return;
		}

		self.record_input(leptoskit_trace::Input::Viewport { width, height });
		self.surface.set_viewport(width, height);
		self.resync_map();

		if let Err(error) = self.report_viewport(width, height) {
			self.deferred.get_or_insert(error);
		}
	}

	fn report_viewport(&mut self, width: f32, height: f32) -> Result<(), WasmError> {
		if !self.runtime.has_viewport() {
			return Ok(());
		}

		let result = (|| {
			self.refuel()?;
			self.runtime
				.viewport(width, height)
				.map_err(|error| in_export("leptoskit_viewport", error))?;
			self.drain_commit()
		})();
		self.finish_call(result)
	}

	/// Updates the host appearance and re-evaluates retained `dark:` utilities.
	/// Any replacement widgets keep their original guest event targets.
	pub fn set_dark_mode(&mut self, dark: bool) {
		if self.render_error().is_some() {
			return;
		}

		self.record_input(leptoskit_trace::Input::DarkMode { dark });
		self.surface.set_dark_mode(dark);
		self.resync_map();
	}

	/// Shows text at the size the person chose for their device; see
	/// [`NativeSurface::set_text_scale`](leptoskit_native::NativeSurface::set_text_scale).
	/// Call it with the platform's setting before [`Self::start`], and again
	/// when the setting changes.
	pub fn set_text_scale(&mut self, scale: leptoskit_native::TextScale) {
		if self.surface.text_scale() == scale || self.render_error().is_some() {
			return;
		}

		self.record_input(leptoskit_trace::Input::TextScale {
			factor: scale.factor(),
		});
		self.surface.set_text_scale(scale);
	}

	/// Refreshes native font metrics after the host's font or DPI changes.
	/// Any replacement widgets retain their original guest event targets.
	pub fn refresh_text_measurer(&mut self) {
		if self.render_error().is_some() {
			return;
		}

		self.surface.refresh_text_measurer();
		self.resync_map();
	}

	/// Changes native backend settings and refreshes layout and event targets.
	/// Hosts use this when a window moves to a display with a different DPI.
	pub fn update_backend(&mut self, update: impl FnOnce(&mut B)) {
		if self.render_error().is_some() {
			return;
		}

		update(self.surface.backend_mut());
		self.surface
			.backend_mut()
			.limit_mutation_log(MAX_RENDER_MUTATION_BYTES);
		self.refresh_text_measurer();
	}

	/// Host-owned plugin transport. Register and grant capabilities before
	/// [`Self::start`], then drain cancellations and requests after each guest
	/// entry point.
	///
	/// Native callbacks complete calls through this transport on the owning
	/// thread. Call [`Self::wake_plugins`] to let the guest consume responses
	/// and events, avoiding an idle polling loop.
	pub fn plugins(&mut self) -> &mut leptoskit_bridge::Bridge {
		&mut self.runtime.state_mut().plugins
	}

	/// Offers the guest the timer clock: a real, cancellable sleep that wakes
	/// at its deadline rather than on a frame or a poll loop.
	///
	/// Call it before [`Self::start`]. A host that cannot schedule timers must
	/// not call it: the reserved plugin then does not resolve and the guest's
	/// `leptoskit_bridge::guest::sleep` returns
	/// [`leptoskit_bridge::Error::Unavailable`] instead of resolving early.
	///
	/// # Errors
	///
	/// The bridge's error when the reserved plugin cannot be registered or
	/// granted, or when the timer thread cannot start.
	pub fn enable_timers(&mut self) -> Result<(), WasmError> {
		if self.timer_plugin.is_some() {
			return Ok(());
		}

		use leptoskit_bridge::timer::SLEEP;
		use leptoskit_bridge::timer::TIMER_PLUGIN;

		let timers = leptoskit_bridge::timer::host::TimerScheduler::new()
			.map_err(|error| WasmError::Trap(error.to_string()))?;
		let id = {
			let bridge = &mut self.runtime.state_mut().plugins;
			let id = bridge
				.register(TIMER_PLUGIN, [SLEEP])
				.map_err(|error| WasmError::Trap(error.to_string()))?;
			bridge
				.grant(id, SLEEP, true)
				.map_err(|error| WasmError::Trap(error.to_string()))?;
			id
		};

		if let Some(wake) = self.timer_wake.clone() {
			timers.set_wake(move || wake());
		}

		self.timer_plugin = Some(id);
		self.timer = Some(timers);
		Ok(())
	}

	/// Whether this host offers the guest's timer plugin.
	pub fn timers_enabled(&self) -> bool {
		self.timer_plugin.is_some()
	}

	/// Replaces the callback that asks the host to poll timers.
	///
	/// It runs on the timer thread, so it must only wake the event loop; never
	/// enter the guest or borrow host state from it.
	pub fn set_timer_wake(&mut self, wake: impl Fn() + Send + Sync + 'static) {
		let wake: std::sync::Arc<dyn Fn() + Send + Sync> = std::sync::Arc::new(wake);

		if let Some(timers) = &self.timer {
			let wake = std::sync::Arc::clone(&wake);
			timers.set_wake(move || wake());
		}

		self.timer_wake = Some(wake);
	}

	/// How long until [`Self::poll_due_timers`] has work, or `None` when the
	/// host has no timer waiting. `Some(Duration::ZERO)` means due now.
	pub fn next_timer_deadline(&self) -> Option<std::time::Duration> {
		if self.routed_replies_pending || self.timer_routing_pending {
			return Some(std::time::Duration::ZERO);
		}

		self.timer
			.as_ref()
			.and_then(leptoskit_bridge::timer::host::TimerScheduler::next_deadline)
	}

	/// Cancels one timer, returning whether it was waiting or due.
	pub fn cancel_timer(&mut self, id: leptoskit_bridge::CallId) -> bool {
		self.timer.as_ref().is_some_and(|timers| timers.cancel(id))
	}

	/// Takes the next plugin request for the host's own router, serving a
	/// request for one of [`Self::served_plugins`] instead of returning it.
	///
	/// Call this instead of `plugins().next_request()` on a host that enabled
	/// timers, so a timer never reaches the platform.
	pub fn next_host_request(&mut self) -> Option<leptoskit_bridge::Request> {
		loop {
			let request = self.runtime.state_mut().plugins.next_request()?;

			if !self.serve(&request) {
				return Some(request);
			}
		}
	}

	/// The plugins this interpreter answers itself, never the platform: its
	/// timer, once [`Self::enable_timers`] has run.
	pub fn served_plugins(&self) -> impl Iterator<Item = leptoskit_bridge::PluginId> + use<B> {
		self.timer_plugin.into_iter()
	}

	/// Serves `request` when it is for one of [`Self::served_plugins`],
	/// returning whether it did.
	///
	/// An `AppService` may drain `plugins().next_request()` itself and hand
	/// back every call it does not own. Its host passes each one through
	/// here before the platform sees it, as [`Self::next_host_request`] does:
	/// a timer handed back to the platform found no plugin there and failed
	/// as `Unavailable`, so every guest sleep failed on Android.
	pub fn serve(&mut self, request: &leptoskit_bridge::Request) -> bool {
		self.route_timer(request)
	}

	/// Takes a non-timer request held by [`Self::pump_timers`].
	pub fn take_routed_request(&mut self) -> Option<leptoskit_bridge::Request> {
		self.routed_requests.pop_front()
	}

	/// Takes a non-timer cancellation held by [`Self::pump_timers`].
	pub fn take_routed_cancellation(&mut self) -> Option<leptoskit_bridge::CallId> {
		self.routed_cancelled.pop_front()
	}

	/// Routes pending requests and cancellations, completes every timer whose
	/// deadline passed, and lets the guest run.
	///
	/// Direct hosts that have no plugin router of their own call this after
	/// each entry point and whenever [`Self::next_timer_deadline`] elapses.
	/// Non-timer work is kept for [`Self::take_routed_request`] rather than
	/// dropped; more than 64 waiting calls fail with
	/// [`leptoskit_bridge::Error::Busy`].
	///
	/// # Errors
	///
	/// A guest trap while it consumes a completed sleep.
	///
	/// Returns whether a due timer woke the guest.
	pub fn pump_timers(&mut self) -> Result<bool, WasmError> {
		if self.timer_plugin.is_none() {
			return Ok(false);
		}

		let mut woke = false;

		for _ in 0..8 {
			let mut moved = 0;

			// Release abandoned timers before admitting replacement calls.
			// Otherwise a full scheduler can reject work with reusable
			// capacity.
			while moved < TIMER_TURN {
				let Some(id) = self.runtime.state_mut().plugins.next_cancelled() else {
					break;
				};

				if !self.cancel_timer(id) && self.routed_cancelled.len() < MAX_ROUTED_CANCELLATIONS
				{
					self.routed_cancelled.push_back(id);
				}

				moved += 1;
			}

			while moved < TIMER_TURN {
				let Some(request) = self.runtime.state_mut().plugins.next_request() else {
					break;
				};

				if self.serve(&request) {
					moved += 1;
				} else if self.routed_requests.len() < MAX_ROUTED_REQUESTS {
					self.routed_requests.push_back(request);
					moved += 1;
				} else {
					self.reject_routed_request(request.id, leptoskit_bridge::Error::Busy);
					moved += 1;
				}
			}

			let delivered = self.poll_due_timers()?;
			woke |= delivered;

			// A full routing batch can leave requests or cancellations queued
			// even when no timer is due. Drain another bounded batch before
			// sleeping; after the overall budget, request an immediate turn.
			self.timer_routing_pending = moved == TIMER_TURN || delivered;

			if !self.timer_routing_pending {
				break;
			}
		}

		if self.timer_routing_pending
			&& let Some(wake) = &self.timer_wake
		{
			wake();
		}
		Ok(woke)
	}

	/// Completes the timer calls whose deadlines passed and wakes the guest.
	///
	/// Hosts with their own plugin router call this after routing requests.
	///
	/// # Errors
	///
	/// A guest trap while it consumes a completed sleep.
	///
	/// Returns whether a due timer woke the guest.
	pub fn poll_due_timers(&mut self) -> Result<bool, WasmError> {
		let due = self
			.timer
			.as_ref()
			.map(leptoskit_bridge::timer::host::TimerScheduler::take_due)
			.unwrap_or_default();

		let mut delivered = std::mem::take(&mut self.routed_replies_pending);

		for id in due {
			match self
				.runtime
				.state_mut()
				.plugins
				.complete(id, Ok(leptoskit_bridge::Bytes::new()))
			{
				Ok(()) => delivered = true,
				Err(leptoskit_bridge::Error::InvalidCall) => {}

				Err(error) => return Err(WasmError::Trap(error.to_string())),
			}
		}

		if delivered && self.runtime.has_plugins_ready() {
			self.wake_plugins()?;

			return Ok(true);
		}

		Ok(delivered)
	}

	/// Rejected calls have no timer deadline to wake callback-driven hosts.
	/// Queue one owner-thread pump just as a successful timer would.
	fn reject_routed_request(
		&mut self,
		id: leptoskit_bridge::CallId,
		error: leptoskit_bridge::Error,
	) {
		if self
			.runtime
			.state_mut()
			.plugins
			.complete(id, Err(error))
			.is_ok()
		{
			let already_pending = std::mem::replace(&mut self.routed_replies_pending, true);

			if !already_pending && let Some(wake) = &self.timer_wake {
				wake();
			}
		}
	}

	/// Schedules a timer request, returning whether it was one.
	fn route_timer(&mut self, request: &leptoskit_bridge::Request) -> bool {
		if Some(request.plugin) != self.timer_plugin {
			return false;
		}

		let result = leptoskit_bridge::timer::decode(&request.payload).and_then(|duration| {
			self.timer
				.as_ref()
				.ok_or(leptoskit_bridge::Error::Unavailable)?
				.schedule(request.id, duration)
		});

		if let Err(error) = result {
			self.reject_routed_request(request.id, error);
		}

		true
	}

	/// Notifies the guest that plugin replies or events are available.
	///
	/// Plugin-aware guests export `leptoskit_plugins_ready()`. The callback
	/// is fuel-metered and can update the UI through the usual rendering ABI.
	pub fn wake_plugins(&mut self) -> Result<(), WasmError> {
		self.runtime.check_plugins_ready()?;
		self.record_input(leptoskit_trace::Input::WakePlugins);
		let result = (|| {
			self.refuel()?;
			self.runtime.plugins_ready()?;
			self.runtime.poll()?;
			self.settle()
		})();
		self.finish_call(result)
	}

	/// Offers the platform's Back, such as Android's Back gesture or button,
	/// to the module's optional `leptoskit_system_back` export, then settles
	/// and commits what it changed.
	///
	/// [`EventOutcome::Handled`] means the module went back, so the platform
	/// stays where it is. [`EventOutcome::Unhandled`] means the platform
	/// leaves, as Back does when nothing handles it: the module had nothing
	/// to go back to, or does not export `leptoskit_system_back`.
	pub fn system_back(&mut self) -> Result<EventOutcome, WasmError> {
		if let Some(error) = self.deferred.take() {
			return Err(error);
		}

		self.record_input(leptoskit_trace::Input::SystemBack);

		if !self.runtime.has_system_back() {
			return Ok(EventOutcome::Unhandled);
		}

		self.check_render()?;

		let result = (|| {
			self.refuel()?;
			let went_back = self.runtime.system_back()?;
			self.settle()?;
			Ok(if went_back == 1 {
				EventOutcome::Handled
			} else {
				EventOutcome::Unhandled
			})
		})();
		self.finish_call(result)
	}

	/// Settles the values the guest bound, then commits. A turn such as a
	/// plugin poll or system Back may write signals without rendering; this
	/// settles them before the commit is drained, so an application never has
	/// to flush them itself.
	fn settle(&mut self) -> Result<(), WasmError> {
		self.runtime.flush()?;
		self.drain_commit()
	}

	/// The number of commits the module has made. The host renders once per
	/// entry, so several made in one turn show as one.
	pub fn commits(&self) -> u32 {
		self.runtime.state().commits
	}

	/// What the guest last sent for a committed node: its classes and, from
	/// a guest built with `DevTools`, where it was created. `None` for a node
	/// the guest did not build, such as one inherited from a replaced guest
	/// that has not committed yet.
	pub fn wire_node(&self, node: NodeId) -> Option<&WireNode> {
		if !self.surface.is_alive(node) {
			return None;
		}

		let state = self.runtime.state();
		let wire = state.wire_for_node(node.index())?;
		state.nodes.get(&wire).map(|node| &node.wire)
	}

	/// The interpreter instructions the last entry-point call consumed.
	///
	/// A device cannot profile a guest, so this is how a render's interpreted
	/// work is compared across builds: sum it over the entry points a frame
	/// runs, and a build's total is its cost in interpreter work.
	pub fn last_fuel_used(&self) -> u64 {
		self.fuel_budget.saturating_sub(self.runtime.fuel_left())
	}

	/// Sets the fuel granted to each later entry-point call, replacing
	/// [`DEFAULT_FUEL_BUDGET`].
	pub fn set_fuel_budget(&mut self, fuel: u64) {
		self.fuel_budget = fuel;
	}

	/// Installs or clears a host-owned [`PluginPolicy`] allowlist governing
	/// which plugins and methods the guest may resolve or invoke.
	///
	/// The policy is automatically preserved across [`Self::replace_guest`] so
	/// code-push guest updates cannot widen host capabilities.
	pub fn set_plugin_policy(&mut self, policy: Option<PluginPolicy>) {
		self.runtime.state_mut().plugin_policy = policy;
	}

	/// Returns the currently active host-owned [`PluginPolicy`], if any.
	#[must_use]
	pub fn plugin_policy(&self) -> Option<&PluginPolicy> {
		self.runtime.state().plugin_policy.as_ref()
	}

	/// Runs `leptoskit_main` and commits the initial tree.
	pub fn start(&mut self, width: f32, height: f32) -> Result<(), WasmError> {
		self.set_viewport(width, height);

		if let Some(error) = self.deferred.take() {
			return Err(error);
		}

		self.record_input(leptoskit_trace::Input::Start);
		let result = self.run_main_inner();
		self.finish_call(result)
	}

	fn run_main_inner(&mut self) -> Result<(), WasmError> {
		self.refuel()?;
		self.runtime
			.main()
			.map_err(|error| in_export("leptoskit_main", error))?;
		self.drain_commit()
	}

	pub(crate) fn run_main_for_replay(&mut self) -> Result<(), WasmError> {
		self.run_main_inner()
	}

	/// Delivers an event to the module at the node the surface committed.
	///
	/// Payload events need the module's `leptoskit_alloc` export. Control
	/// proposals are checked against the committed widget kind and slider
	/// configuration; application state remains authoritative after dispatch.
	///
	/// [`NativeEvent::PressIn`] and [`NativeEvent::PressOut`] stay on the
	/// host: they hold and release the control's `active:` styles through
	/// [`NativeSurface::press_in`] without running the guest, and report
	/// [`EventOutcome::Unhandled`]. A [`NativeEvent::Hover`] applies `hover:`
	/// styles the same way through [`NativeSurface::hover`], and reaches the
	/// guest only where the element handles it.
	pub fn dispatch(
		&mut self,
		target: NodeId,
		event: &NativeEvent,
	) -> Result<EventOutcome, WasmError> {
		if let Some(error) = self.deferred.take() {
			return Err(error);
		}

		self.check_render()?;

		if !self.surface.is_alive(target) {
			return Ok(EventOutcome::Unhandled);
		}

		match event {
			NativeEvent::PressIn => {
				self.surface.press_in(target);
				self.resync_map();
				self.check_backend()?;
				return Ok(EventOutcome::Unhandled);
			}
			NativeEvent::PressOut => {
				self.surface.press_out(target);
				self.resync_map();
				self.check_backend()?;
				return Ok(EventOutcome::Unhandled);
			}
			NativeEvent::Hover { entered } => {
				self.surface.hover(target, *entered);
				// `hover:` utilities may only change color, opacity, or cursor,
				// so `restyle_pointed` updates props in place without ever
				// inserting, removing, replacing, or reordering tree nodes.
				self.check_backend()?;

				// An element that only restyles has nothing to tell the
				// guest, so moving the pointer never runs it.
				if self.surface.props(target).tracks_hover == Some(HoverTracking::Style) {
					return Ok(EventOutcome::Unhandled);
				}
			}
			_ => {}
		}

		// The surface lays out by how far a view is scrolled, also when the
		// guest does not listen.
		let scrolled;
		let event = if let NativeEvent::Scroll { offset_x, offset_y } = *event {
			let (offset_x, offset_y) = self.surface.note_scroll(target, offset_x, offset_y);

			if self.surface.follow_scroll(target) {
				self.resync_map();
				self.check_backend()?;
			}

			scrolled = NativeEvent::Scroll { offset_x, offset_y };
			&scrolled
		} else {
			event
		};

		let Some(wire_id) = self.runtime.state().wire_for_node(target.index()) else {
			return Ok(EventOutcome::Unhandled);
		};
		let mut ancestor = Some(target);

		while let Some(node) = ancestor {
			let props = self.surface.props(node);

			if props.hidden == Some(true)
				|| props.enabled == Some(false)
				|| (self.surface.kind(node) == NativeKind::ActivityIndicator
					&& props.running == Some(false))
			{
				return Ok(EventOutcome::Unhandled);
			}

			ancestor = self.surface.parent(node);
		}

		let Some((kind, payload)) = self.event_payload(target, event) else {
			return Ok(EventOutcome::Unhandled);
		};
		let secure = self.surface.kind(target) == NativeKind::PasswordInput;
		self.dispatch_wire_inner(wire_id, kind, payload.as_deref(), secure)
	}

	/// Feeds one pointer sample into the host surface's gesture arena and
	/// delivers any fired gesture callbacks to the Wasm guest.
	pub fn pointer(
		&mut self,
		sample: leptoskit_native::PointerSample,
	) -> Result<leptoskit_native::PointerDecision, WasmError> {
		if let Some(error) = self.deferred.take() {
			return Err(error);
		}

		self.check_render()?;

		let decision = self.surface.pointer(sample);
		self.drain_gesture_events()?;
		Ok(decision)
	}

	/// Advances clock-driven gesture recognizers (such as long-press) on the
	/// host surface and delivers any fired gesture callbacks to the Wasm guest.
	pub fn advance_gestures(
		&mut self,
		now_ms: u64,
	) -> Result<leptoskit_native::PointerDecision, WasmError> {
		if let Some(error) = self.deferred.take() {
			return Err(error);
		}

		self.check_render()?;

		let decision = self.surface.advance_gestures(now_ms);
		self.drain_gesture_events()?;
		Ok(decision)
	}

	fn drain_gesture_events(&mut self) -> Result<(), WasmError> {
		let events = {
			let sink = &self.runtime.state().gesture_events;
			let mut guard = sink
				.lock()
				.unwrap_or_else(std::sync::PoisonError::into_inner);
			std::mem::take(&mut *guard)
		};

		for (wire_id, callback) in events {
			if let Ok(payload) = serde_json::to_string(&callback) {
				let _ = self.dispatch_wire(wire_id, EventKind::Gesture, Some(&payload))?;
			}
		}

		Ok(())
	}

	/// Delivers an event by wire id, with an optional JSON payload.
	///
	/// A payload is copied into a buffer from the module's `leptoskit_alloc`
	/// export, which must exist when `payload` is `Some`.
	/// This low-level entry point calls the guest directly; [`Self::dispatch`]
	/// applies native visibility and enabled-state checks.
	pub fn dispatch_wire(
		&mut self,
		wire_id: i64,
		kind: EventKind,
		payload: Option<&str>,
	) -> Result<EventOutcome, WasmError> {
		self.dispatch_wire_inner(wire_id, kind, payload, false)
	}

	fn dispatch_wire_inner(
		&mut self,
		wire_id: i64,
		kind: EventKind,
		payload: Option<&str>,
		secure: bool,
	) -> Result<EventOutcome, WasmError> {
		if let Some(trace::Session::Recording(recorder)) = &mut self.runtime.state_mut().trace {
			let recorded_payload =
				trace::prepare_event_payload(recorder.redaction(), kind, payload, secure);
			recorder.record(leptoskit_trace::Input::Event {
				wire_id,
				event_kind: kind.code(),
				payload: recorded_payload,
			});
		}

		let result = self.dispatch_wire_raw(wire_id, kind.code(), payload.map(str::as_bytes));
		self.finish_call(result)
	}

	pub(crate) fn dispatch_wire_raw(
		&mut self,
		wire_id: i64,
		event_kind: i32,
		payload: Option<&[u8]>,
	) -> Result<EventOutcome, WasmError> {
		let (ptr, len) = match payload {
			Some(payload) => self.write_into_wasm(payload)?,
			None => (0, 0),
		};

		self.refuel()?;
		let result = self
			.runtime
			.event(wire_id, event_kind, ptr as i32, len as i32)
			.map_err(|error| in_export("leptoskit_event", error))?;
		self.drain_commit()?;
		Ok(if result == 1 {
			EventOutcome::Handled
		} else {
			EventOutcome::Unhandled
		})
	}

	fn event_payload(
		&self,
		target: NodeId,
		event: &NativeEvent,
	) -> Option<(EventKind, Option<String>)> {
		Some(match event {
			// Press phases never cross the ABI; `dispatch` handles them.
			NativeEvent::PressIn | NativeEvent::PressOut => return None,
			NativeEvent::Press => (EventKind::Press, None),
			NativeEvent::Focus => (EventKind::Focus, None),
			NativeEvent::Blur => (EventKind::Blur, None),
			NativeEvent::Dismiss => (EventKind::Dismiss, None),
			NativeEvent::Scroll { offset_x, offset_y } => (
				EventKind::Scroll,
				Some(format!(r#"{{"x":{offset_x},"y":{offset_y}}}"#)),
			),
			NativeEvent::Change { value } => (EventKind::Change, Some(serialize_value(value))),
			NativeEvent::Submit { value } => (EventKind::Submit, Some(serialize_value(value))),
			NativeEvent::Toggle { checked } => (
				EventKind::Toggle,
				Some(self.toggle_payload(target, *checked)?),
			),
			NativeEvent::ValueChange { value } => (
				EventKind::ValueChange,
				Some(self.value_payload(target, *value)?),
			),
			NativeEvent::Key(key) => (
				EventKind::Key,
				Some(key_payload(
					key,
					leptoskit_native::props::primary_is_command(),
				)?),
			),
			NativeEvent::Pointer(pointer) => (
				EventKind::Pointer,
				Some(serde_json::to_string(pointer).ok()?),
			),
			NativeEvent::Hover { entered } => (
				EventKind::Hover,
				Some(format!(r#"{{"entered":{entered}}}"#)),
			),
			NativeEvent::Wheel(wheel) => {
				(EventKind::Wheel, Some(serde_json::to_string(wheel).ok()?))
			}
			NativeEvent::ContextMenu { x, y } => (
				EventKind::ContextMenu,
				Some(format!(r#"{{"x":{x},"y":{y}}}"#)),
			),
			NativeEvent::Layout(rect) => {
				(EventKind::Layout, Some(serde_json::to_string(rect).ok()?))
			}
			NativeEvent::Gesture(gesture) => (
				EventKind::Gesture,
				Some(serde_json::to_string(gesture).ok()?),
			),
		})
	}

	fn toggle_payload(&self, target: NodeId, checked: bool) -> Option<String> {
		let kind = self.surface.kind(target);

		if !matches!(
			kind,
			NativeKind::Switch | NativeKind::Checkbox | NativeKind::Radio
		) || (kind == NativeKind::Radio && !checked)
		{
			return None;
		}

		Some(format!(r#"{{"checked":{checked}}}"#))
	}

	fn value_payload(&self, target: NodeId, value: f64) -> Option<String> {
		if self.surface.kind(target) != NativeKind::Slider {
			return None;
		}

		let value = self
			.surface
			.props(target)
			.slider
			.unwrap_or_default()
			.proposed_value(value)?;

		Some(format!(r#"{{"value":{value}}}"#))
	}

	/// Grants a fresh fuel budget before an entry point, and tells a module
	/// that exports `leptoskit_clock` what time it is.
	fn refuel(&mut self) -> Result<(), WasmError> {
		self.check_backend()?;
		self.runtime.state_mut().budget.refuel()?;
		self.runtime.set_fuel(self.fuel_budget)?;

		if !self.runtime.has_clock() {
			return Ok(());
		}

		let ms = match &mut self.runtime.state_mut().trace {
			None => unix_ms(),
			Some(trace::Session::Recording(recorder)) => {
				let ms = unix_ms();
				recorder.record(leptoskit_trace::Input::Clock { unix_ms: ms });
				ms
			}
			Some(trace::Session::Replaying(replayer)) => replayer.expect_clock()?,
		};

		self.runtime
			.clock(ms)
			.map_err(|error| in_export("leptoskit_clock", error))
	}

	pub(crate) fn wire_id_for_node(&self, node: NodeId) -> Option<i64> {
		if !self.surface.is_alive(node) {
			return None;
		}

		self.runtime.state().wire_for_node(node.index())
	}

	pub(crate) fn take_deferred_error(&mut self) -> Option<WasmError> {
		self.deferred.take()
	}

	pub(crate) fn peek_replay_entry(&self) -> Option<&leptoskit_trace::TapeEntry> {
		match &self.runtime.state().trace {
			Some(trace::Session::Replaying(replayer)) => replayer.peek_next(),
			_ => None,
		}
	}

	pub(crate) fn pop_replay_entry(&mut self) -> Option<leptoskit_trace::TapeEntry> {
		match &mut self.runtime.state_mut().trace {
			Some(trace::Session::Replaying(replayer)) => replayer.pop_next(),
			_ => None,
		}
	}

	pub(crate) fn replay_last_step(&self) -> u64 {
		match &self.runtime.state().trace {
			Some(trace::Session::Replaying(replayer)) => replayer.last_step(),
			_ => 0,
		}
	}

	pub(crate) fn take_replay_divergence(&mut self) -> Option<trace::Divergence> {
		match &mut self.runtime.state_mut().trace {
			Some(trace::Session::Replaying(replayer)) => replayer.take_divergence(),
			_ => None,
		}
	}

	pub(crate) fn check_missed_replay_observations(
		&mut self,
		upto_step: u64,
	) -> Option<trace::Divergence> {
		match &mut self.runtime.state_mut().trace {
			Some(trace::Session::Replaying(replayer)) => {
				replayer.check_missed_observations(upto_step)
			}
			_ => None,
		}
	}

	/// Writes bytes into the module's memory through its allocator, returning
	/// the guest pointer and length.
	fn write_into_wasm(&mut self, bytes: &[u8]) -> Result<(u32, u32), WasmError> {
		if !self.runtime.has_alloc() {
			return Err(WasmError::MissingExport("leptoskit_alloc".to_owned()));
		}

		let len = u32::try_from(bytes.len())
			.map_err(|_| WasmError::Trap("event payload exceeds 4 GiB".to_owned()))?;
		self.refuel()?;
		let ptr = self
			.runtime
			.alloc(len)
			.map_err(|error| in_export("leptoskit_alloc", error))?
			.ok_or_else(|| WasmError::Trap("allocator returned no pointer".to_owned()))?;

		if ptr == 0 {
			return Err(WasmError::Trap("allocator refused the request".to_owned()));
		}

		self.runtime.write(ptr, bytes)?;
		Ok((ptr, len))
	}

	/// Renders the tree the guest last committed, if it committed since the
	/// host last rendered, and resyncs the id map.
	///
	/// This is where a commit's work happens, once per guest entry: a turn
	/// that commits for every part it changed costs what one commit of all
	/// of them does.
	fn drain_commit(&mut self) -> Result<(), WasmError> {
		let state = self.runtime.state_mut();
		let Some(root) = state.requested.take() else {
			return Ok(());
		};
		let edits = state.rewind();
		let rendered = self.render_commit(root);
		self.runtime.state_mut().replay(edits);
		rendered?;
		self.check_backend()?;
		self.deliver_layout_changes()
	}

	/// Renders the tree under `root`: the regions changed since the last
	/// commit, or every node when they cannot be patched in place.
	fn render_commit(&mut self, root: i64) -> Result<(), WasmError> {
		let state = self.runtime.state_mut();
		let planned = state
			.plan_patches(root)
			.map_err(|error| in_commit(&error))?;
		let patching = planned.is_some();

		if let Some(patches) = planned {
			state.clear_dirty();

			match incremental::apply(&mut self.surface, state, patches) {
				Ok(true) => {
					state.relationships = self.surface.resolves_relationships();
					return Ok(());
				}
				// The surface found something that resolves across the whole
				// tree; commit all of it.
				Ok(false) => {}
				Err(error) => return Err(self.reject_patch(error)),
			}
		}

		let state = self.runtime.state_mut();
		let Assembled { tree, structure } = match state.assemble_checked(root) {
			Ok(assembled) => assembled,
			// The patches already took the changes they were made of.
			Err(error) if patching => return Err(self.reject_patch(in_commit(&error))),
			Err(error) => return Err(in_commit(&error).into()),
		};
		state.clear_dirty();

		self.surface.set_owned_root(tree);
		let state = self.runtime.state_mut();
		state.committed.reset(root, structure);
		state.relationships = self.surface.resolves_relationships();
		self.resync_map();
		Ok(())
	}

	fn deliver_layout_changes(&mut self) -> Result<(), WasmError> {
		const MAX_LAYOUT_FEEDBACK_DEPTH: u8 = 2;
		let changes = self.surface.take_layout_changes();
		// During exact replay, recorded Layout events are fed from the tape so
		// platform layout differences never perturb guest execution.
		if matches!(
			self.runtime.state().trace,
			Some(trace::Session::Replaying(_))
		) || changes.is_empty()
			|| self.layout_depth >= MAX_LAYOUT_FEEDBACK_DEPTH
		{
			return Ok(());
		}

		self.layout_depth += 1;
		let result = (|| {
			for (node, rect) in changes {
				let Some(wire_id) = self.runtime.state().wire_for_node(node.index()) else {
					continue;
				};
				if let Ok(payload) = serde_json::to_string(&rect) {
					let _ = self.dispatch_wire(wire_id, EventKind::Layout, Some(&payload))?;
				}
			}

			Ok(())
		})();
		self.layout_depth -= 1;
		result
	}

	/// Forgets the committed tree after a rejected patch, so the next commit
	/// renders every node again instead of losing the rejected changes.
	fn reject_patch(&mut self, error: HostTrap) -> WasmError {
		self.runtime.state_mut().committed.root = None;
		error.into()
	}

	/// The error that stopped rendering, if one did.
	fn check_render(&self) -> Result<(), WasmError> {
		self.render_error()
			.map_or(Ok(()), |error| Err(host_trap(error).into()))
	}

	fn check_backend(&mut self) -> Result<(), WasmError> {
		if let Some(error) = self.surface.backend().render_error() {
			return Err(self.runtime.state_mut().budget.reject(error).into());
		}

		Ok(())
	}

	/// Pairs the committed surface nodes with the wire ids they were built
	/// from, after a change that may have rebuilt widgets anywhere.
	fn resync_map(&mut self) {
		resync(&self.surface, self.runtime.state_mut());
	}
}

/// Pairs every committed surface node with the wire id it was built from.
/// The surface mirrors the committed element tree exactly, so a pre-order
/// walk of each lines up one to one.
fn resync<B: NativeBackend>(surface: &NativeSurface<B>, state: &mut HostState) {
	state.wire_by_node.fill(None);
	state.committed.node_by_wire.clear();

	// No committed root over a committed surface means a replacement guest
	// has not committed yet, and the widgets it inherited target no guest.
	let Some(root) = state.committed.root else {
		return;
	};

	let allocated = surface.allocated_nodes();

	if state.wire_by_node.len() < allocated {
		state.wire_by_node.resize(allocated, None);
	}

	let order = state.committed.pre_order(root);
	state.committed.node_by_wire.reserve(order.len());
	let mut wire_ids = order.iter().copied();
	let mut stack: Vec<NodeId> = surface.root().into_iter().collect();

	while let Some(node) = stack.pop() {
		let wire_id = wire_ids.next().expect("surface and wire tree diverged");
		state.set_wire_by_node(node.index(), wire_id);
		state.committed.node_by_wire.insert(wire_id, node);
		stack.extend(surface.children(node).iter().rev());
	}

	debug_assert!(wire_ids.next().is_none(), "surface and wire tree diverged");
}

/// The wall clock, in milliseconds since the Unix epoch, or zero when the
/// system clock is before it.
fn unix_ms() -> i64 {
	std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.map_or(0, |elapsed| {
			i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
		})
}

/// A key as the guest reads it, which says so on a device whose shortcuts use
/// ⌘: the same module runs everywhere and can't tell.
fn key_payload(press: &leptoskit_native::KeyPress, command: bool) -> Option<String> {
	let mut payload = serde_json::to_string(press).ok()?;

	if command {
		payload.insert_str(1, r#""command":true,"#);
	}

	Some(payload)
}

fn serialize_value(value: &str) -> String {
	format!(
		r#"{{"value":{}}}"#,
		serde_json::Value::String(value.to_owned())
	)
}
