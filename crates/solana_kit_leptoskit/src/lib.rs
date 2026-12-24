//! <!-- {=solanaKitSummary|trim|linePrefix:"//! ":true} -->
//!
//! Explicit leptoskit RPC transports and optional wallet controls for off-chain Solana Kit
//! clients. Interpreted Wasm guests use typed clients while the native host owns network
//! connections, signing sessions, and platform access; published in lockstep with
//! leptoskit.
//!
//! <!-- {/solanaKitSummary} -->

#![doc(
	html_logo_url = "https://raw.githubusercontent.com/pina-rs/solana_kit/main/assets/brand/solana-kit-mark.png"
)]
#![doc(
	html_favicon_url = "https://raw.githubusercontent.com/pina-rs/solana_kit/main/assets/brand/solana-kit-favicon-32.png"
)]
#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![doc = include_str!("../README.md")]

#[cfg(any(feature = "host", all(feature = "guest", target_arch = "wasm32")))]
mod wire;

#[cfg(all(feature = "guest", target_arch = "wasm32"))]
mod rest_guest;
#[cfg(any(feature = "host", all(feature = "guest", target_arch = "wasm32")))]
mod rest_wire;
#[cfg(all(feature = "guest", target_arch = "wasm32"))]
pub use rest_guest::GuestRest;

#[cfg(any(feature = "host", all(feature = "guest", target_arch = "wasm32")))]
mod socket_wire;
#[cfg(any(feature = "host", all(feature = "guest", target_arch = "wasm32")))]
pub use socket_wire::SocketFailure;

#[cfg(all(feature = "guest", target_arch = "wasm32"))]
mod socket_guest;
#[cfg(all(feature = "guest", target_arch = "wasm32"))]
pub use socket_guest::GuestWebSocket;
#[cfg(all(feature = "guest", target_arch = "wasm32"))]
pub use socket_guest::SocketCall;
#[cfg(all(feature = "guest", target_arch = "wasm32"))]
pub use socket_guest::SocketState;

#[cfg(all(feature = "guest", target_arch = "wasm32"))]
mod socket_session;
#[cfg(all(feature = "guest", target_arch = "wasm32"))]
pub use socket_session::GuestSubscriptionSocket;

#[cfg(feature = "host")]
mod socket_actor;
#[cfg(feature = "host")]
mod socket_driver;
#[cfg(feature = "host")]
pub use socket_driver::SocketCompletion;
#[cfg(feature = "host")]
pub use socket_driver::SocketDriver;
#[cfg(feature = "host")]
pub use socket_driver::SocketLimits;

#[cfg(all(feature = "guest", target_arch = "wasm32"))]
mod guest;
#[cfg(all(feature = "guest", target_arch = "wasm32"))]
pub use guest::GuestExchange;
#[cfg(all(feature = "guest", target_arch = "wasm32"))]
pub use guest::GuestHttp;

#[cfg(all(feature = "wallet-platform", target_arch = "wasm32"))]
mod wallet_platform;
#[cfg(all(feature = "wallet-platform", target_arch = "wasm32"))]
pub use wallet_platform::GuestWalletPlatform;
#[cfg(all(feature = "wallet-platform", target_arch = "wasm32"))]
pub use wallet_platform::WalletPlatformError;

#[cfg(any(
	feature = "wallet-host",
	all(feature = "wallet-session", target_arch = "wasm32")
))]
mod wallet_wire;

/// Native session service with one joined worker and one wallet authority.
#[cfg(feature = "wallet-host")]
pub mod wallet_service;

#[cfg(all(feature = "wallet-session", target_arch = "wasm32"))]
mod wallet_guest;
#[cfg(all(feature = "wallet-session", target_arch = "wasm32"))]
pub use wallet_guest::GuestLocalWallet;
#[cfg(all(feature = "wallet-session", target_arch = "wasm32"))]
pub use wallet_guest::GuestMobileWallet;
#[cfg(all(feature = "wallet-session", target_arch = "wasm32"))]
pub use wallet_guest::WalletSessionError;

/// Optional accessible native wallet view and bounded local action channel.
#[cfg(feature = "wallet-ui")]
pub mod wallet_ui;

#[cfg(feature = "host")]
mod driver;
#[cfg(feature = "host")]
mod host;
#[cfg(feature = "host")]
pub use driver::HostError;
#[cfg(feature = "host")]
pub use driver::HostLimits;
#[cfg(feature = "host")]
pub use driver::HttpCompletion;
#[cfg(feature = "host")]
pub use driver::HttpDriver;

#[cfg(feature = "host")]
pub use driver::Routed;
#[cfg(feature = "host")]
pub use host::HttpHost;
