//! <!-- {=uikitSummary|trim|linePrefix:"//! ":true} -->
//!
//! It consumes the same Yoga mutation stream as every other backend. Custom Rust hosts
//! embed it through `UIKitHost`. Generated iOS apps use the smaller Swift renderer in
//! `leptoskit_bridge_ffi`.
//!
//! <!-- {/uikitSummary} -->
//!
//! Widgets and callback state remain on the main thread. The text measurer
//! creates independent Core Text values for every measurement.
#![allow(unsafe_code)]

#[cfg(all(target_os = "ios", feature = "backend"))]
mod accessibility;
#[cfg(all(target_os = "ios", feature = "backend"))]
mod backdrop;
#[cfg(all(target_os = "ios", feature = "backend"))]
mod backend;
#[cfg(all(target_os = "ios", feature = "backend"))]
mod events;
#[cfg(target_os = "ios")]
mod fonts;
#[cfg(all(target_os = "ios", feature = "backend"))]
mod host;

#[cfg(target_os = "ios")]
mod measure;
#[cfg(all(target_os = "ios", feature = "backend"))]
mod overlay;
#[cfg(all(target_os = "ios", feature = "backend"))]
mod rive;
#[cfg(all(target_os = "ios", feature = "backend"))]
mod text;
#[cfg(all(target_os = "ios", feature = "backend"))]
mod text_box;
#[cfg(all(target_os = "ios", feature = "backend"))]
mod vector;

#[cfg(all(target_os = "ios", feature = "backend"))]
pub use backend::UIKitBackend;
#[cfg(all(target_os = "ios", feature = "backend"))]
pub use events::EventListener;
#[cfg(all(target_os = "ios", feature = "backend"))]
pub use host::UIKitHost;
#[cfg(all(target_os = "ios", feature = "backend"))]
pub use host::run_application;
#[cfg(all(target_os = "ios", feature = "backend"))]
pub use host::text_scale;
#[cfg(target_os = "ios")]
pub use measure::UIKitTextMeasurer;
#[cfg(target_os = "ios")]
pub use measure::fonts_changed;
#[cfg(target_os = "ios")]
pub use objc2::MainThreadMarker;
