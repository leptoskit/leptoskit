//! Serializable contracts and domain types shared by the app and backend.
//!
//! Server builds also derive `JsonSchema`, so the published RPC describes it
//! and `leptoskit rpc generate` writes it into every generated client while
//! keeping `schemars` out of client Wasm builds.

use serde::Deserialize;
use serde::Serialize;

/// The response returned by `GET /api/health`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "server", derive(schemars::JsonSchema))]
pub struct Health {
	/// Whether the backend is ready to receive requests.
	pub ready: bool,
}
