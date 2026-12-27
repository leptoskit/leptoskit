//! Public addresses for servers on a computer nobody can reach.
//!
//! `leptoskit review --share` uses it to give a review a link that opens
//! anywhere. The computer that runs the review calls the relay, so nothing
//! has to be able to reach that computer: no port to open, no address on the
//! same network.
//!
//! ```text
//! a phone ── https ──▶ relay ◀── one WebSocket ── the computer ──▶ 127.0.0.1:7350
//! ```
//!
//! The WebSocket carries one HTTP/2 connection the other way around: the
//! relay is its client and the computer its server. So every request is a
//! stream of its own, bodies stream in both directions, and a slow download
//! holds up nothing else.
//!
//! One computer can have several names at the relay, since a review has three
//! origins: its page, and the app before and after the change. They are
//! `r-<id>`, `r-<id>-before`, and `r-<id>-after` under the relay's domain. The
//! id comes from a key that only this computer has, so an address is the same
//! after a restart, and nobody else can take it.
//!
//! - [`client`] is the computer's side.
//! - `server`, with the feature of that name, is the relay.

pub mod client;
mod names;
#[cfg(feature = "server")]
pub mod server;
mod wire;

pub use names::Key;
pub use wire::PATH;
