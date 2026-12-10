//! <!-- {=traceSummary|trim|linePrefix:"//! ":true} -->
//!
//! Portable trace format, compressed codec, text redaction, and replay outcome types for
//! deterministic record-and-replay of native Wasm guests. It has no platform code, so
//! hosts, replayers, CLI commands, and debugger front ends share one format.
//!
//! <!-- {/traceSummary} -->
//!
//! A native leptoskit interface runs as a deterministic Wasm guest inside
//! `WasmHost`: it has no clock, randomness, threads, or I/O of its own.
//! Recording every input that crosses the host boundary into a [`Trace`] lets
//! any machine replay the exact same guest bytes headlessly to reproduce a
//! failure or inspect the tree at any step.
#![doc(
	html_logo_url = "https://raw.githubusercontent.com/leptoskit/leptoskit/main/docs/src/assets/icon.svg"
)]
#![doc(
	html_favicon_url = "https://raw.githubusercontent.com/leptoskit/leptoskit/main/docs/src/assets/mark.svg"
)]

pub mod codec;
pub mod format;
pub mod redaction;
pub mod replay;

pub use codec::CodecError;
pub use codec::MAGIC;
pub use codec::MAX_DECODED_BYTES;
pub use codec::decode;
pub use codec::decode_json;
pub use codec::encode;
pub use codec::encode_json;
pub use codec::encode_json_pretty;
pub use format::CaptureReason;
pub use format::DEFAULT_MAX_TAPE_BYTES;
pub use format::DigestHasher;
pub use format::FORMAT_VERSION;
pub use format::GuestPanic;
pub use format::Header;
pub use format::Input;
pub use format::Observation;
pub use format::ObservationEntry;
pub use format::Outcome;
pub use format::PanicLocation;
pub use format::TapeEntry;
pub use format::Trace;
pub use format::sha256_hex;
pub use redaction::Redaction;
pub use redaction::SECURE_PLACEHOLDER;
pub use redaction::redact;
pub use redaction::redact_secure;
pub use redaction::redact_text;
pub use replay::ReplayOutcome;
pub use replay::TreeFrame;
pub use replay::TreeNode;
pub use replay::TreeSnapshot;
