//! Lazy-loaded LeptosKit CMS Studio UI.
//!
//! Public app pages never depend on this crate — Studio code loads on demand
//! only on `/_leptoskit/cms` or inside the LeptosKit Cloud Console.

#![forbid(unsafe_code)]

pub mod state;
pub mod views;

pub use state::ClickToEditSelection;
pub use state::LocaleHealth;
pub use state::SlotSummary;
pub use state::StudioMediaItem;
pub use state::StudioState;
pub use state::StudioTab;
pub use state::WorkingsInspection;
pub use views::canvas_designer_panel;
pub use views::canvist_editor_panel;
pub use views::media_library_panel;
pub use views::releases_and_diff_panel;
pub use views::slot_browser_panel;
pub use views::studio_app;
pub use views::studio_header;
pub use views::workings_drawer;
pub use views::zone_builder_panel;
