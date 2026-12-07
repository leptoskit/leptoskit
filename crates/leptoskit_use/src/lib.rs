// No unsafe code, except `callable`'s one reinterpretation, which gives
// `MaybeRwSignal` call syntax the way leptos gives its signals.
#![deny(unsafe_code)]
#![deny(missing_docs)]
//! <!-- {=useSummary|trim|linePrefix:"//! ":true} -->
//!
//! Cross-platform reactive hooks and utilities built on `leptoskit_reactive` signals and
//! explicit host services, so the same hook code runs in browsers and inside native Wasm
//! guests without browser coupling.
//!
//! <!-- {/useSummary} -->
//!
//! Pure hooks use signals from `leptoskit_reactive::prelude`. Host-dependent
//! hooks take explicit inputs: a monotonic time signal, a viewport signal, or a
//! [`Storage`] or [`AsyncStorage`] implementation. Pure hooks require no DOM
//! or executor. The optional `local-storage` feature supplies persistent JSON
//! adapters for native application directories and browser local storage.
//!
//! Create hooks inside a `leptoskit_reactive::Owner`. Watchers run
//! synchronously on every platform and stop on owner cleanup. Timer callbacks
//! run when the host advances its clock. Async storage futures are polled by
//! the host executor; native file adapters offload blocking I/O to worker
//! threads.
//!
//! ```
//! use leptoskit_use::UseToggleReturn;
//! use leptoskit_use::use_toggle;
//! use leptoskit_reactive::Owner;
//! use leptoskit_reactive::prelude::*;
//!
//! let owner = Owner::new();
//! owner.with(|| {
//! 	let UseToggleReturn { value, toggle, .. } = use_toggle(false);
//! 	toggle();
//! 	assert!(value.get());
//! });
//! ```
mod async_state;
mod async_storage;
mod callable;
mod derived;
#[cfg(feature = "local-storage")]
mod persistent;
mod posture;
mod state;

mod storage;
mod time;
mod viewport;

mod watch;
/// Browser-only hooks behind the `web` feature.
#[cfg(all(feature = "web", target_arch = "wasm32", target_os = "unknown"))]
pub mod web;

pub use async_state::*;
pub use async_storage::*;
pub use derived::*;
#[cfg(feature = "local-storage")]
pub use persistent::*;
pub use posture::*;
pub use state::*;
pub use storage::*;
pub use time::*;
pub use viewport::*;
pub use watch::*;

/// A cloneable action, suitable for event handlers on any platform.
pub type Action = std::sync::Arc<dyn Fn() + Send + Sync>;
