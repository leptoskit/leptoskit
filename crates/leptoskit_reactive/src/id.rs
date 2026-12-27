//! Stable identities for reactive nodes, owners, transactions, and source
//! sites.

use core::fmt;
use core::panic::Location;
use core::sync::atomic::AtomicU64;
use core::sync::atomic::Ordering;
use std::borrow::Cow;

static NEXT_NODE_ID: AtomicU64 = AtomicU64::new(1);
static NEXT_OWNER_ID: AtomicU64 = AtomicU64::new(1);
static NEXT_TX_ID: AtomicU64 = AtomicU64::new(1);

/// Stable identity of a reactive node (signal, memo, effect, trigger, store, or
/// stored value).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(transparent))]
pub struct NodeId(pub u64);

impl NodeId {
	/// Allocates a fresh process-unique node id.
	#[must_use]
	pub fn next() -> Self {
		Self(NEXT_NODE_ID.fetch_add(1, Ordering::Relaxed))
	}

	/// Raw numeric identifier.
	#[must_use]
	pub const fn get(self) -> u64 {
		self.0
	}
}

impl fmt::Display for NodeId {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(f, "#{}", self.0)
	}
}

/// Stable identity of a reactive ownership scope ([`crate::owner::Owner`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(transparent))]
pub struct OwnerId(pub u64);

impl OwnerId {
	/// Allocates a fresh process-unique owner id.
	#[must_use]
	pub fn next() -> Self {
		Self(NEXT_OWNER_ID.fetch_add(1, Ordering::Relaxed))
	}

	/// Raw numeric identifier.
	#[must_use]
	pub const fn get(self) -> u64 {
		self.0
	}
}

impl fmt::Display for OwnerId {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(f, "Owner(#{})", self.0)
	}
}

/// Monotonic reactive transaction identifier assigned to each signal write or
/// batch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(transparent))]
pub struct TxId(pub u64);

impl TxId {
	/// Sentinel transaction used before any write has occurred.
	pub const ZERO: Self = Self(0);

	/// Allocates the next monotonic transaction id.
	#[must_use]
	pub fn next() -> Self {
		Self(NEXT_TX_ID.fetch_add(1, Ordering::Relaxed))
	}

	/// Raw numeric identifier.
	#[must_use]
	pub const fn get(self) -> u64 {
		self.0
	}
}

impl fmt::Display for TxId {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(f, "tx#{}", self.0)
	}
}

/// Compact numeric source-site identifier for production telemetry
/// symbolication.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(transparent))]
pub struct SiteId(pub u32);

impl SiteId {
	/// Raw numeric identifier.
	#[must_use]
	pub const fn get(self) -> u32 {
		self.0
	}
}

impl fmt::Display for SiteId {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(f, "site#{}", self.0)
	}
}

/// The kind of reactive node tracked by the graph and observer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum NodeKind {
	/// A read/write signal (`RwSignal` / `ArcRwSignal`).
	Signal,
	/// A valueless reactive trigger (`Trigger` / `ArcTrigger`).
	Trigger,
	/// A cached derived computation (`Memo` / `ArcMemo`).
	Memo,
	/// A scheduled side effect (`Effect`).
	Effect,
	/// A synchronous side effect (`ImmediateEffect`).
	ImmediateEffect,
	/// A synchronous render binding effect (`RenderEffect`).
	RenderEffect,
	/// A non-reactive arena-owned value (`StoredValue`).
	StoredValue,
	/// A fine-grained field store (`Store` / `ArcStore`).
	Store,
	/// An ownership scope (`Owner`).
	Owner,
	/// An external subscriber plugged into the graph (such as a native region
	/// or DOM binding).
	CustomSubscriber,
}

impl fmt::Display for NodeKind {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		let label = match self {
			Self::Signal => "Signal",
			Self::Trigger => "Trigger",
			Self::Memo => "Memo",
			Self::Effect => "Effect",
			Self::ImmediateEffect => "ImmediateEffect",
			Self::RenderEffect => "RenderEffect",
			Self::StoredValue => "StoredValue",
			Self::Store => "Store",
			Self::Owner => "Owner",
			Self::CustomSubscriber => "CustomSubscriber",
		};

		f.write_str(label)
	}
}

/// Owned, serializable source location captured from `core::panic::Location`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct SourceSite {
	/// Source file path reported by `Location::file`.
	pub file: Cow<'static, str>,
	/// One-based line number.
	pub line: u32,
	/// One-based column number.
	pub column: u32,
}

impl SourceSite {
	/// Converts a static `Location` into a `SourceSite` without allocating.
	#[must_use]
	pub const fn from_location(location: &Location<'static>) -> Self {
		Self {
			file: Cow::Borrowed(location.file()),
			line: location.line(),
			column: location.column(),
		}
	}

	/// Placeholder site used when `diagnostics` source capture is disabled.
	#[must_use]
	pub const fn unknown() -> Self {
		Self {
			file: Cow::Borrowed(""),
			line: 0,
			column: 0,
		}
	}
}

impl fmt::Display for SourceSite {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(f, "{}:{}:{}", self.file, self.line, self.column)
	}
}

/// Captures the caller's static [`Location`] when `diagnostics` (or unit tests)
/// are enabled; returns `None` in lean production builds so no `Location`
/// metadata or `#[track_caller]` argument is emitted.
#[cfg(any(test, feature = "diagnostics"))]
#[allow(clippy::unnecessary_wraps)]
#[track_caller]
#[inline]
#[must_use]
pub(crate) fn caller_location() -> Option<&'static Location<'static>> {
	Some(Location::caller())
}

/// Returns `None` when `diagnostics` source capture is disabled.
#[cfg(not(any(test, feature = "diagnostics")))]
#[inline]
#[must_use]
pub(crate) const fn caller_location() -> Option<&'static Location<'static>> {
	None
}
