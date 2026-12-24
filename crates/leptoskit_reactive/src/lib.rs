//! <!-- {=reactiveSummary|trim|linePrefix:"//! ":true} -->
//!
//! Fine-grained push-pull reactive graph, field-level `Store`s, scoped async executor,
//! causal `Observer` graph hooks, automatic cycle and use-after-dispose forensics, and a
//! bounded zero-PII production `FlightRecorder`. Compiles to pure WebAssembly with zero
//! `web-sys`, `js-sys`, or `wasm-bindgen` imports by default and supports callable signal
//! reads on stable Rust.
//!
//! <!-- {/reactiveSummary} -->
//!
//! Fine-grained push-pull reactive graph, field-level stores, scoped async
//! execution, causal observability, and production flight recording for
//! `leptoskit`.
//!
//! This crate has zero dependency on `web-sys`, `js-sys`, or `wasm-bindgen` in
//! its default feature set, so native Wasm guests compile cleanly to pure
//! WebAssembly without browser shims.

pub mod async_derived;
pub mod callable;
mod edges;
pub mod effect;
pub mod executor;
pub mod flight_recorder;
pub mod graph;
pub mod id;

pub mod memo;
pub mod observer;
pub mod owner;
pub mod signal;
pub mod store;
pub mod stored_value;
pub mod suspense;
pub mod sync;
pub mod traits;

#[cfg(test)]
mod tests;

pub use async_derived::Action;
pub use async_derived::ArcAsyncDerived;
pub use async_derived::AsyncDerivedFuture;
pub use effect::Effect;
pub use effect::ImmediateEffect;
pub use effect::RenderEffect;
pub use executor::CustomExecutor;
pub use executor::Executor;
pub use executor::LocalCustomExecutor;
pub use executor::PinnedFuture;
pub use executor::PinnedLocalFuture;
pub use executor::ScopedFuture;
pub use executor::spawn;
pub use executor::spawn_local;
pub use executor::tick;
pub use graph::batch;
pub use graph::flush_effects;
pub use graph::untrack;
pub use id::NodeId;
pub use id::NodeKind;
pub use id::OwnerId;
pub use id::SiteId;
pub use id::SourceSite;
pub use id::TxId;
pub use memo::ArcMemo;
pub use memo::Memo;
pub use observer::GraphRecorder;
pub use observer::GraphSnapshot;
pub use observer::Observer;
pub use owner::MemorySharedContext;
pub use owner::Owner;
pub use owner::SharedContext;
pub use owner::expect_context;
pub use owner::on_cleanup;
pub use owner::provide_context;
pub use owner::use_context;
pub use owner::with_owner;
pub use signal::ArcReadSignal;
pub use signal::ArcRwSignal;
pub use signal::ArcTrigger;
pub use signal::ArcWriteSignal;
pub use signal::ReadSignal;
pub use signal::RwSignal;
pub use signal::Signal;
pub use signal::Trigger;
pub use signal::WriteSignal;
pub use signal::signal;
pub use store::ArcField;
pub use store::ArcStore;
pub use store::PatchField;
pub use store::Store;
pub use store::StoreAccess;
pub use store::StorePath;
pub use store::Subfield;
pub use stored_value::LocalStoredValue;
pub use stored_value::StoredValue;
pub use suspense::SuspenseContext;
pub use suspense::SuspenseGuard;
pub use traits::DefinedAt;
pub use traits::Dispose;
pub use traits::Get;
pub use traits::GetUntracked;
pub use traits::GetValue;
pub use traits::Notify;
pub use traits::Set;
pub use traits::SetValue;
pub use traits::Track;
pub use traits::Update;
pub use traits::UpdateUntracked;
pub use traits::UpdateValue;
pub use traits::With;
pub use traits::WithUntracked;
pub use traits::WithValue;

/// Common reactive primitives and traits.
pub mod prelude {
	pub use crate::Action;
	pub use crate::ArcAsyncDerived;
	pub use crate::ArcField;
	pub use crate::ArcMemo;
	pub use crate::ArcReadSignal;
	pub use crate::ArcRwSignal;
	pub use crate::ArcStore;
	pub use crate::ArcTrigger;
	pub use crate::ArcWriteSignal;
	pub use crate::DefinedAt;
	pub use crate::Dispose;
	pub use crate::Effect;
	pub use crate::Get;
	pub use crate::GetUntracked;
	pub use crate::GetValue;
	pub use crate::ImmediateEffect;
	pub use crate::LocalStoredValue;
	pub use crate::Memo;
	pub use crate::Notify;
	pub use crate::Owner;
	pub use crate::PatchField;
	pub use crate::ReadSignal;
	pub use crate::RenderEffect;
	pub use crate::RwSignal;
	pub use crate::ScopedFuture;
	pub use crate::Set;
	pub use crate::SetValue;
	pub use crate::Signal;
	pub use crate::Store;
	pub use crate::StoredValue;
	pub use crate::SuspenseContext;
	pub use crate::SuspenseGuard;
	pub use crate::Track;
	pub use crate::Trigger;
	pub use crate::Update;
	pub use crate::UpdateUntracked;
	pub use crate::UpdateValue;
	pub use crate::With;
	pub use crate::WithUntracked;
	pub use crate::WithValue;
	pub use crate::WriteSignal;
	pub use crate::batch;
	pub use crate::expect_context;
	pub use crate::on_cleanup;
	pub use crate::provide_context;
	pub use crate::signal;
	pub use crate::spawn;
	pub use crate::spawn_local;
	pub use crate::untrack;
	pub use crate::use_context;
}
