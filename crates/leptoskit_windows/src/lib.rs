//! <!-- {=windowsSummary|trim|linePrefix:"//! ":true} -->
//!
//! The backend owns its HWNDs on one UI thread and consumes the existing Yoga mutation
//! stream; it never embeds a browser or creates a second layout tree. The executable
//! includes the provided manifest for version 6 common controls and layered-window support.
//!
//! <!-- {/windowsSummary} -->
//!
//! Each element owns a Win32 child window. Interactive elements additionally
//! own a standard Windows control, preserving native keyboard and accessibility
//! behavior. The backend and its windows stay on their creating UI thread.
//! This crate is empty on other operating systems.
#![allow(unsafe_code)]

#[cfg(target_os = "windows")]
mod accessibility;
#[cfg(target_os = "windows")]
mod backend;
#[cfg(target_os = "windows")]
mod behind;
#[cfg(target_os = "windows")]
mod color;
#[cfg(target_os = "windows")]
mod drawing;
#[cfg(target_os = "windows")]
mod events;
#[cfg(target_os = "windows")]
mod fonts;

#[cfg(target_os = "windows")]
mod host;
#[cfg(target_os = "windows")]
mod keys;
#[cfg(target_os = "windows")]
mod overlay;
#[cfg(target_os = "windows")]
mod pointer;
#[cfg(target_os = "windows")]
mod rive;
#[cfg(target_os = "windows")]
mod select;
#[cfg(any(target_os = "windows", test))]
mod stacking;
#[cfg(target_os = "windows")]
mod text_view;
#[cfg(all(not(target_os = "windows"), test))]
#[allow(dead_code)]
#[path = "text_view/model.rs"]
mod text_view_model;
#[cfg(target_os = "windows")]
mod vector;

#[cfg(target_os = "windows")]
pub use backend::WindowsBackend;
#[cfg(target_os = "windows")]
pub use drawing::WindowsTextMeasurer;
#[cfg(target_os = "windows")]
pub use events::EventListener;
#[cfg(target_os = "windows")]
pub use host::CloseDecision;
#[cfg(target_os = "windows")]
pub use host::CloseListener;
#[cfg(target_os = "windows")]
pub use host::WindowsWindow;
#[cfg(target_os = "windows")]
pub use host::show_stopped;
#[cfg(target_os = "windows")]
pub use keys::KeyListener;
#[cfg(target_os = "windows")]
pub use text_view::BulkText;
#[cfg(target_os = "windows")]
pub use text_view::BulkTextError;
#[cfg(target_os = "windows")]
pub use text_view::BulkTextSource;
#[cfg(target_os = "windows")]
pub use text_view::MAX_TEXT_VIEW_UTF16_UNITS;
#[cfg(target_os = "windows")]
pub use text_view::TextEditIntent;
#[cfg(target_os = "windows")]
pub use text_view::TextEditKind;
#[cfg(target_os = "windows")]
pub use text_view::TextSelection;
#[cfg(target_os = "windows")]
pub use text_view::TextView;
#[cfg(target_os = "windows")]
pub use text_view::TextViewBinding;
#[cfg(target_os = "windows")]
pub use text_view::TextViewConfig;
#[cfg(target_os = "windows")]
pub use text_view::TextViewError;
#[cfg(target_os = "windows")]
pub use text_view::TextViewImeMode;
#[cfg(target_os = "windows")]
pub use text_view::TextViewListener;
#[cfg(target_os = "windows")]
pub use text_view::Utf16Count;
