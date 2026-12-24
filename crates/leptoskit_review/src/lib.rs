//! <!-- {=reviewSummary|trim|linePrefix:"//! ":true} -->
//!
//! Guided reviews for leptoskit apps: the tour of a change, the room that the reviewer
//! and the agent share while they walk through it, and what changed on screen between the
//! version before the change and the one after it.
//!
//! <!-- {/reviewSummary} -->
//!
//! A [`Review`] is the tour: what a change does, and the stops to look at.
//! A [`Room`] is that review while it is going on: the computer, a phone, and
//! the agent that made the change all hold a copy, and stay together by
//! sending each other [`Entry`]s. [`compare`] says what is different on
//! screen between the version before the change and the one after it.
//!
//! The crate has no clock, network, or files of its own, so the server and
//! the page in the browser use the same code.
#![doc(
	html_logo_url = "https://raw.githubusercontent.com/leptoskit/leptoskit/main/docs/src/assets/icon.svg"
)]
#![doc(
	html_favicon_url = "https://raw.githubusercontent.com/leptoskit/leptoskit/main/docs/src/assets/mark.svg"
)]

pub mod compare;
pub mod live;
pub mod review;
pub mod room;
#[cfg(test)]
mod testing;
pub mod words;

pub use compare::Difference;
pub use compare::Spot;
pub use compare::What;
pub use compare::compare;
pub use live::Ask;
pub use live::Device;
pub use live::Frames;
pub use live::Links;
pub use live::Live;
pub use live::Opening;
pub use live::Screen;
pub use live::Update;
pub use review::Change;
pub use review::Invalid;
pub use review::Media;
pub use review::Review;
pub use review::Side;
pub use review::Stop;
pub use review::Target;
pub use room::Action;
pub use room::Answer;
pub use room::BuildState;
pub use room::By;
pub use room::Decision;
pub use room::Entry;
pub use room::Note;
pub use room::Pin;
pub use room::Refused;
pub use room::Room;
pub use room::Verdict;
